use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use eframe::egui::{self, Button, Context, ProgressBar, RichText, TextEdit, TextureHandle, Ui};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
    task::JoinHandle,
};

use crate::{
    content::{
        self, CacheStats, InstalledEntry, Kind, ModUpdate, ModrinthTarget, Pack, PackSource,
        PackUpdate, Project, SearchResults, setup_share as share,
    },
    primary_button,
    setup::{Progress, preflight::human},
    theme,
};

const FEATURED_PACKS: usize = 3;
const CARD_GAP: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardClick {
    None,
    Install,
    Details,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Mods,
    Modpacks,
    ResourcePacks,
    Shaders,
    DataPacks,
    Installed,
}

impl Tab {
    fn kind(self) -> Option<Kind> {
        match self {
            Self::Mods => Some(Kind::Mod),
            Self::Modpacks => Some(Kind::Pack),
            Self::ResourcePacks => Some(Kind::ResourcePack),
            Self::Shaders => Some(Kind::Shader),
            Self::DataPacks => Some(Kind::DataPack),
            Self::Installed => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Mods => "Mods",
            Self::Modpacks => "Modpacks",
            Self::ResourcePacks => "Resource packs",
            Self::Shaders => "Shaders",
            Self::DataPacks => "Data packs",
            Self::Installed => "Installed",
        }
    }
}

pub enum Action {
    SetupFabric,
    SelectPack(Option<String>),
}

enum Completion {
    Imported(String),
    LowEndPreset(String),
    SharePreview(Option<Box<share::ImportPlan>>),
    Shared(String),
    Pack(Box<Pack>),
    PackUpdated(Box<Pack>),
}

struct Install {
    task: JoinHandle<Result<Completion>>,
    progress: watch::Receiver<Progress>,
}

struct ArtworkDownload {
    task: JoinHandle<Result<()>>,
    images: mpsc::UnboundedReceiver<(String, image::RgbaImage)>,
}

#[derive(Default)]
struct Catalog {
    query: String,
    submitted: String,
    target: ModrinthTarget,
    last_edit: Option<std::time::Instant>,
    results: Option<SearchResults>,
    error: Option<String>,
    task: Option<JoinHandle<Result<SearchResults>>>,
    offset: usize,
    artwork: HashMap<String, TextureHandle>,
    artwork_download: Option<ArtworkDownload>,
    details_request: Option<(Project, Kind)>,
}

impl Catalog {
    fn request(
        &mut self,
        runtime: &Runtime,
        kind: Kind,
        target: &ModrinthTarget,
        offset: usize,
        limit: usize,
    ) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(download) = self.artwork_download.take() {
            download.task.abort();
        }
        self.artwork.clear();
        if offset == 0 {
            self.submitted = self.query.trim().to_owned();
        }
        self.target = target.clone();
        self.last_edit = None;
        self.error = None;
        self.offset = offset;
        self.results = None;
        let query = self.submitted.clone();
        let target_owned = target.clone();
        self.task = Some(runtime.spawn(async move {
            content::search_for(kind, &target_owned, query, offset, limit).await
        }));
    }

    fn load_if_needed(
        &mut self,
        runtime: &Runtime,
        kind: Kind,
        target: &ModrinthTarget,
        limit: usize,
    ) {
        let target_changed = self.target != *target;
        if target_changed || (self.results.is_none() && self.error.is_none() && self.task.is_none())
        {
            self.request(runtime, kind, target, 0, limit);
        }
    }

    fn poll(&mut self, ctx: &Context, runtime: &Runtime) {
        if let Some(task) = &self.task {
            if !task.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
                return;
            }
            let task = self.task.take().expect("running catalog search");
            match runtime
                .block_on(task)
                .context("Modrinth search stopped.")
                .and_then(|result| result)
            {
                Ok(results) => {
                    self.start_artwork(ctx, runtime, &results);
                    self.results = Some(results);
                }
                Err(error) => self.error = Some(format!("{error:#}")),
            }
            ctx.request_repaint();
        }
        if let Some(download) = &mut self.artwork_download {
            while let Ok((url, image)) = download.images.try_recv() {
                let size = [image.width() as usize, image.height() as usize];
                let texture = ctx.load_texture(
                    &url,
                    egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                    egui::TextureOptions::LINEAR,
                );
                self.artwork.insert(url, texture);
            }
            if download.images.is_closed() && download.images.is_empty() {
                self.artwork_download = None;
            }
        }
    }

    fn start_artwork(&mut self, ctx: &Context, runtime: &Runtime, results: &SearchResults) {
        let mut seen = HashSet::new();
        let urls: Vec<_> = results
            .hits
            .iter()
            .flat_map(|project| [project.icon_url.as_deref(), project.preview_url()])
            .flatten()
            .filter(|url| !url.is_empty() && seen.insert(*url))
            .map(str::to_owned)
            .collect();
        if urls.is_empty() {
            return;
        }
        let (report, images) = mpsc::unbounded_channel();
        let ctx = ctx.clone();
        let task = runtime.spawn(content::load_project_artwork(urls, move |url, image| {
            if report.send((url, image)).is_ok() {
                ctx.request_repaint();
            }
        }));
        self.artwork_download = Some(ArtworkDownload { task, images });
    }
}

pub struct ModsPage {
    root: Option<PathBuf>,
    tab: Tab,
    target: ModrinthTarget,
    mods: Catalog,
    modpacks: Catalog,
    resourcepacks: Catalog,
    shaders: Catalog,
    datapacks: Catalog,
    featured: Catalog,
    packs: Vec<Pack>,
    pack_all_versions: bool,
    pack_updates: Vec<PackUpdate>,
    pack_update_check_task: Option<JoinHandle<Result<Vec<PackUpdate>>>>,
    pack_update_status: Option<String>,
    mods_list: Vec<InstalledEntry>,
    mod_locks: std::collections::BTreeSet<String>,
    resource_packs_list: Vec<InstalledEntry>,
    shaders_list: Vec<InstalledEntry>,
    worlds_list: Vec<String>,
    selected_world: Option<String>,
    datapacks_list: Vec<InstalledEntry>,
    mod_updates: Vec<ModUpdate>,
    selected_updates: std::collections::BTreeSet<String>,
    expanded_changelogs: std::collections::BTreeSet<String>,
    update_check_task: Option<(PathBuf, JoinHandle<Result<Vec<ModUpdate>>>)>,
    update_status: Option<String>,
    cache_stats: CacheStats,
    viewed_game: Option<PathBuf>,
    install: Option<Install>,
    picker: Option<(Kind, Option<PathBuf>, JoinHandle<Option<PathBuf>>)>,
    details_for: Option<String>,
    details_data: Option<content::ProjectDetails>,
    details_error: Option<String>,
    details_task: Option<JoinHandle<Result<content::ProjectDetails>>>,
    details_shots: Vec<TextureHandle>,
    shots_task: Option<JoinHandle<Result<()>>>,
    shots_rx: Option<mpsc::UnboundedReceiver<(String, image::RgbaImage)>>,
    versions: Vec<String>,
    versions_task: Option<JoinHandle<Result<Vec<String>>>>,
    share_msg: Option<String>,
    share_export_task: Option<JoinHandle<Result<Option<String>>>>,
    pending_import: Option<Box<share::ImportPlan>>,
    last_installed_pack: Option<(String, String)>,
    pending_low_end_enable: bool,
}

impl ModsPage {
    pub fn new(root: Option<PathBuf>) -> Self {
        let packs = root
            .as_deref()
            .map(content::installed_packs)
            .unwrap_or_default();
        Self {
            root,
            tab: Tab::default(),
            target: ModrinthTarget::default(),
            mods: Catalog::default(),
            modpacks: Catalog::default(),
            resourcepacks: Catalog::default(),
            shaders: Catalog::default(),
            datapacks: Catalog::default(),
            featured: Catalog::default(),
            packs,
            pack_all_versions: true,
            pack_updates: Vec::new(),
            pack_update_check_task: None,
            pack_update_status: None,
            mods_list: Vec::new(),
            mod_locks: std::collections::BTreeSet::new(),
            resource_packs_list: Vec::new(),
            shaders_list: Vec::new(),
            worlds_list: Vec::new(),
            selected_world: None,
            datapacks_list: Vec::new(),
            mod_updates: Vec::new(),
            selected_updates: std::collections::BTreeSet::new(),
            expanded_changelogs: std::collections::BTreeSet::new(),
            update_check_task: None,
            update_status: None,
            cache_stats: CacheStats::default(),
            viewed_game: None,
            install: None,
            picker: None,
            details_for: None,
            details_data: None,
            details_error: None,
            details_task: None,
            details_shots: Vec::new(),
            shots_task: None,
            shots_rx: None,
            versions: Vec::new(),
            versions_task: None,
            share_msg: None,
            share_export_task: None,
            pending_import: None,
            last_installed_pack: None,
            pending_low_end_enable: false,
        }
    }

    pub fn pack(&self, id: Option<&str>) -> Option<&Pack> {
        self.packs.iter().find(|pack| Some(pack.id.as_str()) == id)
    }

    pub fn packs(&self) -> &[Pack] {
        &self.packs
    }

    pub fn open_installed(&mut self) {
        self.tab = Tab::Installed;
    }

    pub fn open_deep_link(&mut self, kind: Kind, query: String, runtime: &Runtime) {
        self.tab = match kind {
            Kind::Mod => Tab::Mods,
            Kind::Pack => Tab::Modpacks,
            Kind::ResourcePack => Tab::ResourcePacks,
            Kind::Shader => Tab::Shaders,
            Kind::DataPack => Tab::DataPacks,
        };
        let target = self.target.clone();
        let catalog = match kind {
            Kind::Mod => &mut self.mods,
            Kind::Pack => &mut self.modpacks,
            Kind::ResourcePack => &mut self.resourcepacks,
            Kind::Shader => &mut self.shaders,
            Kind::DataPack => &mut self.datapacks,
        };
        catalog.query = query;
        catalog.offset = 0;
        catalog.request(runtime, kind, &target, 0, content::PAGE_SIZE);
    }

    pub fn start_share_preview_bytes(
        &mut self,
        runtime: &Runtime,
        bytes: Vec<u8>,
        destination: share::Destination,
    ) {
        self.tab = Tab::Installed;
        self.share_msg = None;
        self.start(runtime, move |progress| async move {
            let plan = share::plan_import_bytes(&bytes, destination, progress)
                .await
                .context("Could not preview shared mods.")?;
            Ok(Completion::SharePreview(Some(Box::new(plan))))
        });
    }

    pub fn is_busy(&self) -> bool {
        self.install.is_some() || self.picker.is_some() || self.share_export_task.is_some()
    }

    pub fn progress(&self) -> Option<Progress> {
        self.install
            .as_ref()
            .map(|install| *install.progress.borrow())
    }

    pub fn show_featured(&mut self, ui: &mut Ui, runtime: &Runtime, enabled: bool) -> bool {
        let p = theme::palette(ui.ctx());
        let default_target = ModrinthTarget::default();
        self.featured
            .load_if_needed(runtime, Kind::Pack, &default_target, FEATURED_PACKS);
        let Some(results) = &self.featured.results else {
            return false;
        };
        if results.hits.is_empty() {
            return false;
        }

        ui.add_space(14.0);
        let mut browse = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading("Discover modpacks", 20.0).color(p.text));
            browse = ui.button("Browse modpacks").clicked();
        });
        ui.add_space(5.0);

        let can_install = enabled && !self.is_busy() && self.root.is_some();
        let columns = card_columns(ui.available_width());
        let featured = &results.hits[..columns.min(results.hits.len())];
        match self
            .featured
            .show_cards(ui, featured, Kind::Pack, can_install)
        {
            Some((project, CardClick::Install)) => {
                self.start_pack(runtime, PackSource::Catalog(project));
                browse = true;
            }
            Some((project, CardClick::Details)) => {
                self.open_details(runtime, &project, Kind::Pack, &default_target)
            }
            _ => {}
        }
        if browse {
            self.tab = Tab::Modpacks;
        }
        browse
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        game: Option<&Path>,
        target: &ModrinthTarget,
        target_label: &str,
        active: Option<&str>,
        destination: Option<&share::Destination>,
        enabled: bool,
    ) -> Option<Action> {
        self.target = target.clone();
        let p = theme::palette(ui.ctx());
        self.show_details_window(ui.ctx());
        let can_install = enabled && !self.is_busy() && self.root.is_some();
        let mut action = None;
        // Sleek pixel-crisp segmented tab bar (keeps mods immediately above the fold).
        ui.horizontal_wrapped(|ui| {
            let tr = p.widget_radius();
            for tab in [
                Tab::Mods,
                Tab::Modpacks,
                Tab::ResourcePacks,
                Tab::Shaders,
                Tab::DataPacks,
                Tab::Installed,
            ] {
                let selected = self.tab == tab;
                let btn = Button::new(RichText::new(tab.label()).size(12.5).color(if selected {
                    egui::Color32::WHITE
                } else {
                    p.muted
                }))
                .fill(if selected {
                    p.accent
                } else {
                    egui::Color32::TRANSPARENT
                })
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if selected {
                        p.border_glow.gamma_multiply(0.7)
                    } else {
                        p.subtle_border()
                    },
                ))
                .corner_radius(tr);
                if ui.add(btn).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(6.0);
        if self.tab == Tab::Installed {
            self.share_setup_ui(ui, runtime, destination, enabled && !self.is_busy());
            ui.add_space(6.0);
        }
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            match self.tab {
                Tab::Mods => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::semibold(format!("Target: {target_label}")));
                        theme::badge_pill(
                            ui,
                            &format!("{} · {}", target.mc_version, target.loader.label()),
                            p.accent_icon,
                        );
                    });
                    if game.is_none() || !target.loader.is_modded() {
                        ui.label(
                            RichText::new(
                                "Select a modded instance (Fabric, Quilt, Forge, NeoForge) or set up Fabric to install individual mods.",
                            )
                            .color(p.muted),
                        );
                        if game.is_none()
                            && ui
                                .add_enabled(can_install, primary_button("Set up Fabric"))
                                .clicked()
                        {
                            action = Some(Action::SetupFabric);
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(can_install, Button::new("Add local .jar"))
                                .clicked()
                            {
                                self.pick(runtime, Kind::Mod, game.map(Path::to_owned));
                            }
                            if ui
                                .add_enabled(can_install, primary_button("Low-End preset"))
                                .on_hover_text(
                                    "Installs Fabric API + performance mods (skipping any unavailable for this loader), tunes options.txt, and enables low-end G1GC flags.",
                                )
                                .clicked()
                                && let Some(game_dir) = game
                            {
                                let target_owned = target.clone();
                                let game_owned = game_dir.to_owned();
                                self.start(runtime, move |report| async move {
                                    content::install_low_end_preset_for(
                                        target_owned,
                                        game_owned,
                                        report,
                                    )
                                    .await
                                    .map(Completion::LowEndPreset)
                                });
                            }
                            ui.label(
                                RichText::new("Supported: Fabric .jar")
                                    .small()
                                    .color(p.muted),
                            );
                        });
                    }
                }
                Tab::Modpacks => {
                    ui.label(theme::semibold(
                        "Each modpack gets its own isolated mods, settings, and worlds",
                    ));
                    ui.label(
                        RichText::new(
                            "Browse Modrinth modpacks across all Minecraft versions & loaders, or import a .mrpack.",
                        )
                        .color(p.muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(can_install, Button::new("Import .mrpack"))
                            .clicked()
                        {
                            self.pick(runtime, Kind::Pack, None);
                        }
                        ui.checkbox(&mut self.pack_all_versions, "All Minecraft versions");
                        ui.label(
                            RichText::new("Loaders: Vanilla, Fabric, Quilt, Forge, NeoForge")
                                .small()
                                .color(p.muted),
                        );
                    });
                }
                Tab::ResourcePacks => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::semibold(format!(
                            "Resource Packs for {target_label}"
                        )));
                        theme::badge_pill(ui, &target.mc_version, p.accent_icon);
                    });
                    ui.label(
                        RichText::new(
                            "Installed directly into the selected setup's resourcepacks folder.",
                        )
                        .color(p.muted),
                    );
                    if game.is_none() {
                        ui.label(
                            RichText::new("Install Minecraft first to add resource packs.")
                                .color(p.muted),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(can_install, Button::new("Add local .zip"))
                                .clicked()
                            {
                                self.pick(runtime, Kind::ResourcePack, game.map(Path::to_owned));
                            }
                            ui.label(
                                RichText::new("Supported: .zip resource pack")
                                    .small()
                                    .color(p.muted),
                            );
                        });
                    }
                }
                Tab::Shaders => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::semibold(format!("Shader Packs for {target_label}")));
                        theme::badge_pill(ui, &target.mc_version, p.accent_icon);
                    });
                    ui.label(
                        RichText::new(
                            "Installed into shaderpacks (requires Iris or Oculus mod in your setup).",
                        )
                        .color(p.muted),
                    );
                    if game.is_none() {
                        ui.label(
                            RichText::new("Install Minecraft first to add shader packs.")
                                .color(p.muted),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(can_install, Button::new("Add local .zip"))
                                .clicked()
                            {
                                self.pick(runtime, Kind::Shader, game.map(Path::to_owned));
                            }
                            ui.label(
                                RichText::new("Supported: .zip shader pack")
                                    .small()
                                    .color(p.muted),
                            );
                        });
                    }
                }
                Tab::DataPacks => {
                    if self.viewed_game.as_deref() != game {
                        self.refresh_mods(game);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::semibold(format!("Data Packs for {target_label}")));
                        theme::badge_pill(ui, &target.mc_version, p.accent_icon);
                    });
                    ui.label(
                        RichText::new(
                            "Installed directly into the selected world's saves/<world>/datapacks folder.",
                        )
                        .color(p.muted),
                    );
                    if game.is_none() {
                        ui.label(
                            RichText::new("Install Minecraft first to add data packs.")
                                .color(p.muted),
                        );
                    } else if self.worlds_list.is_empty() {
                        ui.label(
                            RichText::new(
                                "Create a single-player world in Minecraft first, then pick it here to install data packs.",
                            )
                            .color(p.muted),
                        );
                    } else {
                        let before_world = self.selected_world.clone();
                        ui.horizontal_wrapped(|ui| {
                            ui.label("World:");
                            let selected_label =
                                self.selected_world.as_deref().unwrap_or("Select a world");
                            egui::ComboBox::from_id_salt("mods_datapack_world_picker")
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for world in &self.worlds_list {
                                        ui.selectable_value(
                                            &mut self.selected_world,
                                            Some(world.clone()),
                                            world,
                                        );
                                    }
                                });
                            if ui
                                .add_enabled(
                                    can_install && self.selected_world.is_some(),
                                    Button::new("Add local .zip"),
                                )
                                .clicked()
                            {
                                self.pick(runtime, Kind::DataPack, self.selected_world_dir(game));
                            }
                            if let Some(world_dir) = self.selected_world_dir(game)
                                && ui.button("Open folder").clicked()
                            {
                                let dp_dir = world_dir.join("datapacks");
                                let _ = std::fs::create_dir_all(&dp_dir);
                                crate::launcher::open_folder(&dp_dir);
                            }
                        });
                        if self.selected_world != before_world {
                            self.refresh_datapacks(game);
                        }
                    }
                }
                Tab::Installed => {
                    ui.label(theme::semibold("Installed content"));
                    ui.horizontal_wrapped(|ui| {
                        if active.is_some()
                            && ui
                                .add_enabled(can_install, Button::new("Use main installation"))
                                .clicked()
                        {
                            action = Some(Action::SelectPack(None));
                        }
                        if ui
                            .add_enabled(game.is_some(), Button::new("Open game folder"))
                            .clicked()
                            && let Some(game) = game
                        {
                            crate::launcher::open_folder(game);
                        }
                    });
                }
            }
            if let Some(progress) = self.progress() {
                if progress.total == 0 {
                    ui.label(RichText::new(progress.label).color(p.accent_icon));
                } else {
                    ui.add(
                        ProgressBar::new(progress.done as f32 / progress.total as f32).text(
                            format!(
                                "{} · {} / {}",
                                progress.label, progress.done, progress.total
                            ),
                        ),
                    );
                }
            }
        });

        if let Some(kind) = self.tab.kind() {
            let pack_target = if kind == Kind::Pack && self.pack_all_versions {
                ModrinthTarget {
                    mc_version: String::new(),
                    loader: target.loader,
                }
            } else {
                target.clone()
            };
            let install_project = match kind {
                Kind::Mod => self.mods.show(
                    ui,
                    runtime,
                    kind,
                    target,
                    can_install && game.is_some() && target.loader.is_modded(),
                ),
                Kind::Pack => self
                    .modpacks
                    .show(ui, runtime, kind, &pack_target, can_install),
                Kind::ResourcePack => self.resourcepacks.show(
                    ui,
                    runtime,
                    kind,
                    target,
                    can_install && game.is_some(),
                ),
                Kind::Shader => {
                    self.shaders
                        .show(ui, runtime, kind, target, can_install && game.is_some())
                }
                Kind::DataPack => self.datapacks.show(
                    ui,
                    runtime,
                    kind,
                    target,
                    can_install && self.selected_world_dir(game).is_some(),
                ),
            };
            if let Some(project) = install_project {
                match kind {
                    Kind::Mod | Kind::ResourcePack | Kind::Shader => {
                        let Some(game) = game.map(Path::to_owned) else {
                            return action;
                        };
                        let target_owned = target.clone();
                        self.start(runtime, move |report| async move {
                            content::install_content_for(project, kind, target_owned, game, report)
                                .await
                                .map(Completion::Imported)
                        });
                    }
                    Kind::DataPack => {
                        let Some(world_dir) = self.selected_world_dir(game) else {
                            return action;
                        };
                        let target_owned = target.clone();
                        self.start(runtime, move |report| async move {
                            content::install_content_for(
                                project,
                                Kind::DataPack,
                                target_owned,
                                world_dir,
                                report,
                            )
                            .await
                            .map(Completion::Imported)
                        });
                    }
                    Kind::Pack => {
                        let preferred =
                            (!self.pack_all_versions).then(|| target.mc_version.clone());
                        self.start_pack_for(runtime, PackSource::Catalog(project), preferred);
                    }
                }
            }
        } else {
            if !self.packs.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    let checking_packs = self.pack_update_check_task.is_some();
                    if ui
                        .add_enabled(
                            can_install && !checking_packs && !self.is_busy(),
                            Button::new(if checking_packs {
                                "Checking modpacks…"
                            } else {
                                "Check modpack updates"
                            }),
                        )
                        .clicked()
                    {
                        let packs = self.packs.clone();
                        self.pack_update_status =
                            Some("Checking Modrinth for modpack updates…".to_owned());
                        self.pack_update_check_task =
                            Some(runtime.spawn(content::check_pack_updates(packs)));
                    }
                    if let Some(status) = &self.pack_update_status {
                        ui.label(RichText::new(status).color(p.accent_icon).size(12.0));
                    }
                });
                ui.add_space(6.0);
            }
            if self.packs.is_empty() {
                ui.label(
                    RichText::new("Browse or import a modpack to add it here.").color(p.muted),
                );
            }
            let mut export_pack: Option<Pack> = None;
            let mut update_pack: Option<(Pack, PackUpdate)> = None;
            for pack in &self.packs {
                let pack_upd = self
                    .pack_updates
                    .iter()
                    .find(|u| u.pack_id == pack.id)
                    .cloned();
                theme::glass_card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::heading(&pack.name, 18.0));
                        if let Some(upd) = &pack_upd {
                            theme::badge_pill(
                                ui,
                                &format!("Update -> {}", upd.new_release),
                                p.online,
                            );
                        }
                    });
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  Minecraft {}  ·  {}",
                            pack.release,
                            pack.mc_version,
                            pack.loader_display()
                        ))
                        .color(p.muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let selected = Some(pack.id.as_str()) == active;
                        let label = if selected {
                            "Selected for Play"
                        } else {
                            "Select for Play"
                        };
                        if ui
                            .add_enabled(can_install && !selected, primary_button(label))
                            .clicked()
                        {
                            action = Some(Action::SelectPack(Some(pack.id.clone())));
                        }
                        if let Some(upd) = pack_upd
                            && ui
                                .add_enabled(
                                    can_install && !self.is_busy(),
                                    primary_button(&format!("Update to {}", upd.new_release)),
                                )
                                .clicked()
                        {
                            update_pack = Some((pack.clone(), upd));
                        }
                        if ui
                            .add_enabled(
                                can_install && !self.is_busy(),
                                Button::new("Export .mrpack…"),
                            )
                            .clicked()
                        {
                            export_pack = Some(pack.clone());
                        }
                    });
                });
            }
            if let Some(pack) = export_pack {
                self.start_export_mrpack(runtime, pack);
            }
            if let Some((pack, upd)) = update_pack
                && let Some(root) = self.root.clone()
            {
                self.pack_updates.retain(|u| u.pack_id != pack.id);
                let backup_dir = pack.game_dir();
                self.start(runtime, move |report| async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::world_backup::auto_backup_all_worlds(&backup_dir, 5)
                    })
                    .await;
                    content::update_installed_pack(root, pack, upd.new_version_id, report)
                        .await
                        .map(|updated| Completion::PackUpdated(Box::new(updated)))
                });
            }
            if self.viewed_game.as_deref() != game {
                self.refresh_mods(game);
            }
            ui.add_space(13.0);
            let mut reload_list = false;
            let mut single_update: Option<ModUpdate> = None;
            let mut run_all_updates = false;
            let mut run_check_updates = false;
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::semibold("Installed mods in active setup"));
                    ui.label(RichText::new(format!("({})", self.mods_list.len())).color(p.muted));
                    let checking = self.update_check_task.is_some();
                    if ui
                        .add_enabled(
                            game.is_some()
                                && !checking
                                && can_install
                                && !self.mods_list.is_empty(),
                            Button::new(if checking {
                                "Checking…"
                            } else {
                                "Check updates"
                            }),
                        )
                        .clicked()
                    {
                        run_check_updates = true;
                    }
                    let selected_count = self
                        .mod_updates
                        .iter()
                        .filter(|u| {
                            !self.mod_locks.contains(&u.current_filename)
                                && self.selected_updates.contains(&u.current_filename)
                        })
                        .count();
                    if selected_count > 0
                        && ui
                            .add_enabled(
                                game.is_some() && can_install,
                                primary_button(&format!("Update selected ({selected_count})")),
                            )
                            .on_hover_text(
                                "Auto-backs up worlds first and updates only checked, unlocked mods.",
                            )
                            .clicked()
                    {
                        run_all_updates = true;
                    }
                    if ui
                        .add_enabled(game.is_some(), Button::new("Refresh"))
                        .clicked()
                    {
                        reload_list = true;
                    }
                    if ui
                        .add_enabled(game.is_some(), Button::new("Open folder"))
                        .clicked()
                        && let Some(game) = game
                    {
                        crate::launcher::open_folder(&game.join("mods"));
                    }
                });
                if let Some(status) = &self.update_status {
                    ui.label(RichText::new(status).color(p.accent_icon).size(12.0));
                }
                if self.mods_list.is_empty() {
                    ui.label(RichText::new("Installed mods will appear here.").color(p.muted));
                }
                for entry in &self.mods_list {
                    let is_locked = self.mod_locks.contains(&entry.filename);
                    let update = self
                        .mod_updates
                        .iter()
                        .find(|u| u.current_filename == entry.filename)
                        .cloned();
                    let changelog_open = self.expanded_changelogs.contains(&entry.filename);
                    ui.horizontal_wrapped(|ui| {
                        if update.is_some() {
                            let mut checked =
                                !is_locked && self.selected_updates.contains(&entry.filename);
                            if ui
                                .add_enabled(!is_locked, egui::Checkbox::without_text(&mut checked))
                                .on_hover_text("Include this mod in Update selected")
                                .changed()
                            {
                                if checked {
                                    self.selected_updates.insert(entry.filename.clone());
                                } else {
                                    self.selected_updates.remove(&entry.filename);
                                }
                            }
                        }
                        theme::badge_pill(
                            ui,
                            if entry.enabled { "ON" } else { "OFF" },
                            if entry.enabled { p.online } else { p.muted },
                        );
                        if is_locked {
                            theme::badge_pill(ui, "LOCKED", p.warn);
                        }
                        ui.label(RichText::new(&entry.filename).color(if entry.enabled {
                            p.text
                        } else {
                            p.muted
                        }));
                        if let Some(upd) = &update {
                            theme::badge_pill(
                                ui,
                                &format!("-> {}", upd.new_version_number),
                                if is_locked { p.muted } else { p.online },
                            );
                            if upd.changelog.is_some()
                                && ui
                                    .small_button(if changelog_open {
                                        "Hide notes"
                                    } else {
                                        "Notes"
                                    })
                                    .clicked()
                            {
                                if changelog_open {
                                    self.expanded_changelogs.remove(&entry.filename);
                                } else {
                                    self.expanded_changelogs.insert(entry.filename.clone());
                                }
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(game_dir) = game {
                                if ui
                                    .add_enabled(
                                        can_install && !is_locked,
                                        Button::new("Remove").small(),
                                    )
                                    .on_disabled_hover_text("Unlock this mod before removing.")
                                    .clicked()
                                {
                                    match content::remove_installed_file(
                                        game_dir,
                                        Kind::Mod,
                                        &entry.filename,
                                    ) {
                                        Ok(()) => {
                                            self.mod_updates
                                                .retain(|u| u.current_filename != entry.filename);
                                            self.update_status =
                                                Some(format!("Removed {}.", entry.filename));
                                            reload_list = true;
                                        }
                                        Err(err) => {
                                            self.update_status = Some(format!("{err:#}"));
                                        }
                                    }
                                }
                                let lock_label = if is_locked { "Unlock" } else { "Lock" };
                                if ui
                                    .add(Button::new(lock_label).small())
                                    .on_hover_text(if is_locked {
                                        "Allow bulk updates and removal for this mod."
                                    } else {
                                        "Pin this mod version so Update all skips it."
                                    })
                                    .clicked()
                                {
                                    match content::toggle_mod_lock(game_dir, &entry.filename) {
                                        Ok(now_locked) => {
                                            if now_locked {
                                                self.mod_locks.insert(entry.filename.clone());
                                            } else {
                                                self.mod_locks.remove(&entry.filename);
                                            }
                                            self.update_status = Some(format!(
                                                "{} {}.",
                                                if now_locked { "Locked" } else { "Unlocked" },
                                                entry.filename
                                            ));
                                        }
                                        Err(err) => {
                                            self.update_status = Some(format!("{err:#}"));
                                        }
                                    }
                                }
                                let toggle_label = if entry.enabled { "Disable" } else { "Enable" };
                                if ui
                                    .add_enabled(can_install, Button::new(toggle_label).small())
                                    .clicked()
                                {
                                    match content::toggle_installed_file(
                                        game_dir,
                                        Kind::Mod,
                                        &entry.filename,
                                    ) {
                                        Ok(renamed) => {
                                            self.mod_updates.retain(|u| {
                                                u.current_filename != entry.filename
                                                    && u.current_filename != renamed
                                            });
                                            self.update_status = Some(format!(
                                                "{} {}.",
                                                if entry.enabled { "Disabled" } else { "Enabled" },
                                                renamed
                                            ));
                                            reload_list = true;
                                        }
                                        Err(err) => {
                                            self.update_status = Some(format!("{err:#}"));
                                        }
                                    }
                                }
                                if let Some(upd) = update
                                    && ui
                                        .add_enabled(
                                            can_install && !is_locked,
                                            Button::new("Update").small(),
                                        )
                                        .on_disabled_hover_text("Unlock this mod before updating.")
                                        .clicked()
                                {
                                    single_update = Some(upd);
                                }
                            }
                        });
                    });
                    if changelog_open
                        && let Some(upd) = self
                            .mod_updates
                            .iter()
                            .find(|u| u.current_filename == entry.filename)
                        && let Some(notes) = &upd.changelog
                    {
                        egui::Frame::new()
                            .fill(p.panel)
                            .stroke(egui::Stroke::new(1.0_f32, p.border))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                let preview: String = notes.chars().take(600).collect();
                                let suffix = if notes.chars().count() > 600 {
                                    "…"
                                } else {
                                    ""
                                };
                                ui.label(
                                    RichText::new(format!("{preview}{suffix}"))
                                        .small()
                                        .color(p.muted),
                                );
                            });
                    }
                }
            });

            if run_check_updates && let Some(game_dir) = game.map(Path::to_owned) {
                let target_owned = target.clone();
                let check_game = game_dir.clone();
                self.update_status = Some("Checking Modrinth for updates…".to_owned());
                self.update_check_task = Some((
                    check_game,
                    runtime.spawn(content::check_mod_updates(game_dir, target_owned)),
                ));
            }
            if let Some(upd) = single_update
                && let Some(game_dir) = game.map(Path::to_owned)
            {
                self.mod_updates
                    .retain(|u| u.current_filename != upd.current_filename);
                self.start(runtime, move |report| async move {
                    content::apply_mod_updates(game_dir, vec![upd], report)
                        .await
                        .map(Completion::Imported)
                });
            } else if run_all_updates
                && !self.mod_updates.is_empty()
                && let Some(game_dir) = game.map(Path::to_owned)
            {
                let locks = self.mod_locks.clone();
                let selected = self.selected_updates.clone();
                let mut updates = Vec::new();
                let mut kept = Vec::new();
                for upd in std::mem::take(&mut self.mod_updates) {
                    if !locks.contains(&upd.current_filename)
                        && selected.contains(&upd.current_filename)
                    {
                        self.selected_updates.remove(&upd.current_filename);
                        updates.push(upd);
                    } else {
                        kept.push(upd);
                    }
                }
                self.mod_updates = kept;
                if !updates.is_empty() {
                    self.start(runtime, move |report| async move {
                        let backup_dir = game_dir.clone();
                        let backed_up = tokio::task::spawn_blocking(move || {
                            crate::world_backup::auto_backup_all_worlds(&backup_dir, 5)
                        })
                        .await
                        .unwrap_or(0);
                        let mut msg = content::apply_mod_updates(game_dir, updates, report).await?;
                        if backed_up > 0 {
                            msg.push_str(&format!(" (auto-backed up {backed_up} world(s))"));
                        }
                        Ok(Completion::Imported(msg))
                    });
                }
            }

            ui.add_space(13.0);
            match show_installed_pack_card(
                ui,
                "Installed resource packs",
                "Installed resource packs will appear here.",
                "resourcepacks",
                Kind::ResourcePack,
                &self.resource_packs_list,
                game,
                can_install,
            ) {
                Ok(true) => reload_list = true,
                Ok(false) => {}
                Err(err) => self.update_status = Some(format!("{err:#}")),
            }

            ui.add_space(13.0);
            match show_installed_pack_card(
                ui,
                "Installed shader packs",
                "Installed shader packs will appear here.",
                "shaderpacks",
                Kind::Shader,
                &self.shaders_list,
                game,
                can_install,
            ) {
                Ok(true) => reload_list = true,
                Ok(false) => {}
                Err(err) => self.update_status = Some(format!("{err:#}")),
            }

            if !self.worlds_list.is_empty() {
                ui.add_space(13.0);
                let before_world = self.selected_world.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::semibold("Data packs world:"));
                    let label = self.selected_world.as_deref().unwrap_or("Select a world");
                    egui::ComboBox::from_id_salt("installed_datapack_world_picker")
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            for world in &self.worlds_list {
                                ui.selectable_value(
                                    &mut self.selected_world,
                                    Some(world.clone()),
                                    world,
                                );
                            }
                        });
                });
                if self.selected_world != before_world {
                    self.refresh_datapacks(game);
                }
                let world_dir = self.selected_world_dir(game);
                let world_heading = match &self.selected_world {
                    Some(w) => format!("Installed data packs · {w}"),
                    None => "Installed data packs".to_owned(),
                };
                match show_installed_pack_card(
                    ui,
                    &world_heading,
                    "Data packs installed in this world appear here.",
                    "datapacks",
                    Kind::DataPack,
                    &self.datapacks_list,
                    world_dir.as_deref(),
                    can_install,
                ) {
                    Ok(true) => reload_list = true,
                    Ok(false) => {}
                    Err(err) => self.update_status = Some(format!("{err:#}")),
                }
            }

            ui.add_space(13.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::semibold("Shared mod cache (hardlinks)"));
                    theme::badge_pill(
                        ui,
                        &format!(
                            "{} files · {}",
                            self.cache_stats.files,
                            human(self.cache_stats.cache_bytes)
                        ),
                        p.accent_icon,
                    );
                    if self.cache_stats.saved_bytes > 0 {
                        theme::badge_pill(
                            ui,
                            &format!("Saved {}", human(self.cache_stats.saved_bytes)),
                            p.online,
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                can_install && self.cache_stats.files > 0 && !self.is_busy(),
                                Button::new("Clear cache").small(),
                            )
                            .clicked()
                        {
                            match content::clear_cache(&content::default_cache_root()) {
                                Ok(()) => {
                                    self.cache_stats = CacheStats::default();
                                    self.update_status =
                                        Some("Cleared shared mod cache.".to_owned());
                                }
                                Err(err) => self.update_status = Some(format!("{err:#}")),
                            }
                        }
                    });
                });
                ui.label(
                    RichText::new("Shared across packs and instances via hardlinks so duplicate mods use no extra disk space.")
                        .small()
                        .color(p.muted),
                );
            });
            if reload_list {
                self.refresh_mods(game);
            }
        }
        action
    }

    fn selected_world_dir(&self, game: Option<&Path>) -> Option<PathBuf> {
        let game = game?;
        let world = self.selected_world.as_deref()?;
        Some(game.join("saves").join(world))
    }

    fn refresh_datapacks(&mut self, game: Option<&Path>) {
        self.datapacks_list = self
            .selected_world_dir(game)
            .map(|world| content::installed_entries(content::Kind::DataPack, &world))
            .unwrap_or_default();
    }

    fn refresh_mods(&mut self, game: Option<&Path>) {
        if self.viewed_game.as_deref() != game {
            self.mod_updates.clear();
            self.selected_updates.clear();
            self.expanded_changelogs.clear();
            self.update_status = None;
            if let Some((_, task)) = self.update_check_task.take() {
                task.abort();
            }
        }
        self.viewed_game = game.map(Path::to_owned);
        self.mods_list = game.map(content::installed_mod_entries).unwrap_or_default();
        self.mod_locks = game.map(content::load_mod_locks).unwrap_or_default();
        self.resource_packs_list = game
            .map(|game| content::installed_entries(content::Kind::ResourcePack, game))
            .unwrap_or_default();
        self.shaders_list = game
            .map(|game| content::installed_entries(content::Kind::Shader, game))
            .unwrap_or_default();
        self.worlds_list = game.map(content::installed_worlds).unwrap_or_default();
        if self
            .selected_world
            .as_ref()
            .is_none_or(|w| !self.worlds_list.contains(w))
        {
            self.selected_world = self.worlds_list.first().cloned();
        }
        self.refresh_datapacks(game);
        self.cache_stats = content::cache_stats(&content::default_cache_root());
    }

    fn pick(&mut self, runtime: &Runtime, kind: Kind, target_dir: Option<PathBuf>) {
        let (label, extension) = match kind {
            Kind::Mod => ("Mod JAR", "jar"),
            Kind::Pack => ("Modrinth modpack", "mrpack"),
            Kind::ResourcePack => ("Resource pack", "zip"),
            Kind::Shader => ("Shader pack", "zip"),
            Kind::DataPack => ("Data pack", "zip"),
        };
        self.picker = Some((
            kind,
            target_dir,
            runtime.spawn(async move {
                rfd::AsyncFileDialog::new()
                    .add_filter(label, &[extension])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_owned())
            }),
        ));
    }

    pub fn take_pending_low_end(&mut self) -> bool {
        std::mem::take(&mut self.pending_low_end_enable)
    }

    pub fn start_pack_by_id(
        &mut self,
        runtime: &Runtime,
        project_id: String,
        version_id: Option<String>,
        preferred_mc: Option<String>,
    ) {
        self.start_pack_for(
            runtime,
            PackSource::CatalogVersion {
                project_id,
                version_id,
            },
            preferred_mc,
        );
    }

    pub fn take_last_installed_pack(&mut self) -> Option<(String, String)> {
        self.last_installed_pack.take()
    }

    fn start_export_mrpack(&mut self, runtime: &Runtime, pack: Pack) {
        let game_dir = pack.game_dir();
        let name = pack.name.clone();
        let mc_version = pack.mc_version.clone();
        let loader = pack.effective_loader();
        let loader_version = pack.loader.clone();
        self.start(runtime, move |report| async move {
            report.send_replace(Progress::phase("Waiting for export location"));
            let default_file = content::default_mrpack_filename(&name);
            let Some(file) = rfd::AsyncFileDialog::new()
                .add_filter("Modrinth Modpack", &["mrpack"])
                .set_file_name(&default_file)
                .save_file()
                .await
            else {
                return Ok(Completion::Imported("Export cancelled.".to_owned()));
            };
            report.send_replace(Progress::phase("Building .mrpack archive"));
            let export = content::export_mrpack(
                &name,
                &game_dir,
                &mc_version,
                loader,
                loader_version.as_deref(),
                file.path(),
            )
            .await?;
            Ok(Completion::Imported(format!(
                "Exported {} ({} Modrinth mods, {} override files).",
                file.path()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("modpack.mrpack"),
                export.modrinth_files,
                export.override_files
            )))
        });
    }

    fn start_pack(&mut self, runtime: &Runtime, source: PackSource) {
        self.start_pack_for(runtime, source, None);
    }

    fn start_pack_for(
        &mut self,
        runtime: &Runtime,
        source: PackSource,
        preferred_mc: Option<String>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.start(runtime, move |report| async move {
            content::install_pack_for(root, source, preferred_mc, report)
                .await
                .map(|pack| Completion::Pack(Box::new(pack)))
        });
    }

    fn start<F, Work>(&mut self, runtime: &Runtime, work: F)
    where
        F: FnOnce(watch::Sender<Progress>) -> Work,
        Work: Future<Output = Result<Completion>> + Send + 'static,
    {
        let (report, progress) = watch::channel(Progress::phase("Preparing content"));
        self.install = Some(Install {
            task: runtime.spawn(work(report)),
            progress,
        });
    }

    pub fn poll(
        &mut self,
        ctx: &Context,
        runtime: &Runtime,
        game: Option<&Path>,
        destination: Option<&share::Destination>,
    ) -> Option<Result<String>> {
        if self
            .pending_import
            .as_ref()
            .is_some_and(|plan| Some(&plan.destination) != destination)
        {
            self.pending_import = None;
        }
        self.poll_details(ctx, runtime);
        self.mods.poll(ctx, runtime);
        self.modpacks.poll(ctx, runtime);
        self.resourcepacks.poll(ctx, runtime);
        self.shaders.poll(ctx, runtime);
        self.datapacks.poll(ctx, runtime);
        self.featured.poll(ctx, runtime);
        if let Some(task) = &self.pack_update_check_task {
            if !task.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
            } else {
                let task = self
                    .pack_update_check_task
                    .take()
                    .expect("pack update check task");
                match runtime.block_on(task) {
                    Ok(Ok(updates)) => {
                        self.pack_update_status = Some(if updates.is_empty() {
                            "All catalog modpacks are up to date.".to_owned()
                        } else if updates.len() == 1 {
                            "1 modpack update available.".to_owned()
                        } else {
                            format!("{} modpack updates available.", updates.len())
                        });
                        self.pack_updates = updates;
                    }
                    Ok(Err(err)) => {
                        self.pack_update_status =
                            Some(format!("Modpack update check failed: {err:#}"));
                    }
                    Err(err) => {
                        self.pack_update_status =
                            Some(format!("Modpack update check stopped: {err}"));
                    }
                }
                ctx.request_repaint();
            }
        }
        if let Some((_, task)) = &self.update_check_task {
            if !task.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
            } else {
                let (checked_game, task) =
                    self.update_check_task.take().expect("update check task");
                if self.viewed_game.as_deref() == Some(checked_game.as_path())
                    || game == Some(checked_game.as_path())
                {
                    match runtime.block_on(task) {
                        Ok(Ok(updates)) => {
                            self.update_status = Some(if updates.is_empty() {
                                "All mods are up to date.".to_owned()
                            } else if updates.len() == 1 {
                                "1 mod update available.".to_owned()
                            } else {
                                format!("{} mod updates available.", updates.len())
                            });
                            self.selected_updates = updates
                                .iter()
                                .filter(|u| !self.mod_locks.contains(&u.current_filename))
                                .map(|u| u.current_filename.clone())
                                .collect();
                            self.expanded_changelogs.clear();
                            self.mod_updates = updates;
                        }
                        Ok(Err(err)) => {
                            self.update_status = Some(format!("Update check failed: {err:#}"));
                        }
                        Err(err) => {
                            self.update_status = Some(format!("Update check stopped: {err}"));
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }
        if let Some((_, _, picker)) = &self.picker {
            if !picker.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
                return None;
            }
            let (kind, target_dir, picker) = self.picker.take().expect("open content picker");
            match runtime.block_on(picker) {
                Ok(Some(path)) => match kind {
                    Kind::Mod => {
                        if let Some(game) = target_dir {
                            self.start(runtime, |_| async move {
                                content::import_mod(path, game)
                                    .await
                                    .map(Completion::Imported)
                            });
                        } else {
                            return Some(Err(anyhow::anyhow!(
                                "Select a modded instance before importing a local mod."
                            )));
                        }
                    }
                    Kind::Pack => self.start_pack(runtime, PackSource::Local(path)),
                    Kind::ResourcePack | Kind::Shader => {
                        if let Some(game) = target_dir {
                            self.start(runtime, |_| async move {
                                content::import_file_content_local(path, kind, game)
                                    .await
                                    .map(Completion::Imported)
                            });
                        } else {
                            return Some(Err(anyhow::anyhow!(
                                "Install or select an instance before importing that file."
                            )));
                        }
                    }
                    Kind::DataPack => {
                        if let Some(world_dir) = target_dir {
                            self.start(runtime, |_| async move {
                                content::import_file_content_local(path, Kind::DataPack, world_dir)
                                    .await
                                    .map(Completion::Imported)
                            });
                        } else {
                            return Some(Err(anyhow::anyhow!(
                                "Select a world before importing a data pack."
                            )));
                        }
                    }
                },
                Ok(None) => {}
                Err(error) => {
                    return Some(Err(error).context("The file picker closed unexpectedly."));
                }
            }
            ctx.request_repaint();
        }
        let install = self.install.as_ref()?;
        if !install.task.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(120));
            return None;
        }
        let install = self.install.take().expect("running content installation");
        let result = runtime
            .block_on(install.task)
            .context("Content installation stopped.")
            .and_then(|result| result);
        ctx.request_repaint();
        let completion = match result {
            Ok(Completion::SharePreview(plan)) => {
                self.pending_import = plan.filter(|plan| Some(&plan.destination) == destination);
                return None;
            }
            Ok(completion) => completion,
            Err(error) => return Some(Err(error)),
        };
        self.tab = Tab::Installed;
        Some(Ok(match completion {
            Completion::SharePreview(_) => unreachable!(),
            Completion::Shared(message) => {
                self.refresh_mods(game);
                self.share_msg = Some(message.clone());
                message
            }
            Completion::Imported(message) => {
                self.refresh_mods(game);
                message
            }
            Completion::LowEndPreset(message) => {
                self.pending_low_end_enable = true;
                self.refresh_mods(game);
                message
            }
            Completion::Pack(pack) => {
                let pack = *pack;
                let message = format!("Installed {}. Select it to play.", pack.name);
                self.last_installed_pack = Some((pack.id.clone(), pack.name.clone()));
                self.packs.push(pack);
                self.packs.sort_by(|first, second| {
                    first
                        .name
                        .cmp(&second.name)
                        .then(first.release.cmp(&second.release))
                });
                self.cache_stats = content::cache_stats(&content::default_cache_root());
                message
            }
            Completion::PackUpdated(pack) => {
                let pack = *pack;
                let message = format!("Updated {} to {}.", pack.name, pack.release);
                self.packs.retain(|existing| existing.id != pack.id);
                self.packs.push(pack);
                self.packs.sort_by(|first, second| {
                    first
                        .name
                        .cmp(&second.name)
                        .then(first.release.cmp(&second.release))
                });
                self.refresh_mods(game);
                message
            }
        }))
    }
}

impl Catalog {
    fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        kind: Kind,
        target: &ModrinthTarget,
        enabled: bool,
    ) -> Option<Project> {
        let p = theme::palette(ui.ctx());
        self.load_if_needed(runtime, kind, target, content::PAGE_SIZE);
        ui.add_space(12.0);
        let hint = match kind {
            Kind::Mod => "Search Modrinth mods",
            Kind::Pack => "Search Modrinth modpacks",
            Kind::ResourcePack => "Search Modrinth resource packs",
            Kind::Shader => "Search Modrinth shaders",
            Kind::DataPack => "Search Modrinth data packs",
        };
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            let input = ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text(hint)
                    .desired_width((ui.available_width() - 170.0).clamp(165.0, 340.0))
                    .char_limit(100),
            );
            if input.changed() {
                self.last_edit = Some(std::time::Instant::now());
            }
            submit = ui.button("Search").clicked()
                || (input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if ui
                .add_enabled(
                    !self.query.is_empty() || !self.submitted.is_empty(),
                    Button::new("Clear"),
                )
                .clicked()
            {
                self.query.clear();
                self.request(runtime, kind, target, 0, content::PAGE_SIZE);
            }
        });
        if let Some(edited) = self.last_edit {
            if edited.elapsed() >= Duration::from_millis(320) {
                submit = true;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
        if submit {
            self.request(runtime, kind, target, 0, content::PAGE_SIZE);
        }
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(p.error));
        }
        if self.task.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Searching Modrinth…").color(p.muted));
            });
        }
        let results = self.results.as_ref()?;
        if results.hits.is_empty() {
            ui.label(
                RichText::new("No compatible results. Try a different search.").color(p.muted),
            );
            return None;
        }
        ui.add_space(7.0);
        let clicked = self.show_cards(ui, &results.hits, kind, enabled);
        ui.add_space(7.0);
        let mut page = None;
        let selected = match clicked {
            Some((project, CardClick::Install)) => Some(project),
            Some((project, CardClick::Details)) => {
                self.details_request = Some((project, kind));
                None
            }
            _ => None,
        };
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.offset > 0, Button::new("Previous"))
                .clicked()
            {
                page = Some(self.offset.saturating_sub(content::PAGE_SIZE));
            }
            if ui
                .add_enabled(
                    self.offset + results.hits.len() < results.total_hits,
                    Button::new("Next"),
                )
                .clicked()
            {
                page = Some(self.offset + content::PAGE_SIZE);
            }
        });
        if let Some(page) = page {
            self.request(runtime, kind, target, page, content::PAGE_SIZE);
        }
        selected
    }

    fn show_cards(
        &self,
        ui: &mut Ui,
        projects: &[Project],
        kind: Kind,
        enabled: bool,
    ) -> Option<(Project, CardClick)> {
        let width = ui.available_width();
        let columns = card_columns(width);
        let card_width = ((width + CARD_GAP) / columns as f32 - CARD_GAP).floor();
        let mut selected = None;
        for row in projects.chunks(columns) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = CARD_GAP;
                for project in row {
                    let cover = project.preview_url().and_then(|url| self.artwork.get(url));
                    let icon = project
                        .icon_url
                        .as_ref()
                        .and_then(|url| self.artwork.get(url));
                    ui.push_id(&project.project_id, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(card_width, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                let click = project_card(
                                    ui, project, kind, card_width, cover, icon, enabled,
                                );
                                if click != CardClick::None {
                                    selected = Some((project.clone(), click));
                                }
                            },
                        );
                    });
                }
            });
            ui.add_space(5.0);
        }
        selected
    }
}

fn card_columns(width: f32) -> usize {
    const MIN_CARD_WIDTH: f32 = 245.0;
    (((width + CARD_GAP) / (MIN_CARD_WIDTH + CARD_GAP)) as usize).clamp(1, FEATURED_PACKS)
}

fn project_card(
    ui: &mut Ui,
    project: &Project,
    kind: Kind,
    width: f32,
    cover: Option<&TextureHandle>,
    icon: Option<&TextureHandle>,
    enabled: bool,
) -> CardClick {
    let p = theme::palette(ui.ctx());
    let inner_width = width - 2.0;
    theme::glass_for(ui.ctx())
        .inner_margin(0)
        .show(ui, |ui| {
            ui.set_width(inner_width);
            ui.spacing_mut().item_spacing.y = 0.0;
            project_cover(ui, project, cover, icon, inner_width);

            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(13, 12))
                .show(ui, |ui| {
                    ui.set_width(inner_width - 26.0);
                    ui.add(
                        egui::Label::new(theme::semibold(&project.title).size(17.0).color(p.text))
                            .truncate(),
                    )
                    .on_hover_text(&project.title);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("by {}", project.author))
                                .small()
                                .color(p.muted),
                        )
                        .truncate(),
                    );
                    ui.add_space(6.0);
                    let mut description = egui::text::LayoutJob::simple(
                        project.description.clone(),
                        egui::FontId::proportional(13.5),
                        p.muted,
                        ui.available_width(),
                    );
                    description.wrap.max_rows = 2;
                    ui.allocate_ui(egui::vec2(ui.available_width(), 36.0), |ui| {
                        ui.set_min_height(36.0);
                        ui.add(egui::Label::new(description).selectable(false))
                            .on_hover_text(&project.description);
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let install = ui.add_enabled(enabled, primary_button("Install")).clicked();
                        let details = ui.button("Details").clicked();
                        if let Some(slug) = &project.slug {
                            let url = format!("https://modrinth.com/{}/{}", kind.name(), slug);
                            ui.hyperlink_to("Modrinth", url);
                        }
                        if install {
                            CardClick::Install
                        } else if details {
                            CardClick::Details
                        } else {
                            CardClick::None
                        }
                    })
                    .inner
                })
                .inner
        })
        .inner
}

fn project_cover(
    ui: &mut Ui,
    project: &Project,
    cover: Option<&TextureHandle>,
    icon: Option<&TextureHandle>,
    width: f32,
) {
    let p = theme::palette(ui.ctx());
    // Keep the same image area while artwork arrives and when it is unavailable.
    let height = (width * 0.52).clamp(120.0, 200.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let cr = p.card_radius().saturating_sub(1);
    let corners = egui::CornerRadius {
        nw: cr,
        ne: cr,
        ..egui::CornerRadius::ZERO
    };
    let accent = project.color.map_or(p.accent_icon, |rgb| {
        let [_, r, g, b] = rgb.to_be_bytes();
        egui::Color32::from_rgb(r, g, b)
    });
    ui.painter()
        .rect_filled(rect, corners, p.elevated.lerp_to_gamma(accent, 0.30));
    if let Some(cover) = cover {
        let ratio = cover.aspect_ratio() / (width / height);
        let crop = egui::vec2((1.0 / ratio).min(1.0), ratio.min(1.0));
        egui::Image::from_texture(cover)
            .uv(egui::Rect::from_center_size(egui::pos2(0.5, 0.5), crop))
            .corner_radius(corners)
            .paint_at(ui, rect);
    }

    let size = if cover.is_some() { 48.0 } else { height * 0.71 };
    let center = if cover.is_some() {
        rect.left_bottom() + egui::vec2(12.0 + size / 2.0, -12.0 - size / 2.0)
    } else {
        rect.center()
    };
    let badge = egui::Rect::from_center_size(center, egui::Vec2::splat(size));
    ui.painter().rect_filled(badge, 10, p.panel);
    if let Some(icon) = icon {
        let image_size = icon.size_vec2();
        let fitted = image_size * ((size - 4.0) / image_size.max_elem());
        egui::Image::from_texture(icon)
            .corner_radius(8)
            .paint_at(ui, egui::Rect::from_center_size(center, fitted));
    } else {
        theme::icon(ui.painter(), center, theme::Icon::Mods, p.accent_icon);
    }
}

impl ModsPage {
    fn open_details(
        &mut self,
        runtime: &Runtime,
        project: &Project,
        kind: Kind,
        target: &ModrinthTarget,
    ) {
        if let Some(task) = self.details_task.take() {
            task.abort();
        }
        if let Some(task) = self.versions_task.take() {
            task.abort();
        }
        if let Some(task) = self.shots_task.take() {
            task.abort();
        }
        self.shots_rx = None;
        self.details_for = Some(project.project_id.clone());
        self.details_data = None;
        self.details_error = None;
        self.details_shots.clear();
        self.versions.clear();
        let id = project.project_id.clone();
        self.details_task = Some(runtime.spawn(content::project_details(id.clone())));
        let target_owned = target.clone();
        self.versions_task =
            Some(runtime.spawn(async move {
                content::compatible_versions_for(id, kind, target_owned).await
            }));
    }

    fn poll_details(&mut self, ctx: &Context, runtime: &Runtime) {
        // drain detail requests from catalogs
        let mut requests = Vec::new();
        for catalog in [
            &mut self.mods,
            &mut self.modpacks,
            &mut self.resourcepacks,
            &mut self.shaders,
            &mut self.datapacks,
            &mut self.featured,
        ] {
            if let Some(req) = catalog.details_request.take() {
                requests.push(req);
            }
        }
        let target = self.target.clone();
        for (project, kind) in requests {
            self.open_details(runtime, &project, kind, &target);
        }
        if let Some(task) = &self.details_task {
            if !task.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
            } else {
                let task = self.details_task.take().unwrap();
                match runtime.block_on(task) {
                    Ok(Ok(details)) => {
                        self.details_error = None;
                        let urls: Vec<String> = details
                            .gallery
                            .iter()
                            .filter(|item| !item.url.is_empty())
                            .map(|item| item.url.clone())
                            .collect();
                        if !urls.is_empty() {
                            let (tx, rx) = mpsc::unbounded_channel();
                            let ctx2 = ctx.clone();
                            let shots_task = runtime.spawn(content::load_project_artwork(
                                urls,
                                move |url, image| {
                                    let _ = tx.send((url, image));
                                    ctx2.request_repaint();
                                },
                            ));
                            self.shots_task = Some(shots_task);
                            self.shots_rx = Some(rx);
                        }
                        self.details_data = Some(details);
                    }
                    Ok(Err(err)) => {
                        self.details_data = None;
                        self.details_error =
                            Some(format!("Could not load project details: {err:#}"));
                    }
                    Err(err) => {
                        self.details_data = None;
                        self.details_error = Some(format!("Could not load project details: {err}"));
                    }
                }
                ctx.request_repaint();
            }
        }
        if let Some(task) = &self.versions_task {
            if task.is_finished() {
                let task = self.versions_task.take().unwrap();
                if let Ok(Ok(versions)) = runtime.block_on(task) {
                    self.versions = versions;
                }
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        if let Some(task) = &self.share_export_task {
            if task.is_finished() {
                let task = self.share_export_task.take().unwrap();
                self.share_msg = match runtime.block_on(task) {
                    Ok(Ok(msg)) => msg,
                    Ok(Err(err)) => Some(format!("Could not export setup: {err:#}")),
                    Err(err) => Some(format!("Could not export setup: {err}")),
                };
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        if let Some(rx) = &mut self.shots_rx {
            while let Ok((_url, image)) = rx.try_recv() {
                let size = [image.width() as usize, image.height() as usize];
                let texture = ctx.load_texture(
                    format!("shot-{}", self.details_shots.len()),
                    egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                    egui::TextureOptions::LINEAR,
                );
                self.details_shots.push(texture);
            }
            if rx.is_closed() && rx.is_empty() {
                self.shots_rx = None;
            }
        }
    }

    fn show_details_window(&mut self, ctx: &Context) {
        let Some(_id) = &self.details_for else { return };
        let p = theme::palette(ctx);
        let mut close = false;
        egui::Window::new("Modrinth project")
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .show(ctx, |ui| {
                if let Some(details) = &self.details_data {
                    ui.heading(&details.title);
                    ui.label(RichText::new(&details.description).color(p.muted));
                    ui.add_space(6.0);
                    ui.label(format!("Downloads: {}", details.downloads));
                    if let Some(updated) = &details.updated {
                        ui.label(
                            RichText::new(format!("Updated {updated}"))
                                .color(p.muted)
                                .size(12.0),
                        );
                    }
                    ui.add_space(8.0);
                    ui.label(theme::semibold(format!(
                        "Compatible Minecraft {} versions",
                        self.target.mc_version
                    )));
                    let versions = if !self.versions.is_empty() {
                        &self.versions
                    } else {
                        &details.game_versions
                    };
                    if versions.is_empty() {
                        ui.label(RichText::new("…").color(p.muted));
                    } else {
                        ui.label(
                            RichText::new(
                                versions
                                    .iter()
                                    .take(8)
                                    .cloned()
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            )
                            .color(p.muted),
                        );
                    }
                    ui.label(
                        RichText::new(format!("Loaders: {}", details.loaders.join(", ")))
                            .color(p.muted)
                            .size(12.0),
                    );
                    ui.add_space(8.0);
                    ui.label(theme::semibold("Dependencies"));
                    let required: Vec<_> = details
                        .dependencies
                        .iter()
                        .filter(|d| d.dependency_type == "required")
                        .collect();
                    if required.is_empty() {
                        ui.label(RichText::new("No required dependencies.").color(p.muted));
                    } else {
                        for dep in required {
                            let name = dep
                                .file_name
                                .clone()
                                .or_else(|| dep.project_id.clone())
                                .unwrap_or_else(|| "unknown".into());
                            ui.label(format!("• {name} (required)"));
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(theme::semibold("Screenshots"));
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for shot in &self.details_shots {
                                ui.add(
                                    egui::Image::from_texture(shot)
                                        .max_size(egui::vec2(240.0, 150.0))
                                        .corner_radius(8),
                                );
                                ui.add_space(6.0);
                            }
                        });
                    });
                } else if let Some(err) = &self.details_error {
                    ui.label(RichText::new(err).color(p.error));
                } else {
                    ui.label(RichText::new("Loading…").color(p.muted));
                }
                ui.add_space(8.0);
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        if close {
            if let Some(task) = self.details_task.take() {
                task.abort();
            }
            if let Some(task) = self.versions_task.take() {
                task.abort();
            }
            if let Some(task) = self.shots_task.take() {
                task.abort();
            }
            self.shots_rx = None;
            self.details_for = None;
            self.details_data = None;
            self.details_error = None;
            self.details_shots.clear();
        }
    }

    fn share_setup_ui(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        destination: Option<&share::Destination>,
        enabled: bool,
    ) {
        let p = theme::palette(ui.ctx());
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(theme::heading("Share setup", 18.0));
            let Some(destination) = destination else {
                ui.label(RichText::new("Select a modded offline setup to share.").color(p.muted));
                return;
            };
            ui.label(theme::semibold(format!(
                "Selected setup · {}",
                destination.name
            )));
            ui.label(RichText::new(destination.game.display().to_string()).color(p.muted));
            ui.horizontal_wrapped(|ui| {
                let available = enabled && !self.is_busy() && self.pending_import.is_none();
                if ui
                    .add_enabled(available, Button::new("Export setup…"))
                    .clicked()
                {
                    let destination = destination.clone();
                    self.share_msg = Some("Exporting setup…".to_owned());
                    self.share_export_task = Some(runtime.spawn(async move {
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .add_filter("Nebula setup", &[share::SETUP_EXTENSION])
                            .set_file_name("setup.nebula-setup")
                            .save_file()
                            .await
                        else {
                            return Ok(None);
                        };
                        let mut path = file.path().to_owned();
                        if path
                            .extension()
                            .is_none_or(|ext| ext != share::SETUP_EXTENSION)
                        {
                            path.set_extension(share::SETUP_EXTENSION);
                        }
                        let msg = tokio::task::spawn_blocking(move || {
                            share::export_manifest(&destination, &path).map(|count| {
                                format!("Exported {count} mod listing(s) to {}.", path.display())
                            })
                        })
                        .await??;
                        Ok(Some(msg))
                    }));
                }
                if ui
                    .add_enabled(available, Button::new("Import setup…"))
                    .clicked()
                {
                    let destination = destination.clone();
                    self.share_msg = None;
                    self.start(runtime, move |progress| async move {
                        let selected = rfd::AsyncFileDialog::new()
                            .add_filter("Nebula setup", &[share::SETUP_EXTENSION])
                            .pick_file()
                            .await;
                        let Some(path) = selected else {
                            return Ok(Completion::SharePreview(None));
                        };
                        let plan = share::plan_import(path.path(), destination, progress)
                            .await
                            .context("Could not preview shared setup.")?;
                        Ok(Completion::SharePreview(Some(Box::new(plan))))
                    });
                }
                if share::has_backup(&destination.game)
                    && ui
                        .add_enabled(
                            available && !self.is_busy(),
                            Button::new("Restore previous setup"),
                        )
                        .clicked()
                {
                    let game = destination.game.clone();
                    self.share_msg = None;
                    self.start(runtime, move |_| async move {
                        tokio::task::spawn_blocking(move || share::restore_setup(&game))
                            .await?
                            .context("Could not restore previous setup.")?;
                        Ok(Completion::Shared("Restored previous setup.".to_owned()))
                    });
                }
            });
            if let Some(msg) = &self.share_msg {
                ui.label(RichText::new(msg).color(p.accent_icon));
            }
            let Some(plan) = self
                .pending_import
                .as_ref()
                .filter(|plan| &plan.destination == destination)
            else {
                return;
            };
            ui.separator();
            ui.label(
                RichText::new(format!(
                    "Review import · {} → {}",
                    plan.source, destination.name
                ))
                .strong(),
            );
            ui.label(
                "Unlisted mods will stay installed. Apply saves a backup of the current mods.",
            );
            for change in &plan.changes {
                ui.label(change);
            }
            if plan.changes.is_empty() {
                ui.label("No Modrinth changes to apply.");
            }
            if !plan.missing_local.is_empty() {
                ui.label(
                    RichText::new("Add these local mods manually to the destination’s mods folder")
                        .strong(),
                );
                for filename in &plan.missing_local {
                    ui.label(filename);
                }
            }
            let has_changes = !plan.changes.is_empty();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(enabled && has_changes, primary_button("Apply changes"))
                    .clicked()
                    && let Some(plan) = self.pending_import.take()
                {
                    self.start(runtime, move |progress| async move {
                        share::apply_import(*plan, progress)
                            .await
                            .context("Could not apply shared setup.")
                            .map(Completion::Shared)
                    });
                }
                if ui.button("Cancel").clicked() {
                    self.pending_import = None;
                }
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn show_installed_pack_card(
    ui: &mut Ui,
    heading: &str,
    empty_hint: &str,
    folder: &str,
    kind: Kind,
    entries: &[InstalledEntry],
    game: Option<&Path>,
    can_install: bool,
) -> Result<bool> {
    let p = theme::palette(ui.ctx());
    let mut reload = false;
    let mut err: Option<anyhow::Error> = None;
    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::semibold(heading));
            ui.label(RichText::new(format!("({})", entries.len())).color(p.muted));
            if ui
                .add_enabled(game.is_some(), Button::new("Open folder"))
                .clicked()
                && let Some(game) = game
            {
                crate::launcher::open_folder(&game.join(folder));
            }
        });
        if entries.is_empty() {
            ui.label(RichText::new(empty_hint).color(p.muted));
        }
        for entry in entries {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&entry.filename).color(if entry.enabled {
                    p.text
                } else {
                    p.muted
                }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(game_dir) = game {
                        if ui
                            .add_enabled(can_install, Button::new("Remove").small())
                            .clicked()
                        {
                            match content::remove_installed_file(game_dir, kind, &entry.filename) {
                                Ok(()) => reload = true,
                                Err(e) => err = Some(e),
                            }
                        }
                        let toggle_label = if entry.enabled { "Disable" } else { "Enable" };
                        if ui
                            .add_enabled(can_install, Button::new(toggle_label).small())
                            .clicked()
                        {
                            match content::toggle_installed_file(game_dir, kind, &entry.filename) {
                                Ok(_) => reload = true,
                                Err(e) => err = Some(e),
                            }
                        }
                    }
                });
            });
        }
    });
    if let Some(e) = err {
        return Err(e);
    }
    Ok(reload)
}
