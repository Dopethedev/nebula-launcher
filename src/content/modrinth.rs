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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    #[default]
    Mod,
    Pack,
    ResourcePack,
    Shader,
    DataPack,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Pack => "modpack",
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
            Self::DataPack => "datapack",
        }
    }

    pub fn folder(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::Pack => "packs",
            Self::ResourcePack => "resourcepacks",
            Self::Shader => "shaderpacks",
            Self::DataPack => "datapacks",
        }
    }

    fn loaders(self, loader: LoaderKind) -> String {
        match self {
            Self::Mod => format!(r#"["{}"]"#, loader.modrinth_slug()),
            Self::Pack => r#"["fabric","quilt","forge","neoforge","vanilla"]"#.to_owned(),
            Self::ResourcePack => r#"["minecraft"]"#.to_owned(),
            Self::Shader => r#"["iris","optifine","vanilla","minecraft"]"#.to_owned(),
            Self::DataPack => r#"["datapack"]"#.to_owned(),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Mod => ".jar",
            Self::Pack => ".mrpack",
            Self::ResourcePack | Self::Shader | Self::DataPack => ".zip",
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

#[derive(Clone, Deserialize, Serialize)]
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

#[derive(Deserialize, Serialize)]
pub struct SearchResults {
    pub hits: Vec<Project>,
    pub total_hits: usize,
}

pub const PAGE_SIZE: usize = 12;

const SEARCH_CACHE_TTL_SECS: u64 = 600;
const DETAILS_CACHE_TTL_SECS: u64 = 3600;

#[derive(Deserialize, Serialize)]
struct CachedJson<T> {
    cached_at_unix: u64,
    data: T,
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn metadata_cache_dir() -> PathBuf {
    crate::paths::cache_dir().join("modrinth-cache")
}

fn metadata_cache_path(dir: &Path, key: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(key.as_bytes());
    dir.join(format!("{}.json", hex::encode(digest)))
}

fn cache_get<T: serde::de::DeserializeOwned>(
    dir: &Path,
    key: &str,
    max_age_secs: u64,
) -> Option<(T, bool)> {
    let bytes = fs::read(metadata_cache_path(dir, key)).ok()?;
    let entry: CachedJson<T> = serde_json::from_slice(&bytes).ok()?;
    let now = unix_now_secs();
    let fresh = entry.cached_at_unix <= now && now - entry.cached_at_unix <= max_age_secs;
    Some((entry.data, fresh))
}

fn cache_put<T: Serialize>(dir: &Path, key: &str, data: &T) {
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let entry = CachedJson {
        cached_at_unix: unix_now_secs(),
        data,
    };
    if let Ok(bytes) = serde_json::to_vec(&entry) {
        let _ = crate::setup::write_atomic(&metadata_cache_path(dir, key), &bytes);
    }
}

pub async fn search_for(
    kind: Kind,
    target: &Target,
    query: String,
    offset: usize,
    limit: usize,
) -> Result<SearchResults> {
    let project_type = format!("project_type:{}", kind.name());
    let mut facet_groups = vec![vec![project_type]];
    if !target.mc_version.trim().is_empty() {
        facet_groups.push(vec![format!("versions:{}", target.mc_version)]);
    }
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
        Kind::ResourcePack | Kind::Shader | Kind::DataPack => {}
    }
    facet_groups.push(vec![
        "client_side:required".to_owned(),
        "client_side:optional".to_owned(),
        "client_side:unknown".to_owned(),
    ]);
    let facets = serde_json::to_string(&facet_groups)?;
    let cache_dir = metadata_cache_dir();
    let cache_key = format!("search:{}:{query}:{facets}:{limit}:{offset}", kind.name());
    let stale_fallback =
        match cache_get::<SearchResults>(&cache_dir, &cache_key, SEARCH_CACHE_TTL_SECS) {
            Some((data, true)) => return Ok(data),
            Some((data, false)) => Some(data),
            None => None,
        };
    let request = client()?.get(format!("{API}search")).query(&[
        ("query", query),
        ("facets", facets),
        ("limit", limit.to_string()),
        ("offset", offset.to_string()),
    ]);
    match read_json::<SearchResults>(request).await {
        Ok(results) => {
            cache_put(&cache_dir, &cache_key, &results);
            Ok(results)
        }
        Err(err) => {
            if let Some(cached) = stale_fallback {
                Ok(cached)
            } else {
                Err(err).context("Modrinth search failed.")
            }
        }
    }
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

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub(super) id: String,
    pub(super) project_id: String,
    pub version_number: String,
    version_type: String,
    pub(super) game_versions: Vec<String>,
    loaders: Vec<String>,
    files: Vec<ReleaseFile>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
    #[serde(default)]
    changelog: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct Dependency {
    dependency_type: String,
    project_id: Option<String>,
    version_id: Option<String>,
    file_name: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseFile {
    pub filename: String,
    pub(super) url: String,
    pub(super) hashes: Hashes,
    primary: bool,
    pub(super) size: u64,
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

    fn compatible_pack(&self) -> bool {
        self.loaders.iter().any(|l| {
            matches!(
                l.as_str(),
                "fabric" | "quilt" | "forge" | "neoforge" | "vanilla"
            )
        }) && self.file(Kind::Pack).is_ok()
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
            Kind::ResourcePack | Kind::Shader | Kind::DataPack => true,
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

#[derive(Clone, Deserialize, Serialize)]
pub struct GalleryItem {
    #[serde(default)]
    pub url: String,
}

#[derive(Clone, Deserialize, Serialize)]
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
#[derive(Clone, Deserialize, Serialize)]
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
    let cache_dir = metadata_cache_dir();
    let cache_key = format!("project:{id}");
    let stale_fallback =
        match cache_get::<ProjectDetails>(&cache_dir, &cache_key, DETAILS_CACHE_TTL_SECS) {
            Some((data, true)) => return Ok(data),
            Some((data, false)) => Some(data),
            None => None,
        };
    match read_json::<ProjectDetails>(client.get(format!("{API}project/{id}"))).await {
        Ok(details) => {
            cache_put(&cache_dir, &cache_key, &details);
            Ok(details)
        }
        Err(err) => {
            if let Some(cached) = stale_fallback {
                Ok(cached)
            } else {
                Err(err)
            }
        }
    }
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
    if matches!(kind, Kind::Mod | Kind::Pack | Kind::DataPack) {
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

pub async fn pack_release(
    client: &Client,
    id: &str,
    version_id: Option<&str>,
    preferred_mc: Option<&str>,
) -> Result<Release> {
    if let Some(vid) = version_id.map(str::trim).filter(|v| !v.is_empty()) {
        let vid = project_id(vid).context("Invalid modpack version id.")?;
        let req = client.get(format!("{API}version/{vid}"));
        let release: Release = read_json(req)
            .await
            .with_context(|| format!("Requested modpack version {vid} could not be fetched."))?;
        ensure!(
            release.compatible_pack(),
            "Requested modpack version {vid} is not a compatible .mrpack release."
        );
        return Ok(release);
    }
    best_pack_release(client, id, preferred_mc).await
}

pub async fn best_pack_release(
    client: &Client,
    id: &str,
    preferred_mc: Option<&str>,
) -> Result<Release> {
    let id = project_id(id)?;
    let loaders = Kind::Pack.loaders(LoaderKind::Fabric);
    let req = client
        .get(format!("{API}project/{id}/version"))
        .query(&[("loaders", loaders.as_str())]);
    let releases: Vec<Release> = read_json(req).await?;
    let compatible: Vec<Release> = releases
        .into_iter()
        .filter(|release| release.compatible_pack())
        .collect();
    if let Some(mc) = preferred_mc.filter(|v| !v.trim().is_empty()) {
        if let Some(release) = compatible
            .iter()
            .find(|r| r.version_type == "release" && r.game_versions.iter().any(|v| v == mc))
        {
            return Ok(release.clone());
        }
        if let Some(release) = compatible
            .iter()
            .find(|r| r.game_versions.iter().any(|v| v == mc))
        {
            return Ok(release.clone());
        }
    }
    if let Some(release) = compatible.iter().find(|r| r.version_type == "release") {
        return Ok(release.clone());
    }
    compatible
        .into_iter()
        .next()
        .context("This modpack has no supported release.")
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
    if matches!(kind, Kind::Mod | Kind::Pack | Kind::DataPack) {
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

pub(super) fn release_primary_file(release: &Release, kind: Kind) -> Option<&ReleaseFile> {
    release.file(kind).ok()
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
    installed_mod_entries(game)
        .into_iter()
        .filter(|entry| entry.enabled)
        .map(|entry| entry.filename)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledEntry {
    pub filename: String,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
pub struct ModUpdate {
    pub current_filename: String,
    pub project_id: String,
    pub new_version_number: String,
    pub changelog: Option<String>,
    pub release: Release,
}

pub fn installed_mod_entries(game: &Path) -> Vec<InstalledEntry> {
    let companion_disabled = format!("{COMPANION_NAME}.disabled");
    let mut items: Vec<_> = fs::read_dir(game.join("mods"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            if !entry.file_type().ok()?.is_file()
                || name == COMPANION_NAME
                || name == companion_disabled
            {
                return None;
            }
            if name.ends_with(".jar") {
                Some(InstalledEntry {
                    filename: name,
                    enabled: true,
                })
            } else if name.ends_with(".jar.disabled") {
                Some(InstalledEntry {
                    filename: name,
                    enabled: false,
                })
            } else {
                None
            }
        })
        .collect();
    items.sort_by_key(|entry| entry.filename.to_lowercase());
    items
}

pub fn installed_worlds(game: &Path) -> Vec<String> {
    let mut worlds: Vec<String> = fs::read_dir(game.join("saves"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let path = entry.path();
            if entry.file_type().ok()?.is_dir()
                && portable_name(&name)
                && path.join("level.dat").is_file()
            {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    worlds.sort_by_key(|name| name.to_lowercase());
    worlds
}

pub fn installed_entries(kind: Kind, game: &Path) -> Vec<InstalledEntry> {
    if kind == Kind::Pack {
        return Vec::new();
    }
    if kind == Kind::Mod {
        return installed_mod_entries(game);
    }
    let folder = kind.folder();
    let ext = kind.extension();
    let disabled_ext = format!("{ext}.disabled");
    let mut items: Vec<_> = fs::read_dir(game.join(folder))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            if name.ends_with(ext) {
                Some(InstalledEntry {
                    filename: name,
                    enabled: true,
                })
            } else if name.ends_with(&disabled_ext) {
                Some(InstalledEntry {
                    filename: name,
                    enabled: false,
                })
            } else {
                None
            }
        })
        .collect();
    items.sort_by_key(|entry| entry.filename.to_lowercase());
    items
}

pub fn toggle_installed_file(game: &Path, kind: Kind, filename: &str) -> Result<String> {
    ensure!(kind != Kind::Pack, "Cannot toggle modpack archives.");
    let companion_disabled = format!("{COMPANION_NAME}.disabled");
    ensure!(
        portable_name(filename)
            && !filename.eq_ignore_ascii_case(COMPANION_NAME)
            && !filename.eq_ignore_ascii_case(&companion_disabled),
        "Invalid content filename."
    );
    let ext = kind.extension();
    let new_name = if let Some(base) = filename.strip_suffix(".disabled") {
        ensure!(base.ends_with(ext), "Unsupported content extension.");
        base.to_owned()
    } else {
        ensure!(filename.ends_with(ext), "Unsupported content extension.");
        format!("{filename}.disabled")
    };
    let dir = game.join(kind.folder());
    let src = dir.join(filename);
    let dest = dir.join(&new_name);
    let _lock = if kind == Kind::Mod {
        Some(installation_lock(&game.join(".nebula-content.lock"))?)
    } else {
        None
    };
    ensure!(src.is_file(), "File {filename} no longer exists.");
    ensure!(
        !dest.exists(),
        "Cannot rename because {new_name} already exists."
    );
    fs::rename(&src, &dest)?;
    if kind == Kind::Mod {
        let mut locks = load_mod_locks_checked(game)?;
        let matched: Vec<String> = locks
            .iter()
            .filter(|n| n.eq_ignore_ascii_case(filename))
            .cloned()
            .collect();
        if !matched.is_empty() {
            for old in matched {
                locks.remove(&old);
            }
            locks.insert(new_name.clone());
            if let Err(err) = save_mod_locks(game, &locks) {
                let _ = fs::rename(&dest, &src);
                return Err(err);
            }
        }
    }
    Ok(new_name)
}

pub fn remove_installed_file(game: &Path, kind: Kind, filename: &str) -> Result<()> {
    ensure!(kind != Kind::Pack, "Cannot delete modpack here.");
    let companion_disabled = format!("{COMPANION_NAME}.disabled");
    ensure!(
        portable_name(filename)
            && !filename.eq_ignore_ascii_case(COMPANION_NAME)
            && !filename.eq_ignore_ascii_case(&companion_disabled),
        "Invalid content filename."
    );
    let dir = game.join(kind.folder());
    let path = dir.join(filename);
    if kind == Kind::Mod {
        let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
        let locks = load_mod_locks_checked(game)?;
        ensure!(
            !is_mod_locked(&locks, filename),
            "Unlock {filename} before removing it."
        );
        ensure!(path.is_file(), "File {filename} no longer exists.");
        fs::remove_file(&path)?;
        let mut index = installed_index(game)?;
        let raw_name = filename.strip_suffix(".disabled").unwrap_or(filename);
        index.retain(|_, entry| entry.filename != filename && entry.filename != raw_name);
        crate::setup::write_atomic(&game.join(MOD_INDEX), &serde_json::to_vec_pretty(&index)?)?;
    } else {
        ensure!(path.is_file(), "File {filename} no longer exists.");
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub async fn check_mod_updates(game: PathBuf, target: Target) -> Result<Vec<ModUpdate>> {
    if !target.loader.is_modded() {
        return Ok(Vec::new());
    }
    let mods_dir = game.join("mods");
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }
    let hashed = tokio::task::spawn_blocking(move || -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for entry in installed_mod_entries(&game) {
            if !entry.enabled {
                continue;
            }
            let path = game.join("mods").join(&entry.filename);
            let sha512 = super::hash_reader::<sha2::Sha512>(fs::File::open(&path)?)?;
            out.push((entry.filename, sha512));
        }
        Ok(out)
    })
    .await??;
    if hashed.is_empty() {
        return Ok(Vec::new());
    }

    #[derive(Serialize)]
    struct UpdateRequest<'a> {
        hashes: &'a [String],
        algorithm: &'static str,
        loaders: [&'a str; 1],
        game_versions: [&'a str; 1],
    }

    let hashes: Vec<String> = hashed.iter().map(|(_, h)| h.clone()).collect();
    let loader_slug = if target.loader == LoaderKind::Vanilla {
        "fabric"
    } else {
        target.loader.modrinth_slug()
    };
    let req = UpdateRequest {
        hashes: &hashes,
        algorithm: "sha512",
        loaders: [loader_slug],
        game_versions: [&target.mc_version],
    };
    let client = client()?;
    let response: BTreeMap<String, Release> =
        read_json(client.post(format!("{API}version_files/update")).json(&req))
            .await
            .context("Could not check Modrinth for mod updates.")?;

    Ok(collect_updates(&hashed, response))
}

fn collect_updates(
    hashed: &[(String, String)],
    response: BTreeMap<String, Release>,
) -> Vec<ModUpdate> {
    let mut updates = Vec::new();
    for (filename, current_sha512) in hashed {
        let Some(release) = response.get(current_sha512) else {
            continue;
        };
        let Ok(file) = release.file(Kind::Mod) else {
            continue;
        };
        if !file.hashes.sha512.eq_ignore_ascii_case(current_sha512) {
            updates.push(ModUpdate {
                current_filename: filename.clone(),
                project_id: release.project_id.clone(),
                new_version_number: release.version_number.clone(),
                changelog: release
                    .changelog
                    .clone()
                    .filter(|text| !text.trim().is_empty()),
                release: release.clone(),
            });
        }
    }
    updates
}

pub async fn apply_mod_updates(
    game: PathBuf,
    updates: Vec<ModUpdate>,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    if updates.is_empty() {
        return Ok("All mods are up to date.".to_owned());
    }
    let directory = game.join("mods");
    let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
    fs::create_dir_all(&directory)?;
    let mut index = installed_index(&game)?;
    let locks = load_mod_locks_checked(&game)?;
    let client = client()?;
    let total = updates.len();
    let mut applied = 0usize;

    for (done, update) in updates.into_iter().enumerate() {
        ensure!(
            portable_name(&update.current_filename),
            "Invalid current mod filename."
        );
        if is_mod_locked(&locks, &update.current_filename) {
            continue;
        }
        progress.send_replace(Progress {
            label: "Updating mods",
            done,
            total,
        });
        let file = update.release.file(Kind::Mod)?;
        ensure!(
            portable_name(&file.filename) && !file.filename.eq_ignore_ascii_case(COMPANION_NAME),
            "Invalid updated mod filename."
        );
        ensure!(
            !is_mod_locked(&locks, &file.filename),
            "Cannot overwrite locked mod {}.",
            file.filename
        );
        let old_path = directory.join(&update.current_filename);
        let new_path = directory.join(&file.filename);
        ensure!(
            file.filename.eq_ignore_ascii_case(&update.current_filename) || !new_path.exists(),
            "Cannot update {} because {} already exists.",
            update.current_filename,
            file.filename
        );
        let staging = tempfile::tempdir_in(&game)?;
        let staged = staging.path().join(&file.filename);
        file.download(&client, &staged).await?;

        let backup_path = if old_path.is_file() {
            let backup = staging.path().join(".old-mod.bak");
            fs::rename(&old_path, &backup)?;
            Some(backup)
        } else {
            None
        };
        if let Err(err) = fs::rename(&staged, &new_path) {
            if let Some(backup) = &backup_path {
                let _ = fs::rename(backup, &old_path);
            }
            return Err(err.into());
        }
        index.insert(
            update.project_id.clone(),
            InstalledMod {
                version: update.release.id.clone(),
                filename: file.filename.clone(),
            },
        );
        crate::setup::write_atomic(&game.join(MOD_INDEX), &serde_json::to_vec_pretty(&index)?)?;
        applied += 1;
    }

    Ok(if applied == 1 {
        "Updated 1 mod.".to_owned()
    } else {
        format!("Updated {applied} mods.")
    })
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
        portable_name(&entry.filename)
            && (directory.join(&entry.filename).is_file()
                || directory
                    .join(format!("{}.disabled", entry.filename))
                    .is_file())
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
            !name.eq_ignore_ascii_case(COMPANION_NAME),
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

/// Verified Modrinth project IDs for Nebula's one-click Low-End / Performance preset.
pub const LOW_END_MODS: &[(&str, &str)] = &[
    ("Fabric API", "P7dR8mSH"),
    ("Sodium", "AANobbMI"),
    ("Lithium", "gvQqBUqZ"),
    ("FerriteCore", "uXXizFIs"),
    ("Entity Culling", "NNAgCjsB"),
    ("ImmediatelyFast", "5ZwdcRci"),
    ("ModernFix", "nmDcB62a"),
    ("ScalableLux", "Ps1zyz6x"),
    ("Krypton", "fQEb0iXm"),
    ("BadOptimizations", "g96Z4WVZ"),
];

/// Verified server-safe Modrinth project IDs for headless Fabric dedicated servers
/// (no client-only rendering mods; includes Fabric API required by ServerCore).
pub const SERVER_OPT_MODS: &[(&str, &str)] = &[
    ("Fabric API", "P7dR8mSH"),
    ("Lithium", "gvQqBUqZ"),
    ("FerriteCore", "uXXizFIs"),
    ("ModernFix", "nmDcB62a"),
    ("ScalableLux", "Ps1zyz6x"),
    ("Krypton", "fQEb0iXm"),
    ("ServerCore", "4WWQxlQP"),
    ("Very Many Players", "wnEe9KBa"),
];

const MOD_LOCKS: &str = ".nebula-mod-locks.json";

/// Load the set of mod filenames locked (pinned) against bulk updates or accidental removal.
pub fn load_mod_locks(game: &Path) -> BTreeSet<String> {
    load_mod_locks_checked(game).unwrap_or_default()
}

fn load_mod_locks_checked(game: &Path) -> Result<BTreeSet<String>> {
    match fs::read(game.join(MOD_LOCKS)) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).context("Mod locks file is corrupt or unreadable.")
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(e).context("Could not read mod locks file."),
    }
}

fn is_mod_locked(locks: &BTreeSet<String>, filename: &str) -> bool {
    locks.iter().any(|n| n.eq_ignore_ascii_case(filename))
}

fn save_mod_locks(game: &Path, locks: &BTreeSet<String>) -> Result<()> {
    let json = serde_json::to_vec_pretty(locks)?;
    crate::setup::write_atomic(&game.join(MOD_LOCKS), &json)?;
    Ok(())
}

/// Toggle the update-lock flag for `filename` and return its new locked state.
pub fn toggle_mod_lock(game: &Path, filename: &str) -> Result<bool> {
    ensure!(portable_name(filename), "Invalid mod filename.");
    let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
    let mut locks = load_mod_locks_checked(game)?;
    let existing: Vec<String> = locks
        .iter()
        .filter(|n| n.eq_ignore_ascii_case(filename))
        .cloned()
        .collect();
    let now_locked = if !existing.is_empty() {
        for old in existing {
            locks.remove(&old);
        }
        false
    } else {
        locks.insert(filename.to_owned());
        true
    };
    save_mod_locks(game, &locks)?;
    Ok(now_locked)
}

const LOW_END_GAME_OPTIONS: &[(&str, &str)] = &[
    ("renderDistance", "6"),
    ("simulationDistance", "5"),
    ("entityDistanceScaling", "0.75"),
    ("particles", "1"),
    ("graphicsMode", "0"),
    ("renderClouds", "\"fast\""),
    ("mipmapLevels", "2"),
    ("biomeBlendRadius", "1"),
    ("entityShadows", "false"),
    ("maxFps", "120"),
];

/// Summary of syncing `options.txt` and `resourcepacks/` across instances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub targets: usize,
    pub options_synced: usize,
    pub packs_linked: usize,
}

/// Mirror `options.txt` and `resourcepacks/` entries from `source_game` into each
/// destination game directory (hardlinking packs when on the same volume, copying otherwise).
pub fn sync_options_and_resourcepacks(
    source_game: &Path,
    target_games: &[PathBuf],
) -> Result<SyncReport> {
    let source_options = source_game.join("options.txt");
    let source_options_bytes = if source_options.is_file() {
        Some(fs::read(&source_options)?)
    } else {
        None
    };
    let source_packs_dir = source_game.join("resourcepacks");
    let mut pack_files = Vec::new();
    if source_packs_dir.is_dir() {
        for entry in fs::read_dir(&source_packs_dir)?.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_file() {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if portable_name(&name) && name.to_ascii_lowercase().ends_with(".zip") {
                pack_files.push((name, entry.path()));
            }
        }
    }

    let mut report = SyncReport::default();
    let canonical_source = fs::canonicalize(source_game).ok();
    for target in target_games {
        if canonical_source
            .as_ref()
            .zip(fs::canonicalize(target).ok().as_ref())
            .is_some_and(|(a, b)| a == b)
        {
            continue;
        }
        if fs::create_dir_all(target).is_err() {
            continue;
        }
        report.targets += 1;
        if let Some(bytes) = &source_options_bytes {
            crate::setup::write_atomic(&target.join("options.txt"), bytes)?;
            report.options_synced += 1;
        }
        if !pack_files.is_empty() {
            let dest_dir = target.join("resourcepacks");
            fs::create_dir_all(&dest_dir)?;
            for (name, src_path) in &pack_files {
                let dst_path = dest_dir.join(name);
                if dst_path.exists() {
                    continue;
                }
                if fs::hard_link(src_path, &dst_path).is_err() {
                    let mut tmp = tempfile::NamedTempFile::new_in(&dest_dir)?;
                    let mut src = fs::File::open(src_path)?;
                    std::io::copy(&mut src, &mut tmp)?;
                    tmp.persist_noclobber(&dst_path).map_err(|e| e.error)?;
                }
                report.packs_linked += 1;
            }
        }
    }
    Ok(report)
}

/// Update `options.txt` inside `game` with low-end friendly defaults while preserving
/// unrelated settings (keybinds, audio, language, etc.).
pub fn apply_low_end_game_options(game: &Path) -> Result<()> {
    fs::create_dir_all(game)?;
    let path = game.join("options.txt");
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let line_ending = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut updated = Vec::new();
    let mut seen = BTreeSet::new();
    for line in existing.lines() {
        if let Some((key, _)) = line.split_once(':')
            && let Some((_, value)) = LOW_END_GAME_OPTIONS.iter().find(|(k, _)| *k == key)
        {
            if seen.insert(key) {
                updated.push(format!("{key}:{value}"));
            }
            continue;
        }
        updated.push(line.to_owned());
    }
    for (key, value) in LOW_END_GAME_OPTIONS {
        if !seen.contains(key) {
            updated.push(format!("{key}:{value}"));
        }
    }
    let mut out = updated.join(line_ending);
    out.push_str(line_ending);
    crate::setup::write_atomic(&path, out.as_bytes())?;
    Ok(())
}

/// Install a curated Modrinth mod bundle into `game/mods` with locking,
/// dependency resolution, and SHA-512 hardlink caching.
async fn install_mod_bundle_for(
    bundle_name: &str,
    mods: &[(&str, &str)],
    target: &Target,
    game: &Path,
    progress: &watch::Sender<Progress>,
) -> Result<String> {
    let client = client()?;
    let directory = game.join("mods");
    let _lock = installation_lock(&game.join(".nebula-content.lock"))?;
    fs::create_dir_all(&directory)?;
    let mut index = installed_index(game)?;
    index.retain(|_, entry| {
        portable_name(&entry.filename)
            && (directory.join(&entry.filename).is_file()
                || directory
                    .join(format!("{}.disabled", entry.filename))
                    .is_file())
    });

    let mut chosen = Vec::new();
    let mut skipped = Vec::new();
    for (idx, (title, id)) in mods.iter().enumerate() {
        progress.send_replace(Progress {
            label: "Checking performance mods",
            done: idx,
            total: mods.len(),
        });
        if index.contains_key(*id) {
            continue;
        }
        match best_release_for(&client, id, Kind::Mod, target).await {
            Ok(release) => chosen.push(release),
            Err(_) => skipped.push(*title),
        }
    }

    let mut installed_count = 0usize;
    let mut kept_existing = 0usize;
    if !chosen.is_empty() {
        let releases = resolve_mods_for(&client, chosen, BTreeSet::new(), &index, target).await?;
        let staging = tempfile::tempdir_in(game)?;
        let mut incoming = BTreeMap::new();
        for release in releases.into_values() {
            if let Some(installed) = index.get(&release.project_id) {
                if installed.version != release.id {
                    kept_existing += 1;
                }
                continue;
            }
            let file = release.file(Kind::Mod)?;
            let name = &file.filename;
            ensure!(
                !name.eq_ignore_ascii_case(COMPANION_NAME),
                "A performance mod uses Nebula's reserved companion filename."
            );
            if directory.join(name).exists() {
                if !file_matches(&directory.join(name), &file.hashes)? {
                    kept_existing += 1;
                    continue;
                }
            } else {
                ensure!(
                    incoming.insert(name.clone(), file.clone()).is_none(),
                    "Two performance mods use the same filename."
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

        installed_count = incoming.len();
        for (done, (name, file)) in incoming.iter().enumerate() {
            progress.send_replace(Progress {
                label: "Downloading performance mods",
                done,
                total: installed_count,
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
    } else if skipped.len() == mods.len() {
        bail!(
            "No {bundle_name} mods are available for {} {}.",
            target.loader.label(),
            target.mc_version
        );
    }

    let mut details = Vec::new();
    if installed_count > 0 {
        details.push(format!("installed {installed_count} mod(s)"));
    } else {
        details.push("mods already up to date".to_owned());
    }
    if kept_existing > 0 {
        details.push(format!("kept {kept_existing} existing version(s)"));
    }
    if !skipped.is_empty() {
        details.push(format!("skipped unavailable: {}", skipped.join(", ")));
    }
    Ok(details.join(", "))
}

/// Install Nebula's verified Low-End / Performance Modrinth mod bundle and apply
/// low-end `options.txt` defaults for a modded instance.
pub async fn install_low_end_preset_for(
    target: Target,
    game: PathBuf,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    ensure!(
        target.loader.is_modded(),
        "Low-End preset requires a modded instance (Fabric, Quilt, Forge, or NeoForge)."
    );
    let summary =
        install_mod_bundle_for("Low-End preset", LOW_END_MODS, &target, &game, &progress).await?;
    progress.send_replace(Progress::phase("Applying low-end game options"));
    apply_low_end_game_options(&game)?;
    Ok(format!(
        "Low-End preset applied ({summary}, tuned options.txt & G1GC flags)."
    ))
}

/// Install Nebula's verified server-safe optimization bundle into a Fabric
/// dedicated server's `mods/` directory.
pub async fn install_server_optimization_mods(
    target: Target,
    server_root: PathBuf,
    progress: watch::Sender<Progress>,
) -> Result<String> {
    ensure!(
        target.loader == LoaderKind::Fabric,
        "Dedicated server optimization stack targets Fabric."
    );
    let summary = install_mod_bundle_for(
        "Server optimization",
        SERVER_OPT_MODS,
        &target,
        &server_root,
        &progress,
    )
    .await?;
    Ok(format!("Server optimized ({summary})."))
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
        let mut archive = open_archive(&source).context("Choose a valid mod JAR.")?;
        let is_mod_jar = [
            "fabric.mod.json",
            "quilt.mod.json",
            "META-INF/mods.toml",
            "META-INF/neoforge.mods.toml",
        ]
        .iter()
        .any(|marker| archive.by_name(marker).is_ok());
        ensure!(
            is_mod_jar,
            "This JAR does not declare a Fabric, Quilt, Forge, or NeoForge mod."
        );
        let filename = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| {
                portable_name(name)
                    && name.ends_with(".jar")
                    && !name.eq_ignore_ascii_case(COMPANION_NAME)
            })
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
mod tests {
    use super::*;

    #[test]
    fn toggle_and_remove_installed_mods() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let game = dir.path();
        let mods = game.join("mods");
        fs::create_dir_all(&mods)?;
        fs::write(mods.join("sodium.jar"), b"jar")?;
        fs::write(mods.join(COMPANION_NAME), b"companion")?;

        let entries = installed_mod_entries(game);
        assert_eq!(
            entries,
            vec![InstalledEntry {
                filename: "sodium.jar".to_owned(),
                enabled: true,
            }]
        );

        let disabled = toggle_installed_file(game, Kind::Mod, "sodium.jar")?;
        assert_eq!(disabled, "sodium.jar.disabled");
        assert!(mods.join("sodium.jar.disabled").is_file());
        assert_eq!(
            installed_mod_entries(game),
            vec![InstalledEntry {
                filename: "sodium.jar.disabled".to_owned(),
                enabled: false,
            }]
        );

        let enabled = toggle_installed_file(game, Kind::Mod, "sodium.jar.disabled")?;
        assert_eq!(enabled, "sodium.jar");
        assert!(mods.join("sodium.jar").is_file());

        let mut index = BTreeMap::new();
        index.insert(
            "AANobbMI".to_owned(),
            InstalledMod {
                version: "v1".to_owned(),
                filename: "sodium.jar".to_owned(),
            },
        );
        fs::write(game.join(MOD_INDEX), serde_json::to_vec(&index)?)?;

        remove_installed_file(game, Kind::Mod, "sodium.jar")?;
        assert!(!mods.join("sodium.jar").exists());
        assert!(installed_index(game)?.is_empty());
        assert!(toggle_installed_file(game, Kind::Mod, COMPANION_NAME).is_err());
        assert!(remove_installed_file(game, Kind::Mod, COMPANION_NAME).is_err());
        Ok(())
    }

    #[test]
    fn collect_updates_skips_unchanged_and_collects_newer() {
        let hashed = vec![
            ("same.jar".to_owned(), "a".repeat(128)),
            ("old.jar".to_owned(), "b".repeat(128)),
        ];
        let mut resp = BTreeMap::new();
        resp.insert(
            "a".repeat(128),
            Release {
                id: "v1".to_owned(),
                project_id: "p1".to_owned(),
                version_number: "1.0.0".to_owned(),
                version_type: "release".to_owned(),
                game_versions: vec!["1.21.1".to_owned()],
                loaders: vec!["fabric".to_owned()],
                files: vec![ReleaseFile {
                    filename: "same.jar".to_owned(),
                    url: "https://cdn.modrinth.com/same.jar".to_owned(),
                    hashes: Hashes {
                        sha1: None,
                        sha512: "a".repeat(128),
                    },
                    primary: true,
                    size: 10,
                }],
                dependencies: Vec::new(),
                changelog: None,
            },
        );
        resp.insert(
            "b".repeat(128),
            Release {
                id: "v2".to_owned(),
                project_id: "p2".to_owned(),
                version_number: "2.0.0".to_owned(),
                version_type: "release".to_owned(),
                game_versions: vec!["1.21.1".to_owned()],
                loaders: vec!["fabric".to_owned()],
                files: vec![ReleaseFile {
                    filename: "new.jar".to_owned(),
                    url: "https://cdn.modrinth.com/new.jar".to_owned(),
                    hashes: Hashes {
                        sha1: None,
                        sha512: "c".repeat(128),
                    },
                    primary: true,
                    size: 20,
                }],
                dependencies: Vec::new(),
                changelog: Some("Fixed chunk lag".to_owned()),
            },
        );
        let updates = collect_updates(&hashed, resp);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].current_filename, "old.jar");
        assert_eq!(updates[0].new_version_number, "2.0.0");
        assert_eq!(updates[0].changelog.as_deref(), Some("Fixed chunk lag"));
    }

    #[test]
    fn metadata_cache_round_trips_and_tracks_freshness() {
        let dir = tempfile::tempdir().unwrap();
        assert!(cache_get::<String>(dir.path(), "k1", 60).is_none());
        cache_put(dir.path(), "k1", &"hello".to_owned());
        let (val, fresh) = cache_get::<String>(dir.path(), "k1", 60).unwrap();
        assert_eq!(val, "hello");
        assert!(fresh);

        let expired = CachedJson {
            cached_at_unix: unix_now_secs().saturating_sub(120),
            data: "stale".to_owned(),
        };
        fs::write(
            metadata_cache_path(dir.path(), "k2"),
            serde_json::to_vec(&expired).unwrap(),
        )
        .unwrap();
        let (val, fresh) = cache_get::<String>(dir.path(), "k2", 60).unwrap();
        assert_eq!(val, "stale");
        assert!(!fresh);
    }

    #[test]
    fn low_end_and_server_mod_ids_are_valid() {
        for (title, id) in LOW_END_MODS.iter().chain(SERVER_OPT_MODS.iter()) {
            assert!(
                project_id(id).is_ok(),
                "invalid Modrinth ID for {title}: {id}"
            );
        }
        // Server stack must not include client-only rendering mods.
        for client_only in ["AANobbMI", "NNAgCjsB", "5ZwdcRci", "g96Z4WVZ"] {
            assert!(
                SERVER_OPT_MODS.iter().all(|(_, id)| *id != client_only),
                "client-only mod {client_only} must not be in SERVER_OPT_MODS"
            );
        }
    }

    #[test]
    fn sync_options_and_resourcepacks_mirrors_without_clobbering() -> Result<()> {
        let root = tempfile::tempdir()?;
        let src = root.path().join("src");
        let dst = root.path().join("dst");
        fs::create_dir_all(src.join("resourcepacks"))?;
        fs::create_dir_all(dst.join("resourcepacks"))?;
        fs::write(src.join("options.txt"), "fov:0.5\nrenderDistance:8\n")?;
        fs::write(src.join("resourcepacks/faithful.zip"), b"pack-bytes")?;
        fs::write(dst.join("resourcepacks/existing.zip"), b"keep-me")?;

        let report = sync_options_and_resourcepacks(&src, &[src.clone(), dst.clone()])?;
        assert_eq!(report.targets, 1);
        assert_eq!(report.options_synced, 1);
        assert_eq!(report.packs_linked, 1);
        assert_eq!(
            fs::read_to_string(dst.join("options.txt"))?,
            "fov:0.5\nrenderDistance:8\n"
        );
        assert!(dst.join("resourcepacks/faithful.zip").is_file());
        assert_eq!(
            fs::read(dst.join("resourcepacks/existing.zip"))?,
            b"keep-me"
        );
        Ok(())
    }

    #[test]
    fn mod_locks_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_mod_locks(dir.path()).is_empty());
        assert!(toggle_mod_lock(dir.path(), "sodium.jar").unwrap());
        assert!(load_mod_locks(dir.path()).contains("sodium.jar"));
        assert!(!toggle_mod_lock(dir.path(), "sodium.jar").unwrap());
        assert!(load_mod_locks(dir.path()).is_empty());
        assert!(toggle_mod_lock(dir.path(), "../evil.jar").is_err());

        // Lock migrates with toggle rename and blocks removal.
        let mods_dir = dir.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("keep.jar"), b"jar").unwrap();
        assert!(toggle_mod_lock(dir.path(), "keep.jar").unwrap());
        assert!(remove_installed_file(dir.path(), Kind::Mod, "keep.jar").is_err());
        let disabled = toggle_installed_file(dir.path(), Kind::Mod, "keep.jar").unwrap();
        assert_eq!(disabled, "keep.jar.disabled");
        assert!(!load_mod_locks(dir.path()).contains("keep.jar"));
        assert!(load_mod_locks(dir.path()).contains("keep.jar.disabled"));
        assert!(remove_installed_file(dir.path(), Kind::Mod, "keep.jar.disabled").is_err());
    }

    #[test]
    fn low_end_game_options_create_and_preserve_unrelated_keys() {
        let dir = tempfile::tempdir().unwrap();
        apply_low_end_game_options(dir.path()).unwrap();
        let first = fs::read_to_string(dir.path().join("options.txt")).unwrap();
        assert!(first.contains("renderDistance:6\n"));
        assert!(first.contains("simulationDistance:5\n"));
        assert!(first.contains("renderClouds:\"fast\"\n"));
        assert!(first.contains("entityShadows:false\n"));

        fs::write(
            dir.path().join("options.txt"),
            "lang:en_us\nrenderDistance:20\nkey_key.jump:key.keyboard.space\nrenderDistance:18\n",
        )
        .unwrap();
        apply_low_end_game_options(dir.path()).unwrap();
        let second = fs::read_to_string(dir.path().join("options.txt")).unwrap();
        assert!(second.contains("lang:en_us\n"));
        assert!(second.contains("key_key.jump:key.keyboard.space\n"));
        assert_eq!(second.matches("renderDistance:").count(), 1);
        assert!(second.contains("renderDistance:6\n"));
    }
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
