pub mod launch_config;
pub mod legacy;
pub mod proxy;
pub mod runtime;
pub mod static_unpack;

use crate::detect::{DetectedDmmLauncher, Target};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallMode {
    Proxy,
    Runtime,
    Static,
}

impl InstallMode {
    pub fn default_for(target: Target) -> Self {
        match target {
            Target::SteamGlobal | Target::KomoeTw => Self::Proxy,
            Target::SteamJp | Target::DmmJp => Self::Runtime,
        }
    }

    pub fn from_cli(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "proxy" => Some(Self::Proxy),
            "runtime" => Some(Self::Runtime),
            "static" => Some(Self::Static),
            _ => None,
        }
    }
}

fn validate_mode(target: Target, mode: InstallMode) -> Result<(), String> {
    let supported = match target {
        Target::SteamGlobal | Target::KomoeTw => mode == InstallMode::Proxy,
        Target::SteamJp => mode == InstallMode::Runtime,
        Target::DmmJp => matches!(mode, InstallMode::Runtime | InstallMode::Static),
    };
    if supported {
        Ok(())
    } else {
        Err(format!(
            "Install mode {mode:?} is not supported for target {}.",
            target.id()
        ))
    }
}

#[derive(Clone, Debug)]
pub enum PostInstallInfo {
    None,
    DmmSetupRequired,
    SteamLaunchOption { applied: bool, command: String },
    DmmWindowsShortcut { shortcuts: Vec<PathBuf> },
    DmmWineGuide { guides: Vec<DmmWineLaunch> },
}

#[derive(Clone, Debug)]
pub struct DmmWineLaunch {
    pub title: String,
    pub command: String,
    pub wrapper_path: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct VerificationReport {
    pub issues: Vec<String>,
}

impl VerificationReport {
    pub fn is_valid(&self) -> bool {
        self.issues.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct InstallReport {
    pub legacy_cleaned: Vec<String>,
    pub post_install: PostInstallInfo,
}

pub struct InstallRequest<'a> {
    pub target: Target,
    pub mode: InstallMode,
    pub game_dir: PathBuf,
    pub external_dir: PathBuf,
    pub hachimi_dll: &'a [u8],
    pub selected_dmm_launchers: Vec<DetectedDmmLauncher>,
    pub custom_target_file: Option<String>,
    pub configure_launch: bool,
}

pub fn execute_install(req: &InstallRequest<'_>) -> Result<InstallReport, String> {
    validate_mode(req.target, req.mode)?;
    let selected_dmm_launchers = if req.target == Target::DmmJp {
        req.selected_dmm_launchers
            .iter()
            .map(|launcher| {
                let path = std::fs::canonicalize(&launcher.exe_path).map_err(|e| {
                    format!(
                        "Could not resolve DMM launcher executable {}: {e}",
                        launcher.exe_path.display()
                    )
                })?;
                if !path.is_file() {
                    return Err(format!(
                        "DMM launcher path is not a file: {}",
                        path.display()
                    ));
                }
                Ok(DetectedDmmLauncher {
                    kind: launcher.kind,
                    exe_path: path,
                })
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        Vec::new()
    };

    let post_install = match (req.target, req.mode) {
        (Target::SteamGlobal | Target::KomoeTw, _) | (_, InstallMode::Proxy) => {
            proxy::install(
                req.target,
                &req.game_dir,
                req.hachimi_dll,
                req.custom_target_file.as_deref(),
            )?;
            Ok(PostInstallInfo::None)
        }
        (Target::SteamJp, InstallMode::Runtime) => {
            runtime::install_steam_jp(&req.game_dir, &req.external_dir, req.hachimi_dll)?;
            if req.configure_launch {
                Ok(launch_config::configure_steam_jp(&req.external_dir))
            } else {
                Ok(PostInstallInfo::SteamLaunchOption {
                    applied: false,
                    command: launch_config::steam_launch_command(&req.external_dir),
                })
            }
        }
        (Target::DmmJp, InstallMode::Runtime) => {
            runtime::install_dmm_jp(
                &req.game_dir,
                &req.external_dir,
                req.hachimi_dll,
                &selected_dmm_launchers,
            )?;
            if req.configure_launch {
                launch_config::configure_dmm(&req.external_dir, &req.selected_dmm_launchers)
            } else {
                Ok(PostInstallInfo::None)
            }
        }
        (Target::DmmJp, InstallMode::Static) => {
            static_unpack::install_dmm_static(
                &req.game_dir,
                &req.external_dir,
                req.hachimi_dll,
                &selected_dmm_launchers,
            )?;
            if req.configure_launch {
                launch_config::configure_dmm(&req.external_dir, &req.selected_dmm_launchers)
            } else {
                Ok(PostInstallInfo::None)
            }
        }
        (Target::SteamJp, InstallMode::Static) => {
            return Err(
                "Static unpack mode is not supported for JP Steam; use runtime mode.".to_owned(),
            );
        }
    };

    let post_install = post_install?;
    let legacy_cleaned = legacy::cleanup_legacy_artifacts(req.target, &req.game_dir);

    Ok(InstallReport {
        legacy_cleaned,
        post_install,
    })
}

pub fn verify_install(
    target: Target,
    mode: InstallMode,
    game_dir: &std::path::Path,
    external_dir: &std::path::Path,
    expected_version: Option<&str>,
) -> Result<VerificationReport, String> {
    validate_mode(target, mode)?;
    let mut report = VerificationReport::default();
    if !game_dir.is_dir() {
        report
            .issues
            .push(format!("Missing game directory {}", game_dir.display()));
    }

    match (target, mode) {
        (Target::SteamGlobal | Target::KomoeTw, InstallMode::Proxy) => {
            check_versioned_dll(
                &mut report,
                &game_dir.join("cri_mana_vpx.dll"),
                expected_version,
            );
            if target == Target::SteamGlobal {
                let appid = game_dir.join("steam_appid.txt");
                match std::fs::read_to_string(&appid) {
                    Ok(contents)
                        if contents.trim() == crate::detect::GLOBAL_STEAM_ID.to_string() => {}
                    Ok(_) => report.issues.push(format!(
                        "{} does not contain Steam app ID {}.",
                        appid.display(),
                        crate::detect::GLOBAL_STEAM_ID
                    )),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        report.issues.push(format!("Missing {}", appid.display()))
                    }
                    Err(err) => return Err(format!("Failed to read {}: {err}", appid.display())),
                }
            }
        }
        (Target::SteamJp, InstallMode::Runtime) => {
            check_runtime_files(
                &mut report,
                target,
                mode,
                game_dir,
                external_dir,
                false,
                expected_version,
            );
        }
        (Target::DmmJp, InstallMode::Runtime) => {
            check_runtime_files(
                &mut report,
                target,
                mode,
                game_dir,
                external_dir,
                true,
                expected_version,
            );
        }
        (Target::DmmJp, InstallMode::Static) => {
            check_runtime_files(
                &mut report,
                target,
                mode,
                game_dir,
                external_dir,
                true,
                expected_version,
            );
            let mask_path = external_dir.join("masked_files.txt");
            let mask = match std::fs::read_to_string(&mask_path) {
                Ok(mask) => mask,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    report
                        .issues
                        .push(format!("Missing {}", mask_path.display()));
                    String::new()
                }
                Err(err) => {
                    return Err(format!("Failed to read {}: {err}", mask_path.display()));
                }
            };
            for rel in mask
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
            {
                let active = game_dir.join(rel);
                let mut backup_name = active.as_os_str().to_os_string();
                backup_name.push(".old");
                let backup = PathBuf::from(backup_name);
                check_file(&mut report, &active);
                check_file(&mut report, &backup);
            }
        }
        _ => unreachable!("install mode was validated"),
    }

    Ok(report)
}

fn check_versioned_dll(
    report: &mut VerificationReport,
    path: &std::path::Path,
    expected_version: Option<&str>,
) {
    check_file(report, path);
    if !path.is_file() {
        return;
    }

    let Some(info) = crate::detect::read_pe_version_info(path) else {
        report.issues.push(format!(
            "Could not read MateChimi version information from {}.",
            path.display()
        ));
        return;
    };
    if !info.is_hachimi_or_matechimi() {
        report.issues.push(format!(
            "{} is not a recognized MateChimi DLL.",
            path.display()
        ));
        return;
    }

    check_product_version(report, path, &info, expected_version);
}

fn check_product_version(
    report: &mut VerificationReport,
    path: &std::path::Path,
    info: &crate::detect::PeVersionInfo,
    expected_version: Option<&str>,
) {
    let Some(installed_version) = info
        .product_version
        .as_deref()
        .filter(|version| !version.trim().is_empty())
    else {
        report.issues.push(format!(
            "{} does not contain a product version.",
            path.display()
        ));
        return;
    };
    let Some(expected_version) = expected_version else {
        report.issues.push(format!(
            "Could not check whether {} is outdated because the current version is unavailable.",
            path.display()
        ));
        return;
    };

    match crate::source::is_version_older(installed_version, expected_version) {
        Some(true) => report.issues.push(format!(
            "{} is outdated (installed {installed_version}, available {expected_version}).",
            path.display()
        )),
        Some(false) => {}
        None => report.issues.push(format!(
            "Could not compare the version of {} ({installed_version}) with {expected_version}.",
            path.display()
        )),
    }
}

fn check_file(report: &mut VerificationReport, path: &std::path::Path) {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => report
            .issues
            .push(format!("{} is not a file.", path.display())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            report.issues.push(format!("Missing {}", path.display()))
        }
        Err(err) => report
            .issues
            .push(format!("Failed to inspect {}: {err}", path.display())),
    }
}

fn check_runtime_files(
    report: &mut VerificationReport,
    target: Target,
    mode: InstallMode,
    game_dir: &std::path::Path,
    external_dir: &std::path::Path,
    include_bridge: bool,
    expected_version: Option<&str>,
) {
    check_versioned_dll(
        report,
        &external_dir.join("plugins").join("hachimi.dll"),
        expected_version,
    );
    for path in [
        external_dir.join("matechimi_launcher.exe"),
        external_dir.join("matechimi_payload.dll"),
    ] {
        check_file(report, &path);
    }
    if include_bridge {
        check_file(report, &external_dir.join("matechimi_dmm_bridge.dll"));
    }

    let config_path = external_dir.join("matechimi.conf");
    let config = match std::fs::read_to_string(&config_path) {
        Ok(config) => config,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            report
                .issues
                .push(format!("Missing {}", config_path.display()));
            return;
        }
        Err(err) => {
            report
                .issues
                .push(format!("Failed to read {}: {err}", config_path.display()));
            return;
        }
    };
    let values = config
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect::<std::collections::HashMap<_, _>>();
    let expected_mode = match mode {
        InstallMode::Runtime => "runtime",
        InstallMode::Static => "static",
        InstallMode::Proxy => "proxy",
    };
    if values.get("mode").copied() != Some(expected_mode) {
        report.issues.push(format!(
            "{} has the wrong install mode.",
            config_path.display()
        ));
    }
    if values.get("target").copied() != Some(target.id()) {
        report.issues.push(format!(
            "{} has the wrong client target.",
            config_path.display()
        ));
    }
    if values.get("game_dir").is_none_or(|value| value.is_empty()) {
        report.issues.push(format!(
            "{} is missing its game directory.",
            config_path.display()
        ));
    } else if values.get("game_dir").is_some_and(|stored| {
        normalize_config_path(stored) != normalize_config_path(&game_dir.to_string_lossy())
    }) {
        report.issues.push(format!(
            "{} points to a different game directory.",
            config_path.display()
        ));
    }
    if include_bridge {
        match values.get("dmm_launchers").copied() {
            Some(launchers) if !launchers.is_empty() => {
                for launcher in launchers
                    .split(';')
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                {
                    check_file(report, &PathBuf::from(launcher));
                }
            }
            _ => report
                .issues
                .push("No DMM launcher is configured.".to_owned()),
        }
    }
}

fn normalize_config_path(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub fn execute_uninstall(
    target: Target,
    mode: InstallMode,
    game_dir: &std::path::Path,
    external_dir: &std::path::Path,
    remove_data_dir: bool,
) -> Result<(), String> {
    validate_mode(target, mode)?;

    match (target, mode) {
        (Target::SteamGlobal | Target::KomoeTw, _) | (_, InstallMode::Proxy) => {
            proxy::uninstall(target, game_dir)?;
        }
        (Target::SteamJp, _) | (Target::DmmJp, InstallMode::Runtime) => {
            runtime::uninstall(external_dir)?;
        }
        (Target::DmmJp, InstallMode::Static) => {
            static_unpack::uninstall_dmm_static(game_dir, external_dir)?;
        }
    }

    let _ = legacy::cleanup_legacy_artifacts(target, game_dir);

    if remove_data_dir {
        for data_dir in [
            game_dir.join("hachimi"),
            external_dir.join("plugins").join("hachimi"),
        ] {
            if data_dir.is_dir() {
                std::fs::remove_dir_all(&data_dir)
                    .map_err(|e| format!("Failed to remove {}: {e}", data_dir.display()))?;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_dir() -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("matechimi-verify-test-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn install_modes_are_rejected_for_unsupported_targets() {
        assert!(validate_mode(Target::SteamGlobal, InstallMode::Runtime).is_err());
        assert!(validate_mode(Target::SteamJp, InstallMode::Proxy).is_err());
        assert!(validate_mode(Target::SteamJp, InstallMode::Static).is_err());
        assert!(validate_mode(Target::DmmJp, InstallMode::Proxy).is_err());

        assert!(validate_mode(Target::SteamGlobal, InstallMode::Proxy).is_ok());
        assert!(validate_mode(Target::KomoeTw, InstallMode::Proxy).is_ok());
        assert!(validate_mode(Target::SteamJp, InstallMode::Runtime).is_ok());
        assert!(validate_mode(Target::DmmJp, InstallMode::Runtime).is_ok());
        assert!(validate_mode(Target::DmmJp, InstallMode::Static).is_ok());
    }

    #[test]
    fn verification_reports_missing_files_and_wrong_mode() {
        let game_dir = test_dir();
        let external_dir = game_dir.join("external");
        std::fs::create_dir_all(external_dir.join("plugins")).unwrap();
        std::fs::write(external_dir.join("plugins/hachimi.dll"), b"dll").unwrap();
        std::fs::write(
            external_dir.join("matechimi.conf"),
            "mode=static\ntarget=dmm_jp\ngame_dir=C:\\Games\\UMPD\n",
        )
        .unwrap();

        let report = verify_install(
            Target::DmmJp,
            InstallMode::Runtime,
            &game_dir,
            &external_dir,
            Some("0.36.0"),
        )
        .unwrap();

        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("wrong install mode"))
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("matechimi_launcher.exe"))
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("matechimi_dmm_bridge.dll"))
        );
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("Could not read MateChimi version"))
        );

        std::fs::remove_dir_all(game_dir).unwrap();
    }

    #[test]
    fn verification_flags_outdated_and_accepts_current_dll_versions() {
        let path = std::path::Path::new("hachimi.dll");
        let mut report = VerificationReport::default();
        let outdated = crate::detect::PeVersionInfo {
            product_name: Some("MateChimi".to_owned()),
            product_version: Some("0.34.1".to_owned()),
        };
        check_product_version(&mut report, path, &outdated, Some("v0.35.0"));
        assert!(report.issues.iter().any(|issue| issue.contains("outdated")));

        report.issues.clear();
        let current = crate::detect::PeVersionInfo {
            product_name: Some("MateChimi".to_owned()),
            product_version: Some("0.35.0".to_owned()),
        };
        check_product_version(&mut report, path, &current, Some("v0.35.0"));
        assert!(report.is_valid());
    }

    #[test]
    fn install_rejects_missing_dmm_launcher_before_writing_files() {
        let game_dir = test_dir();
        let external_dir = game_dir.join("external");
        let missing_launcher = game_dir.join("missing").join("DMMGamePlayer.exe");
        let request = InstallRequest {
            target: Target::DmmJp,
            mode: InstallMode::Runtime,
            game_dir: game_dir.clone(),
            external_dir: external_dir.clone(),
            hachimi_dll: b"dll",
            selected_dmm_launchers: vec![DetectedDmmLauncher {
                kind: crate::detect::DmmLauncherKind::GamePlayer,
                exe_path: missing_launcher,
            }],
            custom_target_file: None,
            configure_launch: true,
        };

        assert!(execute_install(&request).is_err());
        assert!(!external_dir.exists());

        std::fs::remove_dir_all(game_dir).unwrap();
    }
}
