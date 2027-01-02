use crate::detect::DetectedDmmLauncher;
use crate::source::write_atomic;
use std::path::Path;

pub fn install_steam_jp(
    game_dir: &Path,
    external_dir: &Path,
    hachimi_dll: &[u8],
) -> Result<(), String> {
    std::fs::create_dir_all(external_dir.join("plugins"))
        .map_err(|e| format!("Failed to create external dir: {e}"))?;

    write_atomic(
        &external_dir.join("plugins").join("hachimi.dll"),
        hachimi_dll,
    )?;
    write_runtime_companions(external_dir, false)?;

    let cfg = format!(
        "mode=runtime\ntarget=steam_jp\ngame_dir={}\ngame_exe=UmamusumePrettyDerby_Jpn.exe\n",
        game_dir.display()
    );
    write_atomic(&external_dir.join("matechimi.conf"), cfg.as_bytes())?;
    Ok(())
}

pub fn install_dmm_jp(
    game_dir: &Path,
    external_dir: &Path,
    hachimi_dll: &[u8],
    launchers: &[DetectedDmmLauncher],
) -> Result<(), String> {
    std::fs::create_dir_all(external_dir.join("plugins"))
        .map_err(|e| format!("Failed to create external dir: {e}"))?;

    write_atomic(
        &external_dir.join("plugins").join("hachimi.dll"),
        hachimi_dll,
    )?;
    write_runtime_companions(external_dir, true)?;

    let launcher_list = launchers
        .iter()
        .map(|l| l.exe_path.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(";");

    let cfg = format!(
        "mode=runtime\ntarget=dmm_jp\ngame_dir={}\ngame_exe=umamusume.exe\nstatic_mask=false\ndmm_launchers={launcher_list}\n",
        game_dir.display()
    );
    write_atomic(&external_dir.join("matechimi.conf"), cfg.as_bytes())?;
    Ok(())
}

pub fn uninstall(external_dir: &Path) -> Result<(), String> {
    for rel in [
        "plugins/hachimi.dll",
        "matechimi_launcher.exe",
        "matechimi_payload.dll",
        "matechimi_dmm_bridge.dll",
        "matechimi.conf",
        "launch_matechimi.sh",
        "launch_matechimi_game_player.sh",
        "launch_matechimi_fast_launcher.sh",
    ] {
        let p = external_dir.join(rel);
        if p.is_file() {
            std::fs::remove_file(&p)
                .map_err(|e| format!("Failed to remove {}: {e}", p.display()))?;
        }
    }
    Ok(())
}

fn copy_sibling_companion(external_dir: &Path, file_name: &str) -> Result<bool, String> {
    let Ok(exe) = std::env::current_exe() else {
        return Ok(false);
    };
    let Some(dir) = exe.parent() else {
        return Ok(false);
    };
    let src = dir.join(file_name);
    if !src.is_file() {
        return Ok(false);
    }
    let bytes = std::fs::read(&src)
        .map_err(|e| format!("Failed to read companion {}: {e}", src.display()))?;
    write_atomic(&external_dir.join(file_name), &bytes)?;
    Ok(true)
}

pub(crate) fn write_runtime_companions(
    external_dir: &Path,
    include_bridge: bool,
) -> Result<(), String> {
    let mut missing = Vec::new();

    #[cfg(feature = "compress_bin")]
    {
        if env!("HAS_EMBEDDED_LAUNCHER") == "true" {
            let bytes = zstd::stream::decode_all(
                &include_bytes!(concat!(env!("OUT_DIR"), "/matechimi_launcher.exe.zst"))[..],
            )
            .map_err(|e| format!("Failed to decompress launcher: {e}"))?;
            write_atomic(&external_dir.join("matechimi_launcher.exe"), &bytes)?;
        } else if !copy_sibling_companion(external_dir, "matechimi_launcher.exe")? {
            missing.push("matechimi_launcher.exe");
        }

        if env!("HAS_EMBEDDED_PAYLOAD") == "true" {
            let bytes = zstd::stream::decode_all(
                &include_bytes!(concat!(env!("OUT_DIR"), "/matechimi_payload.dll.zst"))[..],
            )
            .map_err(|e| format!("Failed to decompress payload: {e}"))?;
            write_atomic(&external_dir.join("matechimi_payload.dll"), &bytes)?;
        } else if !copy_sibling_companion(external_dir, "matechimi_payload.dll")? {
            missing.push("matechimi_payload.dll");
        }

        if include_bridge {
            if env!("HAS_EMBEDDED_BRIDGE") == "true" {
                let bytes = zstd::stream::decode_all(
                    &include_bytes!(concat!(env!("OUT_DIR"), "/matechimi_dmm_bridge.dll.zst"))[..],
                )
                .map_err(|e| format!("Failed to decompress dmm-bridge: {e}"))?;
                write_atomic(&external_dir.join("matechimi_dmm_bridge.dll"), &bytes)?;
            } else if !copy_sibling_companion(external_dir, "matechimi_dmm_bridge.dll")? {
                missing.push("matechimi_dmm_bridge.dll");
            }
        }
    }

    #[cfg(not(feature = "compress_bin"))]
    {
        if !copy_sibling_companion(external_dir, "matechimi_launcher.exe")? {
            missing.push("matechimi_launcher.exe");
        }
        if !copy_sibling_companion(external_dir, "matechimi_payload.dll")? {
            missing.push("matechimi_payload.dll");
        }
        if include_bridge && !copy_sibling_companion(external_dir, "matechimi_dmm_bridge.dll")? {
            missing.push("matechimi_dmm_bridge.dll");
        }
    }

    if !missing.is_empty() {
        return Err(format!(
            "Missing runtime companion binaries ({}). Build with --features compress_bin or place them next to hachimi_installer.exe.",
            missing.join(", ")
        ));
    }

    Ok(())
}
