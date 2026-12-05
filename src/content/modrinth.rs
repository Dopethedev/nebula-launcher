use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::watch;

use crate::{
    offline::VANILLA_ID,
    setup::{COMPANION_NAME, Progress, installation_lock},
};

use super::{API, Hashes, client, download, open_archive, portable_name};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Kind {
    #[default]
    Mod,
    Pack,
    ResourcePack,
    Shader,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Pack => "modpack",
            Self::ResourcePack => "resource pack",
            Self::Shader => "shader pack",
        }
    }

    fn project_type(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Pack => "modpack",
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
        }
    }

    fn loaders(self) -> Option<&'static str> {
        match self {
            Self::Mod => Some(r#"["fabric"]"#),
            Self::Pack => Some(r#"["fabric","vanilla"]"#),
            Self::ResourcePack | Self::Shader => None,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Mod => ".jar",
            Self::Pack => ".mrpack",
            Self::ResourcePack | Self::Shader => ".zip",
        }
    }

    pub fn folder(self) -> Option<&'static str> {
        match self {
            Self::Mod => Some("mods"),
            Self::Pack => None,
            Self::ResourcePack => Some("resourcepacks"),
            Self::Shader => Some("shaderpacks"),
        }
    }
}

#[derive(Clone, Deserialize)]
pub struct Project {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub slug: Option<String>,
}

#[derive(Deserialize)]
pub struct SearchResults {
    pub hits: Vec<Project>,
    pub total_hits: usize,
}

pub const PAGE_SIZE: usize = 12;

pub async fn search(kind: Kind, query: String, offset: usize) -> Result<SearchResults> {
    let mut facets: Vec<Vec<&str>> = vec![
        vec![match kind.project_type() {
            "mod" => "project_type:mod",
            "modpack" => "project_type:modpack",
            "resourcepack" => "project_type:resourcepack",
            "shader" => "project_type:shader",
            _ => "project_type:mod",
        }],
        vec!["versions:1.21.1"],
    ];
    match kind {
        Kind::Mod => facets.push(vec!["categories:fabric"]),
        Kind::Pack => facets.push(vec!["categories:fabric", "categories:vanilla"]),
        Kind::ResourcePack | Kind::Shader => {}
    }
    facets.push(vec![
        "client_side:required",
        "client_side:optional",
        "client_side:unknown",
    ]);
    let facets = serde_json::to_string(&facets)?;
    let request = client()?.get(format!("{API}search")).query(&[
        ("query", query),
        ("facets", facets),
        ("limit", PAGE_SIZE.to_string()),
        ("offset", offset.to_string()),
    ]);
    read_json(request).await.context("Modrinth search failed.")
}

#[derive(Clone, Deserialize)]
pub struct Release {
    id: String,
    project_id: String,
    pub version_number: String,
    version_type: String,
    game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<ReleaseFile>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
}

#[derive(Clone, Deserialize)]
struct Dependency {
    dependency_type: String,
    project_id: Option<String>,
    version_id: Option<String>,
    file_name: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct ReleaseFile {
    pub filename: String,
    url: String,
    hashes: Hashes,
    primary: bool,
    size: u64,
}

impl ReleaseFile {
    pub async fn download(&self, client: &Client, path: &Path) -> Result<()> {
        download(
            client,
            std::slice::from_ref(&self.url),
            &self.hashes,
            self.size,
            path,
        )
        .await
    }
}

impl Release {
    pub fn file(&self, kind: Kind) -> Result<&ReleaseFile> {
        let mut files = self.files.iter().filter(|file| {
            portable_name(&file.filename) && file.filename.ends_with(kind.extension())
        });
        let first = files
            .next()
            .context("This version has no supported download file.")?;
        Ok(if first.primary {
            first
        } else {
            files.find(|file| file.primary).unwrap_or(first)
        })
    }

    fn compatible(&self, kind: Kind) -> bool {
        let game_ok = self
            .game_versions
            .iter()
            .any(|version| version == VANILLA_ID);
        let loader_ok = match kind {
            Kind::Mod => self.loaders.iter().any(|loader| loader == "fabric"),
            Kind::Pack => self
                .loaders
                .iter()
                .any(|loader| loader == "fabric" || loader == "vanilla"),
            Kind::ResourcePack | Kind::Shader => true,
        };
        game_ok && loader_ok && self.file(kind).is_ok()
    }
}

async fn read_json<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T> {
    let mut response = request.send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 16 * 1024 * 1024,
            "Modrinth response is too large."
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn project_id(id: &str) -> Result<&str> {
    ensure!(
        !id.is_empty() && id.len() <= 32 && id.bytes().all(|c| c.is_ascii_alphanumeric()),
        "Invalid Modrinth ID."
    );
    Ok(id)
}

pub async fn best_release(client: &Client, id: &str, kind: Kind) -> Result<Release> {
    let id = project_id(id)?;
    let mut request = client
        .get(format!("{API}project/{id}/version"))
        .query(&[("game_versions", r#"["1.21.1"]"#)]);
    if let Some(loaders) = kind.loaders() {
        request = request.query(&[("loaders", loaders)]);
    }
    let releases: Vec<Release> = read_json(request).await?;
    let mut compatible = releases
        .into_iter()
        .filter(|release| release.compatible(kind));
    let first = compatible.next().with_context(|| {
        format!(
            "This {} has no compatible Minecraft {VANILLA_ID} version.",
            kind.name()
        )
    })?;
    Ok(if first.version_type == "release" {
        first
    } else {
        compatible
            .find(|release| release.version_type == "release")
            .unwrap_or(first)
    })
}

async fn get_release(client: &Client, id: &str) -> Result<Release> {
    let id = project_id(id)?;
    read_json(client.get(format!("{API}version/{id}"))).await
}

#[derive(Clone, Deserialize, Serialize)]
struct InstalledMod {
    version: String,
    filename: String,
}

fn installed_index(game: &Path) -> Result<BTreeMap<String, InstalledMod>> {
    match fs::read(game.join(".nebula-mods.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)
            .context("Could not read Nebula's installed mod list.")?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn installed_mods(game: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(game.join("mods"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            (entry.file_type().ok()?.is_file() && name.ends_with(".jar") && name != COMPANION_NAME)
                .then_some(name)
        })
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

pub async fn install_file_content(
    project: Project,
    kind: Kind,
    game: PathBuf,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    let folder = kind
        .folder()
        .context("This content type has no install folder.")?;
    let directory = game.join(folder);
    fs::create_dir_all(&directory)?;
    let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
    let client = client()?;
    progress.send_replace(Progress::phase("Checking compatible version"));
    let release = best_release(&client, &project.project_id, kind).await?;
    let file = release.file(kind)?;
    let name = &file.filename;
    ensure!(
        portable_name(name) && name.ends_with(kind.extension()),
        "The download filename is not supported."
    );
    let destination = directory.join(name);
    if destination.exists() {
        if file_matches(&destination, &file.hashes)? {
            return Ok(format!("{} is already installed.", project.title));
        }
        bail!("A different file already uses the name {name} in {folder}.");
    }
    progress.send_replace(Progress {
        label: "Downloading content",
        done: 0,
        total: 1,
    });
    let staging = tempfile::tempdir_in(&directory)?;
    file.download(&client, &staging.path().join(name)).await?;
    fs::hard_link(staging.path().join(name), &destination)
        .or_else(|_| fs::copy(staging.path().join(name), &destination).map(|_| ()))
        .with_context(|| format!("Could not add {name} to {folder}."))?;
    Ok(format!("Installed {}.", project.title))
}

pub fn installed_files(kind: Kind, game: &Path) -> Vec<String> {
    let Some(folder) = kind.folder() else {
        return Vec::new();
    };
    let ext = kind.extension();
    let mut names: Vec<_> = fs::read_dir(game.join(folder))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            (entry.file_type().ok()?.is_file() && name.ends_with(ext)).then_some(name)
        })
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

pub async fn install_mod(
    project: Project,
    game: PathBuf,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    let directory = game.join("mods");
    fs::create_dir_all(&directory)?;
    let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
    let mut index = installed_index(&game)?;
    index.retain(|_, entry| {
        portable_name(&entry.filename) && directory.join(&entry.filename).is_file()
    });
    let client = client()?;
    progress.send_replace(Progress::phase("Checking required mods"));
    let chosen = best_release(&client, &project.project_id, Kind::Mod).await?;
    let mut todo = vec![chosen];
    let mut releases = HashMap::<String, Release>::new();
    while let Some(release) = todo.pop() {
        if let Some(existing) = releases.get(&release.project_id) {
            ensure!(
                existing.id == release.id,
                "Two required mods need different versions of the same project."
            );
            continue;
        }
        ensure!(
            releases.len() < 80,
            "This mod has too many required dependencies."
        );
        if let Some(installed) = index.get(&release.project_id) {
            ensure!(
                installed.version == release.id,
                "A different version of {} is already installed ({}).",
                release.project_id,
                installed.filename
            );
        }
        for dependency in release
            .dependencies
            .iter()
            .filter(|dependency| dependency.dependency_type == "required")
        {
            let version = if let Some(id) = &dependency.version_id {
                get_release(&client, id).await?
            } else if let Some(id) = &dependency.project_id {
                if let Some(existing) = releases.get(id) {
                    existing.clone()
                } else if let Some(installed) = index.get(id) {
                    get_release(&client, &installed.version).await?
                } else {
                    best_release(&client, id, Kind::Mod).await?
                }
            } else {
                bail!(
                    "This mod requires a manual download: {}.",
                    dependency.file_name.as_deref().unwrap_or("unknown file")
                );
            };
            ensure!(
                version.compatible(Kind::Mod),
                "A required dependency is incompatible with Fabric {VANILLA_ID}."
            );
            todo.push(version);
        }
        releases.insert(release.project_id.clone(), release);
    }

    let staging = tempfile::tempdir_in(&game)?;
    let mut incoming = BTreeMap::new();
    for release in releases.into_values() {
        if index.contains_key(&release.project_id) {
            continue;
        }
        let file = release.file(Kind::Mod)?;
        let name = &file.filename;
        ensure!(
            name != COMPANION_NAME,
            "The mod uses Nebula's reserved companion filename."
        );
        if directory.join(name).exists() {
            ensure!(
                file_matches(&directory.join(name), &file.hashes)?,
                "A different mod file already uses the name {name}."
            );
        } else {
            ensure!(
                incoming.insert(name.clone(), file.clone()).is_none(),
                "Two required mods use the same filename."
            );
        }
        index.insert(
            release.project_id.clone(),
            InstalledMod {
                version: release.id.clone(),
                filename: name.clone(),
            },
        );
    }

    let total = incoming.len();
    for (done, (name, file)) in incoming.iter().enumerate() {
        progress.send_replace(Progress {
            label: "Downloading Fabric mods",
            done,
            total,
        });
        file.download(&client, &staging.path().join(name)).await?;
    }
    let json = serde_json::to_vec_pretty(&index)?;
    let mut committed = Vec::new();
    let result = (|| -> Result<()> {
        for name in incoming.keys() {
            let destination = directory.join(name);
            fs::hard_link(staging.path().join(name), &destination)
                .with_context(|| format!("Could not add {name} to the mods folder."))?;
            committed.push(destination);
        }
        crate::setup::write_atomic(&game.join(".nebula-mods.json"), &json)?;
        Ok(())
    })();
    if result.is_err() {
        for path in committed {
            let _ = fs::remove_file(path);
        }
    }
    result?;
    Ok(if total > 1 {
        format!(
            "Installed {} and {} required mod(s).",
            project.title,
            total - 1
        )
    } else if total == 1 {
        format!("Installed {}.", project.title)
    } else {
        format!("{} is already installed.", project.title)
    })
}

fn file_matches(path: &Path, hashes: &Hashes) -> Result<bool> {
    use sha2::Sha512;

    let mut file = fs::File::open(path)?;
    ensure!(
        file.metadata()?.len() <= super::FILE_LIMIT,
        "Existing mod is too large."
    );
    let actual = super::hash_reader::<Sha512>(&mut file)?;
    Ok(actual.eq_ignore_ascii_case(&hashes.sha512))
}

pub async fn import_file_content_local(
    source: PathBuf,
    kind: Kind,
    game: PathBuf,
) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let folder = kind
            .folder()
            .context("This content type has no install folder.")?;
        let extension = kind.extension();
        let filename = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| portable_name(name) && name.ends_with(extension))
            .context("Choose a valid file name.")?;
        let directory = game.join(folder);
        fs::create_dir_all(&directory)?;
        let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
        // Basic sanity check: readable archive/file.
        let mut archive = open_archive(&source).context("Choose a valid zip file.")?;
        drop(archive.by_index(0));
        let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
        std::io::copy(&mut fs::File::open(&source)?, &mut temp)?;
        temp.persist_noclobber(directory.join(filename))
            .with_context(|| {
                format!("Could not add {filename}. Check if it is already installed.")
            })?;
        Ok(format!("Added {filename}."))
    })
    .await?
}

pub async fn import_mod(source: PathBuf, game: PathBuf) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let mut archive = open_archive(&source).context("Choose a valid Fabric mod JAR.")?;
        ensure!(
            archive.by_name("fabric.mod.json").is_ok(),
            "This JAR does not declare a Fabric mod."
        );
        let filename = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| portable_name(name) && name.ends_with(".jar") && *name != COMPANION_NAME)
            .context("Choose a valid .jar filename.")?;
        let directory = game.join("mods");
        fs::create_dir_all(&directory)?;
        let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
        let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
        std::io::copy(&mut fs::File::open(&source)?, &mut temp)?;
        temp.persist_noclobber(directory.join(filename))
            .with_context(|| {
                format!("Could not add {filename}. Check if it is already installed.")
            })?;
        Ok(format!("Added {filename}."))
    })
    .await?
}

#[cfg(test)]
mod real_verify {
    // Real-network one-off verification (isolated temp profile).
    #[tokio::test]
    #[ignore]
    async fn real_modrinth_mod_with_dependency() -> anyhow::Result<()> {
        let results = super::search(super::Kind::Mod, "fabric-api".to_owned(), 0).await?;
        let project = results
            .hits
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("no hits"))?;
        let game = tempfile::tempdir()?;
        let (report, _p) = tokio::sync::watch::channel(crate::setup::Progress::phase("test"));
        let msg = super::install_mod(project, game.path().to_owned(), report).await?;
        let mods = game.path().join("mods");
        let jars = std::fs::read_dir(&mods)?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".jar"))
            .count();
        assert!(jars >= 1, "at least one jar installed; msg={msg}");
        Ok(())
    }
}
