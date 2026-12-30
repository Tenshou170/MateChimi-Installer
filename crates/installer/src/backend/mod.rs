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

#[derive(Clone, Debug)]
pub enum PostInstallInfo {
    None,
    SteamLaunchOption {
        applied: bool,
        command: String,
    },
    DmmWindowsShortcut {
        shortcuts: Vec<PathBuf>,
    },
    DmmWineGuide {
        command: String,
        wrapper_path: Option<PathBuf>,
    },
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
    let legacy_cleaned = legacy::cleanup_legacy_artifacts(req.target, &req.game_dir);

    let post_install = match (req.target, req.mode) {
        (Target::SteamGlobal | Target::KomoeTw, _) | (_, InstallMode::Proxy) => {
            proxy::install(
                req.target,
                &req.game_dir,
                req.hachimi_dll,
                req.custom_target_file.as_deref(),
            )?;
            PostInstallInfo::None
        }
        (Target::SteamJp, InstallMode::Runtime) => {
            runtime::install_steam_jp(&req.game_dir, &req.external_dir, req.hachimi_dll)?;
            if req.configure_launch {
                launch_config::configure_steam_jp(&req.external_dir)
            } else {
                PostInstallInfo::SteamLaunchOption {
                    applied: false,
                    command: launch_config::steam_launch_command(&req.external_dir),
                }
            }
        }
        (Target::DmmJp, InstallMode::Runtime) => {
            runtime::install_dmm_jp(
                &req.game_dir,
                &req.external_dir,
                req.hachimi_dll,
                &req.selected_dmm_launchers,
            )?;
            if req.configure_launch {
                launch_config::configure_dmm(&req.external_dir, &req.selected_dmm_launchers)
            } else {
                PostInstallInfo::None
            }
        }
        (Target::DmmJp, InstallMode::Static) => {
            static_unpack::install_dmm_static(
                &req.game_dir,
                &req.external_dir,
                req.hachimi_dll,
                &req.selected_dmm_launchers,
            )?;
            if req.configure_launch {
                launch_config::configure_dmm(&req.external_dir, &req.selected_dmm_launchers)
            } else {
                PostInstallInfo::None
            }
        }
        (Target::SteamJp, InstallMode::Static) => {
            return Err("Static unpack mode is not supported for JP Steam; use runtime mode.".to_owned());
        }
    };

    Ok(InstallReport {
        legacy_cleaned,
        post_install,
    })
}

pub fn execute_uninstall(
    target: Target,
    mode: InstallMode,
    game_dir: &std::path::Path,
    external_dir: &std::path::Path,
    remove_data_dir: bool,
) -> Result<(), String> {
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
                std::fs::remove_dir_all(&data_dir).map_err(|e| {
                    format!("Failed to remove {}: {e}", data_dir.display())
                })?;
            }
        }
    }

    Ok(())
}
