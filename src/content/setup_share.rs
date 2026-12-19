//! Share Modrinth version metadata and local JAR names between Fabric setups.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    offline::safe_segment,
    setup::{COMPANION_NAME, Progress, installation_lock, loaders::LoaderKind, write_atomic},
};

use super::{
    Kind, ModrinthTarget, client,
    modrinth::{
        InstalledMod, MOD_INDEX, ReleaseFile, file_matches, get_release, installed_index,
        resolve_mods_for,
    },
    portable_name,
};

pub const SETUP_EXTENSION: &str = "nebula-setup";
const SETUP_FORMAT: u32 = 1;
const BACKUP_DIR: &str = ".nebula-setup-backup";
const MAX_MANIFEST: u64 = 4 * 1024 * 1024;
const MAX_MODS: usize = 256;
const CONTENT_PATHS: [&str; 2] = ["mods", MOD_INDEX];

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SharedMod {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub version_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub filename: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SetupManifest {
    #[serde(default)]
    format: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    game_version: String,
    #[serde(default)]
    loader: Option<String>,
    #[serde(default)]
    mods: Vec<SharedMod>,
    #[serde(default)]
    ram_mb: Option<u32>,
    #[serde(default)]
    created: String,
}

/// A launcher-selected offline setup, identified by its display name and absolute game path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Destination {
    pub name: String,
    pub game: PathBuf,
    pub mc_version: String,
    pub loader: LoaderKind,
}

struct PlannedMod {
    file: ReleaseFile,
    label: String,
    version: String,
}

pub struct ImportPlan {
    pub destination: Destination,
    pub source: String,
    pub changes: Vec<String>,
    pub missing_local: Vec<String>,
    before: Inventory,
    incoming: BTreeMap<String, PlannedMod>,
}

#[derive(Debug, PartialEq, Eq)]
struct Inventory {
    index: BTreeMap<String, InstalledMod>,
    jars: BTreeSet<String>,
}

impl Inventory {
    fn read(game: &Path) -> Result<Self> {
        check_content_paths(game)?;
        let index = installed_index(game)?;
        let mut jars = BTreeSet::new();
        if game.join("mods").is_dir() {
            for entry in fs::read_dir(game.join("mods"))? {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && let Ok(name) = entry.file_name().into_string()
                    && shareable_jar(&name)
                {
                    jars.insert(name);
                }
            }
        }
        Ok(Self { index, jars })
    }

    fn installed(&self, project: &str) -> Option<&InstalledMod> {
        self.index
            .get(project)
            .filter(|entry| self.jars.contains(&entry.filename))
    }

    fn export_mods(&self) -> Vec<SharedMod> {
        let by_filename: BTreeMap<_, _> = self
            .index
            .iter()
            .map(|(project, entry)| (entry.filename.as_str(), (project, entry)))
            .collect();
        self.jars
            .iter()
            .map(|filename| {
                let (project_id, version_id) = by_filename
                    .get(filename.as_str())
                    .filter(|(project, entry)| valid_id(project) && valid_id(&entry.version))
                    .map(|(project, entry)| ((*project).clone(), entry.version.clone()))
                    .unwrap_or_default();
                SharedMod {
                    project_id,
                    version_id,
                    name: filename.clone(),
                    filename: filename.clone(),
                }
            })
            .collect()
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

pub fn is_shareable_jar_name(name: &str) -> bool {
    shareable_jar(name)
}

fn shareable_jar(name: &str) -> bool {
    portable_name(name)
        && name.len() <= 255
        && name.ends_with(".jar")
        && !name.eq_ignore_ascii_case(COMPANION_NAME)
}

pub fn export_manifest(destination: &Destination, path: &Path) -> Result<usize> {
    let (count, bytes) = export_manifest_bytes(destination)?;
    write_atomic(path, &bytes)?;
    Ok(count)
}

pub fn export_manifest_bytes(destination: &Destination) -> Result<(usize, Vec<u8>)> {
    ensure!(
        destination.loader.is_modded(),
        "Setups without a mod loader cannot export mods."
    );
    let mods = Inventory::read(&destination.game)?.export_mods();
    let manifest = SetupManifest {
        format: SETUP_FORMAT,
        name: destination.name.clone(),
        game_version: destination.mc_version.clone(),
        loader: Some(destination.loader.modrinth_slug().to_owned()),
        mods,
        ram_mb: None,
        created: String::new(),
    };
    validate(&manifest)?;
    let count = manifest.mods.len();
    let bytes = serde_json::to_vec(&manifest)?;
    ensure!(
        bytes.len() as u64 <= MAX_MANIFEST,
        "Setup manifest is too large."
    );
    Ok((count, bytes))
}

fn load_manifest_bytes(bytes: &[u8]) -> Result<SetupManifest> {
    ensure!(
        bytes.len() as u64 <= MAX_MANIFEST,
        "Setup manifest is too large."
    );
    let manifest = serde_json::from_slice(bytes).context("This is not a valid shared setup.")?;
    validate(&manifest)?;
    Ok(manifest)
}

fn load_manifest(path: &Path) -> Result<SetupManifest> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)?;
    load_manifest_bytes(&bytes)
}

fn parse_loader_slug(slug: Option<&str>) -> Result<LoaderKind> {
    match slug {
        Some("fabric") => Ok(LoaderKind::Fabric),
        Some("quilt") => Ok(LoaderKind::Quilt),
        Some("forge") => Ok(LoaderKind::Forge),
        Some("neoforge") => Ok(LoaderKind::NeoForge),
        Some(other) => bail!("Shared setups do not support the {other} loader."),
        None => bail!("Shared setup is missing its mod loader."),
    }
}

fn validate(manifest: &SetupManifest) -> Result<()> {
    ensure!(
        manifest.format == SETUP_FORMAT,
        "Unsupported setup format version; update Nebula."
    );
    ensure!(
        !manifest.game_version.trim().is_empty()
            && manifest.game_version.len() <= 64
            && safe_segment(&manifest.game_version),
        "Shared setup has an invalid Minecraft version."
    );
    let _ = parse_loader_slug(manifest.loader.as_deref())?;
    ensure!(
        manifest.mods.len() <= MAX_MODS,
        "This setup has too many mods."
    );
    let mut projects = BTreeSet::new();
    let mut filenames = BTreeSet::new();
    for entry in &manifest.mods {
        if entry.project_id.is_empty() {
            ensure!(
                entry.version_id.is_empty() && shareable_jar(&entry.filename),
                "A local mod must have a valid JAR filename."
            );
            ensure!(
                filenames.insert(entry.filename.to_ascii_lowercase()),
                "Duplicate local mod filename in shared setup."
            );
        } else {
            ensure!(
                valid_id(&entry.project_id)
                    && projects.insert(&entry.project_id)
                    && (entry.version_id.is_empty() || valid_id(&entry.version_id)),
                "Invalid or duplicate Modrinth project or version."
            );
            ensure!(
                entry.filename.is_empty() || shareable_jar(&entry.filename),
                "Invalid mod filename in shared setup."
            );
            if !entry.filename.is_empty() {
                ensure!(
                    filenames.insert(entry.filename.to_ascii_lowercase()),
                    "Duplicate mod filename in shared setup."
                );
            }
        }
    }
    Ok(())
}

/// Reads metadata only. Every dependency appears in the preview before Apply.
pub async fn plan_import(
    path: &Path,
    destination: Destination,
    progress: watch::Sender<Progress>,
) -> Result<ImportPlan> {
    let manifest = load_manifest(path)?;
    plan_manifest_import(manifest, destination, progress).await
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub modrinth_mods: usize,
    pub local_mods: usize,
    pub missing_local: Vec<String>,
}

/// Fast local check: returns `true` when all Modrinth mods (matching version IDs)
/// and local `.jar` filenames in `bytes` are already present in `game/mods`.
pub fn mods_in_sync_with_bytes(bytes: &[u8], game: &Path) -> Result<bool> {
    let manifest = load_manifest_bytes(bytes)?;
    let before = Inventory::read(game)?;
    for entry in &manifest.mods {
        if entry.project_id.is_empty() {
            if !before.jars.contains(&entry.filename) {
                return Ok(false);
            }
        } else {
            let Some(installed) = before.installed(&entry.project_id) else {
                return Ok(false);
            };
            if !entry.version_id.is_empty() && installed.version != entry.version_id {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Return any custom non-Modrinth `.jar` filenames in `bytes` that are not yet
/// present in `game/mods` and would need to be streamed unverified over P2P.
pub fn missing_local_mods_in_bytes(bytes: &[u8], game: &Path) -> Result<Vec<String>> {
    let manifest = load_manifest_bytes(bytes)?;
    let before = Inventory::read(game)?;
    let mut missing = BTreeSet::new();
    for entry in &manifest.mods {
        if entry.project_id.is_empty() && !before.jars.contains(&entry.filename) {
            missing.insert(entry.filename.clone());
        }
    }
    Ok(missing.into_iter().collect())
}

/// Synchronize all Modrinth mods and missing local `.jar` mods from an invite's
/// `.nebula-setup` JSON payload into `destination`.
pub async fn auto_sync_bytes<F, Fut>(
    bytes: &[u8],
    destination: Destination,
    fetch_local: F,
    progress: watch::Sender<Progress>,
) -> Result<SyncSummary>
where
    F: Fn(String, PathBuf) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let game = destination.game.clone();
    let plan = plan_import_bytes(bytes, destination, progress.clone()).await?;
    fs::create_dir_all(game.join("mods"))?;
    let modrinth_mods = plan
        .incoming
        .iter()
        .filter(|(project, item)| {
            !matches!(
                plan.before.installed(project),
                Some(entry) if entry.version == item.version && entry.filename == item.file.filename
            )
        })
        .count();
    let missing_local = plan.missing_local.clone();

    if modrinth_mods > 0 {
        let client = client()?;
        apply_with(plan, progress.clone(), |file, path| {
            let client = client.clone();
            async move { file.download(&client, &path).await }
        })
        .await?;
    }

    let mut local_mods = 0usize;
    let mut still_missing = Vec::new();
    let mods_dir = game.join("mods");
    let total_local = missing_local.len();
    let _local_lock = if total_local > 0 {
        Some(installation_lock(&game.join(".nebula-content.lock"))?)
    } else {
        None
    };
    for (done, filename) in missing_local.into_iter().enumerate() {
        ensure!(
            shareable_jar(&filename),
            "Invalid shared mod filename: {filename}."
        );
        progress.send_replace(Progress {
            label: "Downloading custom mods from friend",
            done,
            total: total_local,
        });
        let dest = mods_dir.join(&filename);
        if dest.is_file() {
            continue;
        }
        let staged = tempfile::NamedTempFile::new_in(&mods_dir)?;
        let staged_path = staged.path().to_owned();
        drop(staged);
        match fetch_local(filename.clone(), staged_path.clone()).await {
            Ok(()) => {
                // Verify downloaded file is a valid zip/mod archive before persisting into `mods/`.
                let valid = super::open_archive(&staged_path)
                    .map(|mut archive| {
                        [
                            "fabric.mod.json",
                            "quilt.mod.json",
                            "META-INF/mods.toml",
                            "META-INF/neoforge.mods.toml",
                        ]
                        .iter()
                        .any(|marker| archive.by_name(marker).is_ok())
                    })
                    .unwrap_or(false);
                if !valid {
                    let _ = fs::remove_file(&staged_path);
                    anyhow::bail!("Received invalid mod JAR {filename} from friend.");
                }
                fs::rename(&staged_path, &dest)?;
                local_mods += 1;
            }
            Err(_) => {
                let _ = fs::remove_file(&staged_path);
                still_missing.push(filename);
            }
        }
    }

    Ok(SyncSummary {
        modrinth_mods,
        local_mods,
        missing_local: still_missing,
    })
}

/// Reads metadata from an in-memory `.nebula-setup` JSON payload (e.g. received in a world invite).
pub async fn plan_import_bytes(
    bytes: &[u8],
    destination: Destination,
    progress: watch::Sender<Progress>,
) -> Result<ImportPlan> {
    let manifest = load_manifest_bytes(bytes)?;
    plan_manifest_import(manifest, destination, progress).await
}

async fn plan_manifest_import(
    manifest: SetupManifest,
    destination: Destination,
    progress: watch::Sender<Progress>,
) -> Result<ImportPlan> {
    let manifest_loader = parse_loader_slug(manifest.loader.as_deref())?;
    ensure!(
        manifest.game_version == destination.mc_version && manifest_loader == destination.loader,
        "This shared setup targets Minecraft {} ({}), while your active setup is {} ({}).",
        manifest.game_version,
        manifest_loader.label(),
        destination.mc_version,
        destination.loader.label()
    );
    let before = Inventory::read(&destination.game)?;
    progress.send_replace(Progress::phase("Resolving shared mods and dependencies"));
    let client = client()?;
    let mut exact = Vec::new();
    let mut unpinned = BTreeSet::new();
    let mut labels = BTreeMap::new();
    let mut missing_local = BTreeSet::new();
    for entry in manifest.mods {
        if entry.project_id.is_empty() {
            if !before.jars.contains(&entry.filename) {
                missing_local.insert(entry.filename);
            }
            continue;
        }
        if entry.version_id.is_empty() {
            unpinned.insert(entry.project_id.clone());
        } else {
            let version = get_release(&client, &entry.version_id).await?;
            ensure!(
                version.project_id == entry.project_id,
                "Version {} belongs to a different Modrinth project.",
                entry.version_id
            );
            exact.push(version);
        }
        if !entry.name.is_empty() && entry.name != entry.filename {
            labels.insert(entry.project_id, entry.name);
        }
    }
    let target = ModrinthTarget {
        mc_version: destination.mc_version.clone(),
        loader: destination.loader,
    };
    let releases = resolve_mods_for(&client, exact, unpinned, &BTreeMap::new(), &target).await?;
    let mut filenames = BTreeSet::new();
    let mut incoming = BTreeMap::new();
    for (project, release) in releases {
        let file = release.file(Kind::Mod)?.clone();
        ensure!(
            shareable_jar(&file.filename) && filenames.insert(file.filename.to_ascii_lowercase()),
            "The setup uses a reserved or duplicate mod filename."
        );
        let label = labels
            .remove(&project)
            .unwrap_or_else(|| file.filename.clone());
        incoming.insert(
            project,
            PlannedMod {
                file,
                label,
                version: release.id,
            },
        );
    }
    let changes = incoming
        .iter()
        .map(|(project, item)| match before.installed(project) {
            Some(entry)
                if entry.version == item.version && entry.filename == item.file.filename =>
            {
                format!("Keep {} ({})", item.label, item.version)
            }
            Some(entry) => format!(
                "Replace {} with {} ({})",
                entry.filename, item.label, item.version
            ),
            None => format!("Add {} ({})", item.label, item.version),
        })
        .collect();
    Ok(ImportPlan {
        destination,
        source: manifest.name,
        changes,
        missing_local: missing_local.into_iter().collect(),
        before,
        incoming,
    })
}

pub async fn apply_import(plan: ImportPlan, progress: watch::Sender<Progress>) -> Result<String> {
    let client = client()?;
    let count = plan.incoming.len();
    ensure!(count > 0, "This setup has no Modrinth changes to apply.");
    let missing = plan.missing_local.join(", ");
    apply_with(plan, progress, |file, path| {
        let client = client.clone();
        async move { file.download(&client, &path).await }
    })
    .await?;
    let mut message =
        format!("Applied {count} Modrinth mod(s). Restore previous setup is available.");
    if !missing.is_empty() {
        message.push_str(&format!(" Local mods to add manually: {missing}."));
    }
    Ok(message)
}

async fn apply_with<F, Download>(
    plan: ImportPlan,
    progress: watch::Sender<Progress>,
    download: F,
) -> Result<()>
where
    F: Fn(ReleaseFile, PathBuf) -> Download,
    Download: Future<Output = Result<()>>,
{
    let game = &plan.destination.game;
    let _lock = content_lock(game)?;
    ensure!(
        Inventory::read(game)? == plan.before,
        "The destination changed. Open a fresh import preview."
    );

    // Stage on the same volume so commit and rollback use renames. Existing local
    // mods, the companion, and unrelated indexed mods are copied as-is.
    let transaction = tempfile::Builder::new()
        .prefix(".nebula-setup-")
        .tempdir_in(game)?;
    let staged = transaction.path().join("staged");
    copy_content(game, &staged)?;
    let directory = staged.join("mods");
    fs::create_dir_all(&directory)?;
    let mut index = plan.before.index;
    let mut removed_projects = Vec::new();
    for (project, item) in &plan.incoming {
        if let Some(old) = index.get(project)
            && shareable_jar(&old.filename)
            && old.filename != item.file.filename
            && plan.before.jars.contains(&old.filename)
        {
            ensure!(
                !index.iter().any(|(id, entry)| id != project
                    && entry.filename.eq_ignore_ascii_case(&old.filename)),
                "Multiple projects own {}. Repair the installed mod list first.",
                old.filename
            );
            fs::remove_file(directory.join(&old.filename))?;
            removed_projects.push(project.clone());
        }
    }
    for project in removed_projects {
        index.remove(&project);
    }
    let retained_names: BTreeMap<_, _> = fs::read_dir(&directory)?
        .map(|entry| {
            let name = entry?.file_name().to_string_lossy().into_owned();
            Ok((name.to_ascii_lowercase(), name))
        })
        .collect::<io::Result<_>>()?;
    let total = plan.incoming.len();
    for (done, (project, item)) in plan.incoming.into_iter().enumerate() {
        progress.send_replace(Progress {
            label: "Preparing shared mods",
            done,
            total,
        });
        let path = directory.join(&item.file.filename);
        ensure!(
            retained_names
                .get(&item.file.filename.to_ascii_lowercase())
                .is_none_or(|name| name == &item.file.filename),
            "Another file uses the name {} with different capitalization.",
            item.file.filename
        );
        ensure!(
            !index.iter().any(|(id, entry)| id != &project
                && entry.filename.eq_ignore_ascii_case(&item.file.filename)
                && plan.before.jars.contains(&entry.filename)),
            "Another installed project owns {}.",
            item.file.filename
        );
        if exists(&path)? {
            ensure!(
                path.is_file(),
                "A mod directory already uses the name {}.",
                item.file.filename
            );
            if !file_matches(&path, &item.file.hashes)? {
                let previously_owned = index
                    .get(&project)
                    .is_some_and(|old| old.filename == item.file.filename)
                    && plan.before.jars.contains(&item.file.filename);
                ensure!(
                    previously_owned,
                    "A local mod already uses the name {}.",
                    item.file.filename
                );
                fs::remove_file(&path)?;
                download(item.file.clone(), path).await?;
            }
        } else {
            download(item.file.clone(), path).await?;
        }
        index.insert(
            project,
            InstalledMod {
                version: item.version,
                filename: item.file.filename,
            },
        );
    }
    write_atomic(&staged.join(MOD_INDEX), &serde_json::to_vec_pretty(&index)?)?;
    progress.send_replace(Progress::phase("Applying shared setup"));
    swap_content(game, transaction, true)
}

pub fn has_backup(game: &Path) -> bool {
    fs::symlink_metadata(game.join(BACKUP_DIR)).is_ok_and(|meta| meta.is_dir())
}

pub fn restore_setup(game: &Path) -> Result<()> {
    let _lock = content_lock(game)?;
    ensure!(has_backup(game), "No backup to restore.");
    let transaction = tempfile::Builder::new()
        .prefix(".nebula-setup-")
        .tempdir_in(game)?;
    copy_content(&game.join(BACKUP_DIR), &transaction.path().join("staged"))?;
    swap_content(game, transaction, false)
}

fn content_lock(game: &Path) -> Result<fs::File> {
    ensure!(
        game.is_dir(),
        "The selected setup's game folder could not be found."
    );
    installation_lock(&game.join(".nebula-content.lock"))
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn exists(path: &Path) -> io::Result<bool> {
    Ok(metadata(path)?.is_some())
}

fn check_content_paths(game: &Path) -> Result<()> {
    ensure!(
        metadata(&game.join("mods"))?.is_none_or(|meta| meta.is_dir()),
        "The setup's mods path must be a regular directory."
    );
    ensure!(
        metadata(&game.join(MOD_INDEX))?.is_none_or(|meta| meta.is_file()),
        "The setup's mod index must be a regular file."
    );
    Ok(())
}

fn copy_content(source: &Path, target: &Path) -> Result<()> {
    check_content_paths(source)?;
    fs::create_dir(target)?;
    if source.join("mods").is_dir() {
        copy_dir(&source.join("mods"), &target.join("mods"))?;
    }
    if source.join(MOD_INDEX).is_file() {
        fs::copy(source.join(MOD_INDEX), target.join(MOD_INDEX))?;
    }
    Ok(())
}

fn copy_dir(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = target.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &target)?;
        } else {
            bail!(
                "Unsupported link or special file in mods: {}",
                entry.path().display()
            );
        }
    }
    Ok(())
}

/// Keep each original entry until all replacements and the backup are in place.
/// Undo completed moves in reverse order if any rename fails.
fn swap_content(game: &Path, transaction: tempfile::TempDir, save_backup: bool) -> Result<()> {
    swap_content_with(game, transaction, save_backup, |from, to| {
        fs::rename(from, to)
    })
}

fn swap_content_with(
    game: &Path,
    transaction: tempfile::TempDir,
    save_backup: bool,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    check_content_paths(game)?;
    let staged = transaction.path().join("staged");
    let original = transaction.path().join("original");
    fs::create_dir(&original)?;
    let backup = game.join(BACKUP_DIR);
    if save_backup {
        ensure!(
            metadata(&backup)?.is_none_or(|meta| meta.is_dir()),
            "The previous setup backup path must be a regular directory."
        );
    }

    let mut moves = Vec::new();
    let mut move_path = |from: PathBuf, to: PathBuf| -> Result<()> {
        if exists(&from)? {
            rename(&from, &to).with_context(|| format!("Could not move {}.", from.display()))?;
            moves.push((from, to));
        }
        Ok(())
    };
    let result = (|| {
        for name in CONTENT_PATHS {
            move_path(game.join(name), original.join(name))?;
        }
        for name in CONTENT_PATHS {
            move_path(staged.join(name), game.join(name))?;
        }
        if save_backup {
            move_path(backup.clone(), transaction.path().join("older-backup"))?;
            move_path(original, backup)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for (from, to) in moves.into_iter().rev() {
            if let Err(error) = fs::rename(&to, &from) {
                bail!(
                    "Could not roll back setup files ({error}). Recovery files are in {}.",
                    transaction.keep().display()
                );
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn destination(root: &Path, name: &str) -> Destination {
        let game = root.join(name);
        fs::create_dir_all(game.join("mods")).unwrap();
        fs::create_dir_all(game.join("saves/world")).unwrap();
        fs::write(game.join("saves/world/level.dat"), b"save data").unwrap();
        Destination {
            name: name.to_owned(),
            game,
            mc_version: "1.21.1".to_owned(),
            loader: LoaderKind::Fabric,
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct Snapshot {
        jars: Vec<(String, Vec<u8>)>,
        index: Vec<u8>,
        save: Vec<u8>,
    }

    fn inventory_bytes(game: &Path) -> Snapshot {
        let jars = Inventory::read(game).unwrap().jars;
        Snapshot {
            jars: jars
                .into_iter()
                .map(|name| {
                    let bytes = fs::read(game.join("mods").join(&name)).unwrap();
                    (name, bytes)
                })
                .collect(),
            index: fs::read(game.join(MOD_INDEX)).unwrap(),
            save: fs::read(game.join("saves/world/level.dat")).unwrap(),
        }
    }

    fn progress() -> watch::Sender<Progress> {
        watch::channel(Progress::phase("Testing")).0
    }

    fn fixture_mod(version: &str, name: &str) -> PlannedMod {
        PlannedMod {
            file: serde_json::from_value(serde_json::json!({
                "filename": name,
                "primary": true,
                "hashes": {"sha512": "0".repeat(128)},
                "url": "https://cdn.modrinth.com/example.jar",
                "size": 1,
            }))
            .unwrap(),
            label: name.to_owned(),
            version: version.to_owned(),
        }
    }

    #[tokio::test]
    async fn failed_second_mod_preserves_destination_and_existing_backup() {
        let root = tempfile::tempdir().unwrap();
        let target = destination(root.path(), "Recipient");
        fs::write(target.game.join("mods/old.jar"), b"old mod").unwrap();
        let index = br#"{"abc":{"version":"old","filename":"old.jar"}}"#;
        fs::write(target.game.join(MOD_INDEX), index).unwrap();
        let initial = inventory_bytes(&target.game);
        fs::create_dir(target.game.join(BACKUP_DIR)).unwrap();
        fs::write(
            target.game.join(BACKUP_DIR).join(MOD_INDEX),
            b"older backup",
        )
        .unwrap();
        let plan = ImportPlan {
            before: Inventory::read(&target.game).unwrap(),
            destination: target.clone(),
            source: "Sender".to_owned(),
            changes: vec![],
            missing_local: vec![],
            incoming: BTreeMap::from([
                ("abc".to_owned(), fixture_mod("new", "new.jar")),
                ("def".to_owned(), fixture_mod("new", "failing.jar")),
            ]),
        };
        let prepared = Cell::new(0);
        let error = apply_with(plan, progress(), |file, path| {
            let prepared = &prepared;
            async move {
                if file.filename == "failing.jar" {
                    assert_eq!(prepared.get(), 1);
                    bail!("injected failure preparing second mod");
                }
                fs::write(path, b"prepared download")?;
                prepared.set(prepared.get() + 1);
                Ok(())
            }
        })
        .await
        .unwrap_err();

        assert!(error.to_string().contains("injected failure"));
        assert_eq!(inventory_bytes(&target.game), initial);
        assert_eq!(
            fs::read(target.game.join(BACKUP_DIR).join(MOD_INDEX)).unwrap(),
            b"older backup"
        );
    }

    #[test]
    fn failed_backup_rotation_rolls_back_live_mods_and_index() {
        let root = tempfile::tempdir().unwrap();
        let receiver = destination(root.path(), "Recipient");
        let game = &receiver.game;
        fs::write(game.join("mods/old.jar"), b"old mod").unwrap();
        fs::write(game.join(MOD_INDEX), b"{}").unwrap();
        fs::create_dir(game.join(BACKUP_DIR)).unwrap();
        fs::write(game.join(BACKUP_DIR).join(MOD_INDEX), b"older backup").unwrap();
        let initial = inventory_bytes(game);

        let transaction = tempfile::tempdir_in(game).unwrap();
        let staged = transaction.path().join("staged");
        fs::create_dir_all(staged.join("mods")).unwrap();
        fs::write(staged.join("mods/new.jar"), b"new mod").unwrap();
        fs::write(staged.join(MOD_INDEX), b"{ \"new\": true }").unwrap();
        let backup = game.join(BACKUP_DIR);
        let error = swap_content_with(game, transaction, true, |from, to| {
            if to == backup {
                assert!(game.join("mods/new.jar").is_file());
                assert!(!backup.exists());
                return Err(io::Error::other("injected backup publication failure"));
            }
            fs::rename(from, to)
        })
        .unwrap_err();
        assert!(format!("{error:#}").contains("injected backup publication failure"));
        assert_eq!(inventory_bytes(game), initial);
        assert_eq!(
            fs::read(game.join(BACKUP_DIR).join(MOD_INDEX)).unwrap(),
            b"older backup"
        );
    }

    #[tokio::test]
    async fn restore_preserves_an_absent_original_index() {
        let root = tempfile::tempdir().unwrap();
        let target = destination(root.path(), "Recipient");
        fs::write(target.game.join("mods/local.jar"), b"original").unwrap();
        let plan = ImportPlan {
            before: Inventory::read(&target.game).unwrap(),
            destination: target.clone(),
            source: "Sender".to_owned(),
            changes: vec![],
            missing_local: vec![],
            incoming: BTreeMap::from([("abc".to_owned(), fixture_mod("new", "new.jar"))]),
        };
        assert!(!has_backup(&target.game));
        apply_with(plan, progress(), |_, path| async move {
            Ok(fs::write(path, b"prepared download")?)
        })
        .await
        .unwrap();
        assert!(target.game.join(MOD_INDEX).is_file());
        assert!(target.game.join("mods/new.jar").is_file());
        assert!(has_backup(&target.game));

        restore_setup(&target.game).unwrap();
        assert!(!target.game.join(MOD_INDEX).exists());
        assert!(!target.game.join("mods/new.jar").exists());
        assert_eq!(
            fs::read(target.game.join("mods/local.jar")).unwrap(),
            b"original"
        );
        assert_eq!(
            fs::read(target.game.join("saves/world/level.dat")).unwrap(),
            b"save data"
        );
    }

    #[test]
    fn rejects_incompatible_loader_paths_and_embedded_secrets() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("shared.nebula-setup");
        for data in [
            r#"{"format":1,"game_version":"1.21.1","loader":"liteloader"}"#,
            r#"{"format":1,"game_version":"../bad","loader":"fabric"}"#,
            r#"{"format":1,"game_version":"1.21.1","loader":"fabric","mods":[{"filename":"../outside.jar"}]}"#,
            r#"{"format":1,"game_version":"1.21.1","loader":"fabric","accessToken":"secret"}"#,
        ] {
            fs::write(&path, data).unwrap();
            assert!(load_manifest(&path).is_err(), "{data}");
        }
        // Cross-version / cross-loader manifests validate cleanly.
        let forge_json = r#"{"format":1,"game_version":"1.20.1","loader":"forge","mods":[]}"#;
        fs::write(&path, forge_json).unwrap();
        assert!(load_manifest(&path).is_ok());
    }

    #[tokio::test]
    #[ignore = "downloads pinned Modrinth files into disposable profiles"]
    async fn real_setup_share_between_two_profiles() -> Result<()> {
        let root = tempfile::tempdir()?;
        let sender = destination(root.path(), "Sender");
        let receiver = destination(root.path(), "Recipient");
        let modrinth = client()?;
        // Iris 1.8.7 requires Sodium 0.6.9, while Recipient already has Sodium 0.6.1.
        let iris = get_release(&modrinth, "A99vfwJc").await?;
        let old_sodium = get_release(&modrinth, "r9o9ggVu").await?;
        for (setup, release) in [(&sender, &iris), (&receiver, &old_sodium)] {
            let file = release.file(Kind::Mod)?;
            file.download(&modrinth, &setup.game.join("mods").join(&file.filename))
                .await?;
            let index = BTreeMap::from([(
                &release.project_id,
                InstalledMod {
                    version: release.id.clone(),
                    filename: file.filename.clone(),
                },
            )]);
            write_atomic(&setup.game.join(MOD_INDEX), &serde_json::to_vec(&index)?)?;
        }
        fs::write(
            sender.game.join("mods/local-only.jar"),
            b"private jar bytes",
        )?;
        fs::write(sender.game.join("identity.key"), b"private key bytes")?;
        fs::create_dir(sender.game.join("game-files"))?;
        fs::write(
            sender.game.join("game-files/minecraft.jar"),
            b"Minecraft bytes",
        )?;
        let before_sender = inventory_bytes(&sender.game);
        let before_receiver = inventory_bytes(&receiver.game);
        let path = root.path().join("send.nebula-setup");
        assert_eq!(export_manifest(&sender, &path)?, 2);
        let json = fs::read_to_string(&path)?;
        for item in [
            "private jar bytes",
            "identity.key",
            "private key bytes",
            "saves",
            "level.dat",
            "game-files",
            "Minecraft bytes",
        ] {
            assert!(!json.contains(item));
        }

        let mut plan = plan_import(&path, receiver.clone(), progress()).await?;
        assert_eq!(plan.missing_local, ["local-only.jar"]);
        assert!(
            plan.changes
                .iter()
                .any(|change| change.starts_with("Add ") && change.contains("A99vfwJc"))
        );
        assert!(
            plan.changes
                .iter()
                .any(|change| change.starts_with("Replace ") && change.contains("26nVNc41"))
        );
        assert!(!has_backup(&receiver.game));
        assert_eq!(inventory_bytes(&receiver.game), before_receiver);

        // Sodium is first in project-ID order. Make the actual Iris checksum fail
        // once the real Sodium JAR has been downloaded and verified.
        plan.incoming
            .get_mut("YL57xq9U")
            .unwrap()
            .file
            .hashes
            .sha512 = "0".repeat(128);
        let (tx, rx) = watch::channel(Progress::phase("Testing"));
        let error = apply_import(plan, tx).await.unwrap_err();
        assert!(format!("{error:#}").contains("checksum failed"));
        assert_eq!(rx.borrow().done, 1);
        assert_eq!(inventory_bytes(&receiver.game), before_receiver);
        assert!(!has_backup(&receiver.game));

        let plan = plan_import(&path, receiver.clone(), progress()).await?;
        apply_import(plan, progress()).await?;
        let index = installed_index(&receiver.game)?;
        assert_eq!(index["AANobbMI"].version, "26nVNc41");
        assert_eq!(index["YL57xq9U"].version, "A99vfwJc");
        assert!(
            !receiver
                .game
                .join("mods")
                .join(old_sodium.file(Kind::Mod)?.filename.as_str())
                .exists()
        );
        assert!(!receiver.game.join("mods/local-only.jar").exists());
        assert_eq!(
            fs::read(receiver.game.join("saves/world/level.dat"))?,
            b"save data"
        );
        assert!(has_backup(&receiver.game));

        restore_setup(&receiver.game)?;
        assert_eq!(inventory_bytes(&receiver.game), before_receiver);
        assert_eq!(inventory_bytes(&sender.game), before_sender);
        eprintln!(
            "Exported Iris 1.8.7; applied its required Sodium 0.6.9 over 0.6.1; verified download failure, saves isolation, and restore."
        );
        Ok(())
    }

    #[tokio::test]
    async fn auto_sync_detects_missing_local_jar_and_fetches_valid_mod() -> Result<()> {
        let root = tempfile::tempdir()?;
        let receiver = destination(root.path(), "FriendNoMods");
        let manifest = SetupManifest {
            format: SETUP_FORMAT,
            name: "HostSetup".to_owned(),
            game_version: "1.21.1".to_owned(),
            loader: Some("fabric".to_owned()),
            mods: vec![SharedMod {
                project_id: String::new(),
                version_id: String::new(),
                name: "cool-mod.jar".to_owned(),
                filename: "cool-mod.jar".to_owned(),
            }],
            ram_mb: None,
            created: String::new(),
        };
        let bytes = serde_json::to_vec(&manifest)?;
        assert!(!mods_in_sync_with_bytes(&bytes, &receiver.game)?);

        let summary = auto_sync_bytes(
            &bytes,
            receiver.clone(),
            |_filename, dest| async move {
                use std::io::Write as _;
                let f = fs::File::create(&dest)?;
                let mut zip = zip::ZipWriter::new(f);
                zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())?;
                zip.write_all(br#"{"schemaVersion":1,"id":"coolmod"}"#)?;
                zip.finish()?;
                Ok(())
            },
            progress(),
        )
        .await?;
        assert_eq!(summary.local_mods, 1);
        assert!(summary.missing_local.is_empty());
        assert!(mods_in_sync_with_bytes(&bytes, &receiver.game)?);
        Ok(())
    }
}
