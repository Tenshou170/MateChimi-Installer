//! Unified runtime payload & plugin loader for MateChimi.
//!
//! When injected into a suspended JP game process via early-bird APC:
//! 1. In `DllMain` (holding the loader lock), we ONLY record paths and patch
//!    the executable's PE entry point with a 14-byte x86-64 absolute JMP to
//!    `launch_unity` — keeping the CrackProof unpacker stub from ever running
//!    and avoiding loader-lock deadlocks.
//! 2. Once the OS resumes the main thread, execution jumps directly to
//!    `launch_unity()` (outside the loader lock), which loads `plugins/*.dll`
//!    (including MateChimi's `hachimi.dll`), loads `UnityPlayer.dll`, strips
//!    `argv[0]` from the command line, and calls `UnityMain`.

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Environment::GetCommandLineW;
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW, SetDllDirectoryW,
    };
    use windows::Win32::System::Memory::{
        PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect,
    };
    use windows::core::{PCWSTR, s, w};

    type UnityMainFn = unsafe extern "system" fn(
        h_instance: isize,
        h_prev_instance: *mut c_void,
        lp_cmd_line: *const u16,
        n_show_cmd: i32,
    ) -> i32;

    static PAYLOAD_DIR: OnceLock<PathBuf> = OnceLock::new();
    static GAME_DIR: OnceLock<PathBuf> = OnceLock::new();

    fn module_dir(hmodule: Option<HMODULE>) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32768];
        let len = unsafe { GetModuleFileNameW(hmodule, &mut buf) };
        if len == 0 {
            return None;
        }
        PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))
            .parent()
            .map(Path::to_path_buf)
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Reads the host executable's `AddressOfEntryPoint` from its PE header.
    unsafe fn get_host_entry_point() -> Option<*mut u8> {
        let base = unsafe { GetModuleHandleW(None).ok()? }.0 as *const u8;
        if base.is_null() {
            return None;
        }
        // DOS header magic "MZ"
        if unsafe { *(base as *const u16) } != 0x5A4D {
            return None;
        }
        let e_lfanew = unsafe { *(base.add(0x3C) as *const i32) } as isize;
        if e_lfanew <= 0 {
            return None;
        }
        let nt = unsafe { base.offset(e_lfanew) };
        // PE signature "PE\0\0"
        if unsafe { *(nt as *const u32) } != 0x0000_4550 {
            return None;
        }
        // OptionalHeader starts at nt + 24; AddressOfEntryPoint is at +16
        let opt = unsafe { nt.add(24) };
        let ep_rva = unsafe { *(opt.add(16) as *const u32) } as usize;
        if ep_rva == 0 {
            return None;
        }
        Some(unsafe { base.add(ep_rva) as *mut u8 })
    }

    unsafe fn strip_argv0(cmdline: *const u16) -> *const u16 {
        if cmdline.is_null() {
            return cmdline;
        }
        let mut p = cmdline;
        unsafe {
            if *p == b'"' as u16 {
                p = p.add(1);
                while *p != 0 && *p != b'"' as u16 {
                    p = p.add(1);
                }
                if *p == b'"' as u16 {
                    p = p.add(1);
                }
            } else {
                while *p != 0 && *p != b' ' as u16 && *p != b'\t' as u16 {
                    p = p.add(1);
                }
            }
            while *p == b' ' as u16 || *p == b'\t' as u16 {
                p = p.add(1);
            }
        }
        p
    }

    fn load_plugins() {
        let Some(base_dir) = PAYLOAD_DIR.get() else {
            return;
        };
        let plugins_dir = base_dir.join("plugins");
        if !plugins_dir.is_dir() {
            return;
        }

        let plugins_w = to_wide(&plugins_dir.to_string_lossy());
        unsafe {
            let _ = SetDllDirectoryW(PCWSTR(plugins_w.as_ptr()));
        }

        if let Ok(entries) = std::fs::read_dir(&plugins_dir) {
            let mut dlls: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
                })
                .collect();
            dlls.sort();

            for dll in dlls {
                let w = to_wide(&dll.to_string_lossy());
                unsafe {
                    let _ = LoadLibraryW(PCWSTR(w.as_ptr()));
                }
            }
        }

        unsafe {
            let _ = SetDllDirectoryW(PCWSTR::null());
        }
    }

    unsafe extern "system" fn launch_unity() -> ! {
        // Safe to call LoadLibraryW here: we are outside the DllMain loader lock.
        load_plugins();

        let unity_mod = if let Some(game_dir) = GAME_DIR.get() {
            let unity_path = to_wide(&game_dir.join("UnityPlayer.dll").to_string_lossy());
            unsafe { LoadLibraryW(PCWSTR(unity_path.as_ptr())) }
                .or_else(|_| unsafe { LoadLibraryW(w!("UnityPlayer.dll")) })
        } else {
            unsafe { LoadLibraryW(w!("UnityPlayer.dll")) }
        };

        let exit_code = match unity_mod {
            Ok(hmod) => match unsafe { GetProcAddress(hmod, s!("UnityMain")) } {
                Some(proc) => {
                    let unity_main: UnityMainFn = unsafe { std::mem::transmute(proc) };
                    let h_instance = unsafe { GetModuleHandleW(None) }
                        .map(|h| h.0 as isize)
                        .unwrap_or(0);
                    let raw_cmd = unsafe { GetCommandLineW() };
                    let args_cmd = unsafe { strip_argv0(raw_cmd.0) };
                    unsafe { unity_main(h_instance, std::ptr::null_mut(), args_cmd, 10) }
                }
                None => 1,
            },
            Err(_) => 1,
        };

        std::process::exit(exit_code);
    }

    pub unsafe fn init(hmodule: HMODULE) {
        if let Some(dir) = module_dir(Some(hmodule)) {
            let _ = PAYLOAD_DIR.set(dir);
        }
        if let Some(dir) = module_dir(None) {
            let _ = GAME_DIR.set(dir);
        }

        let Some(ep) = (unsafe { get_host_entry_point() }) else {
            return;
        };

        let mut old_prot = PAGE_PROTECTION_FLAGS(0);
        if unsafe { VirtualProtect(ep.cast(), 14, PAGE_EXECUTE_READWRITE, &mut old_prot) }.is_ok() {
            let target = launch_unity as *const () as u64;
            let bytes = target.to_le_bytes();
            unsafe {
                // x86-64 absolute indirect JMP: FF 25 00 00 00 00 <8-byte addr>
                *ep.add(0) = 0xFF;
                *ep.add(1) = 0x25;
                *ep.add(2) = 0x00;
                *ep.add(3) = 0x00;
                *ep.add(4) = 0x00;
                *ep.add(5) = 0x00;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ep.add(6), 8);
                let _ = VirtualProtect(ep.cast(), 14, old_prot, &mut old_prot);
            }
        }
    }
}

#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(
    hmodule: windows::Win32::Foundation::HMODULE,
    call_reason: u32,
    _reserved: *mut core::ffi::c_void,
) -> windows::core::BOOL {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if call_reason == DLL_PROCESS_ATTACH {
        unsafe {
            win::init(hmodule);
        }
    }
    windows::core::BOOL(1)
}
