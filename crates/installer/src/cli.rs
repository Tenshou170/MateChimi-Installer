use crate::backend::{self, InstallMode, InstallRequest, PostInstallInfo};
use crate::detect::{
    Target, default_external_dir, detect_dmm_launchers, detect_install_dir,
    detect_target_from_path, is_any_game_running,
};
use crate::i18n::{tr, tr_fmt};
use crate::source;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct CliArgs {
    command: Option<Command>,
    install_dir: Option<PathBuf>,
    external_dir: Option<PathBuf>,
    target_file: Option<String>,
    explicit_target: Option<Target>,
    dmm_launcher: Option<PathBuf>,
    mode: Option<InstallMode>,
    offline: bool,
    sleep_ms: Option<u64>,
    prompt_for_game_exit: bool,
    launch_game: bool,
    game_args: Vec<String>,
    // Accepted for backwards compatibility with MateChimi updater CLI contract
    _pre_install: bool,
    _post_install: bool,
}

#[derive(Clone, Copy)]
enum Command {
    Install,
    Uninstall,
    Verify,
}

fn require_next(iter: &mut impl Iterator<Item = String>) -> String {
    iter.next().unwrap_or_else(|| std::process::exit(128))
}

impl CliArgs {
    fn parse() -> Self {
        let mut args = Self::default();
        let mut iter = std::env::args().skip(1);
        let mut in_game_args = false;

        while let Some(arg) = iter.next() {
            if in_game_args {
                args.game_args.push(arg);
                continue;
            }
            match arg.as_str() {
                "install" => args.command = Some(Command::Install),
                "uninstall" => args.command = Some(Command::Uninstall),
                "verify" => args.command = Some(Command::Verify),
                "--install-dir" => args.install_dir = Some(PathBuf::from(require_next(&mut iter))),
                "--external-dir" => {
                    args.external_dir = Some(PathBuf::from(require_next(&mut iter)))
                }
                "--dmm-launcher" => {
                    args.dmm_launcher = Some(PathBuf::from(require_next(&mut iter)))
                }
                "--target" => args.target_file = Some(require_next(&mut iter)),
                "--explicit-target" => {
                    let name = require_next(&mut iter).to_ascii_lowercase();
                    args.explicit_target = match name.as_str() {
                        "unityplayer.dll" | "umamusume.exe" | "dmm" | "dmm_jp" => {
                            Some(Target::DmmJp)
                        }
                        "umamusumeprettyderby_jpn.exe" | "steam_jp" => Some(Target::SteamJp),
                        "umamusumeprettyderby.exe" | "steam_global" => Some(Target::SteamGlobal),
                        "komoeumamusume.exe" | "komoe_tw" | "tw" => Some(Target::KomoeTw),
                        "cri_mana_vpx.dll" => Some(Target::SteamGlobal),
                        _ => None,
                    };
                }
                "--mode" => {
                    let m = require_next(&mut iter);
                    args.mode = InstallMode::from_cli(&m);
                    if args.mode.is_none() {
                        std::process::exit(128);
                    }
                }
                "--offline" => args.offline = true,
                "--sleep" => {
                    args.sleep_ms = Some(
                        require_next(&mut iter)
                            .parse()
                            .unwrap_or_else(|_| std::process::exit(128)),
                    );
                }
                "--prompt-for-game-exit" => args.prompt_for_game_exit = true,
                "--launch-game" => args.launch_game = true,
                "--pre-install" => args._pre_install = true,
                "--post-install" => args._post_install = true,
                "--" => in_game_args = true,
                _ => std::process::exit(128),
            }
        }
        args
    }
}

fn read_matechimi_conf(dir: &Path) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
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

fn infer_external_dir_from_target(target_file: Option<&str>) -> Option<PathBuf> {
    let p = Path::new(target_file?);
    if !p.is_absolute() {
        return None;
    }
    let parent = p.parent()?;
    if parent
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("plugins"))
    {
        return parent.parent().map(Path::to_path_buf);
    }
    None
}

fn load_launchers_from_conf(
    conf: &std::collections::HashMap<String, String>,
) -> Vec<crate::detect::DetectedDmmLauncher> {
    use crate::detect::{DetectedDmmLauncher, DmmLauncherKind};
    let Some(raw) = conf.get("dmm_launchers") else {
        return Vec::new();
    };
    raw.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let p = PathBuf::from(s);
            let kind = if p.file_name().is_some_and(|n| {
                n.to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("fastlauncher")
            }) {
                DmmLauncherKind::FastLauncher
            } else {
                DmmLauncherKind::GamePlayer
            };
            DetectedDmmLauncher { kind, exe_path: p }
        })
        .collect()
}

pub fn run() -> Result<bool, String> {
    let args = CliArgs::parse();
    let Some(command) = args.command else {
        return Ok(false);
    };

    if let Some(ms) = args.sleep_ms {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    if args.prompt_for_game_exit {
        while is_any_game_running() {
            if !confirm_ok_cancel(&tr("app.title"), &tr("msg.game_running")) {
                return Ok(true);
            }
        }
    }

    let install_dir = args
        .install_dir
        .clone()
        .or_else(|| {
            let tf = args.target_file.as_deref()?;
            let p = Path::new(tf);
            if p.is_absolute() {
                p.parent().map(Path::to_path_buf)
            } else {
                None
            }
        })
        .or_else(|| args.explicit_target.and_then(detect_install_dir))
        .or_else(|| Target::ALL.iter().find_map(|t| detect_install_dir(*t)))
        .ok_or_else(|| tr("msg.no_game_dir"))?;

    let target = args
        .explicit_target
        .or_else(|| detect_target_from_path(&install_dir))
        .unwrap_or(Target::SteamGlobal);
    if args.dmm_launcher.is_some() && target != Target::DmmJp {
        return Err("--dmm-launcher is only valid for the DMM JP target.".to_owned());
    }

    let is_custom_external = args.external_dir.is_some();
    let external_dir = args
        .external_dir
        .or_else(|| infer_external_dir_from_target(args.target_file.as_deref()))
        .unwrap_or_else(|| default_external_dir(target));

    let existing_conf = read_matechimi_conf(&external_dir);
    let mode = args
        .mode
        .or_else(|| {
            existing_conf
                .get("mode")
                .and_then(|m| InstallMode::from_cli(m))
        })
        .unwrap_or_else(|| InstallMode::default_for(target));

    match command {
        Command::Install => {
            let dll_bytes = resolve_cli_dll(args.offline)?;
            let launchers = if target == Target::DmmJp {
                if let Some(path) = args.dmm_launcher.clone() {
                    vec![detected_dmm_launcher(path)]
                } else {
                    let saved = load_launchers_from_conf(&existing_conf);
                    if saved.is_empty() {
                        detect_dmm_launchers()
                    } else {
                        saved
                    }
                }
            } else {
                Vec::new()
            };

            // Avoid clobbering existing launch options/shortcuts during an in-place
            // self-update (when MateChimi invokes us with --target <existing dll>),
            // unless the caller explicitly passed --dmm-launcher or --external-dir.
            let is_self_update = args.target_file.is_some()
                && !existing_conf.is_empty()
                && !is_custom_external
                && args.dmm_launcher.is_none();

            let req = InstallRequest {
                target,
                mode,
                game_dir: install_dir.clone(),
                external_dir: external_dir.clone(),
                hachimi_dll: &dll_bytes,
                selected_dmm_launchers: launchers,
                custom_target_file: args.target_file,
                configure_launch: !is_self_update,
            };

            let report = backend::execute_install(&req)?;
            if let PostInstallInfo::SteamLaunchOption {
                applied: false,
                command,
            } = &report.post_install
            {
                show_info(
                    &tr("post.steam_title"),
                    &format!("{}\n\n{command}", tr("post.steam_manual")),
                );
            }
            match &report.post_install {
                PostInstallInfo::DmmWindowsShortcut { shortcuts } => {
                    for shortcut in shortcuts {
                        println!("{}", shortcut.display());
                    }
                }
                PostInstallInfo::DmmWineGuide { guides } => {
                    for guide in guides {
                        println!("{}: {}", guide.title, guide.wrapper_path.display());
                    }
                }
                PostInstallInfo::DmmSetupRequired => {
                    eprintln!("{}", tr("dmm.setup_required_body"));
                    #[cfg(target_os = "windows")]
                    show_info(
                        &tr("dmm.setup_required_title"),
                        &tr("dmm.setup_required_body"),
                    );
                }
                _ => {}
            }
        }
        Command::Uninstall => {
            backend::execute_uninstall(target, mode, &install_dir, &external_dir, false)?;
        }
        Command::Verify => {
            let report = backend::verify_install(
                target,
                mode,
                &install_dir,
                &external_dir,
                source::embedded_version(),
            )?;
            if report.is_valid() {
                println!("{}", tr("msg.verify_ok"));
                #[cfg(target_os = "windows")]
                show_info(&tr("app.title"), &tr("msg.verify_ok"));
            } else {
                let details = format!("{}\n{}", tr("msg.verify_failed"), report.issues.join("\n"));
                eprintln!("{details}");
                return Err(details);
            }
        }
    }

    if args.launch_game && matches!(command, Command::Install) {
        launch_target_game(target, mode, &install_dir, &external_dir, &args.game_args);
    }

    fn detected_dmm_launcher(path: PathBuf) -> crate::detect::DetectedDmmLauncher {
        use crate::detect::{DetectedDmmLauncher, DmmLauncherKind};
        let kind = if path.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .to_ascii_lowercase()
                .contains("fastlauncher")
        }) {
            DmmLauncherKind::FastLauncher
        } else {
            DmmLauncherKind::GamePlayer
        };
        DetectedDmmLauncher {
            kind,
            exe_path: path,
        }
    }

    Ok(true)
}

fn resolve_cli_dll(force_offline: bool) -> Result<Vec<u8>, String> {
    if force_offline {
        if let (Some(emb), Ok(online)) =
            (source::embedded_version(), source::fetch_latest_release())
        {
            if source::is_embedded_older(emb, &online.tag_name) {
                let body = tr_fmt(
                    "offline.older_body",
                    &[("embedded", emb), ("online", &online.tag_name)],
                );
                if !confirm_ok_cancel(&tr("offline.older_title"), &body) {
                    return source::download_hachimi_dll(&online);
                }
            }
        }
        return source::load_embedded_dll();
    }

    match source::fetch_latest_release().and_then(|rel| source::download_hachimi_dll(&rel)) {
        Ok(bytes) => Ok(bytes),
        Err(online_err) => source::load_embedded_dll().map_err(|_| online_err),
    }
}

#[cfg(target_os = "windows")]
fn launch_target_game(
    target: Target,
    mode: InstallMode,
    game_dir: &Path,
    external_dir: &Path,
    game_args: &[String],
) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_NORMAL;
    use windows::core::HSTRING;

    let exe = match (target, mode) {
        (Target::SteamJp, InstallMode::Runtime) => external_dir.join("matechimi_launcher.exe"),
        _ => game_dir.join(target.exe_name()),
    };
    let cwd = exe.parent().unwrap_or(game_dir);
    let args = game_args.join(" ");
    unsafe {
        let _ = ShellExecuteW(
            None,
            None,
            &HSTRING::from(exe.to_string_lossy().as_ref()),
            &HSTRING::from(args),
            &HSTRING::from(cwd.to_string_lossy().as_ref()),
            SW_NORMAL,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn launch_target_game(
    _target: Target,
    _mode: InstallMode,
    _game_dir: &Path,
    _external_dir: &Path,
    _game_args: &[String],
) {
}

#[cfg(target_os = "windows")]
fn confirm_ok_cancel(title: &str, body: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        IDOK, MB_ICONINFORMATION, MB_OKCANCEL, MessageBoxW,
    };
    use windows::core::HSTRING;
    let res = unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(body),
            &HSTRING::from(title),
            MB_ICONINFORMATION | MB_OKCANCEL,
        )
    };
    res == IDOK
}

#[cfg(not(target_os = "windows"))]
fn confirm_ok_cancel(_title: &str, _body: &str) -> bool {
    true
}

#[cfg(target_os = "windows")]
fn show_info(title: &str, body: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    use windows::core::HSTRING;
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(body),
            &HSTRING::from(title),
            MB_ICONINFORMATION | MB_OK,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_info(title: &str, body: &str) {
    println!("[{title}] {body}");
}
