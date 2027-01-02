use crate::backend::{DmmWineLaunch, PostInstallInfo};
use crate::detect::{
    DetectedDmmLauncher, JP_STEAM_ID, detect_steam_dir, is_running_under_wine, is_steam_running,
};
use crate::source::write_atomic;
use std::path::{Path, PathBuf};

pub fn steam_launch_command(external_dir: &Path) -> String {
    let launcher = external_dir.join("matechimi_launcher.exe");
    format!("\"{}\" %command%", launcher.display())
}

pub fn configure_steam_jp(external_dir: &Path) -> PostInstallInfo {
    let command = steam_launch_command(external_dir);
    // Native Linux/Proton Steam expects a host wrapper or manual launch option,
    // not a raw Windows `localconfig.vdf` rewrite.
    if is_running_under_wine() || is_steam_running() {
        return PostInstallInfo::SteamLaunchOption {
            applied: false,
            command,
        };
    }

    let applied = detect_steam_dir()
        .map(|dir| try_patch_localconfig_vdf(&dir, JP_STEAM_ID, &command))
        .unwrap_or(false);

    PostInstallInfo::SteamLaunchOption { applied, command }
}

/// Best-effort, conservative updater for `userdata/<id>/config/localconfig.vdf`.
/// Creates a `.bak` backup and writes atomically. Returns `true` only if an
/// existing app entry was safely updated.
pub fn try_patch_localconfig_vdf(steam_dir: &Path, app_id: u32, launch_options: &str) -> bool {
    let userdata = steam_dir.join("userdata");
    let Ok(entries) = std::fs::read_dir(userdata) else {
        return false;
    };

    let mut updated_any = false;
    for entry in entries.flatten() {
        let vdf_path = entry.path().join("config").join("localconfig.vdf");
        if !vdf_path.is_file() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&vdf_path) else {
            continue;
        };
        let Some(new_content) = patch_vdf_launch_options(&content, app_id, launch_options) else {
            continue;
        };
        let backup = vdf_path.with_extension("vdf.matechimi.bak");
        if !backup.exists() {
            let _ = std::fs::copy(&vdf_path, &backup);
        }
        let tmp = vdf_path.with_extension("vdf.tmp");
        if std::fs::write(&tmp, new_content).is_ok() && std::fs::rename(&tmp, &vdf_path).is_ok() {
            updated_any = true;
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    updated_any
}

pub fn patch_vdf_launch_options(
    content: &str,
    app_id: u32,
    launch_options: &str,
) -> Option<String> {
    let needle = format!("\"{app_id}\"");
    let escaped = launch_options.replace('\\', "\\\\").replace('"', "\\\"");
    let lines: Vec<&str> = content.lines().collect();

    // Find the `"apps"` block if present so we don't match app IDs in other sections.
    let (search_start, search_end) = find_apps_block(&lines).unwrap_or((0, lines.len()));

    let mut i = search_start;
    while i < search_end {
        if lines[i].trim() == needle {
            // Find opening brace of this app block
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j >= lines.len() || lines[j].trim() != "{" {
                i += 1;
                continue;
            }
            let block_start = j;
            let mut depth = 1i32;
            let mut k = j + 1;
            let mut launch_line_idx = None;
            while k < lines.len() && depth > 0 {
                let t = lines[k].trim();
                if t == "{" {
                    depth += 1;
                } else if t == "}" {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                } else if depth == 1 && t.starts_with("\"LaunchOptions\"") {
                    launch_line_idx = Some(k);
                }
                k += 1;
            }
            if depth != 0 {
                return None;
            }
            let indent = {
                let base = lines[block_start];
                let ws_len = base.len() - base.trim_start().len();
                format!("{}\t", &base[..ws_len])
            };
            let new_line = format!("{indent}\"LaunchOptions\"\t\t\"{escaped}\"");
            let mut out: Vec<String> = lines.iter().map(|s| (*s).to_owned()).collect();
            if let Some(idx) = launch_line_idx {
                out[idx] = new_line;
            } else {
                out.insert(block_start + 1, new_line);
            }
            return Some(out.join("\n"));
        }
        i += 1;
    }
    None
}

fn find_apps_block(lines: &[&str]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim().eq_ignore_ascii_case("\"apps\"") {
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j >= lines.len() || lines[j].trim() != "{" {
                i += 1;
                continue;
            }
            let mut depth = 1i32;
            let mut k = j + 1;
            while k < lines.len() && depth > 0 {
                let t = lines[k].trim();
                if t == "{" {
                    depth += 1;
                } else if t == "}" {
                    depth -= 1;
                    if depth == 0 {
                        return Some((j + 1, k));
                    }
                }
                k += 1;
            }
            return None;
        }
        i += 1;
    }
    None
}

pub fn configure_dmm(
    external_dir: &Path,
    launchers: &[DetectedDmmLauncher],
) -> Result<PostInstallInfo, String> {
    if launchers.is_empty() {
        return Ok(PostInstallInfo::DmmSetupRequired);
    }

    let launcher_exe = external_dir.join("matechimi_launcher.exe");
    if is_running_under_wine() || !cfg!(target_os = "windows") {
        let mut guides = Vec::new();
        for target in launchers {
            let cmd = format!(
                "\"{}\" --dmm-launcher \"{}\"",
                launcher_exe.display(),
                target.exe_path.display()
            );
            let stem = match target.kind {
                crate::detect::DmmLauncherKind::GamePlayer => "game_player",
                crate::detect::DmmLauncherKind::FastLauncher => "fast_launcher",
            };
            let wrapper_path = external_dir.join(format!("launch_matechimi_{stem}.sh"));
            let script = wine_wrapper_script(&launcher_exe, &target.exe_path);
            write_atomic(&wrapper_path, script.as_bytes())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let metadata = std::fs::metadata(&wrapper_path).map_err(|e| {
                    format!("Failed to inspect wrapper {}: {e}", wrapper_path.display())
                })?;
                let mut permissions = metadata.permissions();
                permissions.set_mode(0o755);
                std::fs::set_permissions(&wrapper_path, permissions).map_err(|e| {
                    format!(
                        "Failed to make wrapper executable {}: {e}",
                        wrapper_path.display()
                    )
                })?;
            }
            guides.push(DmmWineLaunch {
                title: target.kind.display_name().to_owned(),
                command: cmd,
                wrapper_path,
            });
        }
        return Ok(PostInstallInfo::DmmWineGuide { guides });
    }

    let mut created = Vec::new();
    for target in launchers {
        let lnk_name = format!("MateChimi ({}).lnk", target.kind.display_name());
        let path = create_elevated_shortcut(
            &lnk_name,
            &launcher_exe,
            &format!("--dmm-launcher \"{}\"", target.exe_path.display()),
            external_dir,
        )?;
        created.push(path);
    }
    Ok(PostInstallInfo::DmmWindowsShortcut { shortcuts: created })
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn wine_wrapper_script(matechimi_launcher: &Path, dmm_launcher: &Path) -> String {
    format!(
        "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         if [[ -z \"${{WINEPREFIX:-}}\" ]]; then\n\
           if [[ -n \"${{STEAM_COMPAT_DATA_PATH:-}}\" ]]; then\n\
             export WINEPREFIX=\"${{STEAM_COMPAT_DATA_PATH%/}}/pfx\"\n\
           else\n\
             export WINEPREFIX=\"${{HOME}}/.wine\"\n\
           fi\n\
         fi\n\
         wine_cmd=\"${{WINE:-wine}}\"\n\
         exec \"$wine_cmd\" {} --dmm-launcher {} \"$@\"\n",
        shell_quote(&matechimi_launcher.to_string_lossy()),
        shell_quote(&dmm_launcher.to_string_lossy()),
    )
}

#[cfg(target_os = "windows")]
fn create_elevated_shortcut(
    lnk_name: &str,
    target_exe: &Path,
    arguments: &str,
    working_dir: &Path,
) -> Result<PathBuf, String> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, IShellLinkDataList, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        SLDF_RUNAS_USER, ShellLink,
    };
    use windows::core::{HSTRING, Interface};

    let desktop_pwstr = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }
        .map_err(|e| format!("Failed to locate the Desktop folder: {e}"))?;
    let desktop_str = unsafe { desktop_pwstr.to_string() };
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(desktop_pwstr.0.cast())) };
    let desktop =
        PathBuf::from(desktop_str.map_err(|e| format!("Invalid Desktop folder path: {e}"))?);
    let lnk_path = desktop.join(lnk_name);

    unsafe {
        let init_result = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if init_result.0 < 0 {
            return Err(format!(
                "Failed to initialize shortcut creation (HRESULT 0x{:08X}).",
                init_result.0 as u32
            ));
        }
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _com = ComGuard;

        let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("Failed to create shortcut: {e}"))?;
        shell_link
            .SetPath(&HSTRING::from(target_exe.to_string_lossy().as_ref()))
            .map_err(|e| format!("Failed to set shortcut target: {e}"))?;
        shell_link
            .SetArguments(&HSTRING::from(arguments))
            .map_err(|e| format!("Failed to set shortcut arguments: {e}"))?;
        shell_link
            .SetWorkingDirectory(&HSTRING::from(working_dir.to_string_lossy().as_ref()))
            .map_err(|e| format!("Failed to set shortcut working directory: {e}"))?;
        shell_link
            .SetDescription(&HSTRING::from("MateChimi DMM Launcher"))
            .map_err(|e| format!("Failed to set shortcut description: {e}"))?;

        let data_list: IShellLinkDataList = shell_link
            .cast()
            .map_err(|e| format!("Failed to configure shortcut elevation: {e}"))?;
        let flags = data_list
            .GetFlags()
            .map_err(|e| format!("Failed to read shortcut flags: {e}"))?;
        data_list
            .SetFlags(flags | SLDF_RUNAS_USER.0 as u32)
            .map_err(|e| format!("Failed to enable administrator launch: {e}"))?;

        let persist: IPersistFile = shell_link
            .cast()
            .map_err(|e| format!("Failed to prepare shortcut save: {e}"))?;
        persist
            .Save(&HSTRING::from(lnk_path.to_string_lossy().as_ref()), true)
            .map_err(|e| format!("Failed to save shortcut {}: {e}", lnk_path.display()))?;
    }

    Ok(lnk_path)
}

#[cfg(not(target_os = "windows"))]
fn create_elevated_shortcut(
    _lnk_name: &str,
    _target_exe: &Path,
    _arguments: &str,
    _working_dir: &Path,
) -> Result<PathBuf, String> {
    Err("Windows shortcut creation is unavailable on this platform.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_vdf_inserts_and_updates_launch_options() {
        let vdf = "\"3564400\"\n{\n\t\"LastPlayed\"\t\t\"12345\"\n}\n";
        let inserted = patch_vdf_launch_options(
            vdf,
            3564400,
            "\"C:\\MateChimi\\matechimi_launcher.exe\" %command%",
        )
        .unwrap();
        assert!(inserted.contains("\"LaunchOptions\""));
        assert!(inserted.contains("matechimi_launcher.exe"));

        let updated = patch_vdf_launch_options(
            &inserted,
            3564400,
            "\"D:\\New\\matechimi_launcher.exe\" %command%",
        )
        .unwrap();
        assert!(updated.contains("New"));
        assert!(!updated.contains("C:\\\\MateChimi"));
    }

    #[test]
    fn patch_vdf_prefers_apps_block() {
        let vdf = "\"other\"\n{\n\t\"3564400\"\n\t{\n\t\t\"Flag\"\t\t\"1\"\n\t}\n}\n\"apps\"\n{\n\t\"3564400\"\n\t{\n\t\t\"LastPlayed\"\t\t\"1\"\n\t}\n}\n";
        let updated =
            patch_vdf_launch_options(vdf, 3564400, "\"X\\matechimi_launcher.exe\" %command%")
                .unwrap();
        let other_pos = updated.find("\"Flag\"").unwrap();
        let launch_pos = updated.find("\"LaunchOptions\"").unwrap();
        assert!(launch_pos > other_pos);
    }

    #[test]
    fn shell_quote_preserves_paths_with_spaces_and_quotes() {
        assert_eq!(shell_quote("/tmp/O'Brien App"), "'/tmp/O'\\''Brien App'");
    }

    #[test]
    fn wine_wrapper_prefers_selected_proton_prefix_and_allows_wineprefix_override() {
        let script = wine_wrapper_script(
            Path::new("/opt/Mate Chimi/matechimi_launcher.exe"),
            Path::new("/home/user/AppData/DMM Game Player.exe"),
        );
        assert!(script.contains("STEAM_COMPAT_DATA_PATH%/}/pfx"));
        assert!(script.contains("WINEPREFIX:-"));
        assert!(script.contains("WINE:-wine"));
        assert!(script.contains("'/opt/Mate Chimi/matechimi_launcher.exe'"));
        assert!(script.contains("'/home/user/AppData/DMM Game Player.exe'"));
    }

    #[test]
    fn dmm_setup_without_a_launcher_is_reported() {
        assert!(matches!(
            configure_dmm(Path::new("/tmp/matechimi"), &[]),
            Ok(PostInstallInfo::DmmSetupRequired)
        ));
    }
}
