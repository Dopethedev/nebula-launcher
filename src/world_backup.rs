use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{self, Button, Color32, Margin, RichText};
use tokio::runtime::Runtime;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{primary_button, setup::preflight::human, theme};

const BACKUP_DIR_NAME: &str = "nebula-backups";
const MAX_RESTORE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_RESTORE_ENTRIES: usize = 50_000;

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub filename: String,
    pub created: SystemTime,
    pub size_bytes: u64,
}

pub enum BackupEvent {
    Created { world: String, filename: String },
    Restored { world: String, filename: String },
    Error(String),
}

enum TaskOutcome {
    Created { world: String, filename: String },
    Restored { world: String, filename: String },
}

#[derive(Default)]
pub struct WorldBackupManager {
    modal_world: Option<String>,
    confirm_restore: Option<PathBuf>,
    backups: Vec<BackupInfo>,
    counts: BTreeMap<String, usize>,
    counts_dir: Option<PathBuf>,
    counts_checked: Option<Instant>,
    task: Option<tokio::task::JoinHandle<Result<TaskOutcome>>>,
}

impl WorldBackupManager {
    pub fn is_busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn open(&mut self, game_dir: &Path, world: &str) {
        self.modal_world = Some(world.to_owned());
        self.confirm_restore = None;
        self.refresh_modal_list(game_dir);
    }

    pub fn count_for(&self, world: &str) -> usize {
        self.counts.get(world).copied().unwrap_or(0)
    }

    pub fn refresh_counts(&mut self, game_dir: Option<&Path>) {
        let root = game_dir.map(|dir| dir.join(BACKUP_DIR_NAME));
        if self.counts_dir == root
            && self
                .counts_checked
                .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        self.counts_dir = root.clone();
        self.counts_checked = Some(Instant::now());
        self.counts.clear();
        let Some(root) = root else {
            return;
        };
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !entry.path().is_dir() {
                continue;
            }
            let Ok(files) = fs::read_dir(entry.path()) else {
                continue;
            };
            let count = files
                .filter_map(Result::ok)
                .filter(|f| {
                    f.path().is_file()
                        && f.path()
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
                })
                .count();
            if count > 0 {
                self.counts.insert(name, count);
            }
        }
    }

    fn refresh_modal_list(&mut self, game_dir: &Path) {
        if let Some(world) = &self.modal_world {
            self.backups = list_backups(game_dir, world);
            self.counts.insert(world.clone(), self.backups.len());
            self.counts_checked = Some(Instant::now());
        } else {
            self.backups.clear();
        }
    }

    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        runtime: &Runtime,
        game_dir: Option<&Path>,
    ) -> Option<BackupEvent> {
        let handle = self.task.as_ref()?;
        if !handle.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(80));
            return None;
        }
        let handle = self.task.take()?;
        let outcome = match runtime.block_on(handle) {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(err)) => return Some(BackupEvent::Error(format!("{err:#}"))),
            Err(err) => return Some(BackupEvent::Error(format!("Backup task failed: {err}"))),
        };
        if let Some(dir) = game_dir {
            self.refresh_modal_list(dir);
            self.counts_checked = None;
            self.refresh_counts(Some(dir));
        }
        Some(match outcome {
            TaskOutcome::Created { world, filename } => BackupEvent::Created { world, filename },
            TaskOutcome::Restored { world, filename } => BackupEvent::Restored { world, filename },
        })
    }

    pub fn show_modal(
        &mut self,
        ctx: &egui::Context,
        runtime: &Runtime,
        game_dir: Option<&Path>,
        can_modify: bool,
    ) {
        let Some(world) = self.modal_world.clone() else {
            return;
        };
        let p = theme::palette(ctx);
        let mut open = true;
        let busy = self.is_busy();
        let mut create_now = false;
        let mut restore_path: Option<PathBuf> = None;
        let mut delete_path: Option<PathBuf> = None;
        let mut open_folder_path: Option<PathBuf> = None;

        egui::Window::new(format!("World Backups · {world}"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Save zip snapshots before opening a world to Co-op or updating mods.",
                    )
                    .color(p.muted)
                    .size(12.5),
                );
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    let create_btn = ui.add_enabled(
                        can_modify && !busy && game_dir.is_some(),
                        primary_button(if busy {
                            "Working…"
                        } else {
                            "Create backup now"
                        }),
                    );
                    if create_btn
                        .on_disabled_hover_text(
                            "Close Minecraft and wait for active tasks before backing up.",
                        )
                        .clicked()
                    {
                        create_now = true;
                    }
                    if let Some(dir) = game_dir
                        && let Ok(folder) = backups_root(dir, &world)
                        && ui.button("Open folder").clicked()
                    {
                        let _ = fs::create_dir_all(&folder);
                        open_folder_path = Some(folder);
                    }
                    if busy {
                        ui.spinner();
                    }
                });

                ui.add_space(6.0);
                if !can_modify {
                    ui.label(
                        RichText::new(
                            "Close Minecraft before creating or restoring a world backup.",
                        )
                        .color(p.warn)
                        .size(12.0),
                    );
                    ui.add_space(4.0);
                }

                ui.label(
                    RichText::new("Restoring replaces the live save folder cleanly.")
                        .color(p.muted)
                        .size(12.0),
                );
                ui.add_space(8.0);

                egui::Frame::new()
                    .fill(p.sidebar)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .corner_radius(10)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if self.backups.is_empty() {
                            ui.label(
                                RichText::new("No backups saved for this world yet.")
                                    .color(p.muted),
                            );
                        } else {
                            egui::ScrollArea::vertical()
                                .max_height(260.0)
                                .show(ui, |ui| {
                                    for item in &self.backups {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(theme::semibold(&item.filename));
                                                let when = chrono::DateTime::<chrono::Local>::from(
                                                    item.created,
                                                )
                                                .format("%b %e, %H:%M:%S");
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{when}  ·  {}",
                                                        human(item.size_bytes)
                                                    ))
                                                    .color(p.muted)
                                                    .size(11.5),
                                                );
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add_enabled(
                                                            !busy,
                                                            Button::new(
                                                                RichText::new("Delete")
                                                                    .color(Color32::WHITE),
                                                            )
                                                            .fill(p.error)
                                                            .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        delete_path = Some(item.path.clone());
                                                    }
                                                    let confirming = self.confirm_restore.as_ref()
                                                        == Some(&item.path);
                                                    let restore_label = if confirming {
                                                        "Confirm restore"
                                                    } else {
                                                        "Restore"
                                                    };
                                                    let restore_btn = if confirming {
                                                        Button::new(
                                                            RichText::new(restore_label)
                                                                .color(Color32::WHITE),
                                                        )
                                                        .fill(p.warn)
                                                        .small()
                                                    } else {
                                                        Button::new(restore_label).small()
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            can_modify && !busy,
                                                            restore_btn,
                                                        )
                                                        .clicked()
                                                    {
                                                        if confirming {
                                                            restore_path = Some(item.path.clone());
                                                            self.confirm_restore = None;
                                                        } else {
                                                            self.confirm_restore =
                                                                Some(item.path.clone());
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                        ui.add_space(6.0);
                                    }
                                });
                        }
                    });
            });

        if !open {
            self.modal_world = None;
            self.confirm_restore = None;
            return;
        }
        if let Some(folder) = open_folder_path {
            crate::open_folder(&folder);
        }
        if let Some(dir) = game_dir {
            if create_now && !busy && can_modify {
                let dir_owned = dir.to_path_buf();
                let world_owned = world.clone();
                self.task = Some(runtime.spawn_blocking(move || {
                    let info = create_backup(&dir_owned, &world_owned)?;
                    Ok(TaskOutcome::Created {
                        world: world_owned,
                        filename: info.filename,
                    })
                }));
            } else if let Some(path) = restore_path
                && !busy
                && can_modify
            {
                let dir_owned = dir.to_path_buf();
                let world_owned = world.clone();
                let filename = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("backup.zip")
                    .to_owned();
                self.task = Some(runtime.spawn_blocking(move || {
                    restore_backup(&dir_owned, &world_owned, &path)?;
                    Ok(TaskOutcome::Restored {
                        world: world_owned,
                        filename,
                    })
                }));
            } else if let Some(path) = delete_path
                && !busy
                && delete_backup(dir, &world, &path).is_ok()
            {
                if self.confirm_restore.as_ref() == Some(&path) {
                    self.confirm_restore = None;
                }
                self.refresh_modal_list(dir);
            }
        }
    }
}

pub fn valid_world_name(world: &str) -> bool {
    let mut components = Path::new(world).components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !world.contains(['/', '\\'])
}

pub fn backups_root(game_dir: &Path, world: &str) -> Result<PathBuf> {
    ensure!(valid_world_name(world), "Invalid Minecraft world name.");
    Ok(game_dir.join(BACKUP_DIR_NAME).join(world))
}

pub fn list_backups(game_dir: &Path, world: &str) -> Vec<BackupInfo> {
    let Ok(dir) = backups_root(game_dir, world) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<BackupInfo> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                return None;
            }
            let meta = entry.metadata().ok()?;
            let filename = entry.file_name().into_string().ok()?;
            Some(BackupInfo {
                path,
                filename,
                created: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                size_bytes: meta.len(),
            })
        })
        .collect();
    items.sort_unstable_by(|a, b| {
        b.created
            .cmp(&a.created)
            .then_with(|| b.filename.cmp(&a.filename))
    });
    items
}

pub fn create_backup(game_dir: &Path, world: &str) -> Result<BackupInfo> {
    create_backup_with_prefix(game_dir, world, "")
}

/// Automatically create rolling `auto-` backups of every valid world under
/// `game_dir/saves/` (keeping at most `keep_last` auto-backups per world)
/// before risky operations such as mod or modpack updates.
pub fn auto_backup_all_worlds(game_dir: &Path, keep_last: usize) -> usize {
    let saves = game_dir.join("saves");
    let Ok(entries) = fs::read_dir(saves) else {
        return 0;
    };
    let mut created = 0usize;
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_world_name(&name) || !entry.path().join("level.dat").is_file() {
            continue;
        }
        if create_backup_with_prefix(game_dir, &name, "auto-").is_ok() {
            created += 1;
            prune_auto_backups(game_dir, &name, keep_last);
        }
    }
    created
}

fn prune_auto_backups(game_dir: &Path, world: &str, keep_last: usize) {
    let mut autos: Vec<BackupInfo> = list_backups(game_dir, world)
        .into_iter()
        .filter(|b| b.filename.starts_with("auto-"))
        .collect();
    if autos.len() <= keep_last {
        return;
    }
    // `list_backups` returns newest first.
    for old in autos.drain(keep_last..) {
        let _ = fs::remove_file(old.path);
    }
}

fn create_backup_with_prefix(game_dir: &Path, world: &str, prefix: &str) -> Result<BackupInfo> {
    ensure!(valid_world_name(world), "Invalid Minecraft world name.");
    let world_dir = game_dir.join("saves").join(world);
    ensure!(
        world_dir.join("level.dat").is_file(),
        "World save '{}' has no level.dat.",
        world
    );

    let dest_dir = backups_root(game_dir, world)?;
    fs::create_dir_all(&dest_dir).context("Could not create backups directory.")?;

    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let mut filename = format!("{prefix}{stamp}.zip");
    let mut dest_path = dest_dir.join(&filename);
    let mut suffix = 1usize;
    while dest_path.exists() {
        filename = format!("{prefix}{stamp}-{suffix}.zip");
        dest_path = dest_dir.join(&filename);
        suffix += 1;
    }

    let temp = tempfile::NamedTempFile::new_in(&dest_dir)?;
    {
        let mut writer = ZipWriter::new(temp.as_file());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        write_dir_recursive(&world_dir, &world_dir, &mut writer, opts)?;
        writer.finish()?;
        temp.as_file().flush()?;
        temp.as_file().sync_all()?;
    }

    temp.persist_noclobber(&dest_path)
        .map_err(|err| err.error)
        .context("Could not save world backup zip.")?;
    let meta = fs::metadata(&dest_path)?;
    Ok(BackupInfo {
        path: dest_path,
        filename,
        created: meta.modified().unwrap_or_else(|_| SystemTime::now()),
        size_bytes: meta.len(),
    })
}

fn write_dir_recursive<W: Write + io::Seek>(
    base: &Path,
    dir: &Path,
    writer: &mut ZipWriter<W>,
    opts: SimpleFileOptions,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .context("World entry escaped world directory")?;
        let rel_str = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if rel_str.is_empty() {
            continue;
        }
        if file_type.is_dir() {
            writer.add_directory(format!("{rel_str}/"), opts)?;
            write_dir_recursive(base, &path, writer, opts)?;
        } else if file_type.is_file() {
            if rel.file_name().is_some_and(|n| n == "session.lock") {
                continue;
            }
            writer.start_file(rel_str, opts)?;
            let mut file = File::open(&path)?;
            io::copy(&mut file, writer)?;
        }
    }
    Ok(())
}

pub fn restore_backup(game_dir: &Path, world: &str, backup_path: &Path) -> Result<()> {
    ensure!(valid_world_name(world), "Invalid Minecraft world name.");
    let expected_parent = fs::canonicalize(backups_root(game_dir, world)?)
        .context("World backup directory does not exist.")?;
    let canonical_zip =
        fs::canonicalize(backup_path).context("Selected backup file no longer exists.")?;
    ensure!(
        canonical_zip.parent() == Some(expected_parent.as_path()) && canonical_zip.is_file(),
        "Backup file is outside this world's backup directory."
    );

    let saves_dir = game_dir.join("saves");
    fs::create_dir_all(&saves_dir).context("Could not access Minecraft saves folder.")?;

    let file = File::open(&canonical_zip)?;
    let mut archive = ZipArchive::new(file).context("Backup archive is corrupt.")?;
    ensure!(
        archive.len() <= MAX_RESTORE_ENTRIES,
        "Backup archive contains too many entries."
    );

    let staging = tempfile::Builder::new()
        .prefix(".nebula-restore-")
        .tempdir_in(&saves_dir)?;

    let mut total_unpacked: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        ensure!(!entry.is_symlink(), "Backup contains unsafe symlinks.");
        let entry_name = entry
            .name()
            .context("Backup archive contains invalid UTF-8 filenames.")?
            .into_owned();
        let rel = checked_zip_relative(&entry_name)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = staging.path().join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target)?;
        let mut limited = entry.take(MAX_RESTORE_BYTES - total_unpacked + 1);
        let copied = io::copy(&mut limited, &mut out)?;
        total_unpacked = total_unpacked.saturating_add(copied);
        ensure!(
            total_unpacked <= MAX_RESTORE_BYTES,
            "Backup exceeds the 2 GiB safety limit."
        );
    }

    let extracted_root = if staging.path().join("level.dat").is_file() {
        staging.path().to_path_buf()
    } else if staging.path().join(world).join("level.dat").is_file() {
        staging.path().join(world)
    } else {
        bail!("Backup archive does not contain a valid level.dat.");
    };

    let live_world = saves_dir.join(world);
    let rollback_dir = tempfile::Builder::new()
        .prefix(".nebula-prev-")
        .tempdir_in(&saves_dir)?;
    let rollback_world = rollback_dir.path().join("previous");
    let had_live = live_world.exists();
    if had_live {
        fs::rename(&live_world, &rollback_world)
            .context("Could not move existing world out of the way.")?;
    }
    if let Err(err) = fs::rename(&extracted_root, &live_world) {
        if had_live && rollback_world.exists() {
            let _ = fs::rename(&rollback_world, &live_world);
        }
        return Err(err).context("Could not move restored world into saves folder.");
    }
    Ok(())
}

pub fn delete_backup(game_dir: &Path, world: &str, backup_path: &Path) -> Result<()> {
    let expected_parent = fs::canonicalize(backups_root(game_dir, world)?)?;
    let canonical = fs::canonicalize(backup_path)?;
    ensure!(
        canonical.parent() == Some(expected_parent.as_path()) && canonical.is_file(),
        "Refusing to delete file outside world backups."
    );
    fs::remove_file(canonical)?;
    Ok(())
}

fn checked_zip_relative(name: &str) -> Result<PathBuf> {
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(PathBuf::new());
    }
    ensure!(
        !trimmed.starts_with('/') && !trimmed.contains('\\'),
        "Backup entry contains an unsafe path."
    );
    let mut clean = PathBuf::new();
    for part in Path::new(trimmed).components() {
        match part {
            Component::Normal(seg) => clean.push(seg),
            _ => bail!("Backup entry contains an invalid path component."),
        }
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_list_restore_and_delete_world_backup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let world_dir = dir.path().join("saves").join("Survival");
        fs::create_dir_all(world_dir.join("region"))?;
        fs::write(world_dir.join("level.dat"), b"original-level-dat")?;
        fs::write(world_dir.join("region/r.0.0.mca"), b"chunk-data-123")?;
        fs::write(world_dir.join("session.lock"), b"lock")?;

        let created = create_backup(dir.path(), "Survival")?;
        assert!(created.path.is_file());
        let listed = list_backups(dir.path(), "Survival");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].filename, created.filename);

        // Mutate the live world and remove a region file.
        fs::write(world_dir.join("level.dat"), b"corrupted")?;
        fs::remove_file(world_dir.join("region/r.0.0.mca"))?;

        restore_backup(dir.path(), "Survival", &created.path)?;
        assert_eq!(
            fs::read(world_dir.join("level.dat"))?,
            b"original-level-dat"
        );
        assert_eq!(
            fs::read(world_dir.join("region/r.0.0.mca"))?,
            b"chunk-data-123"
        );
        // session.lock is excluded from backups so live restores start cleanly.
        assert!(!world_dir.join("session.lock").exists());

        delete_backup(dir.path(), "Survival", &created.path)?;
        assert!(list_backups(dir.path(), "Survival").is_empty());
        Ok(())
    }

    #[test]
    fn restore_rejects_zip_slip_and_missing_level_dat() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let world_dir = dir.path().join("saves").join("Demo");
        fs::create_dir_all(&world_dir)?;
        fs::write(world_dir.join("level.dat"), b"keep-me")?;

        let backup_dir = backups_root(dir.path(), "Demo")?;
        fs::create_dir_all(&backup_dir)?;

        // Missing level.dat
        let no_level = backup_dir.join("no-level.zip");
        {
            let file = File::create(&no_level)?;
            let mut w = ZipWriter::new(file);
            w.start_file("readme.txt", SimpleFileOptions::default())?;
            w.write_all(b"hi")?;
            w.finish()?;
        }
        assert!(restore_backup(dir.path(), "Demo", &no_level).is_err());
        assert_eq!(fs::read(world_dir.join("level.dat"))?, b"keep-me");

        // Zip slip entry
        let slip = backup_dir.join("slip.zip");
        {
            let file = File::create(&slip)?;
            let mut w = ZipWriter::new(file);
            w.start_file("../escape.txt", SimpleFileOptions::default())?;
            w.write_all(b"evil")?;
            w.finish()?;
        }
        assert!(restore_backup(dir.path(), "Demo", &slip).is_err());
        assert!(!dir.path().join("saves/escape.txt").exists());
        Ok(())
    }

    #[test]
    fn auto_backup_all_worlds_creates_and_prunes_rolling_backups() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let world_dir = dir.path().join("saves/SMP");
        fs::create_dir_all(&world_dir)?;
        fs::write(world_dir.join("level.dat"), b"world-data")?;
        let manual = create_backup(dir.path(), "SMP")?;

        assert_eq!(auto_backup_all_worlds(dir.path(), 2), 1);
        assert_eq!(auto_backup_all_worlds(dir.path(), 2), 1);
        assert_eq!(auto_backup_all_worlds(dir.path(), 2), 1);

        let all = list_backups(dir.path(), "SMP");
        let auto_count = all
            .iter()
            .filter(|b| b.filename.starts_with("auto-"))
            .count();
        assert_eq!(auto_count, 2);
        assert!(all.iter().any(|b| b.filename == manual.filename));
        Ok(())
    }
}
