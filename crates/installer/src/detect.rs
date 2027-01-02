use serde_json::Value;
use std::path::{Path, PathBuf};

pub const JP_STEAM_ID: u32 = 3564400;
pub const GLOBAL_STEAM_ID: u32 = 3224770;
#[cfg(target_os = "windows")]
const KOMOE_REG_KEY: &str = r"Software\komoemumamusume";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Target {
    DmmJp,
    SteamJp,
    SteamGlobal,
    KomoeTw,
}

impl Target {
    pub const ALL: &[Self] = &[Self::DmmJp, Self::SteamJp, Self::SteamGlobal, Self::KomoeTw];

    pub fn id(self) -> &'static str {
        match self {
            Self::DmmJp => "dmm_jp",
            Self::SteamJp => "steam_jp",
            Self::SteamGlobal => "steam_global",
            Self::KomoeTw => "komoe_tw",
        }
    }

    pub fn exe_name(self) -> &'static str {
        match self {
            Self::DmmJp => "umamusume.exe",
            Self::SteamJp => "UmamusumePrettyDerby_Jpn.exe",
            Self::SteamGlobal => "UmamusumePrettyDerby.exe",
            Self::KomoeTw => "komoeumamusume.exe",
        }
    }

    pub fn proxy_dll_name(self) -> Option<&'static str> {
        match self {
            Self::SteamGlobal | Self::KomoeTw => Some("cri_mana_vpx.dll"),
            Self::DmmJp | Self::SteamJp => None,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn supports_static(self) -> bool {
        matches!(self, Self::DmmJp)
    }

    pub fn is_proxy(self) -> bool {
        matches!(self, Self::SteamGlobal | Self::KomoeTw)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DmmLauncherKind {
    GamePlayer,
    FastLauncher,
}

impl DmmLauncherKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::GamePlayer => "DMM Game Player",
            Self::FastLauncher => "DMM Fast Launcher",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DetectedDmmLauncher {
    pub kind: DmmLauncherKind,
    pub exe_path: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct PeVersionInfo {
    pub product_name: Option<String>,
    pub product_version: Option<String>,
}

impl PeVersionInfo {
    pub fn is_hachimi_or_matechimi(&self) -> bool {
        matches!(
            self.product_name.as_deref(),
            Some("Hachimi" | "Hachimi Edge" | "MateChimi")
        )
    }
}

pub fn is_running_under_wine() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        use windows::core::{s, w};
        unsafe {
            let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
                return false;
            };
            GetProcAddress(ntdll, s!("wine_get_version")).is_some()
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn default_external_dir(target: Target) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    base.join("MateChimi").join(target.id())
}

pub fn read_pe_version_info(path: &Path) -> Option<PeVersionInfo> {
    let map = pelite::FileMap::open(path).ok()?;
    let pe = pelite::PeFile::from_bytes(map.as_ref()).ok()?;
    let resources = pe.resources().ok()?;
    let vi = resources.version_info().ok()?;
    let lang = pelite::resources::version_info::Language {
        lang_id: 0x0000,
        charset_id: 0x04b0,
    };
    Some(PeVersionInfo {
        product_name: vi.value(lang, "ProductName").map(|s| s.to_owned()),
        product_version: vi.value(lang, "ProductVersion").map(|s| s.to_owned()),
    })
}

pub fn detect_target_from_path(path: &Path) -> Option<Target> {
    for target in Target::ALL {
        if path.join(target.exe_name()).is_file() {
            return Some(*target);
        }
    }
    None
}

pub fn detect_install_dir(target: Target) -> Option<PathBuf> {
    match target {
        Target::DmmJp => detect_dmm_install_dir(),
        Target::SteamJp => detect_steam_install_dir(JP_STEAM_ID),
        Target::SteamGlobal => detect_steam_install_dir(GLOBAL_STEAM_ID),
        Target::KomoeTw => detect_komoe_install_dir(),
    }
}

pub fn detect_dmm_install_dir() -> Option<PathBuf> {
    let roaming = roaming_app_data()?;
    let cfg_path = roaming.join("dmmgameplayer5").join("dmmgame.cnf");
    let text = std::fs::read_to_string(cfg_path).ok()?;
    parse_dmm_game_dir(&text)
}

pub fn parse_dmm_game_dir(json_text: &str) -> Option<PathBuf> {
    let root: Value = serde_json::from_str(json_text).ok()?;
    let contents = root.get("contents")?.as_array()?;
    for item in contents {
        if item.get("productId").and_then(Value::as_str) == Some("umamusume") {
            let path = PathBuf::from(item.get("detail")?.get("path")?.as_str()?);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    None
}

pub fn detect_steam_install_dir(app_id: u32) -> Option<PathBuf> {
    let steam_dir = steamlocate::SteamDir::locate().ok()?;
    let (app, lib) = steam_dir.find_app(app_id).ok()??;
    let path = lib.resolve_app_dir(&app);
    path.is_dir().then_some(path)
}

pub fn detect_steam_dir() -> Option<PathBuf> {
    steamlocate::SteamDir::locate()
        .ok()
        .map(|s| s.path().to_path_buf())
}

#[cfg(target_os = "windows")]
pub fn detect_komoe_install_dir() -> Option<PathBuf> {
    read_hkcu_string(KOMOE_REG_KEY, "GameInstallPath").map(PathBuf::from)
}

#[cfg(not(target_os = "windows"))]
pub fn detect_komoe_install_dir() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "windows")]
fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegOpenKeyExW,
    };
    use windows::core::HSTRING;

    let subkey_w = HSTRING::from(subkey);
    let value_w = HSTRING::from(value_name);
    let mut hkey = HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &subkey_w, Some(0), KEY_READ, &mut hkey) };
    if status.is_err() {
        return None;
    }

    let mut size: u32 = 0;
    let _ = unsafe {
        RegGetValueW(
            hkey,
            None,
            &value_w,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if size == 0 {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        return None;
    }

    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let status = unsafe {
        RegGetValueW(
            hkey,
            None,
            &value_w,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if status.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

pub fn detect_dmm_launchers() -> Vec<DetectedDmmLauncher> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = roaming_app_data();
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let program_files_x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
    let (candidates_gp, candidates_fl) = dmm_launcher_candidates(
        local.as_deref(),
        roaming.as_deref(),
        program_files.as_deref(),
        program_files_x86.as_deref(),
    );

    let mut found = Vec::new();
    if let Some(exe) = candidates_gp.into_iter().find(|p| p.is_file()) {
        found.push(DetectedDmmLauncher {
            kind: DmmLauncherKind::GamePlayer,
            exe_path: exe,
        });
    }
    if let Some(exe) = candidates_fl.into_iter().find(|p| p.is_file()) {
        found.push(DetectedDmmLauncher {
            kind: DmmLauncherKind::FastLauncher,
            exe_path: exe,
        });
    }

    found
}

fn dmm_launcher_candidates(
    local: Option<&Path>,
    roaming: Option<&Path>,
    program_files: Option<&Path>,
    program_files_x86: Option<&Path>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut candidates_gp = Vec::new();
    let mut candidates_fl = Vec::new();

    if let Some(local) = local {
        candidates_gp.push(
            local
                .join("Programs")
                .join("DMMGamePlayer")
                .join("DMMGamePlayer.exe"),
        );
        candidates_fl.push(
            local
                .join("Programs")
                .join("DMMFastLauncher")
                .join("DMMFastLauncher.exe"),
        );
        candidates_fl.push(local.join("DMMFastLauncher").join("DMMFastLauncher.exe"));
    }
    if let Some(roaming) = roaming {
        candidates_fl.push(
            roaming
                .join("DMMGamePlayerFastLauncher")
                .join("DMMGamePlayerFastLauncher.exe"),
        );
    }
    for program_files in [program_files, program_files_x86].into_iter().flatten() {
        candidates_gp.push(
            program_files
                .join("DMMGamePlayer")
                .join("DMMGamePlayer.exe"),
        );
        candidates_fl.push(
            program_files
                .join("DMMFastLauncher")
                .join("DMMFastLauncher.exe"),
        );
    }

    (candidates_gp, candidates_fl)
}

fn roaming_app_data() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{
            FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        };
        let pwstr =
            unsafe { SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, None).ok()? };
        let s = unsafe { pwstr.to_string() };
        unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
        Some(PathBuf::from(s.ok()?))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
}

pub fn is_process_running(exe_name: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        let snap = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
            Ok(h) => h,
            Err(_) => return false,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        if unsafe { Process32FirstW(snap, &mut entry) }.is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if name.eq_ignore_ascii_case(exe_name) {
                    found = true;
                    break;
                }
                if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        unsafe {
            let _ = CloseHandle(snap);
        }
        found
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exe_name;
        false
    }
}

pub fn is_any_game_running() -> bool {
    Target::ALL.iter().any(|t| is_process_running(t.exe_name()))
}

pub fn is_steam_running() -> bool {
    is_process_running("steam.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_mode_matrix_matches_plan() {
        assert!(!Target::SteamJp.supports_static());
        assert!(!Target::SteamJp.is_proxy());
        assert!(Target::DmmJp.supports_static());
        assert!(!Target::DmmJp.is_proxy());
        assert!(Target::SteamGlobal.is_proxy());
        assert!(Target::KomoeTw.is_proxy());
    }

    #[test]
    fn fast_launcher_candidates_include_standard_roaming_install() {
        let roaming = Path::new("C:/Users/user/AppData/Roaming");
        let (_, candidates) = dmm_launcher_candidates(None, Some(roaming), None, None);

        assert_eq!(
            candidates,
            vec![
                roaming
                    .join("DMMGamePlayerFastLauncher")
                    .join("DMMGamePlayerFastLauncher.exe")
            ]
        );
    }
}
