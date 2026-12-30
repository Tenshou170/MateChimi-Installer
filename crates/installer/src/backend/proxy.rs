use crate::detect::{GLOBAL_STEAM_ID, Target};
use crate::source::write_atomic;
use std::path::Path;

pub fn install(
    target: Target,
    game_dir: &Path,
    hachimi_dll: &[u8],
    custom_target_file: Option<&str>,
) -> Result<(), String> {
    if !game_dir.is_dir() {
        return Err(format!("Game directory does not exist: {}", game_dir.display()));
    }

    let file_name = custom_target_file
        .or_else(|| target.proxy_dll_name())
        .unwrap_or("cri_mana_vpx.dll");
    let dst = if Path::new(file_name).is_absolute() {
        file_name.into()
    } else {
        game_dir.join(file_name)
    };

    write_atomic(&dst, hachimi_dll)?;

    if target == Target::SteamGlobal {
        let appid_path = game_dir.join("steam_appid.txt");
        write_atomic(&appid_path, GLOBAL_STEAM_ID.to_string().as_bytes())?;
    }

    Ok(())
}

pub fn uninstall(target: Target, game_dir: &Path) -> Result<(), String> {
    if let Some(dll_name) = target.proxy_dll_name() {
        let dll_path = game_dir.join(dll_name);
        if dll_path.is_file() {
            std::fs::remove_file(&dll_path)
                .map_err(|e| format!("Failed to remove {}: {e}", dll_path.display()))?;
        }
    }
    Ok(())
}
