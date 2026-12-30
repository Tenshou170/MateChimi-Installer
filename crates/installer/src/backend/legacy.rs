use crate::detect::{Target, read_pe_version_info};
use std::path::Path;

/// Detects and removes leftover Cellar (`apphelp.dll`), DotLocal (`*.exe.local/`),
/// FunnyHoney patched exes (restoring `*.old.exe` when present), and legacy
/// `UnityPlayer.dll` proxies. Does not touch any registry keys.
pub fn cleanup_legacy_artifacts(target: Target, game_dir: &Path) -> Vec<String> {
    let mut cleaned = Vec::new();
    if !game_dir.is_dir() {
        return cleaned;
    }

    for local_name in ["umamusume.exe.local", "UmamusumePrettyDerby_Jpn.exe.local"] {
        let local_dir = game_dir.join(local_name);
        if local_dir.is_dir() {
            let cellar = local_dir.join("apphelp.dll");
            if cellar.is_file() && std::fs::remove_file(&cellar).is_ok() {
                cleaned.push(format!("{local_name}\\apphelp.dll"));
            }
            let unity_proxy = local_dir.join("UnityPlayer.dll");
            if unity_proxy.is_file()
                && read_pe_version_info(&unity_proxy).is_some_and(|v| v.is_hachimi_or_matechimi())
                && std::fs::remove_file(&unity_proxy).is_ok()
            {
                cleaned.push(format!("{local_name}\\UnityPlayer.dll"));
            }
            if std::fs::remove_dir(&local_dir).is_ok() {
                cleaned.push(local_name.to_owned());
            }
        }
    }

    if target == Target::SteamJp {
        let backup = game_dir.join("UmamusumePrettyDerby_Jpn.old.exe");
        let orig = game_dir.join("UmamusumePrettyDerby_Jpn.exe");
        if backup.is_file() && std::fs::rename(&backup, &orig).is_ok() {
            cleaned.push("Restored UmamusumePrettyDerby_Jpn.old.exe".to_owned());
        }
    }

    let loose_cellar = game_dir.join("cellar.dll");
    if loose_cellar.is_file() && std::fs::remove_file(&loose_cellar).is_ok() {
        cleaned.push("cellar.dll".to_owned());
    }

    cleaned
}
