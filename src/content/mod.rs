mod cache;
mod modrinth;
mod pack;
pub mod setup_share;

use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use tokio::io::AsyncWriteExt;

pub use cache::{CacheStats, cache_stats, clear_cache, default_cache_root};
pub use modrinth::{
    InstalledEntry, Kind, ModUpdate, PAGE_SIZE, Project, ProjectDetails, SearchResults,
    Target as ModrinthTarget, apply_mod_updates, check_mod_updates, compatible_versions_for,
    import_file_content_local, import_mod, install_content_for, install_low_end_preset_for,
    install_server_optimization_mods, installed_entries, installed_mod_entries, installed_mods,
    installed_worlds, load_mod_locks, load_project_artwork, project_details, remove_installed_file,
    search_for, sync_options_and_resourcepacks, toggle_installed_file, toggle_mod_lock,
};
pub use pack::{
    Pack, PackSource, PackUpdate, check_pack_updates, default_mrpack_filename, export_mrpack,
    install_pack_for, installed_packs, update_installed_pack,
};

const FILE_LIMIT: u64 = 512 * 1024 * 1024;
const API: &str = "https://api.modrinth.com/v2/";
const CDN: &str = "cdn.modrinth.com";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Hashes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha1: Option<String>,
    sha512: String,
}

fn allowed_download(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some(
                CDN | "github.com"
                    | "raw.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "gitlab.com"
            )
        )
}

fn client() -> Result<Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(Client::builder()
        .https_only(true)
        .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(30))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() <= 5 && allowed_download(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("Unsupported download redirect")
            }
        }))
        .build()?)
}

async fn download(
    client: &Client,
    urls: &[String],
    hashes: &Hashes,
    size: u64,
    destination: &Path,
) -> Result<()> {
    cache::download_cached(
        client,
        urls,
        hashes,
        size,
        destination,
        &default_cache_root(),
    )
    .await
}

async fn download_from(
    client: &Client,
    url: &str,
    hashes: &Hashes,
    size: u64,
    destination: &Path,
) -> Result<()> {
    let url = Url::parse(url).context("Invalid content download URL.")?;
    ensure!(allowed_download(&url), "Unsupported content download host.");
    let mut response = client.get(url).send().await?.error_for_status()?;
    let (file, temp) =
        tempfile::NamedTempFile::new_in(destination.parent().context("Missing download folder.")?)?
            .into_parts();
    let mut output = tokio::fs::File::from_std(file);
    let mut hash = Sha512::new();
    let mut read = 0;
    while let Some(chunk) = response.chunk().await? {
        read += chunk.len() as u64;
        ensure!(read <= size, "Download exceeded its advertised size.");
        hash.update(&chunk);
        output.write_all(&chunk).await?;
    }
    ensure!(read == size, "Download size failed verification.");
    ensure!(
        hex::encode(hash.finalize()).eq_ignore_ascii_case(&hashes.sha512),
        "Download checksum failed verification."
    );
    output.flush().await?;
    drop(output);
    temp.persist_noclobber(destination)?;
    Ok(())
}

pub(crate) fn open_archive(path: &Path) -> Result<zip::ZipArchive<File>> {
    let file = File::open(path)?;
    ensure!(
        file.metadata()?.len() <= FILE_LIMIT,
        "Archive exceeds 512 MiB."
    );
    Ok(zip::ZipArchive::new(file)?)
}

fn hash_reader<D: Digest>(mut reader: impl Read) -> io::Result<String> {
    let mut hash = D::new();
    let mut buffer = [0; 32 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex::encode(hash.finalize()));
        }
        hash.update(&buffer[..read]);
    }
}

fn portable_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:\"<>|?*".contains(c))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}
