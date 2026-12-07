use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use futures_util::{StreamExt, stream};
use image::{ImageReader, Limits, RgbaImage};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::watch;

use crate::{
    offline::VANILLA_ID,
    setup::{COMPANION_NAME, Progress, installation_lock, loaders::LoaderKind},
};

use super::{API, CDN, Hashes, allowed_download, client, download, open_archive, portable_name};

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
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
        }
    }

    pub fn folder(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::Pack => "packs",
            Self::ResourcePack => "resourcepacks",
            Self::Shader => "shaderpacks",
        }
    }

    fn loaders(self, loader: LoaderKind) -> String {
        match self {
            Self::Mod => format!(r#"["{}"]"#, loader.modrinth_slug()),
            Self::Pack => r#"["fabric","quilt","forge","neoforge","vanilla"]"#.to_owned(),
            Self::ResourcePack => r#"["minecraft"]"#.to_owned(),
            Self::Shader => r#"["iris","optifine","vanilla","minecraft"]"#.to_owned(),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Mod => ".jar",
            Self::Pack => ".mrpack",
            Self::ResourcePack | Self::Shader => ".zip",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub mc_version: String,
    pub loader: LoaderKind,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            mc_version: VANILLA_ID.to_owned(),
            loader: LoaderKind::Fabric,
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
    pub icon_url: Option<String>,
    pub color: Option<u32>,
    featured_gallery: Option<String>,
    gallery: Option<Vec<String>>,
}

impl Project {
    pub fn preview_url(&self) -> Option<&str> {
        self.featured_gallery
            .as_deref()
            .into_iter()
            .chain(self.gallery.iter().flatten().map(String::as_str))
            .find(|url| !url.is_empty())
    }
}

#[derive(Deserialize)]
pub struct SearchResults {
    pub hits: Vec<Project>,
    pub total_hits: usize,
}

pub const PAGE_SIZE: usize = 12;

pub async fn search_for(
    kind: Kind,
    target: &Target,
    query: String,
    offset: usize,
    limit: usize,
) -> Result<SearchResults> {
    let project_type = format!("project_type:{}", kind.name());
    let version_facet = format!("versions:{}", target.mc_version);
    let mut facet_groups = vec![vec![project_type], vec![version_facet]];
    match kind {
        Kind::Mod => {
            let cat = if target.loader == LoaderKind::Vanilla {
                "categories:fabric".to_owned()
            } else {
                format!("categories:{}", target.loader.modrinth_slug())
            };
            facet_groups.push(vec![cat]);
        }
        Kind::Pack => {
            facet_groups.push(vec![
                "categories:fabric".to_owned(),
                "categories:quilt".to_owned(),
                "categories:forge".to_owned(),
                "categories:neoforge".to_owned(),
                "categories:vanilla".to_owned(),
            ]);
        }
        Kind::ResourcePack | Kind::Shader => {}
    }
    facet_groups.push(vec![
        "client_side:required".to_owned(),
        "client_side:optional".to_owned(),
        "client_side:unknown".to_owned(),
    ]);
    let facets = serde_json::to_string(&facet_groups)?;
    let request = client()?.get(format!("{API}search")).query(&[
        ("query", query),
        ("facets", facets),
        ("limit", limit.to_string()),
        ("offset", offset.to_string()),
    ]);
    read_json(request).await.context("Modrinth search failed.")
}

pub async fn load_project_artwork(
    urls: Vec<String>,
    mut ready: impl FnMut(String, RgbaImage),
) -> Result<()> {
    let client = client()?;
    let mut images = stream::iter(urls)
        .map(|url| {
            let client = &client;
            async move {
                let image = project_image(client, &url).await;
                (url, image)
            }
        })
        .buffer_unordered(4);
    while let Some((url, image)) = images.next().await {
        if let Ok(image) = image {
            ready(url, image);
        }
    }
    Ok(())
}

async fn project_image(client: &Client, url: &str) -> Result<RgbaImage> {
    const MAX_BYTES: usize = 2 * 1024 * 1024;
    let url = Url::parse(url)?;
    ensure!(allowed_download(&url) && url.host_str() == Some(CDN));
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(12))
        .send()
        .await?
        .error_for_status()?;
    ensure!(response.url().host_str() == Some(CDN));
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= MAX_BYTES);
        bytes.extend_from_slice(&chunk);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?;
    if image.width() > 420 || image.height() > 256 {
        return Ok(image.thumbnail(420, 256).into_rgba8());
    }
    Ok(image.into_rgba8())
}

#[derive(Clone, Deserialize)]
pub struct Release {
    pub(super) id: String,
    pub(super) project_id: String,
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
    pub(super) hashes: Hashes,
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

    fn compatible_for(&self, kind: Kind, target: &Target) -> bool {
        let mc_ok = self
            .game_versions
            .iter()
            .any(|version| version == &target.mc_version);
        let loader_ok = match kind {
            Kind::Mod => self
                .loaders
                .iter()
                .any(|l| l == target.loader.modrinth_slug()),
            Kind::Pack => self.loaders.iter().any(|l| {
                matches!(
                    l.as_str(),
                    "fabric" | "quilt" | "forge" | "neoforge" | "vanilla"
                )
            }),
            Kind::ResourcePack | Kind::Shader => true,
        };
        mc_ok && loader_ok && self.file(kind).is_ok()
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

#[derive(Clone, Deserialize)]
pub struct GalleryItem {
    #[serde(default)]
    pub url: String,
}

#[derive(Clone, Deserialize)]
pub struct ProjectDependency {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
    #[serde(default)]
    pub file_name: Option<String>,
}

/// In-app Modrinth project details with screenshots, compatible versions and
/// dependencies. Fetched on demand; never bundled.
#[derive(Clone, Deserialize)]
pub struct ProjectDetails {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub gallery: Vec<GalleryItem>,
    #[serde(default)]
    pub dependencies: Vec<ProjectDependency>,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub updated: Option<String>,
}

pub async fn project_details(id: String) -> Result<ProjectDetails> {
    let client = client()?;
    let id = project_id(&id)?;
    read_json(client.get(format!("{API}project/{id}"))).await
}

/// Compatible versions for a project (newest first).
pub async fn compatible_versions_for(
    id: String,
    kind: Kind,
    target: Target,
) -> Result<Vec<String>> {
    let client = client()?;
    let id = project_id(&id)?;
    let game_versions = serde_json::to_string(&[&target.mc_version])?;
    let mut req = client
        .get(format!("{API}project/{id}/version"))
        .query(&[("game_versions", game_versions.as_str())]);
    if matches!(kind, Kind::Mod | Kind::Pack) {
        let loaders = kind.loaders(target.loader);
        req = req.query(&[("loaders", loaders.as_str())]);
    }
    let releases: Vec<Release> = read_json(req).await?;
    Ok(releases
        .into_iter()
        .filter(|release| release.compatible_for(kind, &target))
        .map(|release| release.version_number)
        .collect())
}

pub async fn best_release(client: &Client, id: &str, kind: Kind) -> Result<Release> {
    best_release_for(client, id, kind, &Target::default()).await
}

pub async fn best_release_for(
    client: &Client,
    id: &str,
    kind: Kind,
    target: &Target,
) -> Result<Release> {
    let id = project_id(id)?;
    let game_versions = serde_json::to_string(&[&target.mc_version])?;
    let mut req = client
        .get(format!("{API}project/{id}/version"))
        .query(&[("game_versions", game_versions.as_str())]);
    if matches!(kind, Kind::Mod | Kind::Pack) {
        let loaders = kind.loaders(target.loader);
        req = req.query(&[("loaders", loaders.as_str())]);
    }
    let releases: Vec<Release> = read_json(req).await?;
    let mut compatible = releases
        .into_iter()
        .filter(|release| release.compatible_for(kind, target));
    let first = compatible.next().with_context(|| {
        format!(
            "This {} has no compatible Minecraft {} version.",
            kind.name(),
            target.mc_version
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

pub(super) async fn get_release(client: &Client, id: &str) -> Result<Release> {
    let id = project_id(id)?;
    let release: Release = read_json(client.get(format!("{API}version/{id}"))).await?;
    ensure!(release.id == id, "Modrinth returned a different version.");
    Ok(release)
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct InstalledMod {
    pub(super) version: String,
    pub(super) filename: String,
}

pub(super) const MOD_INDEX: &str = ".nebula-mods.json";

pub(super) fn installed_index(game: &Path) -> Result<BTreeMap<String, InstalledMod>> {
    match fs::read(game.join(MOD_INDEX)) {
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

pub fn installed_files(kind: Kind, game: &Path) -> Vec<String> {
    if kind == Kind::Pack {
        return Vec::new();
    }
    let folder = kind.folder();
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

pub async fn install_content_for(
    project: Project,
    kind: Kind,
    target: Target,
    game: PathBuf,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    let client = client()?;
    if kind != Kind::Mod {
        progress.send_replace(Progress::phase("Finding compatible version"));
        let release = best_release_for(&client, &project.project_id, kind, &target).await?;
        let file = release.file(kind)?;
        let dir = game.join(kind.folder());
        fs::create_dir_all(&dir)?;
        let dest = dir.join(&file.filename);
        if !dest.exists() {
            progress.send_replace(Progress {
                label: "Downloading content",
                done: 0,
                total: 1,
            });
            file.download(&client, &dest).await?;
        }
        return Ok(format!("Installed {} ({}).", project.title, file.filename));
    }
    progress.send_replace(Progress::phase("Checking required mods"));
    let chosen = best_release_for(&client, &project.project_id, Kind::Mod, &target).await?;
    install_chosen(client, project.title, chosen, target, game, progress).await
}

/// Resolve exact requirements before choosing versions for unpinned dependencies.
pub(super) async fn resolve_mods(
    client: &Client,
    exact: Vec<Release>,
    unpinned: BTreeSet<String>,
    preferred: &BTreeMap<String, InstalledMod>,
) -> Result<BTreeMap<String, Release>> {
    resolve_mods_for(client, exact, unpinned, preferred, &Target::default()).await
}

pub(super) async fn resolve_mods_for(
    client: &Client,
    mut exact: Vec<Release>,
    mut unpinned: BTreeSet<String>,
    preferred: &BTreeMap<String, InstalledMod>,
    target: &Target,
) -> Result<BTreeMap<String, Release>> {
    let mut releases = BTreeMap::<String, Release>::new();
    loop {
        let release = match exact.pop() {
            Some(release) => release,
            None => {
                let Some(id) = unpinned.pop_first() else {
                    break;
                };
                if releases.contains_key(&id) {
                    continue;
                }
                if let Some(installed) = preferred.get(&id) {
                    get_release(client, &installed.version).await?
                } else {
                    best_release_for(client, &id, Kind::Mod, target).await?
                }
            }
        };
        if let Some(existing) = releases.get(&release.project_id) {
            ensure!(
                existing.id == release.id,
                "Two required mods need different versions of the same project ({}).",
                release.project_id
            );
            continue;
        }
        ensure!(
            releases.len() < 256,
            "This setup has too many required mods."
        );
        ensure!(
            release.compatible_for(Kind::Mod, target),
            "Version {} is incompatible with {} for Minecraft {}.",
            release.id,
            target.loader.label(),
            target.mc_version
        );
        for dependency in release
            .dependencies
            .iter()
            .filter(|dependency| dependency.dependency_type == "required")
        {
            if let Some(id) = &dependency.version_id {
                let version = get_release(client, id).await?;
                ensure!(
                    dependency
                        .project_id
                        .as_ref()
                        .is_none_or(|id| id == &version.project_id),
                    "A required Modrinth version belongs to a different project."
                );
                exact.push(version);
            } else if let Some(id) = &dependency.project_id {
                unpinned.insert(id.clone());
            } else {
                bail!(
                    "This mod requires a manual download: {}.",
                    dependency.file_name.as_deref().unwrap_or("unknown file")
                );
            }
        }
        releases.insert(release.project_id.clone(), release);
    }
    Ok(releases)
}

async fn install_chosen(
    client: Client,
    title: String,
    chosen: Release,
    target: Target,
    game: PathBuf,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    let directory = game.join("mods");
    let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
    fs::create_dir_all(&directory)?;
    let mut index = installed_index(&game)?;
    index.retain(|_, entry| {
        portable_name(&entry.filename) && directory.join(&entry.filename).is_file()
    });
    let releases =
        resolve_mods_for(&client, vec![chosen], BTreeSet::new(), &index, &target).await?;
    ensure!(
        releases.len() <= 80,
        "This mod has too many required dependencies."
    );
    for release in releases.values() {
        if let Some(installed) = index.get(&release.project_id) {
            ensure!(
                installed.version == release.id,
                "A different version of {} is already installed ({}).",
                release.project_id,
                installed.filename
            );
        }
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
        crate::setup::write_atomic(&game.join(MOD_INDEX), &json)?;
        Ok(())
    })();
    if result.is_err() {
        for path in committed {
            let _ = fs::remove_file(path);
        }
    }
    result?;
    Ok(if total > 1 {
        format!("Installed {} and {} required mod(s).", title, total - 1)
    } else if total == 1 {
        format!("Installed {}.", title)
    } else {
        format!("{} is already installed.", title)
    })
}

pub(super) fn file_matches(path: &Path, hashes: &Hashes) -> Result<bool> {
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
        ensure!(
            kind != Kind::Pack,
            "This content type has no install folder."
        );
        let folder = kind.folder();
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
        let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
        fs::create_dir_all(&directory)?;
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
        let results = super::search_for(
            super::Kind::Mod,
            &super::Target::default(),
            "fabric-api".to_owned(),
            0,
            super::PAGE_SIZE,
        )
        .await?;
        let project = results
            .hits
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("no hits"))?;
        let game = tempfile::tempdir()?;
        let (report, _p) = tokio::sync::watch::channel(crate::setup::Progress::phase("test"));
        let msg = super::install_content_for(
            project,
            super::Kind::Mod,
            super::Target::default(),
            game.path().to_owned(),
            report,
        )
        .await?;
        let mods = game.path().join("mods");
        let jars = std::fs::read_dir(&mods)?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".jar"))
            .count();
        assert!(jars >= 1, "at least one jar installed; msg={msg}");
        Ok(())
    }
}
