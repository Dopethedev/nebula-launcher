use std::{
    io::{self, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use futures_util::{StreamExt, TryStreamExt, stream};
use reqwest::{Client, Response, Url};
use serde::Deserialize;
use sha1_smol::Sha1;
use tempfile::NamedTempFile;
use tokio::{fs, io::AsyncReadExt, sync::watch, time::sleep};

use super::Progress;

const DOWNLOAD_LIMIT: u64 = 512 * 1024 * 1024;
const METADATA_LIMIT: u64 = 16 * 1024 * 1024;
const PARALLEL_FILES: usize = 16;

#[derive(Clone, Deserialize)]
pub struct RemoteFile {
    pub url: String,
    pub sha1: String,
    pub size: Option<u64>,
}

#[derive(Clone)]
pub struct FileJob {
    pub source: RemoteFile,
    pub relative: PathBuf,
    pub executable: bool,
}

pub fn client() -> Result<Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(Client::builder()
        .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(25))
        .build()?)
}

pub async fn get_metadata(client: &Client, url: &str) -> Result<Vec<u8>> {
    let mut response = request(client, url).await?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            (data.len() + chunk.len()) as u64 <= METADATA_LIMIT,
            "Metadata response is too large."
        );
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

pub async fn get_verified_metadata(client: &Client, source: &RemoteFile) -> Result<Vec<u8>> {
    let data = get_metadata(client, &source.url).await?;
    source.verify(&Sha1::from(&data), data.len() as u64)?;
    Ok(data)
}

async fn request(client: &Client, url: &str) -> Result<Response> {
    let url = Url::parse(url).context("Invalid upstream download URL.")?;
    ensure!(
        url.scheme() == "https"
            && matches!(
                url.host_str(),
                Some(
                    "piston-meta.mojang.com"
                        | "piston-data.mojang.com"
                        | "launchermeta.mojang.com"
                        | "libraries.minecraft.net"
                        | "resources.download.minecraft.net"
                        | "meta.fabricmc.net"
                        | "maven.fabricmc.net"
                        | "meta.quiltmc.org"
                        | "maven.quiltmc.org"
                        | "files.minecraftforge.net"
                        | "maven.minecraftforge.net"
                        | "maven.neoforged.net"
                        | "repo1.maven.org"
                )
            ),
        "Unsupported download host: {}",
        url.host_str().unwrap_or("unknown")
    );
    response_for(client, url).await
}

pub async fn get_optional_metadata(client: &Client, url: &str) -> Result<Option<Vec<u8>>> {
    let url = Url::parse(url).context("Invalid upstream download URL.")?;
    ensure!(
        url.scheme() == "https"
            && matches!(
                url.host_str(),
                Some(
                    "piston-meta.mojang.com"
                        | "piston-data.mojang.com"
                        | "launchermeta.mojang.com"
                        | "libraries.minecraft.net"
                        | "resources.download.minecraft.net"
                        | "meta.fabricmc.net"
                        | "maven.fabricmc.net"
                        | "meta.quiltmc.org"
                        | "maven.quiltmc.org"
                        | "files.minecraftforge.net"
                        | "maven.minecraftforge.net"
                        | "maven.neoforged.net"
                        | "repo1.maven.org"
                )
            ),
        "Unsupported download host."
    );
    let resp = client.get(url).send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let mut resp = resp.error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        ensure!(
            (data.len() + chunk.len()) as u64 <= METADATA_LIMIT,
            "Metadata response is too large."
        );
        data.extend_from_slice(&chunk);
    }
    Ok(Some(data))
}

pub async fn download_installer_bytes(client: &Client, url: &str) -> Result<Vec<u8>> {
    let mut resp = request(client, url).await?;
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        ensure!(
            (data.len() + chunk.len()) as u64 <= 64 * 1024 * 1024,
            "Installer download is too large."
        );
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn response_for(client: &Client, url: Url) -> Result<Response> {
    for attempt in 0..3 {
        let result = client
            .get(url.clone())
            .send()
            .await
            .and_then(Response::error_for_status);
        match result {
            Ok(response) => return Ok(response),
            Err(error) if attempt < 2 && should_retry(&error) => {
                sleep(Duration::from_millis(250 * (1 << attempt))).await;
            }
            Err(error) => return Err(error).with_context(|| format!("Could not download {url}.")),
        }
    }
    unreachable!("the last download attempt returns")
}

fn should_retry(error: &reqwest::Error) -> bool {
    error.is_connect()
        || error.is_timeout()
        || error
            .status()
            .is_some_and(|status| status.is_server_error() || status.as_u16() == 429)
}

impl RemoteFile {
    fn verify(&self, digest: &Sha1, size: u64) -> Result<()> {
        ensure!(
            self.size.is_none_or(|expected| expected == size),
            "File size check failed."
        );
        if !self.sha1.is_empty() {
            ensure!(
                digest.digest().to_string().eq_ignore_ascii_case(&self.sha1),
                "File checksum failed."
            );
        }
        Ok(())
    }

    async fn matches_digest(&self, path: &Path) -> bool {
        let Ok(metadata) = fs::symlink_metadata(path).await else {
            return false;
        };
        if !metadata.is_file()
            || metadata.len() > DOWNLOAD_LIMIT
            || self.size.is_some_and(|expected| expected != metadata.len())
        {
            return false;
        }

        let Ok(mut file) = fs::File::open(path).await else {
            return false;
        };
        let mut digest = Sha1::new();
        let mut buffer = vec![0; 64 * 1024];
        let mut size = 0;
        loop {
            match file.read(&mut buffer).await {
                Ok(0) => return self.verify(&digest, size).is_ok(),
                Ok(read) => {
                    size += read as u64;
                    if size > DOWNLOAD_LIMIT {
                        return false;
                    }
                    digest.update(&buffer[..read]);
                }
                Err(_) => return false,
            }
        }
    }
}

pub async fn download_files(
    client: &Client,
    root: &Path,
    import: Option<&Path>,
    jobs: Vec<FileJob>,
    label: &'static str,
    progress: &watch::Sender<Progress>,
) -> Result<()> {
    let total = jobs.len();
    progress.send_replace(Progress {
        label,
        done: 0,
        total,
    });
    let mut files = stream::iter(jobs)
        .map(|job| async move {
            let relative = job.relative.clone();
            install_file(client, root, import, job)
                .await
                .with_context(|| format!("Could not prepare {}.", relative.display()))
        })
        .buffer_unordered(PARALLEL_FILES);

    let mut done = 0;
    while files.try_next().await?.is_some() {
        done += 1;
        progress.send_replace(Progress { label, done, total });
    }
    Ok(())
}

async fn install_file(
    client: &Client,
    root: &Path,
    import: Option<&Path>,
    job: FileJob,
) -> Result<()> {
    let relative = checked_relative(&job.relative)?;
    let destination = root.join(relative);
    if !job.source.sha1.is_empty() && job.source.matches_digest(&destination).await {
        return set_executable(&destination, job.executable);
    }
    if job.source.sha1.is_empty() && destination.is_file() {
        return set_executable(&destination, job.executable);
    }
    let parent = destination
        .parent()
        .context("Download path has no parent.")?;
    fs::create_dir_all(parent).await?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    let from_import = if let Some(import) = import {
        let source = import.join(relative);
        if !job.source.sha1.is_empty() && job.source.matches_digest(&source).await {
            fs::copy(source, temporary.path()).await?;
            job.source.matches_digest(temporary.path()).await
        } else {
            false
        }
    } else {
        false
    };

    if !from_import {
        temporary.as_file_mut().set_len(0)?;
        let mut response = request(client, &job.source.url).await?;
        let mut digest = Sha1::new();
        let mut size = 0;
        while let Some(chunk) = response.chunk().await? {
            size += chunk.len() as u64;
            ensure!(
                size <= job
                    .source
                    .size
                    .unwrap_or(DOWNLOAD_LIMIT)
                    .min(DOWNLOAD_LIMIT),
                "Download exceeded its expected size."
            );
            digest.update(&chunk);
            temporary.write_all(&chunk)?;
        }
        job.source.verify(&digest, size)?;
        temporary.flush()?;
    }
    set_executable(temporary.path(), job.executable)?;
    temporary.persist(&destination)?;
    Ok(())
}

pub fn checked_relative(path: &Path) -> Result<&Path> {
    ensure!(
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "Invalid path in installation metadata."
    );
    Ok(path)
}

pub fn write_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing parent directory"))?;
    std::fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(content)?;
    temporary.flush()?;
    temporary.persist(path)?;
    Ok(())
}

fn set_executable(path: &Path, executable: bool) -> Result<()> {
    #[cfg(unix)]
    if executable {
        use std::{fs, os::unix::fs::PermissionsExt};
        let mode = fs::metadata(path)?.permissions().mode();
        if mode & 0o111 != 0o111 {
            fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o111))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (path, executable);
    Ok(())
}
