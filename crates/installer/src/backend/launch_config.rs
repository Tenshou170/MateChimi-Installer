use crate::backend::PostInstallInfo;
use crate::detect::{
    DetectedDmmLauncher, JP_STEAM_ID, detect_steam_dir, is_running_under_wine, is_steam_running,
};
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

pub fn patch_vdf_launch_options(content: &str, app_id: u32, launch_options: &str) -> Option<String> {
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
) -> PostInstallInfo {
    let launcher_exe = external_dir.join("matechimi_launcher.exe");
    if is_running_under_wine() || !cfg!(target_os = "windows") {
        let cmd = match launchers.first() {
            Some(l) => format!(
                "\"{}\" --dmm-launcher \"{}\"",
                launcher_exe.display(),
                l.exe_path.display()
            ),
            None => format!("\"{}\"", launcher_exe.display()),
        };
        let wrapper_path = external_dir.join("launch_matechimi.sh");
        let script = format!(
            "#!/usr/bin/env bash\n\
             set -euo pipefail\n\
             # Launch MateChimi DMM via Wine/Proton\n\
             export WINEPREFIX=\"${{WINEPREFIX:-$HOME/.wine}}\"\n\
             exec wine {cmd} \"$@\"\n"
        );
        let written = std::fs::write(&wrapper_path, script).ok().map(|_| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&wrapper_path) {
                    let mut perms = meta.permissions();
                    perms.set_mode(0o755);
                    let _ = std::fs::set_permissions(&wrapper_path, perms);
                }
            }
            wrapper_path
        });
        return PostInstallInfo::DmmWineGuide {
            command: cmd,
            wrapper_path: written,
        };
    }

    let mut created = Vec::new();
    for target in launchers {
        let lnk_name = format!("MateChimi ({}).lnk", target.kind.display_name());
        if let Some(path) = create_elevated_shortcut(
            &lnk_name,
            &launcher_exe,
            &format!("--dmm-launcher \"{}\"", target.exe_path.display()),
            external_dir,
        ) {
            created.push(path);
        }
    }
    PostInstallInfo::DmmWindowsShortcut { shortcuts: created }
}

#[cfg(target_os = "windows")]
fn create_elevated_shortcut(
    lnk_name: &str,
    target_exe: &Path,
    arguments: &str,
    working_dir: &Path,
) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        IPersistFile,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, IShellLinkDataList, IShellLinkW, KF_FLAG_DEFAULT,
        SHGetKnownFolderPath, SLDF_RUNAS_USER, ShellLink,
    };
    use windows::core::{HSTRING, Interface};

    let desktop_pwstr =
        unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()? };
    let desktop_str = unsafe { desktop_pwstr.to_string() };
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(desktop_pwstr.0.cast())) };
    let desktop = PathBuf::from(desktop_str.ok()?);
    let lnk_path = desktop.join(lnk_name);

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell_link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell_link.SetPath(&HSTRING::from(target_exe.to_string_lossy().as_ref())).ok()?;
        shell_link.SetArguments(&HSTRING::from(arguments)).ok()?;
        shell_link.SetWorkingDirectory(&HSTRING::from(working_dir.to_string_lossy().as_ref())).ok()?;
        shell_link.SetDescription(&HSTRING::from("MateChimi DMM Launcher")).ok()?;

        // Set Run-as-Administrator flag (SLDF_RUNAS_USER)
        if let Ok(data_list) = shell_link.cast::<IShellLinkDataList>() {
            if let Ok(flags) = data_list.GetFlags() {
                let _ = data_list.SetFlags(flags | SLDF_RUNAS_USER.0 as u32);
            }
        }

        let persist: IPersistFile = shell_link.cast().ok()?;
        persist
            .Save(&HSTRING::from(lnk_path.to_string_lossy().as_ref()), true)
            .ok()?;
    }

    Some(lnk_path)
}

#[cfg(not(target_os = "windows"))]
fn create_elevated_shortcut(
    _lnk_name: &str,
    _target_exe: &Path,
    _arguments: &str,
    _working_dir: &Path,
) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_vdf_inserts_and_updates_launch_options() {
        let vdf = "\"3564400\"\n{\n\t\"LastPlayed\"\t\t\"12345\"\n}\n";
        let inserted = patch_vdf_launch_options(vdf, 3564400, "\"C:\\MateChimi\\matechimi_launcher.exe\" %command%").unwrap();
        assert!(inserted.contains("\"LaunchOptions\""));
        assert!(inserted.contains("matechimi_launcher.exe"));

        let updated = patch_vdf_launch_options(&inserted, 3564400, "\"D:\\New\\matechimi_launcher.exe\" %command%").unwrap();
        assert!(updated.contains("New"));
        assert!(!updated.contains("C:\\\\MateChimi"));
    }

    #[test]
    fn patch_vdf_prefers_apps_block() {
        let vdf = "\"other\"\n{\n\t\"3564400\"\n\t{\n\t\t\"Flag\"\t\t\"1\"\n\t}\n}\n\"apps\"\n{\n\t\"3564400\"\n\t{\n\t\t\"LastPlayed\"\t\t\"1\"\n\t}\n}\n";
        let updated = patch_vdf_launch_options(vdf, 3564400, "\"X\\matechimi_launcher.exe\" %command%").unwrap();
        let other_pos = updated.find("\"Flag\"").unwrap();
        let launch_pos = updated.find("\"LaunchOptions\"").unwrap();
        assert!(launch_pos > other_pos);
    }
}
