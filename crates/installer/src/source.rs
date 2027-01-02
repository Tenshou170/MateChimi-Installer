use serde::Deserialize;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

#[allow(dead_code)]
pub const REPO_PATH: &str = "Tenshou170/MateChimi";
pub const GITHUB_API_LATEST: &str =
    "https://api.github.com/repos/Tenshou170/MateChimi/releases/latest";

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub dll_url: String,
    pub blake3_url: Option<String>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Blake3Manifest {
    #[serde(rename = "hachimi.dll")]
    hachimi_dll: Option<String>,
}

pub fn embedded_version() -> Option<&'static str> {
    let v = env!("EMBEDDED_HACHIMI_VERSION");
    (!v.is_empty()).then_some(v)
}

pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let trimmed = tag.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_version_older(installed: &str, expected: &str) -> Option<bool> {
    Some(parse_semver(installed)? < parse_semver(expected)?)
}

/// Returns true only when `embedded` is strictly older than `online`.
pub fn is_embedded_older(embedded: &str, online: &str) -> bool {
    is_version_older(embedded, online).unwrap_or(false)
}

pub fn verify_blake3(data: &[u8], expected_hex: &str) -> bool {
    let actual = blake3::hash(data).to_hex();
    actual.as_str().eq_ignore_ascii_case(expected_hex.trim())
}

fn make_agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent("MateChimi-Installer")
        .build();
    cfg.into()
}

pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let agent = make_agent();
    let release: GithubRelease = agent
        .get(GITHUB_API_LATEST)
        .call()
        .map_err(|e| format!("Failed to fetch latest release: {e}"))?
        .body_mut()
        .read_json()
        .map_err(|e| format!("Invalid release JSON: {e}"))?;

    let dll_url = release
        .assets
        .iter()
        .find(|a| a.name == "hachimi.dll")
        .map(|a| a.browser_download_url.clone())
        .ok_or_else(|| "Release is missing hachimi.dll asset".to_owned())?;

    let blake3_url = release
        .assets
        .iter()
        .find(|a| a.name == "blake3.json")
        .map(|a| a.browser_download_url.clone());

    Ok(ReleaseInfo {
        tag_name: release.tag_name,
        dll_url,
        blake3_url,
    })
}

pub fn download_hachimi_dll(info: &ReleaseInfo) -> Result<Vec<u8>, String> {
    let agent = make_agent();
    let mut bytes = Vec::new();
    agent
        .get(&info.dll_url)
        .call()
        .map_err(|e| format!("Failed to download hachimi.dll: {e}"))?
        .body_mut()
        .as_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed to read hachimi.dll stream: {e}"))?;

    if let Some(hash_url) = &info.blake3_url {
        let manifest: Blake3Manifest = agent
            .get(hash_url)
            .call()
            .map_err(|e| format!("Failed to fetch blake3.json: {e}"))?
            .body_mut()
            .read_json()
            .map_err(|e| format!("Invalid blake3.json: {e}"))?;
        if let Some(expected) = manifest.hachimi_dll {
            if !verify_blake3(&bytes, &expected) {
                return Err("hachimi.dll blake3 checksum mismatch".to_owned());
            }
        }
    }

    Ok(bytes)
}

#[cfg(feature = "compress_bin")]
pub fn load_embedded_dll() -> Result<Vec<u8>, String> {
    if env!("HAS_EMBEDDED_DLL") != "true" {
        return Err("No embedded hachimi.dll in this build".to_owned());
    }
    let raw: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hachimi.dll.zst"));
    zstd::stream::decode_all(raw).map_err(|e| format!("Failed to decompress embedded DLL: {e}"))
}

#[cfg(not(feature = "compress_bin"))]
pub fn load_embedded_dll() -> Result<Vec<u8>, String> {
    Err("This build does not include embedded offline payloads".to_owned())
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create directory: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data).map_err(|e| format!("Failed to write temp file: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed to replace file: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_for_offline_prompt() {
        assert!(is_embedded_older("v0.34.1", "v0.35.0"));
        assert!(is_embedded_older("0.34.1-cc6ef51", "v0.35.0"));
        assert!(!is_embedded_older("v0.35.0", "v0.35.0"));
        assert!(!is_embedded_older("v0.36.0", "v0.35.0"));
        assert!(!is_embedded_older("unknown", "v0.35.0"));
        assert_eq!(is_version_older("0.34.1", "v0.35.0"), Some(true));
        assert_eq!(is_version_older("v0.35.0", "0.35.0"), Some(false));
        assert_eq!(is_version_older("unknown", "0.35.0"), None);
    }

    #[test]
    fn blake3_verification_works() {
        let sample = b"matechimi";
        let expected = blake3::hash(sample).to_hex().to_string();
        assert!(verify_blake3(sample, &expected));
        assert!(!verify_blake3(b"other", &expected));
    }
}
