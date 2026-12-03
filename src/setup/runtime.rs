use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use reqwest::Client;
use serde::Deserialize;
use tokio::{fs, sync::watch};

use super::{
    Progress,
    download::{
        FileJob, RemoteFile, checked_relative, download_files, get_metadata, get_verified_metadata,
    },
};

const INDEX_URL: &str = "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

#[derive(Deserialize)]
struct RuntimeRelease {
    manifest: RemoteFile,
}

#[derive(Deserialize)]
struct RuntimeManifest {
    files: BTreeMap<PathBuf, RuntimeEntry>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RuntimeEntry {
    Directory,
    File {
        downloads: RuntimeDownloads,
        executable: bool,
    },
    Link {
        target: PathBuf,
    },
}

#[derive(Deserialize)]
struct RuntimeDownloads {
    raw: RemoteFile,
}

pub async fn install_java(
    client: &Client,
    root: &Path,
    component: &str,
    progress: &watch::Sender<Progress>,
) -> Result<PathBuf> {
    let platform = platform_key().context("Managed Java 21 is unavailable for this platform.")?;
    let index: BTreeMap<String, BTreeMap<String, Vec<RuntimeRelease>>> =
        serde_json::from_slice(&get_metadata(client, INDEX_URL).await?)?;
    let release = index
        .get(platform)
        .and_then(|runtimes| runtimes.get(component))
        .and_then(|runtimes| runtimes.first())
        .context("Mojang does not publish the Java 21 runtime for this platform.")?;
    let manifest: RuntimeManifest =
        serde_json::from_slice(&get_verified_metadata(client, &release.manifest).await?)?;
    ensure!(
        release.manifest.sha1.len() == 40
            && release.manifest.sha1.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid Java runtime version hash."
    );
    let directory = root.join("runtime").join(&release.manifest.sha1);
    let mut jobs = Vec::new();
    let mut links = Vec::new();

    for (relative, entry) in manifest.files {
        checked_relative(&relative)?;
        match entry {
            RuntimeEntry::Directory => fs::create_dir_all(directory.join(relative)).await?,
            RuntimeEntry::File {
                downloads,
                executable,
            } => jobs.push(FileJob {
                source: downloads.raw,
                relative,
                executable,
            }),
            RuntimeEntry::Link { target } => links.push((relative, target)),
        }
    }
    download_files(
        client,
        &directory,
        None,
        jobs,
        "Setting up Java 21",
        progress,
    )
    .await?;
    for (relative, target) in links {
        let target = resolve_link(&relative, &target)?;
        let source = directory.join(target);
        let destination = directory.join(relative);
        ensure!(
            source.is_file(),
            "Java runtime link does not point to a file."
        );
        if !destination.exists() {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).await?;
            }
            fs::copy(source, destination).await?;
        }
    }

    let java = directory.join(if cfg!(target_os = "windows") {
        "bin/java.exe"
    } else if cfg!(target_os = "macos") {
        "jre.bundle/Contents/Home/bin/java"
    } else {
        "bin/java"
    });
    ensure!(
        java.is_file(),
        "The Java runtime is missing its executable."
    );
    Ok(java)
}

/// Detect a suitable Java first; only download a managed runtime if none found.
pub async fn ensure_java(
    client: &Client,
    root: &Path,
    component: &str,
    min_major: u32,
    progress: &watch::Sender<Progress>,
) -> Result<PathBuf> {
    if let Some(system) = detect_suitable_java(min_major).await {
        return Ok(system);
    }
    install_java(client, root, component, progress).await
}

/// Look for a usable `java`: `JAVA_HOME`, then `PATH`. Require `major >= min_major`.
async fn detect_suitable_java(min_major: u32) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let bin = PathBuf::from(home)
            .join("bin")
            .join(if cfg!(target_os = "windows") {
                "java.exe"
            } else {
                "java"
            });
        candidates.push(bin);
    }
    candidates.push(PathBuf::from(if cfg!(target_os = "windows") {
        "java.exe"
    } else {
        "java"
    }));
    for candidate in candidates {
        if let Some(major) = java_major(&candidate).await
            && major >= min_major
        {
            return Some(candidate);
        }
    }
    None
}

async fn java_major(java: &Path) -> Option<u32> {
    let output = std::process::Command::new(java)
        .arg("-version")
        .output()
        .ok()?;
    if !output.status.success() && output.stdout.is_empty() && output.stderr.is_empty() {
        return None;
    }
    let mut text = String::new();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    parse_java_major(&text)
}

fn parse_java_major(text: &str) -> Option<u32> {
    // `java version "21.0.1"`, `openjdk version "21.0.1"`, `version "1.8.0_362"`, `version "17"`
    let quoted = text.split('"').nth(1)?;
    let mut parts = quoted.split(['.', '_', '-']);
    let first = parts.next()?.trim();
    if first == "1" {
        parts.next()?.trim().parse().ok()
    } else {
        first.parse().ok()
    }
}

fn platform_key() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux"),
        ("macos", "x86_64") => Some("mac-os"),
        ("macos", "aarch64") => Some("mac-os-arm64"),
        ("windows", "x86_64") => Some("windows-x64"),
        ("windows", "aarch64") => Some("windows-arm64"),
        ("windows", "x86") => Some("windows-x86"),
        _ => None,
    }
}

fn resolve_link(relative: &Path, target: &Path) -> Result<PathBuf> {
    let mut resolved = relative
        .parent()
        .context("Runtime link has no parent.")?
        .to_owned();
    for component in target.components() {
        match component {
            Component::Normal(name) => resolved.push(name),
            Component::ParentDir => {
                ensure!(resolved.pop(), "Java runtime link escapes its directory.")
            }
            Component::CurDir => {}
            _ => anyhow::bail!("Invalid Java runtime link target."),
        }
    }
    checked_relative(&resolved)?;
    Ok(resolved)
}
