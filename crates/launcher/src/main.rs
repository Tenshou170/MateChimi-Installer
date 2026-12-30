#![windows_subsystem = "windows"]

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
    };
    use windows::Win32::System::Threading::{
        CREATE_SUSPENDED, CreateProcessW, PROCESS_INFORMATION, QueueUserAPC, ResumeThread,
        STARTUPINFOW,
    };
    use windows::core::{PCWSTR, PWSTR, s, w};

    fn self_dir() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn read_conf(dir: &Path) -> HashMap<String, String> {
        let mut map = HashMap::new();
        let Ok(text) = std::fs::read_to_string(dir.join("matechimi.conf")) else {
            return map;
        };
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                map.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
        map
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn inject_dll_apc(h_process: HANDLE, h_thread: HANDLE, dll_path: &Path) -> bool {
        let wide = to_wide(&dll_path.to_string_lossy());
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        let remote = unsafe {
            VirtualAllocEx(
                h_process,
                None,
                byte_len,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if remote.is_null() {
            return false;
        }

        let mut written = 0usize;
        let ok = unsafe {
            WriteProcessMemory(
                h_process,
                remote,
                wide.as_ptr().cast(),
                byte_len,
                Some(&mut written),
            )
        };
        if ok.is_err() || written != byte_len {
            unsafe {
                let _ = VirtualFreeEx(h_process, remote, 0, MEM_RELEASE);
            }
            return false;
        }

        let k32 = match unsafe { GetModuleHandleW(w!("kernel32.dll")) } {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = VirtualFreeEx(h_process, remote, 0, MEM_RELEASE);
                }
                return false;
            }
        };
        let Some(load_lib) = (unsafe { GetProcAddress(k32, s!("LoadLibraryW")) }) else {
            unsafe {
                let _ = VirtualFreeEx(h_process, remote, 0, MEM_RELEASE);
            }
            return false;
        };
        let apc_fn: unsafe extern "system" fn(usize) = unsafe { std::mem::transmute(load_lib) };
        let queued = unsafe { QueueUserAPC(Some(apc_fn), h_thread, remote as usize) != 0 };
        if !queued {
            unsafe {
                let _ = VirtualFreeEx(h_process, remote, 0, MEM_RELEASE);
            }
        }
        queued
    }

    pub fn run() -> i32 {
        let dir = self_dir();
        let args: Vec<String> = std::env::args().skip(1).collect();

        // Parse optional `--dmm-launcher <path>` mode
        let mut dmm_launcher: Option<PathBuf> = None;
        let mut forward_args: Vec<String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            if args[i] == "--dmm-launcher" && i + 1 < args.len() {
                dmm_launcher = Some(PathBuf::from(&args[i + 1]));
                i += 2;
                continue;
            }
            forward_args.push(args[i].clone());
            i += 1;
        }

        let (target_exe, inject_dll, pass_args) = if let Some(launcher_path) = dmm_launcher {
            (launcher_path, dir.join("matechimi_dmm_bridge.dll"), forward_args)
        } else if !forward_args.is_empty() && forward_args[0].to_ascii_lowercase().ends_with(".exe") {
            let exe = PathBuf::from(&forward_args[0]);
            (exe, dir.join("matechimi_payload.dll"), forward_args[1..].to_vec())
        } else {
            let conf = read_conf(&dir);
            let game_dir = conf.get("game_dir").map(PathBuf::from).unwrap_or_default();
            let game_exe = conf
                .get("game_exe")
                .map(|s| game_dir.join(s))
                .unwrap_or_else(|| game_dir.join("UmamusumePrettyDerby_Jpn.exe"));
            (game_exe, dir.join("matechimi_payload.dll"), forward_args)
        };

        let mut cmdline = format!("\"{}\"", target_exe.display());
        for a in &pass_args {
            cmdline.push(' ');
            if a.contains(' ') {
                cmdline.push('"');
                cmdline.push_str(a);
                cmdline.push('"');
            } else {
                cmdline.push_str(a);
            }
        }
        let mut cmdline_w = to_wide(&cmdline);
        let target_w = to_wide(&target_exe.to_string_lossy());
        let cwd_w = target_exe.parent().map(|p| to_wide(&p.to_string_lossy()));

        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();

        let created = unsafe {
            CreateProcessW(
                PCWSTR(target_w.as_ptr()),
                Some(PWSTR(cmdline_w.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED,
                None,
                cwd_w.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                &si,
                &mut pi,
            )
        };

        if created.is_err() {
            return 1;
        }

        if inject_dll.is_file() {
            let _ = unsafe { inject_dll_apc(pi.hProcess, pi.hThread, &inject_dll) };
        }

        unsafe {
            let _ = ResumeThread(pi.hThread);
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }

        0
    }
}

fn main() {
    #[cfg(target_os = "windows")]
    std::process::exit(win::run());
}
