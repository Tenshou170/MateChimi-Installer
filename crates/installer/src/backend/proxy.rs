use crate::detect::{GLOBAL_STEAM_ID, Target};
use crate::source::write_atomic;
use std::path::{Path, PathBuf};

pub fn install(
    target: Target,
    game_dir: &Path,
    hachimi_dll: &[u8],
    custom_target_file: Option<&str>,
) -> Result<(), String> {
    if !game_dir.is_dir() {
        return Err(format!(
            "Game directory does not exist: {}",
            game_dir.display()
        ));
    }

    let file_name = custom_target_file
        .or_else(|| target.proxy_dll_name())
        .unwrap_or("cri_mana_vpx.dll");
    let dst = if Path::new(file_name).is_absolute() {
        file_name.into()
    } else {
        game_dir.join(file_name)
    };

    let appid_path = if target == Target::SteamGlobal {
        let path = game_dir.join("steam_appid.txt");
        backup_existing_appid(&path)?;
        Some(path)
    } else {
        None
    };

    if !is_matechimi_proxy(&dst) {
        backup_existing_file(&dst)?;
    }
    write_atomic(&dst, hachimi_dll)?;
    let proxy_hash = blake3::hash(hachimi_dll).to_hex().to_string();
    write_atomic(&installed_hash_path(&dst), proxy_hash.as_bytes())?;

    if let Some(appid_path) = appid_path {
        write_atomic(&appid_path, GLOBAL_STEAM_ID.to_string().as_bytes())?;
    }

    Ok(())
}

pub fn uninstall(target: Target, game_dir: &Path) -> Result<(), String> {
    if let Some(dll_name) = target.proxy_dll_name() {
        let dll_path = game_dir.join(dll_name);
        if !restore_backup(&dll_path)? && dll_path.is_file() {
            std::fs::remove_file(&dll_path)
                .map_err(|e| format!("Failed to remove {}: {e}", dll_path.display()))?;
        }
        remove_installed_hash(&dll_path)?;
    }

    if target == Target::SteamGlobal {
        let appid_path = game_dir.join("steam_appid.txt");
        if !restore_backup(&appid_path)?
            && std::fs::read_to_string(&appid_path)
                .is_ok_and(|contents| contents.trim() == GLOBAL_STEAM_ID.to_string())
        {
            std::fs::remove_file(&appid_path)
                .map_err(|e| format!("Failed to remove {}: {e}", appid_path.display()))?;
        }
    }

    Ok(())
}

fn is_matechimi_proxy(path: &Path) -> bool {
    if let (Ok(current), Ok(installed_hash)) = (
        std::fs::read(path),
        std::fs::read_to_string(installed_hash_path(path)),
    ) {
        return blake3::hash(&current)
            .to_hex()
            .as_str()
            .eq_ignore_ascii_case(installed_hash.trim());
    }

    crate::detect::read_pe_version_info(path).is_some_and(|info| info.is_hachimi_or_matechimi())
}

fn backup_existing_file(path: &Path) -> Result<(), String> {
    let backup = backup_path(path);
    if !path.is_file() || backup.is_file() {
        return Ok(());
    }

    let contents =
        std::fs::read(path).map_err(|e| format!("Failed to preserve {}: {e}", path.display()))?;
    write_atomic(&backup, &contents)
}

fn backup_existing_appid(path: &Path) -> Result<(), String> {
    backup_existing_file(path)
}

fn restore_backup(path: &Path) -> Result<bool, String> {
    let backup = backup_path(path);
    if !backup.is_file() {
        return Ok(false);
    }

    std::fs::rename(&backup, path)
        .map_err(|e| format!("Failed to restore {}: {e}", path.display()))?;
    Ok(true)
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".matechimi.bak");
    PathBuf::from(name)
}

fn installed_hash_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".matechimi.hash");
    PathBuf::from(name)
}

fn remove_installed_hash(path: &Path) -> Result<(), String> {
    let marker = installed_hash_path(path);
    if marker.is_file() {
        std::fs::remove_file(&marker)
            .map_err(|e| format!("Failed to remove {}: {e}", marker.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_game_dir() -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("matechimi-proxy-test-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn uninstall_restores_proxy_and_appid_files() {
        let game_dir = test_game_dir();
        let proxy = game_dir.join("cri_mana_vpx.dll");
        let appid = game_dir.join("steam_appid.txt");
        std::fs::write(&proxy, b"original proxy").unwrap();
        std::fs::write(&appid, b"pre-existing app id").unwrap();

        install(Target::SteamGlobal, &game_dir, b"MateChimi proxy", None).unwrap();
        assert_eq!(std::fs::read(&proxy).unwrap(), b"MateChimi proxy");
        assert_eq!(std::fs::read(&appid).unwrap(), b"3224770");

        uninstall(Target::SteamGlobal, &game_dir).unwrap();
        assert_eq!(std::fs::read(&proxy).unwrap(), b"original proxy");
        assert_eq!(std::fs::read(&appid).unwrap(), b"pre-existing app id");
        assert!(!installed_hash_path(&proxy).exists());

        std::fs::remove_dir_all(game_dir).unwrap();
    }

    #[test]
    fn uninstall_removes_only_files_created_by_fresh_install() {
        let game_dir = test_game_dir();

        install(Target::SteamGlobal, &game_dir, b"MateChimi proxy", None).unwrap();
        uninstall(Target::SteamGlobal, &game_dir).unwrap();

        assert!(!game_dir.join("cri_mana_vpx.dll").exists());
        assert!(!installed_hash_path(&game_dir.join("cri_mana_vpx.dll")).exists());
        assert!(!game_dir.join("steam_appid.txt").exists());

        std::fs::remove_dir_all(game_dir).unwrap();
    }

    #[test]
    fn repeated_install_preserves_original_appid_backup() {
        let game_dir = test_game_dir();
        let appid = game_dir.join("steam_appid.txt");
        std::fs::write(&appid, b"pre-existing app id").unwrap();

        backup_existing_appid(&appid).unwrap();
        std::fs::write(&appid, b"3224770").unwrap();
        backup_existing_appid(&appid).unwrap();
        std::fs::write(&appid, b"changed by user").unwrap();
        backup_existing_appid(&appid).unwrap();

        assert_eq!(
            std::fs::read(backup_path(&appid)).unwrap(),
            b"pre-existing app id"
        );
        std::fs::remove_dir_all(game_dir).unwrap();
    }

    #[test]
    fn install_preserves_existing_proxy_backup() {
        let game_dir = test_game_dir();
        let proxy = game_dir.join("cri_mana_vpx.dll");
        let backup = backup_path(&proxy);
        std::fs::write(&proxy, b"existing proxy").unwrap();
        std::fs::write(&backup, b"pre-existing backup").unwrap();

        install(Target::SteamGlobal, &game_dir, b"MateChimi proxy", None).unwrap();
        install(
            Target::SteamGlobal,
            &game_dir,
            b"updated MateChimi proxy",
            None,
        )
        .unwrap();

        assert_eq!(std::fs::read(&backup).unwrap(), b"pre-existing backup");
        uninstall(Target::SteamGlobal, &game_dir).unwrap();
        assert_eq!(std::fs::read(&proxy).unwrap(), b"pre-existing backup");

        std::fs::remove_dir_all(game_dir).unwrap();
    }
}
