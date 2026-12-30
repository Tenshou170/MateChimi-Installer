use std::env;
use std::path::PathBuf;

fn detect_embedded_version(manifest_dir: &std::path::Path) -> Option<String> {
    let dll_path = manifest_dir.join("../../hachimi.dll");
    if !dll_path.is_file() {
        return None;
    }
    let map = pelite::FileMap::open(&dll_path).ok()?;
    let pe = pelite::PeFile::from_bytes(map.as_ref()).ok()?;
    let resources = pe.resources().ok()?;
    let version_info = resources.version_info().ok()?;
    let lang = pelite::resources::version_info::Language {
        lang_id: 0x0000,
        charset_id: 0x04b0,
    };
    version_info
        .value(lang, "ProductVersion")
        .map(|s| s.to_owned())
}

#[cfg(feature = "compress_bin")]
fn compress_if_present(src: &std::path::Path, dst: &std::path::Path) -> bool {
    if !src.is_file() {
        return false;
    }
    let data = std::fs::read(src).expect("failed to read payload for compression");
    let compressed = zstd::bulk::compress(&data, 19).expect("zstd compression failed");
    std::fs::write(dst, compressed).expect("failed to write compressed payload");
    true
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir.join("../..");
    println!("cargo:rerun-if-changed={}", repo_root.join("assets").display());
    println!("cargo:rerun-if-changed={}", repo_root.join("hachimi.dll").display());
    println!("cargo:rerun-if-changed={}", repo_root.join("matechimi_launcher.exe").display());
    println!("cargo:rerun-if-changed={}", repo_root.join("matechimi_payload.dll").display());
    println!("cargo:rerun-if-changed={}", repo_root.join("matechimi_dmm_bridge.dll").display());
    println!("cargo:rerun-if-env-changed=HACHIMI_VERSION");

    let embedded_ver = env::var("HACHIMI_VERSION")
        .ok()
        .or_else(|| detect_embedded_version(&manifest_dir))
        .unwrap_or_default();
    println!("cargo:rustc-env=EMBEDDED_HACHIMI_VERSION={embedded_ver}");

    #[cfg(feature = "compress_bin")]
    {
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
        let has_dll = compress_if_present(&repo_root.join("hachimi.dll"), &out_dir.join("hachimi.dll.zst"));
        let has_launcher = compress_if_present(
            &repo_root.join("matechimi_launcher.exe"),
            &out_dir.join("matechimi_launcher.exe.zst"),
        );
        let has_payload = compress_if_present(
            &repo_root.join("matechimi_payload.dll"),
            &out_dir.join("matechimi_payload.dll.zst"),
        );
        let has_bridge = compress_if_present(
            &repo_root.join("matechimi_dmm_bridge.dll"),
            &out_dir.join("matechimi_dmm_bridge.dll.zst"),
        );
        println!("cargo:rustc-env=HAS_EMBEDDED_DLL={has_dll}");
        println!("cargo:rustc-env=HAS_EMBEDDED_LAUNCHER={has_launcher}");
        println!("cargo:rustc-env=HAS_EMBEDDED_PAYLOAD={has_payload}");
        println!("cargo:rustc-env=HAS_EMBEDDED_BRIDGE={has_bridge}");
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let ver_str = env!("CARGO_PKG_VERSION");
        let ver_num = format!(
            "{},{},{},0",
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"),
            env!("CARGO_PKG_VERSION_PATCH")
        );
        let rc_path = repo_root.join("assets/installer.rc");
        let icon_path = repo_root
            .join("assets/hachimi.ico")
            .canonicalize()
            .unwrap_or_else(|_| repo_root.join("assets/hachimi.ico"));
        let manifest_path = repo_root
            .join("assets/installer.manifest")
            .canonicalize()
            .unwrap_or_else(|_| repo_root.join("assets/installer.manifest"));
        let res = embed_resource::compile(
            rc_path,
            [
                format!("VERSION_INFO_STR=\"{ver_str}\""),
                format!("VERSION_INFO_VER={ver_num}"),
                format!(
                    "ICON_PATH=\"{}\"",
                    icon_path.to_string_lossy().replace('\\', "/")
                ),
                format!(
                    "MANIFEST_PATH=\"{}\"",
                    manifest_path.to_string_lossy().replace('\\', "/")
                ),
            ],
        );
        if let Err(err) = res.manifest_required() {
            println!("cargo:warning=embed-resource failed: {err}");
        }
    }
}
