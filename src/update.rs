//! Phase 7 updates.
//!
//! On start (and from Settings, if `check_for_updates`) query GitHub Releases
//! for a newer version. Show **"Update available"** banner + release notes +
//! one-click download. **Verify SHA-256 checksum before installing.** Never
//! update silently. Offline/timeout/no-asset are non-fatal.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const CHECKSUMS_ASSET: &str = "SHA256SUMS.txt";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub checksums_url: String,
}

impl UpdateInfo {
    pub fn is_newer(&self) -> bool {
        version_newer(&self.version, CURRENT_VERSION)
    }
}

/// `owner/repo` from `CARGO_PKG_REPOSITORY` or env `NEBULA_REPOSITORY`.
pub fn repo() -> String {
    if let Ok(r) = std::env::var("NEBULA_REPOSITORY")
        && !r.trim().is_empty()
    {
        return normalize_repo(&r);
    }
    let pkg = env!("CARGO_PKG_REPOSITORY");
    if !pkg.is_empty() {
        return normalize_repo(pkg);
    }
    "Dopethedev/nebula-launcher".to_owned()
}

fn normalize_repo(repo: &str) -> String {
    repo.trim()
        .trim_end_matches('/')
        .trim_start_matches("https://github.com/")
        .trim_start_matches("http://github.com/")
        .trim_start_matches("git@github.com:")
        .trim_end_matches(".git")
        .to_owned()
}

fn latest_url() -> String {
    format!("https://api.github.com/repos/{}/releases/latest", repo())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Query GitHub Releases `latest`; return `Some` only if newer. Non-fatal `None`.
pub async fn check_for_updates() -> Result<Option<UpdateInfo>> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(10))
        .build()
        .context("Could not create the update client.")?;
    let resp = client
        .get(latest_url())
        .header("Accept", "application/vnd.github+json")
        .header(
            "User-Agent",
            concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await
        .context("Could not reach GitHub Releases.")?;
    if !resp.status().is_success() {
        bail!("GitHub Releases returned {}.", resp.status());
    }
    let release: Release = resp.json().await.context("Invalid GitHub release JSON.")?;
    let version = release.tag_name.trim_start_matches('v').to_owned();
    let tag = release.tag_name.clone();
    let notes = if release.body.trim().is_empty() {
        release.name.clone()
    } else {
        release.body.clone()
    };
    let html_url = if release.html_url.is_empty() {
        format!("https://github.com/{}/releases/tag/{}", repo(), tag)
    } else {
        release.html_url.clone()
    };

    // pick asset for current OS
    let asset = release
        .assets
        .iter()
        .find(|a| asset_matches_current_os(&a.name))
        .cloned();
    let checksums = release
        .assets
        .iter()
        .find(|a| a.name == CHECKSUMS_ASSET)
        .cloned();
    let info = UpdateInfo {
        tag,
        version,
        notes,
        html_url,
        asset_name: asset.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
        download_url: asset.map(|a| a.browser_download_url).unwrap_or_default(),
        checksums_url: checksums
            .map(|a| a.browser_download_url)
            .unwrap_or_default(),
    };
    if info.is_newer() {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

fn asset_matches_current_os(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if cfg!(target_os = "windows") {
        n.ends_with(".exe") && (n.starts_with("nebula-setup") || n.contains("x64"))
    } else if cfg!(target_os = "macos") {
        n.ends_with(".dmg") || n.ends_with(".app.tar.gz")
    } else if n.ends_with(".appimage") {
        n.contains("x86_64") || n.contains("amd64") || !n.contains('-')
    } else {
        n.ends_with(".deb") // Linux .deb fallback
    }
}

/// Compare SemVer versions, with the legacy numeric fallback for older tags.
pub fn version_newer(a: &str, b: &str) -> bool {
    if let (Ok(a), Ok(b)) = (
        semver::Version::parse(a.trim_start_matches('v')),
        semver::Version::parse(b.trim_start_matches('v')),
    ) {
        return a.cmp_precedence(&b).is_gt();
    }
    fn parts(v: &str) -> Vec<u64> {
        v.trim_start_matches('v')
            .split(['.', '-', '+'])
            .map(|p| {
                p.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let mut a = parts(a);
    let mut b = parts(b);
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// Download `download_url`, verify SHA-256 against `SHA256SUMS.txt` `checksums_url`,
/// save into logs/downloads; **return path only if checksum matches. Never install silently.**
pub async fn download_and_verify(
    client: &reqwest::Client,
    info: &UpdateInfo,
) -> Result<std::path::PathBuf> {
    if info.download_url.is_empty() {
        bail!("No downloadable asset for this OS.");
    }
    // fetch checksums
    let checksums_text = if !info.checksums_url.is_empty() {
        client
            .get(&info.checksums_url)
            .header(
                "User-Agent",
                concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")),
            )
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?
    } else {
        bail!("No SHA256SUMS.txt; refusing to install unverified update.");
    };
    let expected = expected_sha256(&checksums_text, &info.asset_name)
        .context("No matching SHA-256 in SHA256SUMS.txt; refusing to install unverified update.")?;

    // download artifact
    let bytes = client
        .get(&info.download_url)
        .header(
            "User-Agent",
            concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let actual = hex::encode(Sha256::digest(&bytes));
    if !actual.eq_ignore_ascii_case(&expected) {
        bail!("Update checksum mismatch.\nexpected {expected}\nactual   {actual}\nNot installing.");
    }

    let dir = crate::paths::cache_dir().join("updates");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(sanitize_filename(&info.asset_name));
    crate::setup::write_atomic(&dest, &bytes)?;
    Ok(dest)
}

/// Launch a previously SHA-256-verified update artifact (user-initiated only).
pub fn launch_verified_update(path: &std::path::Path) -> Result<()> {
    anyhow::ensure!(path.is_file(), "Verified update file no longer exists.");
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new(path)
            .spawn()
            .context("Could not launch the update installer.")?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .context("Could not open the update package.")?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        let is_appimage = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("appimage"));
        if is_appimage {
            let mut perms = std::fs::metadata(path)?.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(path, perms)?;
            std::process::Command::new(path)
                .spawn()
                .context("Could not launch the updated AppImage.")?;
        } else {
            std::process::Command::new("xdg-open")
                .arg(path)
                .spawn()
                .context("Could not open the downloaded update package.")?;
        }
        Ok(())
    }
}

fn expected_sha256(sums: &str, asset_name: &str) -> Option<String> {
    for line in sums.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // `<hash>  <filename>` (sha256sum) or `<hash> <filename>` (supports filenames with spaces)
        let Some((hash, rest)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let name = rest.trim_start().trim_start_matches('*');
        if name.is_empty() {
            continue;
        }
        let base = std::path::Path::new(name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(name);
        if (name == asset_name || base == asset_name)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_owned());
        }
    }
    None
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_newer_works() {
        assert!(version_newer("0.2.0", "0.1.0"));
        assert!(version_newer("v0.1.1", "0.1.0"));
        assert!(version_newer("0.1.0.1", "0.1.0"));
        assert!(!version_newer("0.1.0", "0.1.0"));
        assert!(!version_newer("0.1.0", "0.2.0"));
        assert!(version_newer("v0.1.4", "0.1.4-rc.1"));
        assert!(!version_newer("0.1.4-rc.1", "0.1.4"));
    }

    #[test]
    fn repo_normalizes() {
        assert_eq!(normalize_repo("https://github.com/a/b.git"), "a/b");
        assert_eq!(normalize_repo("git@github.com:a/b.git"), "a/b");
        assert_eq!(normalize_repo("a/b/"), "a/b");
    }

    #[test]
    fn expected_sha256_parses_sums() {
        let h = "a".repeat(64);
        let sums = format!(
            "{h}  Nebula-0.1.0-x86_64.AppImage\n{}  SHA256SUMS.txt",
            "b".repeat(64)
        );
        assert_eq!(
            expected_sha256(&sums, "Nebula-0.1.0-x86_64.AppImage").as_deref(),
            Some(h.as_str())
        );
        // Blank lines must not abort the scan.
        let with_blank = format!("\n\n{sums}\n\n");
        assert_eq!(
            expected_sha256(&with_blank, "Nebula-0.1.0-x86_64.AppImage").as_deref(),
            Some(h.as_str())
        );
        // Filename-less hashes must never match, and filenames with spaces must match.
        let space_hash = "c".repeat(64);
        let bare_and_space = format!("{}\n{space_hash}  Nebula Setup 0.1.9.exe\n", "d".repeat(64));
        assert_eq!(expected_sha256(&bare_and_space, "other.AppImage"), None);
        assert_eq!(
            expected_sha256(&bare_and_space, "Nebula Setup 0.1.9.exe").as_deref(),
            Some(space_hash.as_str())
        );
    }
}
