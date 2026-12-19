mod download;
pub mod loaders;
pub mod preflight;
pub mod runtime;

use std::{
    collections::{BTreeMap, HashMap},
    fs::OpenOptions,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::{fs, sync::watch};

pub use download::{RemoteFile, write_atomic};

use crate::offline::{OfflineProfile, VANILLA_ID, Version, safe_segment};
use download::{FileJob, client, download_files, get_metadata, get_verified_metadata};

const VERSIONS: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const FABRIC_LOADER: &str = "0.16.14";
pub const COMPANION_NAME: &str = "nebula-companion-0.1.0.jar";
const COMPANION: &[u8] = include_bytes!("../../companion/dist/nebula-companion-0.1.0.jar");
const IMPORT_DIRECTORIES: &[&str] = &["saves", "resourcepacks", "shaderpacks", "mods"];
const IMPORT_FILES: &[&str] = &["options.txt", "servers.dat"];

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Edition {
    #[default]
    Vanilla,
    Fabric,
}

impl Edition {
    pub fn name(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Fabric => "Fabric · World hosting",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Progress {
    pub label: &'static str,
    pub done: usize,
    pub total: usize,
}

impl Progress {
    pub const fn phase(label: &'static str) -> Self {
        Self {
            label,
            done: 0,
            total: 0,
        }
    }
}

pub struct Installed {
    pub game_files: PathBuf,
    pub game_directory: PathBuf,
    pub java: PathBuf,
    pub edition: Edition,
}

impl Installed {
    pub fn activate(self, profile: &mut OfflineProfile) -> Result<()> {
        let files = displayable(&self.game_files)?;
        let game = displayable(&self.game_directory)?;
        let java = displayable(&self.java)?;
        profile.install_directory = files;
        profile.game_directory = game;
        profile.java = java;
        profile.version = game_version((self.edition == Edition::Fabric).then_some(FABRIC_LOADER));
        profile.managed_edition = Some(self.edition);
        Ok(())
    }
}

pub(super) fn displayable(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .with_context(|| format!("Cannot use the path {}.", path.display()))
}

#[derive(Clone)]
pub struct ImportSource {
    files: PathBuf,
    game: PathBuf,
}

impl ImportSource {
    pub fn open(selected: &Path) -> Result<Self> {
        let selected = selected
            .canonicalize()
            .with_context(|| format!("Could not open {}.", selected.display()))?;
        let game = [
            selected.join(".minecraft"),
            selected.join("minecraft"),
            selected.clone(),
        ]
        .into_iter()
        .find(|folder| {
            folder.join("versions").is_dir()
                || IMPORT_DIRECTORIES
                    .iter()
                    .any(|name| folder.join(name).is_dir())
                || folder.join("options.txt").is_file()
        })
        .context("Choose a Minecraft game directory with versions, worlds, mods, or options.")?;
        let files = if game.join("libraries").is_dir() {
            game.clone()
        } else {
            selected
        };
        Ok(Self { files, game })
    }
}

#[derive(Deserialize)]
struct VersionCatalog {
    versions: Vec<CatalogEntry>,
}

#[derive(Deserialize)]
struct CatalogEntry {
    id: String,
    #[serde(flatten)]
    source: RemoteFile,
}

#[derive(Deserialize)]
struct AssetCatalog {
    objects: HashMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    hash: String,
    size: u64,
}

#[cfg(test)]
pub async fn install(
    root: PathBuf,
    edition: Edition,
    import: Option<ImportSource>,
    progress: watch::Sender<Progress>,
) -> Result<Installed> {
    install_with_game_dir(root, None, edition, import, progress).await
}

pub async fn install_with_game_dir(
    root: PathBuf,
    custom_game_dir: Option<PathBuf>,
    edition: Edition,
    import: Option<ImportSource>,
    progress: watch::Sender<Progress>,
) -> Result<Installed> {
    fs::create_dir_all(&root).await?;
    let root = fs::canonicalize(root).await?;
    let _lock = installation_lock(&root.join(".setup.lock"))?;

    let game_files = root.join("game-files");
    let game_directory = match custom_game_dir {
        Some(dir) if !dir.as_os_str().is_empty() && dir != root => dir,
        _ => root.join("instance"),
    };
    if let Some(source) = &import {
        ensure!(
            !source.game.starts_with(&root),
            "This instance already belongs to Nebula. Use Repair to check it."
        );
    }

    let client = client()?;
    // Preflight before big downloads: internet + disk space, clear + retryable.
    progress.send_modify(|p| p.label = "Checking internet and disk space");
    preflight::check_internet(&client, preflight::MOJANG_PROBE, 15).await?;
    preflight::check_disk_space(&root, preflight::MIN_FREE_BYTES)?;
    let java = install_game_files(
        &client,
        &game_files,
        &root,
        (edition == Edition::Fabric).then_some(FABRIC_LOADER),
        import.as_ref().map(|source| source.files.as_path()),
        &progress,
    )
    .await?;

    fs::create_dir_all(&game_directory).await?;
    if let Some(source) = import {
        progress.send_replace(Progress::phase("Importing worlds and settings"));
        copy_game_data(&source.game, &game_directory).await?;
    }
    if edition == Edition::Fabric {
        install_companion(&game_directory)?;
    }

    Ok(Installed {
        game_files,
        game_directory,
        java,
        edition,
    })
}

pub fn installation_lock(path: &Path) -> Result<std::fs::File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    lock.try_lock()
        .context("Another Nebula window is installing or repairing files here.")?;
    Ok(lock)
}

pub fn game_version(loader: Option<&str>) -> String {
    match loader {
        Some(loader) => format!("fabric-loader-{loader}-{VANILLA_ID}"),
        None => VANILLA_ID.to_owned(),
    }
}

pub fn install_companion(game: &Path) -> Result<()> {
    write_atomic(&game.join("mods").join(COMPANION_NAME), COMPANION)
        .context("Could not install the Nebula companion mod.")
}

/// Ensure `mods/nebula-companion-0.1.0.jar` is present and matches the embedded
/// build (unless the user explicitly disabled it via `.disabled`).
pub fn sync_companion(game: &Path) -> Result<()> {
    let mods = game.join("mods");
    if mods.join(format!("{COMPANION_NAME}.disabled")).exists() {
        return Ok(());
    }
    let dest = mods.join(COMPANION_NAME);
    if let Ok(meta) = std::fs::symlink_metadata(&dest)
        && meta.file_type().is_symlink()
    {
        std::fs::remove_file(&dest)?;
    }
    if std::fs::read(&dest).ok().as_deref() != Some(COMPANION) {
        install_companion(game)?;
    }
    Ok(())
}

/// Install any Minecraft version + optional mod loader (`Vanilla`, `Fabric`, `Quilt`, `Forge`, `NeoForge`)
/// into `root/game-files`, returning `(version_id, java_executable)`.
pub async fn install_versioned(
    root: &Path,
    game_dir: &Path,
    mc_version: &str,
    loader: loaders::LoaderKind,
    loader_version: Option<&str>,
    progress: &watch::Sender<Progress>,
) -> Result<(String, PathBuf)> {
    let want_companion = matches!(
        loader,
        loaders::LoaderKind::Fabric | loaders::LoaderKind::Quilt
    ) && mc_version == VANILLA_ID;
    install_versioned_with_companion(
        root,
        game_dir,
        mc_version,
        loader,
        loader_version,
        want_companion,
        progress,
    )
    .await
}

pub async fn install_versioned_with_companion(
    root: &Path,
    game_dir: &Path,
    mc_version: &str,
    loader: loaders::LoaderKind,
    loader_version: Option<&str>,
    want_companion: bool,
    progress: &watch::Sender<Progress>,
) -> Result<(String, PathBuf)> {
    fs::create_dir_all(root).await?;
    let root = fs::canonicalize(root).await?;
    let _lock = installation_lock(&root.join(".setup.lock"))?;
    let files = root.join("game-files");
    let client = client()?;

    progress.send_modify(|p| p.label = "Checking internet and disk space");
    preflight::check_internet(&client, preflight::MOJANG_PROBE, 15).await?;
    preflight::check_disk_space(&root, preflight::MIN_FREE_BYTES)?;

    let (version_id, java) = install_game_files_for(
        &client,
        &files,
        &root,
        mc_version,
        loader,
        loader_version,
        None,
        progress,
    )
    .await?;
    fs::create_dir_all(game_dir).await?;
    if want_companion
        && matches!(
            loader,
            loaders::LoaderKind::Fabric | loaders::LoaderKind::Quilt
        )
        && mc_version == VANILLA_ID
        && !game_dir.join("mods").join(COMPANION_NAME).exists()
    {
        install_companion(game_dir)?;
    }
    Ok((version_id, java))
}

async fn install_game_files(
    client: &Client,
    files: &Path,
    root: &Path,
    loader: Option<&str>,
    import: Option<&Path>,
    progress: &watch::Sender<Progress>,
) -> Result<PathBuf> {
    let (kind, ver) = match loader {
        Some(v) => (loaders::LoaderKind::Fabric, Some(v)),
        None => (loaders::LoaderKind::Vanilla, None),
    };
    let (_, java) =
        install_game_files_for(client, files, root, VANILLA_ID, kind, ver, import, progress)
            .await?;
    Ok(java)
}

#[allow(clippy::too_many_arguments)]
async fn install_game_files_for(
    client: &Client,
    files: &Path,
    root: &Path,
    mc_version: &str,
    loader: loaders::LoaderKind,
    loader_version: Option<&str>,
    import: Option<&Path>,
    progress: &watch::Sender<Progress>,
) -> Result<(String, PathBuf)> {
    ensure!(safe_segment(mc_version), "Invalid Minecraft version.");
    progress.send_replace(Progress::phase("Reading Minecraft version information"));
    let catalog: VersionCatalog = serde_json::from_slice(&get_metadata(client, VERSIONS).await?)?;
    let version = catalog
        .versions
        .into_iter()
        .find(|version| version.id == mc_version)
        .with_context(|| {
            format!("Minecraft {mc_version} is missing from Mojang's version catalog.")
        })?;
    let vanilla_json = get_verified_metadata(client, &version.source).await?;
    let vanilla: Version = serde_json::from_slice(&vanilla_json)?;
    ensure!(vanilla.id == mc_version, "Unexpected Minecraft version.");

    let meta_loader = match (loader, loader_version) {
        (loaders::LoaderKind::Fabric | loaders::LoaderKind::Quilt, Some(lv)) => {
            Some(loaders::fetch_meta_loader_profile(client, mc_version, loader, lv).await?)
        }
        (loaders::LoaderKind::Fabric | loaders::LoaderKind::Quilt, None) => {
            let list = loaders::fetch_loader_versions(client, loader, mc_version).await?;
            let chosen = list
                .iter()
                .find(|v| v.stable)
                .or_else(|| list.first())
                .with_context(|| {
                    format!(
                        "No {} loader version found for Minecraft {mc_version}.",
                        loader.label()
                    )
                })?;
            Some(
                loaders::fetch_meta_loader_profile(client, mc_version, loader, &chosen.version)
                    .await?,
            )
        }
        _ => None,
    };

    let mut jobs = BTreeMap::new();
    let client_file = vanilla
        .downloads
        .context("Minecraft client download is missing.")?
        .client;
    let path = PathBuf::from("versions")
        .join(mc_version)
        .join(format!("{mc_version}.jar"));
    jobs.insert(path, client_file);

    for library in vanilla.libraries.iter().chain(
        meta_loader
            .iter()
            .flat_map(|(profile, _)| &profile.libraries),
    ) {
        if !library.applies() {
            continue;
        }
        let has_artifact = library
            .downloads
            .as_ref()
            .is_none_or(|d| d.artifact.is_some() || d.classifiers.is_none());
        if has_artifact {
            let relative = library.path(Path::new(""))?;
            let artifact = library
                .downloads
                .as_ref()
                .and_then(|download| download.artifact.as_ref());
            let source = match artifact.and_then(|artifact| artifact.source.clone()) {
                Some(source) => source,
                None => {
                    let repository = library
                        .url
                        .as_deref()
                        .context("Library download URL is missing.")?;
                    let maven_path = relative.strip_prefix("libraries")?;
                    let url = format!(
                        "{}/{}",
                        repository.trim_end_matches('/'),
                        maven_path.display().to_string().replace('\\', "/")
                    );
                    let checksum = get_metadata(client, &format!("{url}.sha1")).await?;
                    let sha1 = std::str::from_utf8(&checksum)?
                        .split_whitespace()
                        .next()
                        .context("Loader library checksum is missing.")?;
                    ensure!(
                        sha1.len() == 40 && sha1.bytes().all(|c| c.is_ascii_hexdigit()),
                        "Invalid loader library checksum."
                    );
                    RemoteFile {
                        url,
                        sha1: sha1.to_owned(),
                        size: None,
                    }
                }
            };
            jobs.insert(relative, source);
        }
        if let Some(native_art) = library.native_artifact()
            && let Some(source) = native_art.source.clone()
        {
            let native_rel = PathBuf::from("libraries").join(&native_art.path);
            jobs.insert(native_rel, source);
        }
    }

    if let Some(logging) = vanilla.logging
        && let Some(source) = logging.client.file.source
        && safe_segment(&logging.client.file.id)
    {
        jobs.insert(
            PathBuf::from("assets/log_configs").join(logging.client.file.id),
            source,
        );
    }

    let assets = vanilla
        .asset_index
        .context("Minecraft asset index is missing.")?;
    ensure!(safe_segment(&assets.id), "Invalid asset index name.");
    let asset_source = assets
        .source
        .context("Minecraft asset index download is missing.")?;
    let asset_json = get_verified_metadata(client, &asset_source).await?;
    let asset_catalog: AssetCatalog = serde_json::from_slice(&asset_json)?;
    for asset in asset_catalog.objects.into_values() {
        ensure!(
            asset.hash.len() == 40 && asset.hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid Minecraft asset checksum."
        );
        let prefix = &asset.hash[..2];
        let path = PathBuf::from("assets/objects")
            .join(prefix)
            .join(&asset.hash);
        jobs.insert(
            path,
            RemoteFile {
                url: format!(
                    "https://resources.download.minecraft.net/{prefix}/{}",
                    asset.hash
                ),
                sha1: asset.hash,
                size: Some(asset.size),
            },
        );
    }

    let jobs = jobs
        .into_iter()
        .map(|(relative, source)| FileJob {
            source,
            relative,
            executable: false,
        })
        .collect();
    download_files(
        client,
        files,
        import,
        jobs,
        "Checking and downloading game files",
        progress,
    )
    .await?;

    let (java_component, java_major) = match vanilla.java_version {
        Some(jv) => (jv.component, jv.major.max(8)),
        None => infer_java_for_mc(mc_version),
    };
    let java = runtime::ensure_java(client, root, &java_component, java_major, progress).await?;

    write_atomic(
        &files
            .join("assets/indexes")
            .join(format!("{}.json", assets.id)),
        &asset_json,
    )?;
    write_version(files, mc_version, &vanilla_json)?;

    let active_version_id = if let Some((profile, data)) = meta_loader {
        write_version(files, &profile.id, &data)?;
        profile.id
    } else if matches!(
        loader,
        loaders::LoaderKind::Forge | loaders::LoaderKind::NeoForge
    ) {
        let lv = match loader_version {
            Some(v) => v.to_owned(),
            None => {
                let list = loaders::fetch_loader_versions(client, loader, mc_version).await?;
                list.iter()
                    .find(|v| v.stable)
                    .or_else(|| list.first())
                    .with_context(|| {
                        format!(
                            "No {} build found for Minecraft {mc_version}.",
                            loader.label()
                        )
                    })?
                    .version
                    .clone()
            }
        };
        loaders::install_installer_loader(client, files, &java, mc_version, loader, &lv, progress)
            .await?
    } else {
        mc_version.to_owned()
    };

    Ok((active_version_id, java))
}

fn infer_java_for_mc(mc_version: &str) -> (String, u32) {
    let parts: Vec<u32> = mc_version
        .split('.')
        .filter_map(|p| p.parse().ok())
        .collect();
    match parts.as_slice() {
        [1, minor, ..] if *minor <= 16 => ("jre-legacy".to_owned(), 8),
        [1, minor, ..] if *minor <= 20 => ("java-runtime-gamma".to_owned(), 17),
        _ => ("java-runtime-delta".to_owned(), 21),
    }
}

fn write_version(files: &Path, id: &str, json: &[u8]) -> Result<()> {
    ensure!(safe_segment(id), "Invalid Minecraft version ID: {id}.");
    let path = files.join("versions").join(id).join(format!("{id}.json"));
    write_atomic(&path, json)?;
    Ok(())
}

async fn copy_game_data(source: &Path, destination: &Path) -> Result<()> {
    for name in IMPORT_FILES {
        copy_item(&source.join(name), &destination.join(name)).await?;
    }
    for name in IMPORT_DIRECTORIES {
        let from = source.join(name);
        if !fs::symlink_metadata(&from)
            .await
            .is_ok_and(|info| info.is_dir())
        {
            continue;
        }
        let to = destination.join(name);
        let mut entries = fs::read_dir(&from).await?;
        while let Some(entry) = entries.next_entry().await? {
            copy_item(&entry.path(), &to.join(entry.file_name())).await?;
        }
    }
    Ok(())
}

async fn copy_item(from: &Path, to: &Path) -> Result<()> {
    let Ok(metadata) = fs::symlink_metadata(from).await else {
        return Ok(());
    };
    if fs::symlink_metadata(to).await.is_ok() || !(metadata.is_dir() || metadata.is_file()) {
        return Ok(());
    }
    let parent = to.parent().context("Import path has no parent.")?;
    fs::create_dir_all(parent).await?;
    if metadata.is_file() {
        let temporary = tempfile::NamedTempFile::new_in(parent)?;
        fs::copy(from, temporary.path()).await?;
        temporary.persist_noclobber(to)?;
    } else {
        let temporary = tempfile::tempdir_in(parent)?;
        let mut pending = vec![(from.to_owned(), temporary.path().to_owned())];
        while let Some((source, destination)) = pending.pop() {
            let mut entries = fs::read_dir(source).await?;
            while let Some(entry) = entries.next_entry().await? {
                let target = destination.join(entry.file_name());
                let kind = entry.file_type().await?;
                if kind.is_dir() {
                    fs::create_dir(&target).await?;
                    pending.push((entry.path(), target));
                } else if kind.is_file() {
                    fs::copy(entry.path(), target).await?;
                }
            }
        }
        fs::rename(temporary.path(), to).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn import_preserves_existing_worlds_and_copies_new_ones() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("source");
        let target = directory.path().join("target");
        fs::create_dir_all(source.join("saves/Existing")).await?;
        fs::create_dir_all(source.join("saves/New World")).await?;
        fs::create_dir_all(target.join("saves/Existing")).await?;
        fs::write(source.join("saves/Existing/level.dat"), b"source world").await?;
        fs::write(
            source.join("saves/Existing/source-only.txt"),
            b"must not merge",
        )
        .await?;
        fs::write(target.join("saves/Existing/level.dat"), b"managed world").await?;
        fs::write(source.join("saves/New World/level.dat"), b"new world").await?;
        fs::write(source.join("options.txt"), b"existing preferences").await?;

        copy_game_data(&source, &target).await?;

        assert_eq!(
            fs::read(target.join("saves/Existing/level.dat")).await?,
            b"managed world"
        );
        assert!(!target.join("saves/Existing/source-only.txt").exists());
        assert_eq!(
            fs::read(target.join("saves/New World/level.dat")).await?,
            b"new world"
        );
        assert_eq!(
            fs::read(target.join("options.txt")).await?,
            b"existing preferences"
        );
        assert_eq!(
            fs::read(source.join("saves/Existing/level.dat")).await?,
            b"source world"
        );
        Ok(())
    }

    // Requires network access to Mojang; uses an isolated scratch install.
    #[tokio::test]
    #[ignore = "downloads live Minecraft assets from Mojang CDN"]
    async fn imported_save_opens_and_repair_restores_damaged_file() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let scratch = directory.path().join("scratch");
        let source = directory.path().join("existing-minecraft");

        // A real, isolated "existing Minecraft" folder holding one world.
        let save = source.join("saves/ImportedWorld");
        fs::create_dir_all(save.join("region")).await?;
        let level = level_dat("ImportedWorld");
        fs::write(save.join("level.dat"), &level).await?;
        fs::write(save.join("region/r.0.0.mca"), [0u8; 8192]).await?;
        fs::write(source.join("options.txt"), b"fov:90").await?;
        let imported_level_original = level.clone();

        let import = ImportSource::open(&source)?;
        let (progress, _receiver) = watch::channel(Progress::phase("test"));
        let installed = install(
            scratch.clone(),
            Edition::Vanilla,
            Some(import),
            progress.clone(),
        )
        .await?;

        // The imported world was copied into the scratch instance...
        let game = scratch.join("instance");
        let imported_level = game.join("saves/ImportedWorld/level.dat");
        assert_eq!(fs::read(&imported_level).await?, imported_level_original);
        assert_eq!(
            fs::read(game.join("saves/ImportedWorld/region/r.0.0.mca")).await?,
            [0u8; 8192]
        );
        assert_eq!(fs::read(game.join("options.txt")).await?, b"fov:90");
        // ...the original in the source folder is untouched...
        assert_eq!(
            fs::read(save.join("level.dat")).await?,
            imported_level_original
        );
        // ...and level.dat is a gzipped NBT world that Minecraft can open.
        let raw = fs::read(&imported_level).await?;
        let mut decoder = flate2::read::GzDecoder::new(raw.as_slice());
        let mut nbt = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut nbt)?;
        assert_eq!(nbt.first(), Some(&0x0a), "root must be a TAG_Compound");
        assert!(
            nbt.windows(b"Data".len()).any(|window| window == b"Data"),
            "level.dat must contain a Data compound"
        );
        assert!(
            nbt.windows(b"ImportedWorld".len())
                .any(|window| window == b"ImportedWorld"),
            "LevelName must match the imported world"
        );

        // The scratch installation is complete and launchable.
        let mut profile = crate::offline::OfflineProfile {
            username: "PlayerOne".to_owned(),
            ..Default::default()
        };
        installed.activate(&mut profile)?;
        profile
            .command(None, None)
            .expect("scratch installation launches");

        // Damage a managed game file in the scratch installation...
        let client_jar = scratch.join("game-files/versions/1.21.1/1.21.1.jar");
        let original_jar = fs::read(&client_jar).await?;
        fs::write(&client_jar, b"damaged").await?;
        // ...and confirm Repair restores it without touching imported saves.
        install(scratch.clone(), Edition::Vanilla, None, progress).await?;
        assert_eq!(fs::read(&client_jar).await?, original_jar);
        assert_eq!(fs::read(&imported_level).await?, imported_level_original);

        Ok(())
    }

    fn level_dat(name: &str) -> Vec<u8> {
        fn tag_string(out: &mut Vec<u8>, key: &str, value: &str) {
            out.push(0x08);
            out.extend_from_slice(&(key.len() as u16).to_be_bytes());
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(&(value.len() as u16).to_be_bytes());
            out.extend_from_slice(value.as_bytes());
        }
        let mut nbt = vec![0x0a, 0, 0, 0x0a, 0, 4];
        nbt.extend_from_slice(b"Data");
        tag_string(&mut nbt, "LevelName", name);
        nbt.push(0x03); // TAG_Int DataVersion (1.21.1 = 3953)
        nbt.extend_from_slice(&(9u16).to_be_bytes());
        nbt.extend_from_slice(b"DataVersion");
        nbt.extend_from_slice(&3953i32.to_be_bytes());
        nbt.push(0x00); // end Data
        nbt.push(0x00); // end root

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, &nbt).expect("gzip level.dat");
        encoder.finish().expect("gzip level.dat")
    }
}
