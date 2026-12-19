//! Content-addressable shared download cache with hardlinks.
//!
//! Blobs are keyed by verified lowercase SHA-512 under
//! `<minecraft_dir>/mod-cache/<prefix>/<sha512>`. Because `mod-cache`,
//! `packs`, `instances`, and `instance` live under the same directory root,
//! multiple setups that share the same mod or asset link to one underlying file
//! on disk via `std::fs::hard_link` (falling back to atomic copy if another
//! directory is on a different volume).

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use reqwest::Client;
use sha2::Sha512;

use super::{Hashes, download_from, hash_reader};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub files: usize,
    pub cache_bytes: u64,
    pub saved_bytes: u64,
}

pub fn default_cache_root() -> PathBuf {
    crate::paths::minecraft_dir().join("mod-cache")
}

pub(super) async fn download_cached(
    client: &Client,
    urls: &[String],
    hashes: &Hashes,
    size: u64,
    destination: &Path,
    cache_root: &Path,
) -> Result<()> {
    ensure!(
        size <= super::FILE_LIMIT
            && hashes.sha512.len() == 128
            && hashes.sha512.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid download size or SHA-512 checksum."
    );
    let sha512 = hashes.sha512.to_ascii_lowercase();
    let blob = blob_path(cache_root, &sha512);
    let parent = destination.parent().context("Missing download folder.")?;
    tokio::fs::create_dir_all(parent).await?;

    if verify_blob(&blob, &sha512, size) {
        if link_or_copy_to_destination(&blob, destination).is_ok() {
            return Ok(());
        }
        // Destination may already exist; preserve the standard error behavior by
        // falling through only if cache linkage itself wasn't usable.
        if destination.exists() {
            anyhow::bail!("{} already exists.", destination.display());
        }
    } else if blob.exists() {
        clear_readonly(&blob);
        let _ = fs::remove_file(&blob);
    }

    let mut last_error = None;
    for url in urls.iter().take(8) {
        let staged = tempfile::NamedTempFile::new_in(parent)?;
        let staged_path = staged.path().to_owned();
        // Download into a temporary file, populate cache blob, then persist to destination.
        drop(staged);
        match download_from(client, url, hashes, size, &staged_path).await {
            Ok(()) => {
                let _ = populate_blob(&staged_path, &blob);
                let res = link_fresh_to_destination(&staged_path, destination);
                let _ = fs::remove_file(&staged_path);
                res?;
                return Ok(());
            }
            Err(error) => {
                let _ = fs::remove_file(&staged_path);
                last_error = Some(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("The file has no download link.")))
        .with_context(|| format!("Could not download {}.", destination.display()))
}

pub fn cache_stats(cache_root: &Path) -> CacheStats {
    let mut stats = CacheStats::default();
    let Ok(buckets) = fs::read_dir(cache_root) else {
        return stats;
    };
    for bucket in buckets.flatten() {
        if !bucket.file_type().is_ok_and(|ft| ft.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(bucket.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let len = meta.len();
            stats.files += 1;
            stats.cache_bytes = stats.cache_bytes.saturating_add(len);
            let links = hardlink_count(&meta);
            // Subtract 2: 1 for the cache blob itself + 1 for the first linked instance.
            // Savings only accrue when 2+ instances share the same cached blob.
            if links > 2 {
                stats.saved_bytes = stats
                    .saved_bytes
                    .saturating_add(len.saturating_mul(links - 2));
            }
        }
    }
    stats
}

pub fn clear_cache(cache_root: &Path) -> Result<()> {
    if cache_root.exists() {
        clear_readonly_recursive(cache_root);
        fs::remove_dir_all(cache_root).context("Could not clear shared mod cache.")?;
    }
    Ok(())
}

fn set_blob_readonly(path: &Path) {
    // Only mark cache blobs read-only on Unix, where unlink/rename of a hardlinked
    // mod JAR in an instance directory succeeds without PermissionDenied.
    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_readonly(true);
        let _ = fs::set_permissions(path, perms);
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn clear_readonly_recursive(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            clear_readonly_recursive(&path);
        } else {
            clear_readonly(&path);
        }
    }
}

fn blob_path(cache_root: &Path, sha512_lower: &str) -> PathBuf {
    cache_root.join(&sha512_lower[..2]).join(sha512_lower)
}

fn verify_blob(blob: &Path, expected_sha512: &str, expected_size: u64) -> bool {
    let Ok(mut file) = File::open(blob) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected_size {
        return false;
    }
    matches!(
        hash_reader::<Sha512>(&mut file),
        Ok(actual) if actual.eq_ignore_ascii_case(expected_sha512)
    )
}

fn link_or_copy_to_destination(blob: &Path, destination: &Path) -> io::Result<()> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination already exists",
        ));
    }
    match fs::hard_link(blob, destination) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => {
            let parent = destination
                .parent()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing parent"))?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            let mut src = File::open(blob)?;
            io::copy(&mut src, &mut tmp)?;
            tmp.persist_noclobber(destination).map_err(|e| e.error)?;
            Ok(())
        }
    }
}

fn link_fresh_to_destination(staged: &Path, destination: &Path) -> io::Result<()> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination already exists",
        ));
    }
    match fs::hard_link(staged, destination) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => fs::rename(staged, destination),
    }
}

fn populate_blob(staged: &Path, blob: &Path) -> Result<()> {
    if blob.is_file() {
        set_blob_readonly(blob);
        return Ok(());
    }
    let parent = blob.parent().context("Invalid cache blob path.")?;
    fs::create_dir_all(parent)?;
    if fs::hard_link(staged, blob).is_ok() {
        set_blob_readonly(blob);
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut src = File::open(staged)?;
    io::copy(&mut src, &mut tmp)?;
    match tmp.persist_noclobber(blob) {
        Ok(_) => {
            set_blob_readonly(blob);
            Ok(())
        }
        Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
            set_blob_readonly(blob);
            Ok(())
        }
        Err(err) => Err(err.error.into()),
    }
}

#[cfg(unix)]
fn hardlink_count(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.nlink()
}

#[cfg(windows)]
fn hardlink_count(meta: &fs::Metadata) -> u64 {
    // Stable std on Windows doesn't expose nlink without nightly; count conservatively as 1.
    let _ = meta;
    1
}

#[cfg(not(any(unix, windows)))]
fn hardlink_count(_meta: &fs::Metadata) -> u64 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    #[test]
    fn hardlink_cache_hit_shares_inode_and_counts_savings() {
        let dir = tempfile::tempdir().unwrap();
        let cache_root = dir.path().join("mod-cache");
        let payload = b"nebula-mod-bytes-for-hardlink-cache-test";
        let sha512 = hex::encode(Sha512::digest(payload));
        let blob = blob_path(&cache_root, &sha512);
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, payload).unwrap();

        let dest1 = dir.path().join("inst1/mods/sodium.jar");
        let dest2 = dir.path().join("inst2/mods/sodium.jar");
        fs::create_dir_all(dest1.parent().unwrap()).unwrap();
        fs::create_dir_all(dest2.parent().unwrap()).unwrap();

        assert!(verify_blob(&blob, &sha512, payload.len() as u64));
        link_or_copy_to_destination(&blob, &dest1).unwrap();
        link_or_copy_to_destination(&blob, &dest2).unwrap();

        let stats = cache_stats(&cache_root);
        assert_eq!(stats.files, 1);
        assert_eq!(stats.cache_bytes, payload.len() as u64);
        #[cfg(unix)]
        assert_eq!(stats.saved_bytes, payload.len() as u64);

        clear_cache(&cache_root).unwrap();
        assert_eq!(cache_stats(&cache_root).files, 0);
        assert_eq!(fs::read(&dest1).unwrap(), payload);
        assert_eq!(fs::read(&dest2).unwrap(), payload);
    }

    #[test]
    fn corrupt_cached_blob_fails_verification() {
        let dir = tempfile::tempdir().unwrap();
        let cache_root = dir.path().join("mod-cache");
        let expected = hex::encode(Sha512::digest(b"valid-jar"));
        let blob = blob_path(&cache_root, &expected);
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, b"tampered!").unwrap();

        assert!(!verify_blob(&blob, &expected, b"valid-jar".len() as u64));
    }
}
