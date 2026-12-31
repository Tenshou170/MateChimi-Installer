//! DMM Game Player / Fast Launcher bridge for MateChimi.
//!
//! Improvements over legacy `umahide`:
//! - Hooks all 6 file APIs (`CreateFileW`, `DeleteFileW`, `GetFileAttributesW`,
//!   `GetFileAttributesExW`, `MoveFileW`, `MoveFileExW`) when `static_mask=true`.
//! - Matches files by normalized full path inside the configured game directory
//!   instead of raw basename matching.
//! - Intercepts `CreateProcessW`, `CreateProcessA`, `ShellExecuteExW`, and
//!   `WinExec` to catch the target game spawn regardless of launcher path.
//! - Chases DMM Game Player / DMM Fast Launcher carrier children (Electron/PyInstaller)
//!   by propagating `matechimi_dmm_bridge.dll` via early-bird `QueueUserAPC`.
//! - Includes a thread-local re-entrancy guard for Wine/Proton safety.

#[cfg(target_os = "windows")]
mod win {
    use minhook::MinHook;
    use std::cell::Cell;
    use std::collections::{HashMap, HashSet};
    use std::ffi::{CStr, c_void};
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
    use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows::Win32::System::LibraryLoader::{
        DisableThreadLibraryCalls, GetModuleFileNameW, GetModuleHandleW, GetProcAddress,
        LoadLibraryW,
    };
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
    };
    use windows::Win32::System::Threading::{
        CREATE_SUSPENDED, CreateThread, PROCESS_INFORMATION, QueueUserAPC, ResumeThread,
        STARTUPINFOW, THREAD_CREATION_FLAGS,
    };
    use windows::Win32::UI::Shell::SHELLEXECUTEINFOW;
    use windows::core::{BOOL, PCSTR, PCWSTR, PWSTR, s, w};

    struct BridgeConfig {
        game_dir_norms: Vec<String>,
        game_exe_lower: String,
        static_mask: bool,
        masked_paths: HashSet<String>,
        payload_dll: PathBuf,
        bridge_dll: PathBuf,
    }

    static CONFIG: OnceLock<BridgeConfig> = OnceLock::new();

    static CREATE_FILE_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static DELETE_FILE_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static GET_FILE_ATTRS_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static GET_FILE_ATTRS_EX_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static MOVE_FILE_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static MOVE_FILE_EX_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static CREATE_PROCESS_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static CREATE_PROCESS_A_ORIG: AtomicUsize = AtomicUsize::new(0);
    static SHELL_EXECUTE_EX_W_ORIG: AtomicUsize = AtomicUsize::new(0);
    static WIN_EXEC_ORIG: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        static IN_LAUNCH_HOOK: Cell<bool> = const { Cell::new(false) };
    }

    type CreateFileWFn =
        unsafe extern "system" fn(PCWSTR, u32, u32, *const c_void, u32, u32, HANDLE) -> HANDLE;
    type DeleteFileWFn = unsafe extern "system" fn(PCWSTR) -> BOOL;
    type GetFileAttrsWFn = unsafe extern "system" fn(PCWSTR) -> u32;
    type GetFileAttrsExWFn = unsafe extern "system" fn(PCWSTR, u32, *mut c_void) -> BOOL;
    type MoveFileWFn = unsafe extern "system" fn(PCWSTR, PCWSTR) -> BOOL;
    type MoveFileExWFn = unsafe extern "system" fn(PCWSTR, PCWSTR, u32) -> BOOL;
    type CreateProcessWFn = unsafe extern "system" fn(
        PCWSTR,
        PWSTR,
        *const c_void,
        *const c_void,
        BOOL,
        u32,
        *const c_void,
        PCWSTR,
        *const STARTUPINFOW,
        *mut PROCESS_INFORMATION,
    ) -> BOOL;
    type CreateProcessAFn = unsafe extern "system" fn(
        PCSTR,
        *mut u8,
        *const c_void,
        *const c_void,
        BOOL,
        u32,
        *const c_void,
        PCSTR,
        *const c_void,
        *mut PROCESS_INFORMATION,
    ) -> BOOL;
    type ShellExecuteExWFn = unsafe extern "system" fn(*mut SHELLEXECUTEINFOW) -> BOOL;
    type WinExecFn = unsafe extern "system" fn(PCSTR, u32) -> u32;

    fn normalize_path(s: &str) -> String {
        s.trim()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn wide_to_string(ptr: *const u16) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while len < 32768 && unsafe { *ptr.add(len) } != 0 {
            len += 1;
        }
        Some(String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(ptr, len)
        }))
    }

    unsafe fn ansi_to_string(ptr: *const u8) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        unsafe { CStr::from_ptr(ptr.cast()).to_str().ok().map(str::to_owned) }
    }

    fn module_dir(hmodule: HMODULE) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32768];
        let len = unsafe { GetModuleFileNameW(Some(hmodule), &mut buf) };
        if len == 0 {
            return None;
        }
        PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))
            .parent()
            .map(Path::to_path_buf)
    }

    fn path_candidates(s: &str) -> Vec<String> {
        let base = normalize_path(s);
        let mut out = vec![base.clone()];
        if s.trim_start().starts_with('/') {
            let z = format!("z:{base}");
            if !out.contains(&z) {
                out.push(z);
            }
        }
        if let Some(pos) = base.find("\\drive_") {
            let rest = &base[pos + "\\drive_".len()..];
            let mut chars = rest.chars();
            if let (Some(drive), Some('\\')) = (chars.next(), chars.next()) {
                if drive.is_ascii_alphabetic() {
                    let mapped = format!("{drive}:\\{}", chars.as_str());
                    if !out.contains(&mapped) {
                        out.push(mapped);
                    }
                }
            }
        }
        out
    }

    fn is_carrier_process(app_lower: &str, cmd_lower: &str) -> bool {
        let markers = [
            "dmmgameplayer.exe",
            "dmmfastlauncher.exe",
            "gamesplayassist.exe",
            "cmd.exe",
            "powershell.exe",
            "pwsh.exe",
        ];
        markers
            .iter()
            .any(|m| app_lower.ends_with(m) || cmd_lower.contains(m))
    }

    fn classify_spawn(app_lower: &str, cmd_lower: &str) -> SpawnKind {
        let Some(cfg) = CONFIG.get() else {
            return SpawnKind::Other;
        };
        let app_cands = path_candidates(app_lower);
        let cmd_cands = path_candidates(cmd_lower);
        let is_game = (!cfg.game_exe_lower.is_empty()
            && (app_lower.ends_with(&cfg.game_exe_lower) || cmd_lower.contains(&cfg.game_exe_lower)))
            || cfg.game_dir_norms.iter().any(|dir| {
                !dir.is_empty()
                    && (app_cands.iter().any(|c| c.starts_with(dir))
                        || cmd_cands.iter().any(|c| c.contains(dir)))
            });
        if is_game {
            return SpawnKind::Game;
        }
        if is_carrier_process(app_lower, cmd_lower) {
            return SpawnKind::Carrier;
        }
        SpawnKind::Other
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum SpawnKind {
        Game,
        Carrier,
        Other,
    }

    unsafe fn maybe_redirect(ptr: PCWSTR) -> Option<Vec<u16>> {
        let cfg = CONFIG.get()?;
        if !cfg.static_mask || cfg.masked_paths.is_empty() {
            return None;
        }
        let raw = unsafe { wide_to_string(ptr.0) }?;
        let norm = normalize_path(&raw);
        if cfg.masked_paths.contains(&norm) {
            Some(to_wide(&format!("{raw}.old")))
        } else {
            None
        }
    }

    unsafe extern "system" fn create_file_w_hook(
        name: PCWSTR,
        access: u32,
        share: u32,
        sa: *const c_void,
        disp: u32,
        flags: u32,
        tmpl: HANDLE,
    ) -> HANDLE {
        let orig: CreateFileWFn =
            unsafe { std::mem::transmute(CREATE_FILE_W_ORIG.load(Ordering::Acquire)) };
        if let Some(alt) = unsafe { maybe_redirect(name) } {
            unsafe { orig(PCWSTR(alt.as_ptr()), access, share, sa, disp, flags, tmpl) }
        } else {
            unsafe { orig(name, access, share, sa, disp, flags, tmpl) }
        }
    }

    unsafe extern "system" fn delete_file_w_hook(name: PCWSTR) -> BOOL {
        let orig: DeleteFileWFn =
            unsafe { std::mem::transmute(DELETE_FILE_W_ORIG.load(Ordering::Acquire)) };
        if let Some(alt) = unsafe { maybe_redirect(name) } {
            unsafe { orig(PCWSTR(alt.as_ptr())) }
        } else {
            unsafe { orig(name) }
        }
    }

    unsafe extern "system" fn get_file_attrs_w_hook(name: PCWSTR) -> u32 {
        let orig: GetFileAttrsWFn =
            unsafe { std::mem::transmute(GET_FILE_ATTRS_W_ORIG.load(Ordering::Acquire)) };
        if let Some(alt) = unsafe { maybe_redirect(name) } {
            unsafe { orig(PCWSTR(alt.as_ptr())) }
        } else {
            unsafe { orig(name) }
        }
    }

    unsafe extern "system" fn get_file_attrs_ex_w_hook(
        name: PCWSTR,
        level: u32,
        info: *mut c_void,
    ) -> BOOL {
        let orig: GetFileAttrsExWFn =
            unsafe { std::mem::transmute(GET_FILE_ATTRS_EX_W_ORIG.load(Ordering::Acquire)) };
        if let Some(alt) = unsafe { maybe_redirect(name) } {
            unsafe { orig(PCWSTR(alt.as_ptr()), level, info) }
        } else {
            unsafe { orig(name, level, info) }
        }
    }

    unsafe extern "system" fn move_file_w_hook(existing: PCWSTR, new_name: PCWSTR) -> BOOL {
        let orig: MoveFileWFn =
            unsafe { std::mem::transmute(MOVE_FILE_W_ORIG.load(Ordering::Acquire)) };
        if let Some(alt) = unsafe { maybe_redirect(new_name) } {
            unsafe { orig(existing, PCWSTR(alt.as_ptr())) }
        } else {
            unsafe { orig(existing, new_name) }
        }
    }

    unsafe extern "system" fn move_file_ex_w_hook(
        existing: PCWSTR,
        new_name: PCWSTR,
        flags: u32,
    ) -> BOOL {
        let orig: MoveFileExWFn =
            unsafe { std::mem::transmute(MOVE_FILE_EX_W_ORIG.load(Ordering::Acquire)) };
        if let Some(alt) = unsafe { maybe_redirect(new_name) } {
            unsafe { orig(existing, PCWSTR(alt.as_ptr()), flags) }
        } else {
            unsafe { orig(existing, new_name, flags) }
        }
    }

    unsafe fn inject_dll_apc(pi: &PROCESS_INFORMATION, dll_path: &Path) -> bool {
        if !dll_path.is_file() {
            return false;
        }
        let wide = to_wide(&dll_path.to_string_lossy());
        let byte_len = wide.len() * std::mem::size_of::<u16>();
        let remote = unsafe {
            VirtualAllocEx(
                pi.hProcess,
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
        if unsafe {
            WriteProcessMemory(
                pi.hProcess,
                remote,
                wide.as_ptr().cast(),
                byte_len,
                Some(&mut written),
            )
        }
        .is_err()
            || written != byte_len
        {
            unsafe {
                let _ = VirtualFreeEx(pi.hProcess, remote, 0, MEM_RELEASE);
            }
            return false;
        }
        let Ok(k32) = (unsafe { GetModuleHandleW(w!("kernel32.dll")) }) else {
            unsafe {
                let _ = VirtualFreeEx(pi.hProcess, remote, 0, MEM_RELEASE);
            }
            return false;
        };
        let Some(load_lib) = (unsafe { GetProcAddress(k32, s!("LoadLibraryW")) }) else {
            unsafe {
                let _ = VirtualFreeEx(pi.hProcess, remote, 0, MEM_RELEASE);
            }
            return false;
        };
        let apc_fn: unsafe extern "system" fn(usize) = unsafe { std::mem::transmute(load_lib) };
        let queued = unsafe { QueueUserAPC(Some(apc_fn), pi.hThread, remote as usize) != 0 };
        if !queued {
            unsafe {
                let _ = VirtualFreeEx(pi.hProcess, remote, 0, MEM_RELEASE);
            }
        }
        queued
    }

    unsafe fn post_spawn_inject(kind: SpawnKind, pi: *mut PROCESS_INFORMATION, already_suspended: bool) {
        if pi.is_null() {
            return;
        }
        if let Some(cfg) = CONFIG.get() {
            let dll = match kind {
                SpawnKind::Game => &cfg.payload_dll,
                SpawnKind::Carrier => &cfg.bridge_dll,
                SpawnKind::Other => return,
            };
            let _ = unsafe { inject_dll_apc(&*pi, dll) };
        }
        if !already_suspended {
            unsafe {
                let _ = ResumeThread((*pi).hThread);
            }
        }
    }

    unsafe extern "system" fn create_process_w_hook(
        app_name: PCWSTR,
        cmd_line: PWSTR,
        pa: *const c_void,
        ta: *const c_void,
        inherit: BOOL,
        flags: u32,
        env: *const c_void,
        cwd: PCWSTR,
        si: *const STARTUPINFOW,
        pi: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        let orig: CreateProcessWFn =
            unsafe { std::mem::transmute(CREATE_PROCESS_W_ORIG.load(Ordering::Acquire)) };

        if IN_LAUNCH_HOOK.with(|c| c.get()) {
            return unsafe { orig(app_name, cmd_line, pa, ta, inherit, flags, env, cwd, si, pi) };
        }
        IN_LAUNCH_HOOK.with(|c| c.set(true));

        let app = unsafe { wide_to_string(app_name.0) }.unwrap_or_default().to_ascii_lowercase();
        let cmd = unsafe { wide_to_string(cmd_line.0) }.unwrap_or_default().to_ascii_lowercase();
        let kind = classify_spawn(&app, &cmd);
        let already_suspended = (flags & CREATE_SUSPENDED.0) != 0;
        let launch_flags = if kind != SpawnKind::Other {
            flags | CREATE_SUSPENDED.0
        } else {
            flags
        };

        let result = unsafe {
            orig(app_name, cmd_line, pa, ta, inherit, launch_flags, env, cwd, si, pi)
        };
        if result.as_bool() && kind != SpawnKind::Other {
            unsafe { post_spawn_inject(kind, pi, already_suspended) };
        }

        IN_LAUNCH_HOOK.with(|c| c.set(false));
        result
    }

    unsafe extern "system" fn create_process_a_hook(
        app_name: PCSTR,
        cmd_line: *mut u8,
        pa: *const c_void,
        ta: *const c_void,
        inherit: BOOL,
        flags: u32,
        env: *const c_void,
        cwd: PCSTR,
        si: *const c_void,
        pi: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        let orig: CreateProcessAFn =
            unsafe { std::mem::transmute(CREATE_PROCESS_A_ORIG.load(Ordering::Acquire)) };

        if IN_LAUNCH_HOOK.with(|c| c.get()) {
            return unsafe { orig(app_name, cmd_line, pa, ta, inherit, flags, env, cwd, si, pi) };
        }
        IN_LAUNCH_HOOK.with(|c| c.set(true));

        let app = unsafe { ansi_to_string(app_name.0) }.unwrap_or_default().to_ascii_lowercase();
        let cmd = unsafe { ansi_to_string(cmd_line) }.unwrap_or_default().to_ascii_lowercase();
        let kind = classify_spawn(&app, &cmd);
        let already_suspended = (flags & CREATE_SUSPENDED.0) != 0;
        let launch_flags = if kind != SpawnKind::Other {
            flags | CREATE_SUSPENDED.0
        } else {
            flags
        };

        let result = unsafe {
            orig(app_name, cmd_line, pa, ta, inherit, launch_flags, env, cwd, si, pi)
        };
        if result.as_bool() && kind != SpawnKind::Other {
            unsafe { post_spawn_inject(kind, pi, already_suspended) };
        }

        IN_LAUNCH_HOOK.with(|c| c.set(false));
        result
    }

    unsafe extern "system" fn shell_execute_ex_w_hook(info: *mut SHELLEXECUTEINFOW) -> BOOL {
        let orig: ShellExecuteExWFn =
            unsafe { std::mem::transmute(SHELL_EXECUTE_EX_W_ORIG.load(Ordering::Acquire)) };
        if info.is_null() || IN_LAUNCH_HOOK.with(|c| c.get()) {
            return unsafe { orig(info) };
        }

        let file = unsafe { wide_to_string((*info).lpFile.0) }.unwrap_or_default();
        let params = unsafe { wide_to_string((*info).lpParameters.0) }.unwrap_or_default();
        let kind = classify_spawn(&file.to_ascii_lowercase(), &params.to_ascii_lowercase());
        if kind == SpawnKind::Other {
            return unsafe { orig(info) };
        }

        let cmd = if params.is_empty() {
            format!("\"{file}\"")
        } else {
            format!("\"{file}\" {params}")
        };
        let mut cmd_w = to_wide(&cmd);
        let file_w = to_wide(&file);
        let cwd_w = unsafe { wide_to_string((*info).lpDirectory.0) }.map(|s| to_wide(&s));
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        let ok = unsafe {
            create_process_w_hook(
                PCWSTR(file_w.as_ptr()),
                PWSTR(cmd_w.as_mut_ptr()),
                std::ptr::null(),
                std::ptr::null(),
                BOOL(0),
                0,
                std::ptr::null(),
                cwd_w.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                &si,
                &mut pi,
            )
        };
        if ok.as_bool() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(pi.hThread);
                let _ = windows::Win32::Foundation::CloseHandle(pi.hProcess);
            }
            return BOOL(1);
        }
        unsafe { orig(info) }
    }

    unsafe extern "system" fn win_exec_hook(cmd_line: PCSTR, cmd_show: u32) -> u32 {
        let orig: WinExecFn =
            unsafe { std::mem::transmute(WIN_EXEC_ORIG.load(Ordering::Acquire)) };
        if IN_LAUNCH_HOOK.with(|c| c.get()) {
            return unsafe { orig(cmd_line, cmd_show) };
        }
        let cmd = unsafe { ansi_to_string(cmd_line.0) }.unwrap_or_default();
        if classify_spawn("", &cmd.to_ascii_lowercase()) == SpawnKind::Other {
            return unsafe { orig(cmd_line, cmd_show) };
        }
        let mut cmd_w = to_wide(&cmd);
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        let ok = unsafe {
            create_process_w_hook(
                PCWSTR::null(),
                PWSTR(cmd_w.as_mut_ptr()),
                std::ptr::null(),
                std::ptr::null(),
                BOOL(0),
                0,
                std::ptr::null(),
                PCWSTR::null(),
                &si,
                &mut pi,
            )
        };
        if ok.as_bool() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(pi.hThread);
                let _ = windows::Win32::Foundation::CloseHandle(pi.hProcess);
            }
            33
        } else {
            unsafe { orig(cmd_line, cmd_show) }
        }
    }

    pub unsafe fn init(hmodule: HMODULE) {
        let Some(base_dir) = module_dir(hmodule) else {
            return;
        };

        let mut kv = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(base_dir.join("matechimi.conf")) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    kv.insert(k.trim().to_owned(), v.trim().to_owned());
                }
            }
        }

        let game_dir = kv.get("game_dir").cloned().unwrap_or_default();
        let game_dir_norms = if game_dir.is_empty() {
            Vec::new()
        } else {
            path_candidates(&game_dir)
        };
        let game_exe_lower = kv
            .get("game_exe")
            .cloned()
            .unwrap_or_else(|| "umamusume.exe".to_owned())
            .to_ascii_lowercase();
        let static_mask = kv.get("static_mask").is_some_and(|v| v == "true");

        let mut masked_paths = HashSet::new();
        if static_mask && !game_dir.is_empty() {
            if let Ok(mask_text) = std::fs::read_to_string(base_dir.join("masked_files.txt")) {
                for rel in mask_text.lines().map(str::trim).filter(|s| !s.is_empty()) {
                    let full = Path::new(&game_dir).join(rel);
                    for cand in path_candidates(&full.to_string_lossy()) {
                        masked_paths.insert(cand);
                    }
                }
            }
        }

        let _ = CONFIG.set(BridgeConfig {
            game_dir_norms,
            game_exe_lower,
            static_mask,
            masked_paths,
            payload_dll: base_dir.join("matechimi_payload.dll"),
            bridge_dll: base_dir.join("matechimi_dmm_bridge.dll"),
        });

        let Ok(k32) = (unsafe { GetModuleHandleW(w!("kernel32.dll")) }) else {
            return;
        };
        let shell32 = unsafe { GetModuleHandleW(w!("shell32.dll")) }
            .or_else(|_| unsafe { LoadLibraryW(w!("shell32.dll")) })
            .ok();

        unsafe {
            let install_in = |module: HMODULE,
                              name: &CStr,
                              detour: *mut c_void,
                              slot: &AtomicUsize| {
                if let Some(proc) = GetProcAddress(module, windows::core::PCSTR(name.as_ptr().cast()))
                {
                    if let Ok(orig) = MinHook::create_hook(proc as *mut c_void, detour) {
                        slot.store(orig as usize, Ordering::Release);
                    }
                }
            };

            install_in(k32, c"CreateProcessW", create_process_w_hook as *mut c_void, &CREATE_PROCESS_W_ORIG);
            install_in(k32, c"CreateProcessA", create_process_a_hook as *mut c_void, &CREATE_PROCESS_A_ORIG);
            install_in(k32, c"WinExec", win_exec_hook as *mut c_void, &WIN_EXEC_ORIG);
            if let Some(s32) = shell32 {
                install_in(
                    s32,
                    c"ShellExecuteExW",
                    shell_execute_ex_w_hook as *mut c_void,
                    &SHELL_EXECUTE_EX_W_ORIG,
                );
            }

            if static_mask {
                install_in(k32, c"CreateFileW", create_file_w_hook as *mut c_void, &CREATE_FILE_W_ORIG);
                install_in(k32, c"DeleteFileW", delete_file_w_hook as *mut c_void, &DELETE_FILE_W_ORIG);
                install_in(k32, c"GetFileAttributesW", get_file_attrs_w_hook as *mut c_void, &GET_FILE_ATTRS_W_ORIG);
                install_in(k32, c"GetFileAttributesExW", get_file_attrs_ex_w_hook as *mut c_void, &GET_FILE_ATTRS_EX_W_ORIG);
                install_in(k32, c"MoveFileW", move_file_w_hook as *mut c_void, &MOVE_FILE_W_ORIG);
                install_in(k32, c"MoveFileExW", move_file_ex_w_hook as *mut c_void, &MOVE_FILE_EX_W_ORIG);
            }
            let _ = MinHook::enable_all_hooks();
        }
    }

    unsafe extern "system" fn init_thread(param: *mut c_void) -> u32 {
        unsafe { init(HMODULE(param)) };
        0
    }

    /// Spawns initialization outside the `DllMain` loader lock to avoid
    /// deadlocks during file I/O, `LoadLibraryW`, and MinHook patching.
    pub unsafe fn schedule_init(hmodule: HMODULE) {
        unsafe {
            let _ = DisableThreadLibraryCalls(hmodule);
            if let Ok(thread) = CreateThread(
                None,
                0,
                Some(init_thread),
                Some(hmodule.0),
                THREAD_CREATION_FLAGS(0),
                None,
            ) {
                let _ = CloseHandle(thread);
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
            win::schedule_init(hmodule);
        }
    }
    windows::core::BOOL(1)
}
