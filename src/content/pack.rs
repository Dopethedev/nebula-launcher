use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::sync::watch;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    offline::{OfflineProfile, VANILLA_ID, safe_segment},
    setup::{
        self, Progress,
        loaders::{self, LoaderKind},
    },
};

use super::{
    FILE_LIMIT, Hashes, Kind, Project, client, download, modrinth, open_archive, portable_name,
};

const MANIFEST_LIMIT: u64 = 4 * 1024 * 1024;
const PACK_LIMIT: u64 = 16 * 1024 * 1024 * 1024;
const PACK_METADATA: &str = ".nebula-pack.json";

fn default_mc_version() -> String {
    VANILLA_ID.to_owned()
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub release: String,
    #[serde(default = "default_mc_version")]
    pub mc_version: String,
    pub loader: Option<String>,
    #[serde(default)]
    pub loader_kind: Option<LoaderKind>,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub modrinth_project_id: Option<String>,
    #[serde(default)]
    pub modrinth_version_id: Option<String>,
    java: PathBuf,
    #[serde(skip)]
    root: PathBuf,
}

impl Pack {
    pub fn game_dir(&self) -> PathBuf {
        self.root.join("packs").join(&self.id).join("game")
    }

    pub fn effective_loader(&self) -> LoaderKind {
        self.loader_kind.unwrap_or(if self.loader.is_some() {
            LoaderKind::Fabric
        } else {
            LoaderKind::Vanilla
        })
    }

    pub fn effective_version_id(&self) -> String {
        self.version_id
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                loaders::expected_version_id(
                    &self.mc_version,
                    self.effective_loader(),
                    self.loader.as_deref(),
                )
            })
    }

    pub fn profile(&self, username: &str) -> Result<OfflineProfile> {
        let files = self.root.join("game-files");
        let java_path = if self.java.is_absolute() {
            self.java.clone()
        } else {
            self.root.join(&self.java)
        };
        let loader_kind = self.effective_loader();
        Ok(OfflineProfile {
            username: username.to_owned(),
            install_directory: setup::displayable(&files)?,
            game_directory: setup::displayable(&self.game_dir())?,
            java: setup::displayable(&java_path)?,
            version: self.effective_version_id(),
            managed_edition: None,
            ram_mb: crate::offline::default_ram_mb(),
            loader: loader_kind,
            loader_version: self.loader.clone(),
            ..Default::default()
        })
    }

    pub fn loader_display(&self) -> String {
        let kind = self.effective_loader();
        match &self.loader {
            Some(ver) if kind != LoaderKind::Vanilla => format!("{} {ver}", kind.label()),
            _ => kind.label().to_owned(),
        }
    }
}

pub enum PackSource {
    Catalog(Project),
    CatalogVersion {
        project_id: String,
        version_id: Option<String>,
    },
    Local(PathBuf),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format_version: u32,
    game: String,
    version_id: String,
    name: String,
    dependencies: BTreeMap<String, String>,
    files: Vec<PackFile>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PackFile {
    path: String,
    hashes: Hashes,
    downloads: Vec<String>,
    file_size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    env: Option<Environment>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Environment {
    client: ClientSupport,
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<ClientSupport>,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum ClientSupport {
    Required,
    Optional,
    Unsupported,
}

pub fn installed_packs(root: &Path) -> Vec<Pack> {
    let mut packs: Vec<_> = fs::read_dir(root.join("packs"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            if !entry.file_type().ok()?.is_dir()
                || name.len() != 64
                || !name.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return None;
            }
            let mut pack: Pack =
                serde_json::from_slice(&fs::read(entry.path().join(PACK_METADATA)).ok()?).ok()?;
            if pack.id != name
                || !is_valid_pack_java(&pack.java)
                || !pack.loader.as_deref().is_none_or(safe_segment)
                || !entry.path().join("game").is_dir()
            {
                return None;
            }
            pack.root = root.to_owned();
            Some(pack)
        })
        .collect();
    packs.sort_by(|first, second| {
        first
            .name
            .cmp(&second.name)
            .then(first.release.cmp(&second.release))
    });
    packs
}

async fn download_catalog_pack(
    client: &reqwest::Client,
    staging: &Path,
    project_id: String,
    version_id: Option<&str>,
    preferred_mc: Option<&str>,
    progress: &watch::Sender<Progress>,
) -> Result<(PathBuf, Option<String>, Option<String>, Option<String>)> {
    progress.send_replace(Progress::phase("Finding modpack version"));
    let release = modrinth::pack_release(client, &project_id, version_id, preferred_mc).await?;
    progress.send_replace(Progress::phase("Downloading modpack"));
    let archive = staging.join("download.mrpack");
    release.file(Kind::Pack)?.download(client, &archive).await?;
    Ok((
        archive,
        Some(release.version_number),
        Some(project_id),
        Some(release.id),
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackUpdate {
    pub pack_id: String,
    pub pack_name: String,
    pub project_id: String,
    pub current_release: String,
    pub new_version_id: String,
    pub new_release: String,
    pub mc_version: String,
    pub loader_display: String,
}

pub async fn check_pack_updates(packs: Vec<Pack>) -> Result<Vec<PackUpdate>> {
    let client = client()?;
    let mut updates = Vec::new();
    for pack in packs {
        let Some(project_id) = pack.modrinth_project_id.clone() else {
            continue;
        };
        let release =
            match modrinth::best_pack_release(&client, &project_id, Some(&pack.mc_version)).await {
                Ok(r) => r,
                Err(_) => continue,
            };
        let is_same = pack
            .modrinth_version_id
            .as_deref()
            .is_some_and(|vid| vid == release.id);
        if is_same {
            continue;
        }
        // Only offer updates matching the installed pack's MC version to avoid unintended jumps.
        if !release.game_versions.is_empty()
            && !release.game_versions.iter().any(|v| v == &pack.mc_version)
        {
            continue;
        }
        updates.push(PackUpdate {
            pack_id: pack.id.clone(),
            pack_name: pack.name.clone(),
            project_id,
            current_release: pack.release.clone(),
            new_version_id: release.id,
            new_release: release.version_number,
            mc_version: pack.mc_version.clone(),
            loader_display: pack.loader_display(),
        });
    }
    Ok(updates)
}

pub async fn update_installed_pack(
    root: PathBuf,
    existing: Pack,
    new_version_id: String,
    progress: watch::Sender<Progress>,
) -> Result<Pack> {
    let project_id = existing
        .modrinth_project_id
        .clone()
        .context("Only Modrinth catalog modpacks support 1-click updates.")?;
    let packs = root.join("packs");
    fs::create_dir_all(&packs)?;
    let _lock = setup::installation_lock(&packs.join(".nebula-content.lock"))?;
    let root = fs::canonicalize(root)?;
    let pack_dir = packs.join(&existing.id);
    ensure!(
        pack_dir.join("game").is_dir(),
        "Installed modpack directory no longer exists."
    );
    let staging = tempfile::tempdir_in(&pack_dir)?;
    let client = client()?;
    let (archive, catalog_release, _, resolved_vid) = download_catalog_pack(
        &client,
        staging.path(),
        project_id.clone(),
        Some(&new_version_id),
        Some(&existing.mc_version),
        &progress,
    )
    .await?;
    let prepared =
        prepare_pack_game_dir(&client, &root, staging.path(), &archive, &progress).await?;

    progress.send_replace(Progress::phase("Preserving worlds and updating modpack"));
    let live_game = pack_dir.join("game");
    let backup_game = staging.path().join("old-game");
    fs::rename(&live_game, &backup_game)
        .context("Close Minecraft and try updating the modpack again.")?;

    let updated = Pack {
        id: existing.id.clone(),
        name: prepared.manifest.name,
        release: catalog_release.unwrap_or(prepared.manifest.version_id),
        mc_version: prepared.mc_version,
        loader: prepared.loader,
        loader_kind: Some(prepared.loader_kind),
        version_id: Some(prepared.version_id),
        modrinth_project_id: Some(project_id),
        modrinth_version_id: resolved_vid.or(Some(new_version_id)),
        java: stored_java_path(&root, prepared.java),
        root,
    };
    let updated_json = serde_json::to_vec_pretty(&updated)?;
    let meta_path = pack_dir.join(PACK_METADATA);
    let prev_meta = fs::read(&meta_path).ok();

    let mut moved_dirs: Vec<String> = Vec::new();
    let mut moved_packs: Vec<(String, std::ffi::OsString)> = Vec::new();
    let swap_result = (|| -> Result<()> {
        preserve_user_pack_data(
            &backup_game,
            &prepared.game,
            &mut moved_dirs,
            &mut moved_packs,
        )?;
        fs::rename(&prepared.game, &live_game)?;
        setup::write_atomic(&meta_path, &updated_json)?;
        Ok(())
    })();
    if let Err(err) = swap_result {
        if let Some(bytes) = prev_meta {
            let _ = setup::write_atomic(&meta_path, &bytes);
        }
        // Restore anything moved into `prepared.game` before `staging` is dropped.
        for (folder, name) in moved_packs.into_iter().rev() {
            let from = prepared.game.join(&folder).join(&name);
            let to = backup_game.join(&folder).join(&name);
            if from.exists() && !to.exists() {
                let _ = fs::rename(&from, &to);
            }
        }
        for folder in moved_dirs.into_iter().rev() {
            let from = prepared.game.join(&folder);
            let to = backup_game.join(&folder);
            if from.exists() && !to.exists() {
                let _ = fs::rename(&from, &to);
            }
        }
        if live_game.exists()
            && let Err(rm_err) = fs::remove_dir_all(&live_game)
        {
            let kept = staging.keep();
            anyhow::bail!(
                "{err:#} (rollback cleanup failed: {rm_err}; recovery files kept at {})",
                kept.display()
            );
        }
        if let Err(restore_err) = fs::rename(&backup_game, &live_game) {
            let kept = staging.keep();
            anyhow::bail!(
                "{err:#} (rollback restore failed: {restore_err}; recovery files kept at {})",
                kept.display()
            );
        }
        return Err(err);
    }

    Ok(updated)
}

fn preserve_user_pack_data(
    old_game: &Path,
    new_game: &Path,
    moved_dirs: &mut Vec<String>,
    moved_packs: &mut Vec<(String, std::ffi::OsString)>,
) -> Result<()> {
    for folder in ["saves", "nebula-backups", "screenshots", "logs"] {
        let src = old_game.join(folder);
        let dest = new_game.join(folder);
        if src.is_dir() {
            if dest.exists() {
                fs::remove_dir_all(&dest)?;
            }
            fs::rename(&src, &dest)?;
            moved_dirs.push(folder.to_owned());
        }
    }
    for folder in ["resourcepacks", "shaderpacks"] {
        let src = old_game.join(folder);
        let dest = new_game.join(folder);
        if !src.is_dir() {
            continue;
        }
        fs::create_dir_all(&dest)?;
        for entry in fs::read_dir(&src)?.flatten() {
            let name = entry.file_name();
            let target = dest.join(&name);
            if !target.exists() && fs::rename(entry.path(), target).is_ok() {
                moved_packs.push((folder.to_owned(), name));
            }
        }
    }
    for file in ["options.txt", "servers.dat"] {
        let src = old_game.join(file);
        let dest = new_game.join(file);
        if src.is_file() {
            fs::copy(&src, &dest)?;
        }
    }
    Ok(())
}

struct PreparedPack {
    manifest: Manifest,
    digest: String,
    mc_version: String,
    loader_kind: LoaderKind,
    loader: Option<String>,
    version_id: String,
    java: PathBuf,
    game: PathBuf,
}

async fn prepare_pack_game_dir(
    client: &reqwest::Client,
    root: &Path,
    staging_dir: &Path,
    archive: &Path,
    progress: &watch::Sender<Progress>,
) -> Result<PreparedPack> {
    progress.send_replace(Progress::phase("Reading modpack manifest"));
    let (manifest, digest) = tokio::task::spawn_blocking({
        let archive = archive.to_owned();
        move || read_manifest(&archive)
    })
    .await??;
    let (mc_version, loader_kind, loader) = parse_pack_dependencies(&manifest.dependencies)?;

    let game = staging_dir.join("game");
    fs::create_dir(&game)?;
    let downloads: Vec<_> = manifest
        .files
        .iter()
        .filter(|file| {
            file.env
                .as_ref()
                .is_none_or(|env| env.client == ClientSupport::Required)
        })
        .cloned()
        .collect();
    let mut names = HashSet::new();
    let mut size = 0u64;
    for file in &downloads {
        content_path(&file.path)?;
        ensure!(
            names.insert(file.path.to_lowercase()),
            "The modpack lists the same file twice."
        );
        size = size.saturating_add(file.file_size);
        ensure!(
            file.file_size <= FILE_LIMIT && size <= PACK_LIMIT,
            "Modpack downloads exceed the allowed size."
        );
    }
    let total = downloads.len();
    progress.send_replace(Progress {
        label: "Downloading modpack files",
        done: 0,
        total,
    });
    {
        let mut pending = stream::iter(downloads)
            .map(|file| {
                let game = &game;
                async move {
                    download(
                        client,
                        &file.downloads,
                        &file.hashes,
                        file.file_size,
                        &game.join(&file.path),
                    )
                    .await
                }
            })
            .buffer_unordered(8);
        let mut done = 0;
        while pending.try_next().await?.is_some() {
            done += 1;
            progress.send_replace(Progress {
                label: "Downloading modpack files",
                done,
                total,
            });
        }
    }

    progress.send_replace(Progress::phase("Applying modpack settings"));
    tokio::task::spawn_blocking({
        let archive = archive.to_owned();
        let game = game.clone();
        move || apply_overrides(&archive, &game)
    })
    .await??;
    let want_companion = matches!(loader_kind, LoaderKind::Fabric | LoaderKind::Quilt)
        && mc_version == VANILLA_ID
        && (loader_kind == LoaderKind::Quilt || loader.as_deref().is_some_and(supports_companion));
    let (version_id, java) = setup::install_versioned_with_companion(
        root,
        &game,
        &mc_version,
        loader_kind,
        loader.as_deref(),
        want_companion,
        progress,
    )
    .await?;

    Ok(PreparedPack {
        manifest,
        digest,
        mc_version,
        loader_kind,
        loader,
        version_id,
        java,
        game,
    })
}

pub async fn install_pack_for(
    root: PathBuf,
    source: PackSource,
    preferred_mc: Option<String>,
    progress: watch::Sender<Progress>,
) -> Result<Pack> {
    let packs = root.join("packs");
    fs::create_dir_all(&packs)?;
    let _lock = setup::installation_lock(&packs.join(".nebula-content.lock"))?;
    let root = fs::canonicalize(root)?;
    let staging = tempfile::tempdir_in(&packs)?;
    let client = client()?;
    let (archive, catalog_release, modrinth_project_id, modrinth_version_id) = match source {
        PackSource::Catalog(project) => {
            download_catalog_pack(
                &client,
                staging.path(),
                project.project_id,
                None,
                preferred_mc.as_deref(),
                &progress,
            )
            .await?
        }
        PackSource::CatalogVersion {
            project_id,
            version_id,
        } => {
            download_catalog_pack(
                &client,
                staging.path(),
                project_id,
                version_id.as_deref(),
                preferred_mc.as_deref(),
                &progress,
            )
            .await?
        }
        PackSource::Local(path) => (path, None, None, None),
    };
    let prepared =
        prepare_pack_game_dir(&client, &root, staging.path(), &archive, &progress).await?;
    let target = packs.join(&prepared.digest);
    ensure!(
        !target.exists(),
        "This modpack version is already installed. Open Installed to play it."
    );
    let pack = Pack {
        id: prepared.digest,
        name: prepared.manifest.name,
        release: catalog_release.unwrap_or(prepared.manifest.version_id),
        mc_version: prepared.mc_version,
        loader: prepared.loader,
        loader_kind: Some(prepared.loader_kind),
        version_id: Some(prepared.version_id),
        modrinth_project_id,
        modrinth_version_id,
        java: stored_java_path(&root, prepared.java),
        root,
    };
    progress.send_replace(Progress::phase("Finishing modpack setup"));
    setup::write_atomic(
        &staging.path().join(PACK_METADATA),
        &serde_json::to_vec_pretty(&pack)?,
    )?;
    let download_file = staging.path().join("download.mrpack");
    if download_file.exists() {
        fs::remove_file(download_file)?;
    }
    fs::rename(staging.path(), &target).context("Could not save the installed modpack.")?;
    Ok(pack)
}

fn stored_java_path(root: &Path, java: PathBuf) -> PathBuf {
    if let Ok(relative) = java.strip_prefix(root) {
        return relative.to_owned();
    }
    if let Ok(canonical) = fs::canonicalize(&java)
        && let Ok(relative) = canonical.strip_prefix(root)
    {
        return relative.to_owned();
    }
    java
}

fn is_valid_pack_java(java: &Path) -> bool {
    if java.is_absolute() {
        return java.file_name().is_some()
            && !java
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir));
    }
    java.starts_with("runtime")
        && java
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

fn parse_pack_dependencies(
    dependencies: &BTreeMap<String, String>,
) -> Result<(String, LoaderKind, Option<String>)> {
    let mc_version = dependencies
        .get("minecraft")
        .context("This modpack does not specify a Minecraft version.")?;
    ensure!(
        !mc_version.trim().is_empty() && mc_version.len() <= 64 && safe_segment(mc_version),
        "Invalid modpack Minecraft version."
    );

    let mut chosen_loader: Option<(LoaderKind, String)> = None;
    for (dependency, version) in dependencies {
        ensure!(
            version.len() <= 64 && safe_segment(version),
            "Invalid modpack dependency version."
        );
        if dependency == "minecraft" {
            continue;
        }
        let kind = match dependency.as_str() {
            "fabric-loader" => LoaderKind::Fabric,
            "quilt-loader" => LoaderKind::Quilt,
            "forge" => LoaderKind::Forge,
            "neoforge" => LoaderKind::NeoForge,
            other => anyhow::bail!("This pack requires the unsupported {other} loader."),
        };
        ensure!(
            chosen_loader.is_none(),
            "Modpack specifies multiple mod loaders."
        );
        let normalized = if kind == LoaderKind::Forge {
            let prefix = format!("{mc_version}-");
            version.strip_prefix(&prefix).unwrap_or(version).to_owned()
        } else {
            version.clone()
        };
        chosen_loader = Some((kind, normalized));
    }

    match chosen_loader {
        Some((kind, ver)) => Ok((mc_version.clone(), kind, Some(ver))),
        None => Ok((mc_version.clone(), LoaderKind::Vanilla, None)),
    }
}

fn read_manifest(archive: &Path) -> Result<(Manifest, String)> {
    let mut zip = open_archive(archive).context("Choose a valid Modrinth .mrpack archive.")?;
    ensure!(
        zip.len() <= 20_000,
        "This modpack has too many archive entries."
    );
    let index = zip
        .by_name("modrinth.index.json")
        .context("This archive has no Modrinth index.")?;
    ensure!(
        index.size() <= MANIFEST_LIMIT,
        "The modpack manifest is too large."
    );
    let mut bytes = Vec::new();
    index.take(MANIFEST_LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MANIFEST_LIMIT,
        "The modpack manifest is too large."
    );
    let manifest: Manifest =
        serde_json::from_slice(&bytes).context("Invalid Modrinth modpack index.")?;
    ensure!(
        manifest.format_version == 1 && manifest.game == "minecraft",
        "Unsupported Modrinth modpack format."
    );
    let _ = parse_pack_dependencies(&manifest.dependencies)?;
    ensure!(
        !manifest.name.trim().is_empty()
            && manifest.name.chars().count() <= 128
            && !manifest.version_id.trim().is_empty()
            && manifest.version_id.chars().count() <= 128,
        "Invalid modpack name or version."
    );
    ensure!(
        manifest.files.len() <= 10_000,
        "This modpack has too many downloads."
    );
    let digest = super::hash_reader::<Sha256>(&mut fs::File::open(archive)?.take(FILE_LIMIT + 1))?;
    Ok((manifest, digest))
}

fn content_path(name: &str) -> Result<&Path> {
    ensure!(
        name.len() <= 4096
            && name.split('/').all(portable_name)
            && !name.to_ascii_lowercase().starts_with(".nebula")
            && !name
                .split('/')
                .next()
                .is_some_and(|part| part.eq_ignore_ascii_case("nebula-natives")),
        "Invalid or reserved modpack path: {name}."
    );
    Ok(Path::new(name))
}

fn apply_overrides(archive: &Path, game: &Path) -> Result<()> {
    let mut zip = open_archive(archive)?;
    let mut total: u64 = 0;
    for layer in ["overrides/", "client-overrides/"] {
        let mut names = HashSet::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            let name = entry.name()?.into_owned();
            let Some(relative) = name.strip_prefix(layer) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            ensure!(
                entry.is_file() && !entry.is_symlink(),
                "Modpack overrides must be regular files."
            );
            let path = content_path(relative)?;
            ensure!(
                names.insert(relative.to_lowercase()),
                "The modpack contains duplicate overrides."
            );
            let destination = game.join(path);
            let parent = destination.parent().context("Invalid override folder.")?;
            fs::create_dir_all(parent)?;
            let size = entry.size();
            let compressed = entry.compressed_size();
            ensure!(
                !(size > 1024 * 1024 && (compressed == 0 || size / compressed > 200)),
                "Modpack override {} has a suspicious compression ratio.",
                relative
            );
            total = total.saturating_add(size);
            const OVERRIDE_TOTAL_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
            ensure!(
                size <= FILE_LIMIT && total <= OVERRIDE_TOTAL_LIMIT,
                "Modpack overrides exceed the allowed size."
            );
            let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
            let written = io::copy(&mut entry.by_ref().take(size + 1), &mut temporary)?;
            ensure!(written == size, "An override file has an invalid size.");
            temporary.persist(destination)?;
        }
    }
    Ok(())
}

fn supports_companion(loader: &str) -> bool {
    let numbers = loader
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>();
    matches!(numbers.as_deref(), Ok([major, minor, patch]) if (*major, *minor, *patch) >= (0, 16, 14))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MrpackExportReport {
    pub modrinth_files: usize,
    pub override_files: usize,
}

const EXPORT_OVERRIDE_LIMIT: u64 = 128 * 1024 * 1024;

pub fn default_mrpack_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    let upper = trimmed.to_ascii_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    let stem = if trimmed.is_empty() || reserved {
        "modpack"
    } else {
        trimmed
    };
    format!("{stem}.mrpack")
}

pub async fn export_mrpack(
    name: &str,
    game_dir: &Path,
    mc_version: &str,
    loader: LoaderKind,
    loader_version: Option<&str>,
    dest_path: &Path,
) -> Result<MrpackExportReport> {
    let clean_name = name.trim();
    ensure!(
        !clean_name.is_empty() && clean_name.chars().count() <= 128,
        "Invalid modpack export name."
    );
    ensure!(
        game_dir.is_dir(),
        "Game directory does not exist for export."
    );
    let mut dependencies = BTreeMap::new();
    dependencies.insert("minecraft".to_owned(), mc_version.trim().to_owned());
    if loader != LoaderKind::Vanilla {
        let ver = loader_version
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .context("Loader version is missing for this setup.")?;
        let key = match loader {
            LoaderKind::Vanilla => unreachable!(),
            LoaderKind::Fabric => "fabric-loader",
            LoaderKind::Quilt => "quilt-loader",
            LoaderKind::Forge => "forge",
            LoaderKind::NeoForge => "neoforge",
        };
        dependencies.insert(key.to_owned(), ver.to_owned());
    }

    let index = modrinth::installed_index(game_dir).unwrap_or_default();
    let by_filename: BTreeMap<String, &modrinth::InstalledMod> = index
        .values()
        .map(|entry| (entry.filename.clone(), entry))
        .collect();
    let http = client().ok();

    let mut files = Vec::new();
    let mut overrides: Vec<(String, PathBuf)> = Vec::new();
    let mut total_override_bytes: u64 = 0;

    for (folder, kind) in [
        ("mods", Kind::Mod),
        ("resourcepacks", Kind::ResourcePack),
        ("shaderpacks", Kind::Shader),
    ] {
        let dir = game_dir.join(folder);
        if !dir.is_dir() {
            continue;
        }
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .collect();
        entries.sort();

        for path in entries {
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if fname.starts_with('.')
                || fname.ends_with(".disabled")
                || (folder == "mods" && fname.starts_with("nebula-companion"))
                || !portable_name(fname)
            {
                continue;
            }
            let rel = format!("{folder}/{fname}");
            let mut resolved = None;
            if folder == "mods"
                && let Some(entry) = by_filename.get(fname)
                && let Some(http) = &http
                && let Ok(release) = modrinth::get_release(http, &entry.version).await
                && let Some(file) = modrinth::release_primary_file(&release, kind)
                && file.filename == fname
            {
                resolved = Some(PackFile {
                    path: rel.clone(),
                    hashes: file.hashes.clone(),
                    downloads: vec![file.url.clone()],
                    file_size: file.size,
                    env: Some(Environment {
                        client: ClientSupport::Required,
                        server: None,
                    }),
                });
            }
            if let Some(pack_file) = resolved {
                files.push(pack_file);
            } else {
                let len = fs::metadata(&path)?.len();
                total_override_bytes = total_override_bytes.saturating_add(len);
                ensure!(
                    total_override_bytes <= EXPORT_OVERRIDE_LIMIT,
                    "Exported overrides exceed 128 MiB."
                );
                overrides.push((format!("overrides/{rel}"), path));
            }
        }
    }

    // Include safe configuration files (never saves, logs, or Nebula metadata).
    let config_dir = game_dir.join("config");
    if config_dir.is_dir() {
        collect_override_tree(
            &config_dir,
            "overrides/config",
            &mut overrides,
            &mut total_override_bytes,
        )?;
    }
    for single in ["options.txt", "servers.dat"] {
        let p = game_dir.join(single);
        if p.is_file() {
            let len = fs::metadata(&p)?.len();
            total_override_bytes = total_override_bytes.saturating_add(len);
            ensure!(
                total_override_bytes <= EXPORT_OVERRIDE_LIMIT,
                "Exported overrides exceed 128 MiB."
            );
            overrides.push((format!("overrides/{single}"), p));
        }
    }

    let manifest = Manifest {
        format_version: 1,
        game: "minecraft".to_owned(),
        version_id: "1.0.0".to_owned(),
        name: clean_name.to_owned(),
        dependencies,
        files,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    let modrinth_files = manifest.files.len();
    let override_files = overrides.len();

    let dest = dest_path.to_owned();
    let parent = dest
        .parent()
        .context("Invalid export destination.")?
        .to_owned();
    fs::create_dir_all(&parent)?;
    tokio::task::spawn_blocking(move || -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(&parent)?;
        {
            let mut zip = ZipWriter::new(temp.as_file_mut());
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file("modrinth.index.json", opts)?;
            zip.write_all(&manifest_bytes)?;
            for (archive_path, disk_path) in overrides {
                zip.start_file(archive_path, opts)?;
                let mut src = fs::File::open(disk_path)?;
                io::copy(&mut src, &mut zip)?;
            }
            zip.finish()?;
        }
        temp.persist(&dest)?;
        Ok(())
    })
    .await??;

    Ok(MrpackExportReport {
        modrinth_files,
        override_files,
    })
}

fn collect_override_tree(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<(String, PathBuf)>,
    total_bytes: &mut u64,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if name.starts_with('.') || !portable_name(&name) {
            continue;
        }
        let rel = format!("{prefix}/{name}");
        let path = entry.path();
        if ft.is_dir() {
            collect_override_tree(&path, &rel, out, total_bytes)?;
        } else if ft.is_file() {
            let len = entry.metadata()?.len();
            *total_bytes = total_bytes.saturating_add(len);
            ensure!(
                *total_bytes <= EXPORT_OVERRIDE_LIMIT,
                "Exported overrides exceed 128 MiB."
            );
            out.push((rel, path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::sync::watch;

    fn packs_dir_count(root: &Path) -> usize {
        fs::read_dir(root.join("packs"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.file_name() != ".nebula-content.lock")
                    .count()
            })
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn invalid_archive_leaves_no_partial_install() -> Result<()> {
        let root = tempfile::tempdir()?;
        let bad = root.path().join("bad.mrpack");
        fs::write(&bad, b"this is not a zip archive")?;
        let (report, _progress) = watch::channel(Progress::phase("test"));
        let result =
            install_pack_for(root.path().to_owned(), PackSource::Local(bad), None, report).await;
        assert!(result.is_err(), "invalid archive must fail");
        assert_eq!(packs_dir_count(root.path()), 0, "no partial pack left");
        Ok(())
    }

    #[tokio::test]
    async fn failed_download_leaves_no_partial_install() -> Result<()> {
        let root = tempfile::tempdir()?;
        let archive = root.path().join("pack.mrpack");
        // minimal but valid .mrpack with one file whose download host is not allowed
        let manifest = serde_json::json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "1.0.0",
            "name": "TestPack",
            "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.14" },
            "files": [{
                "path": "mods/x.jar",
                "hashes": { "sha512": "0".repeat(128) },
                "downloads": ["https://not-allowed.example/x.jar"],
                "fileSize": 1
            }]
        });
        {
            let file = fs::File::create(&archive)?;
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file(
                "modrinth.index.json",
                zip::write::SimpleFileOptions::default(),
            )?;
            zip.write_all(serde_json::to_string(&manifest)?.as_bytes())?;
            zip.finish()?;
        }
        let (report, _progress) = watch::channel(Progress::phase("test"));
        let result = install_pack_for(
            root.path().to_owned(),
            PackSource::Local(archive),
            None,
            report,
        )
        .await;
        assert!(result.is_err(), "failed download must fail");
        assert_eq!(packs_dir_count(root.path()), 0, "no partial pack left");
        Ok(())
    }

    #[test]
    fn loader_is_taken_from_pack() {
        let loader = Some("0.16.14".to_owned());
        assert_eq!(
            crate::setup::game_version(loader.as_deref()),
            format!("fabric-loader-0.16.14-{}", crate::offline::VANILLA_ID)
        );
    }

    #[test]
    fn pack_java_supports_managed_and_system_java() -> Result<()> {
        let root = tempfile::tempdir()?;
        let canonical_root = fs::canonicalize(root.path())?;
        let managed = canonical_root.join("runtime/abc/bin/java");
        let stored_managed = stored_java_path(&canonical_root, managed);
        assert_eq!(stored_managed, PathBuf::from("runtime/abc/bin/java"));
        assert!(is_valid_pack_java(&stored_managed));

        let system_dir = tempfile::tempdir()?;
        let system_java = fs::canonicalize(system_dir.path())?.join("java");
        let stored_system = stored_java_path(&canonical_root, system_java.clone());
        assert_eq!(stored_system, system_java);
        assert!(is_valid_pack_java(&stored_system));

        let id = "0".repeat(64);
        let pack_dir = canonical_root.join("packs").join(&id);
        fs::create_dir_all(pack_dir.join("game"))?;
        let pack = Pack {
            id: id.clone(),
            name: "Fabulously Optimized".to_owned(),
            release: "6.0.0".to_owned(),
            mc_version: VANILLA_ID.to_owned(),
            loader: Some("0.16.14".to_owned()),
            loader_kind: Some(LoaderKind::Fabric),
            version_id: Some(format!("fabric-loader-0.16.14-{VANILLA_ID}")),
            modrinth_project_id: None,
            modrinth_version_id: None,
            java: stored_system,
            root: canonical_root.clone(),
        };
        fs::write(
            pack_dir.join(PACK_METADATA),
            serde_json::to_vec_pretty(&pack)?,
        )?;

        let loaded = installed_packs(&canonical_root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(
            loaded[0].profile("PlayerOne")?.java,
            system_java.to_string_lossy()
        );

        assert!(!is_valid_pack_java(Path::new("../outside/java")));
        assert!(!is_valid_pack_java(Path::new("/usr/../bin/java")));
        assert!(!is_valid_pack_java(Path::new("mods/java")));
        Ok(())
    }

    #[test]
    fn pack_dependencies_support_all_versions_and_loaders() -> Result<()> {
        let mut forge = BTreeMap::new();
        forge.insert("minecraft".to_owned(), "1.20.1".to_owned());
        forge.insert("forge".to_owned(), "1.20.1-47.3.0".to_owned());
        assert_eq!(
            parse_pack_dependencies(&forge)?,
            (
                "1.20.1".to_owned(),
                LoaderKind::Forge,
                Some("47.3.0".to_owned())
            )
        );

        let mut neoforge = BTreeMap::new();
        neoforge.insert("minecraft".to_owned(), "1.21.1".to_owned());
        neoforge.insert("neoforge".to_owned(), "21.1.77".to_owned());
        assert_eq!(
            parse_pack_dependencies(&neoforge)?,
            (
                "1.21.1".to_owned(),
                LoaderKind::NeoForge,
                Some("21.1.77".to_owned())
            )
        );

        let mut quilt = BTreeMap::new();
        quilt.insert("minecraft".to_owned(), "1.21.4".to_owned());
        quilt.insert("quilt-loader".to_owned(), "0.27.1".to_owned());
        assert_eq!(
            parse_pack_dependencies(&quilt)?,
            (
                "1.21.4".to_owned(),
                LoaderKind::Quilt,
                Some("0.27.1".to_owned())
            )
        );

        let mut vanilla = BTreeMap::new();
        vanilla.insert("minecraft".to_owned(), "1.19.2".to_owned());
        assert_eq!(
            parse_pack_dependencies(&vanilla)?,
            ("1.19.2".to_owned(), LoaderKind::Vanilla, None)
        );
        Ok(())
    }

    #[tokio::test]
    async fn export_mrpack_round_trips_manifest_and_filters_private_dirs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let game = temp.path().join("game");
        fs::create_dir_all(game.join("mods"))?;
        fs::create_dir_all(game.join("config"))?;
        fs::create_dir_all(game.join("saves/MyWorld"))?;
        fs::create_dir_all(game.join("logs"))?;
        fs::write(game.join("mods/local-mod.jar"), b"fake-jar")?;
        fs::write(game.join("mods/local-disabled.jar.disabled"), b"disabled")?;
        fs::write(game.join("mods/nebula-companion-0.1.0.jar"), b"companion")?;
        fs::write(game.join("config/sodium.json"), b"{}")?;
        fs::write(game.join("options.txt"), b"fov:90")?;
        fs::write(game.join("saves/MyWorld/level.dat"), b"secret-save")?;
        fs::write(game.join("logs/latest.log"), b"log-line")?;

        let out = temp.path().join("MyPack.mrpack");
        let report = export_mrpack(
            "My Exported Pack",
            &game,
            "1.21.1",
            LoaderKind::Fabric,
            Some("0.16.14"),
            &out,
        )
        .await?;
        assert_eq!(report.override_files, 3);

        let (manifest, _) = read_manifest(&out)?;
        assert_eq!(manifest.name, "My Exported Pack");
        assert_eq!(
            parse_pack_dependencies(&manifest.dependencies)?,
            (
                "1.21.1".to_owned(),
                LoaderKind::Fabric,
                Some("0.16.14".to_owned())
            )
        );

        let dest_game = temp.path().join("imported-game");
        fs::create_dir_all(&dest_game)?;
        apply_overrides(&out, &dest_game)?;
        assert!(dest_game.join("mods/local-mod.jar").is_file());
        assert!(dest_game.join("config/sodium.json").is_file());
        assert!(dest_game.join("options.txt").is_file());
        assert!(!dest_game.join("mods/local-disabled.jar.disabled").exists());
        assert!(!dest_game.join("mods/nebula-companion-0.1.0.jar").exists());
        assert!(!dest_game.join("saves").exists());
        assert!(!dest_game.join("logs").exists());
        Ok(())
    }
}

#[cfg(test)]
mod real_pack_verify {
    // Real-network one-off verification (isolated temp profile).
    #[tokio::test]
    #[ignore]
    async fn real_modrinth_pack_installs_isolated_and_switches_back() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let project = {
            let results = super::modrinth::search_for(
                super::Kind::Pack,
                &super::modrinth::Target::default(),
                String::new(),
                0,
                super::modrinth::PAGE_SIZE,
            )
            .await?;
            results
                .hits
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("no packs"))?
        };
        let (report, _p) = tokio::sync::watch::channel(crate::setup::Progress::phase("test"));
        let pack = super::install_pack_for(
            root.path().to_owned(),
            super::PackSource::Catalog(project),
            None,
            report,
        )
        .await?;
        assert!(!pack.loader_display().is_empty());
        // per-pack isolated saves/mods/settings dir
        assert!(pack.game_dir().is_dir());
        assert!(pack.game_dir().starts_with(root.path().join("packs")));
        // switching back = active id None; main install untouched
        let installed = super::installed_packs(root.path());
        assert!(installed.iter().any(|p| p.id == pack.id));
        Ok(())
    }
}

#[cfg(test)]
mod pack_update_tests {
    use super::preserve_user_pack_data;
    use std::fs;

    #[test]
    fn pack_update_preserves_saves_and_backups() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let old_game = dir.path().join("old");
        let new_game = dir.path().join("new");
        fs::create_dir_all(old_game.join("saves/Survival"))?;
        fs::create_dir_all(old_game.join("nebula-backups/Survival"))?;
        fs::create_dir_all(&new_game)?;
        fs::write(old_game.join("saves/Survival/level.dat"), b"world-data")?;
        fs::write(
            old_game.join("nebula-backups/Survival/snap.zip"),
            b"backup-data",
        )?;
        fs::write(old_game.join("options.txt"), b"fov:90")?;

        let mut moved_dirs = Vec::new();
        let mut moved_packs = Vec::new();
        preserve_user_pack_data(&old_game, &new_game, &mut moved_dirs, &mut moved_packs)?;

        assert_eq!(
            fs::read(new_game.join("saves/Survival/level.dat"))?,
            b"world-data"
        );
        assert_eq!(
            fs::read(new_game.join("nebula-backups/Survival/snap.zip"))?,
            b"backup-data"
        );
        assert_eq!(fs::read(new_game.join("options.txt"))?, b"fov:90");
        Ok(())
    }
}
