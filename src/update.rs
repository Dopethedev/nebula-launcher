//! Phase 7 updates.
//!
//! On start (and from Settings, if `check_for_updates`) query GitHub Releases
//! for a newer version. Show **"Update available"** banner + release notes +
//! one-click download. **Verify SHA-256 checksum (and Ed25519 signature when
//! `NEBULA_UPDATE_PUBKEY` is configured) before installing.** Never update silently.
//! Offline/timeout/no-asset are non-fatal.

use std::{io::Write as _, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use reqwest::{Url, redirect::Policy};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const OFFICIAL_REPO: &str = "Dopethedev/nebula-launcher";
const DEFAULT_OFFICIAL_UPDATE_PUBKEY: &str = "HFgr85YeMV/Kp3EHZGOj+GS0E/PH8b9cGWk+Sa450Wo=";
const CHECKSUMS_ASSET: &str = "SHA256SUMS.txt";
const SIG_ASSET: &str = "SHA256SUMS.txt.sig";
const MAX_CHECKSUMS_BYTES: usize = 256 * 1024;
const MAX_SIG_BYTES: usize = 4 * 1024;
const MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub checksums_url: String,
    pub sig_url: String,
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
        let normalized = normalize_repo(&r);
        if is_valid_repo_slug(&normalized) {
            return normalized;
        }
    }
    let pkg = env!("CARGO_PKG_REPOSITORY");
    if !pkg.is_empty() {
        let normalized = normalize_repo(pkg);
        if is_valid_repo_slug(&normalized) {
            return normalized;
        }
    }
    "Dopethedev/nebula-launcher".to_owned()
}

fn is_valid_repo_slug(slug: &str) -> bool {
    let Some((owner, name)) = slug.split_once('/') else {
        return false;
    };
    let valid_part = |part: &str| {
        !part.is_empty()
            && !matches!(part, "." | "..")
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    valid_part(owner) && valid_part(name)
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

pub fn allowed_update_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some(
                "api.github.com"
                    | "github.com"
                    | "objects.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

pub fn is_allowed_external_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host_str(), Some("github.com"))
}

pub fn update_client() -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() <= 5 && allowed_update_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("Blocked redirect to untrusted update host")
            }
        }))
        .build()
        .context("Could not create the update client.")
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
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() <= 5 && allowed_update_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("Blocked redirect to untrusted update host")
            }
        }))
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
    let fallback_html = format!("https://github.com/{}/releases/tag/{}", repo(), tag);
    let html_url = if is_allowed_external_url(&release.html_url) {
        release.html_url.clone()
    } else {
        fallback_html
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
    let sig = release.assets.iter().find(|a| a.name == SIG_ASSET).cloned();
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
        sig_url: sig.map(|a| a.browser_download_url).unwrap_or_default(),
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
        if cfg!(target_arch = "aarch64") {
            n.contains("aarch64") || n.contains("arm64")
        } else {
            n.contains("x86_64") || n.contains("amd64") || !n.contains('-')
        }
    } else if n.ends_with(".deb") {
        if cfg!(target_arch = "aarch64") {
            n.contains("arm64") || n.contains("aarch64")
        } else {
            n.contains("x86_64") || n.contains("amd64")
        }
    } else {
        false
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

fn decode_key_32(raw: &str) -> Result<[u8; 32]> {
    let trimmed = raw.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let bytes = hex::decode(trimmed).context("Invalid hex Ed25519 public key.")?;
        return bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("Invalid Ed25519 public key length."));
    }
    let bytes = BASE64
        .decode(trimmed)
        .context("Invalid base64 Ed25519 public key.")?;
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid Ed25519 public key length."))
}

fn decode_sig_64(raw: &str) -> Result<[u8; 64]> {
    let trimmed = raw.trim();
    if trimmed.len() == 128 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let bytes = hex::decode(trimmed).context("Invalid hex Ed25519 signature.")?;
        return bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("Invalid Ed25519 signature length."));
    }
    let bytes = BASE64
        .decode(trimmed)
        .context("Invalid base64 Ed25519 signature.")?;
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid Ed25519 signature length."))
}

fn configured_update_pubkey() -> Result<Option<[u8; 32]>> {
    match option_env!("NEBULA_UPDATE_PUBKEY") {
        Some(raw) if raw.trim().eq_ignore_ascii_case("none") => Ok(None),
        Some(raw) if !raw.trim().is_empty() => Ok(Some(decode_key_32(raw)?)),
        _ if repo().eq_ignore_ascii_case(OFFICIAL_REPO) => {
            Ok(Some(decode_key_32(DEFAULT_OFFICIAL_UPDATE_PUBKEY)?))
        }
        _ => Ok(None),
    }
}

pub fn verify_ed25519_signature(
    pubkey_bytes: &[u8; 32],
    message: &[u8],
    sig_text: &str,
) -> Result<()> {
    let pubkey = iroh::PublicKey::from_bytes(pubkey_bytes)
        .map_err(|e| anyhow::anyhow!("Invalid update signing key: {e}"))?;
    let sig_bytes = decode_sig_64(sig_text)?;
    let signature = iroh::Signature::from_bytes(&sig_bytes);
    pubkey
        .verify(message, &signature)
        .map_err(|_| anyhow::anyhow!("Update signature verification failed; refusing update."))
}

async fn fetch_bounded_bytes(
    client: &reqwest::Client,
    raw_url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let url = Url::parse(raw_url).context("Invalid update asset URL.")?;
    ensure!(
        allowed_update_url(&url),
        "Refusing update download from untrusted host."
    );
    let mut resp = client
        .get(url)
        .header(
            "User-Agent",
            concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await?
        .error_for_status()?;
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        ensure!(
            out.len().saturating_add(chunk.len()) <= max_bytes,
            "Update metadata exceeded allowed size."
        );
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Download `download_url`, verify SHA-256 against `SHA256SUMS.txt` (and Ed25519
/// signature in `SHA256SUMS.txt.sig` when `NEBULA_UPDATE_PUBKEY` is configured),
/// save into cache/updates; **return path only if verification succeeds. Never install silently.**
pub async fn download_and_verify(
    client: &reqwest::Client,
    info: &UpdateInfo,
) -> Result<std::path::PathBuf> {
    ensure!(
        info.is_newer(),
        "Refusing to install an update that is not newer than v{CURRENT_VERSION}."
    );
    if info.download_url.is_empty() {
        bail!("No downloadable asset for this OS.");
    }
    let download_url = Url::parse(&info.download_url).context("Invalid update download URL.")?;
    ensure!(
        allowed_update_url(&download_url),
        "Refusing update download from untrusted host."
    );
    if info.checksums_url.is_empty() {
        bail!("No SHA256SUMS.txt; refusing to install unverified update.");
    }

    let checksums_bytes =
        fetch_bounded_bytes(client, &info.checksums_url, MAX_CHECKSUMS_BYTES).await?;
    if let Some(pubkey) = configured_update_pubkey()? {
        if info.sig_url.is_empty() {
            bail!("No SHA256SUMS.txt.sig; refusing unsigned update.");
        }
        let sig_bytes = fetch_bounded_bytes(client, &info.sig_url, MAX_SIG_BYTES).await?;
        let sig_text =
            std::str::from_utf8(&sig_bytes).context("Invalid UTF-8 in update signature.")?;
        verify_ed25519_signature(&pubkey, &checksums_bytes, sig_text)?;
    }

    let checksums_text =
        std::str::from_utf8(&checksums_bytes).context("Invalid UTF-8 in SHA256SUMS.txt.")?;
    let expected = expected_sha256(checksums_text, &info.asset_name)
        .context("No matching SHA-256 in SHA256SUMS.txt; refusing to install unverified update.")?;

    let dir = crate::paths::cache_dir().join("updates");
    std::fs::create_dir_all(&dir)?;
    let safe_name = sanitize_filename(&info.asset_name);
    ensure!(
        !safe_name.is_empty() && !matches!(safe_name.as_str(), "." | ".."),
        "Invalid update asset filename."
    );
    let dest = dir.join(safe_name);

    let mut resp = client
        .get(download_url)
        .header(
            "User-Agent",
            concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await?
        .error_for_status()?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    while let Some(chunk) = resp.chunk().await? {
        total = total.saturating_add(chunk.len() as u64);
        ensure!(
            total <= MAX_UPDATE_BYTES,
            "Update asset exceeds maximum allowed size."
        );
        hasher.update(&chunk);
        temp.as_file_mut().write_all(&chunk)?;
    }
    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(&expected) {
        bail!("Update checksum mismatch.\nexpected {expected}\nactual   {actual}\nNot installing.");
    }
    temp.as_file_mut().flush()?;
    if dest.exists() {
        let _ = std::fs::remove_file(&dest);
    }
    temp.persist(&dest)
        .map_err(|e| anyhow::anyhow!("Could not save verified update: {}", e.error))?;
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
        assert!(is_valid_repo_slug("Dopethedev/nebula-launcher"));
        assert!(!is_valid_repo_slug("../evil/repo"));
        assert!(!is_valid_repo_slug("a/b?foo=bar"));
    }

    #[test]
    fn allowed_update_urls_rejects_untrusted_hosts() {
        assert!(allowed_update_url(
            &Url::parse("https://github.com/Dopethedev/nebula-launcher/releases").unwrap()
        ));
        assert!(allowed_update_url(
            &Url::parse("https://objects.githubusercontent.com/some/asset").unwrap()
        ));
        assert!(!allowed_update_url(
            &Url::parse("http://github.com/Dopethedev/nebula-launcher").unwrap()
        ));
        assert!(!allowed_update_url(
            &Url::parse("https://evil.example/asset.exe").unwrap()
        ));
        assert!(!allowed_update_url(
            &Url::parse("https://user@github.com/a/b").unwrap()
        ));
        assert!(is_allowed_external_url(
            "https://github.com/Dopethedev/nebula-launcher/releases/tag/v0.1.11"
        ));
        assert!(!is_allowed_external_url("file:///etc/passwd"));
        assert!(!is_allowed_external_url("https://evil.example/"));
    }

    #[test]
    fn ed25519_signature_verifies_and_rejects_tampering() {
        let sk = iroh::SecretKey::generate();
        let pk = sk.public();
        let msg = b"deadbeef  Nebula-0.1.12-x86_64.AppImage\n";
        let sig = sk.sign(msg);

        let sig_b64 = BASE64.encode(sig.to_bytes());
        assert!(verify_ed25519_signature(pk.as_bytes(), msg, &sig_b64).is_ok());

        let sig_hex = hex::encode(sig.to_bytes());
        assert!(verify_ed25519_signature(pk.as_bytes(), msg, &sig_hex).is_ok());

        // Tampered payload must fail.
        assert!(
            verify_ed25519_signature(pk.as_bytes(), b"cafebabe  Nebula.AppImage\n", &sig_b64)
                .is_err()
        );
        // Wrong key must fail.
        let other_pk = iroh::SecretKey::generate().public();
        assert!(verify_ed25519_signature(other_pk.as_bytes(), msg, &sig_b64).is_err());

        // Official default key decodes cleanly as an Ed25519 public key.
        let official = decode_key_32(DEFAULT_OFFICIAL_UPDATE_PUBKEY).unwrap();
        assert!(iroh::PublicKey::from_bytes(&official).is_ok());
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
