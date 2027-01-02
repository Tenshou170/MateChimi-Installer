use crate::backend::runtime;
use crate::detect::DetectedDmmLauncher;
use crate::source::write_atomic;
use std::path::{Path, PathBuf};

/// Static unpack mode for JP DMM using the embedded Senbei engine.
/// Originals are preserved as `<file>.old` and masked from DMM verify checks
/// by `matechimi_dmm_bridge.dll`.
pub fn install_dmm_static(
    game_dir: &Path,
    external_dir: &Path,
    hachimi_dll: &[u8],
    launchers: &[DetectedDmmLauncher],
) -> Result<(), String> {
    if !game_dir.is_dir() {
        return Err(format!(
            "Game directory does not exist: {}",
            game_dir.display()
        ));
    }

    std::fs::create_dir_all(external_dir.join("plugins"))
        .map_err(|e| format!("Failed to create external dir: {e}"))?;

    let mut masked_files = Vec::new();
    let exe_path = game_dir.join("umamusume.exe");
    if exe_path.is_file() {
        if let Some(rel) = unpack_file_with_backup(game_dir, &exe_path)? {
            masked_files.push(rel);
        }
    }

    write_atomic(
        &external_dir.join("plugins").join("hachimi.dll"),
        hachimi_dll,
    )?;
    runtime::write_runtime_companions(external_dir, true)?;

    let launcher_list = launchers
        .iter()
        .map(|l| l.exe_path.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(";");

    let mask_list = masked_files.join("\n");
    let cfg = format!(
        "mode=static\ntarget=dmm_jp\ngame_dir={}\ngame_exe=umamusume.exe\nstatic_mask=true\ndmm_launchers={launcher_list}\n",
        game_dir.display()
    );
    write_atomic(&external_dir.join("matechimi.conf"), cfg.as_bytes())?;
    write_atomic(&external_dir.join("masked_files.txt"), mask_list.as_bytes())?;
    Ok(())
}

pub fn uninstall_dmm_static(game_dir: &Path, external_dir: &Path) -> Result<(), String> {
    let mask_path = external_dir.join("masked_files.txt");
    if let Ok(text) = std::fs::read_to_string(&mask_path) {
        for rel in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let target = game_dir.join(rel);
            let backup = append_old_extension(&target);
            if backup.is_file() {
                std::fs::rename(&backup, &target)
                    .map_err(|e| format!("Failed to restore {}: {e}", target.display()))?;
            }
        }
        let _ = std::fs::remove_file(&mask_path);
    }
    runtime::uninstall(external_dir)
}

fn append_old_extension(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

fn unpack_file_with_backup(game_dir: &Path, file_path: &Path) -> Result<Option<String>, String> {
    let backup_path = append_old_extension(file_path);
    let input = std::fs::read(file_path)
        .map_err(|e| format!("Failed to read {}: {e}", file_path.display()))?;

    // Check whether the current binary on disk is actually packed.
    // If a game update replaced a previously unpacked binary with a new packed one,
    // we refresh the `.old` backup and re-unpack cleanly.
    let is_packed = senbei_engine::detect(&input).is_some();
    if !is_packed {
        if backup_path.is_file() {
            let rel = file_path
                .strip_prefix(game_dir)
                .unwrap_or(file_path)
                .to_string_lossy()
                .into_owned();
            return Ok(Some(rel));
        }
        return Ok(None);
    }

    let (_kind, unpacked) = senbei_engine::unpack_auto(&input)
        .map_err(|e| format!("Senbei unpack failed for {}: {e}", file_path.display()))?;

    let tmp_out = file_path.with_extension("unpacked.tmp");
    std::fs::write(&tmp_out, &unpacked)
        .map_err(|e| format!("Failed to write unpacked temp file: {e}"))?;

    // Refresh backup atomically when unpacking a fresh (or updated) packed binary.
    if backup_path.is_file() {
        let _ = std::fs::remove_file(&backup_path);
    }
    std::fs::rename(file_path, &backup_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_out);
        format!("Failed to back up {}: {e}", file_path.display())
    })?;
    if let Err(e) = std::fs::rename(&tmp_out, file_path) {
        let _ = std::fs::rename(&backup_path, file_path);
        let _ = std::fs::remove_file(&tmp_out);
        return Err(format!(
            "Failed to install unpacked {}: {e}",
            file_path.display()
        ));
    }
    let rel = file_path
        .strip_prefix(game_dir)
        .unwrap_or(file_path)
        .to_string_lossy()
        .into_owned();
    Ok(Some(rel))
}
