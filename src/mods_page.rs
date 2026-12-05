use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use eframe::egui::{self, Button, Context, ProgressBar, RichText, TextEdit, Ui};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};

use crate::{
    ACCENT, ERROR, MUTED,
    content::{self, Kind, Pack, PackSource, Project, SearchResults},
    primary_button,
    setup::Progress,
    theme,
};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Mods,
    Modpacks,
    ResourcePacks,
    Shaders,
    Installed,
}

impl Tab {
    fn kind(self) -> Option<Kind> {
        match self {
            Self::Mods => Some(Kind::Mod),
            Self::Modpacks => Some(Kind::Pack),
            Self::ResourcePacks => Some(Kind::ResourcePack),
            Self::Shaders => Some(Kind::Shader),
            Self::Installed => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Mods => "Mods",
            Self::Modpacks => "Modpacks",
            Self::ResourcePacks => "Resource packs",
            Self::Shaders => "Shaders",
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
    Pack(Pack),
}

struct Install {
    task: JoinHandle<Result<Completion>>,
    progress: watch::Receiver<Progress>,
}

#[derive(Default)]
struct Catalog {
    query: String,
    submitted: String,
    results: Option<SearchResults>,
    error: Option<String>,
    task: Option<JoinHandle<Result<SearchResults>>>,
    offset: usize,
}

impl Catalog {
    fn request(&mut self, runtime: &Runtime, kind: Kind, offset: usize) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if offset == 0 {
            self.submitted = self.query.trim().to_owned();
        }
        self.error = None;
        self.offset = offset;
        self.results = None;
        self.task = Some(runtime.spawn(content::search(kind, self.submitted.clone(), offset)));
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
                Ok(results) => self.results = Some(results),
                Err(error) => self.error = Some(format!("{error:#}")),
            }
            ctx.request_repaint();
        }
    }
}

pub struct ModsPage {
    root: Option<PathBuf>,
    tab: Tab,
    mods: Catalog,
    modpacks: Catalog,
    resource_packs: Catalog,
    shaders: Catalog,
    packs: Vec<Pack>,
    mods_list: Vec<String>,
    resource_packs_list: Vec<String>,
    shaders_list: Vec<String>,
    viewed_game: Option<PathBuf>,
    install: Option<Install>,
    picker: Option<(Kind, JoinHandle<Option<PathBuf>>)>,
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
            mods: Catalog::default(),
            modpacks: Catalog::default(),
            resource_packs: Catalog::default(),
            shaders: Catalog::default(),
            packs,
            mods_list: Vec::new(),
            resource_packs_list: Vec::new(),
            shaders_list: Vec::new(),
            viewed_game: None,
            install: None,
            picker: None,
        }
    }

    pub fn pack(&self, id: Option<&str>) -> Option<&Pack> {
        self.packs.iter().find(|pack| Some(pack.id.as_str()) == id)
    }

    pub fn open_installed(&mut self) {
        self.tab = Tab::Installed;
    }

    pub fn is_busy(&self) -> bool {
        self.install.is_some() || self.picker.is_some()
    }

    pub fn progress(&self) -> Option<Progress> {
        self.install
            .as_ref()
            .map(|install| *install.progress.borrow())
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        game: Option<&Path>,
        active: Option<&str>,
        enabled: bool,
    ) -> Option<Action> {
        let can_install = enabled && !self.is_busy() && self.root.is_some();
        let mut action = None;
        // pill group; active tab in purple
        ui.horizontal_wrapped(|ui| {
            for tab in [
                Tab::Mods,
                Tab::Modpacks,
                Tab::ResourcePacks,
                Tab::Shaders,
                Tab::Installed,
            ] {
                let selected = self.tab == tab;
                let pill = Button::new(RichText::new(tab.label()).color(if selected {
                    egui::Color32::WHITE
                } else {
                    MUTED
                }))
                .fill(if selected {
                    ACCENT
                } else {
                    theme::GLASS_ELEVATED
                })
                .stroke(egui::Stroke::new(1.0_f32, theme::GLASS_BORDER))
                .corner_radius(255);
                if ui.add(pill).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(7.0);
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            match self.tab {
                Tab::Mods => {
                    ui.label(RichText::new("Add to your main Fabric installation").strong());
                    if game.is_none() {
                        ui.label(
                            RichText::new(
                                "Set up Fabric for Minecraft 1.21.1 to install individual mods.",
                            )
                            .color(MUTED),
                        );
                        if ui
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
                                self.pick(runtime, Kind::Mod);
                            }
                            ui.label(RichText::new("Supported: Fabric .jar").small().color(MUTED));
                        });
                    }
                }
                Tab::Modpacks => {
                    ui.label(
                        RichText::new("Each pack gets its own mods, settings, and worlds").strong(),
                    );
                    ui.label(
                        RichText::new(
                            "Minecraft 1.21.1 · Fabric or Vanilla · Required client files",
                        )
                        .color(MUTED),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(can_install, Button::new("Import .mrpack"))
                            .clicked()
                        {
                            self.pick(runtime, Kind::Pack);
                        }
                        ui.label(RichText::new("Supported: .mrpack").small().color(MUTED));
                    });
                }
                Tab::ResourcePacks => {
                    ui.label(RichText::new("Resource packs for Minecraft 1.21.1").strong());
                    ui.label(
                        RichText::new("Installed to the game's resourcepacks folder. Works with Vanilla or Fabric.")
                            .color(MUTED),
                    );
                    if game.is_none() {
                        ui.label(
                            RichText::new("Install Minecraft first to add resource packs.")
                                .color(MUTED),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(can_install, Button::new("Add local .zip"))
                                .clicked()
                            {
                                self.pick(runtime, Kind::ResourcePack);
                            }
                            ui.label(
                                RichText::new("Supported: .zip resource pack")
                                    .small()
                                    .color(MUTED),
                            );
                        });
                    }
                }
                Tab::Shaders => {
                    ui.label(RichText::new("Shader packs for Minecraft 1.21.1").strong());
                    ui.label(
                        RichText::new("Installed to the game's shaderpacks folder. Use a shader mod (like Iris) to load them in-game.")
                            .color(MUTED),
                    );
                    if game.is_none() {
                        ui.label(
                            RichText::new("Install Minecraft first to add shader packs.")
                                .color(MUTED),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(can_install, Button::new("Add local .zip"))
                                .clicked()
                            {
                                self.pick(runtime, Kind::Shader);
                            }
                            ui.label(
                                RichText::new("Supported: .zip shader pack")
                                    .small()
                                    .color(MUTED),
                            );
                        });
                    }
                }
                Tab::Installed => {
                    ui.label(RichText::new("Installed content").strong());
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
                    ui.label(RichText::new(progress.label).color(ACCENT));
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
            let install_project = match kind {
                Kind::Mod => self
                    .mods
                    .show(ui, runtime, kind, can_install && game.is_some()),
                Kind::Pack => self.modpacks.show(ui, runtime, kind, can_install),
                Kind::ResourcePack => {
                    self.resource_packs
                        .show(ui, runtime, kind, can_install && game.is_some())
                }
                Kind::Shader => self
                    .shaders
                    .show(ui, runtime, kind, can_install && game.is_some()),
            };
            if let Some(project) = install_project {
                match kind {
                    Kind::Mod => {
                        let Some(game) = game.map(Path::to_owned) else {
                            return action;
                        };
                        self.start(runtime, move |report| async move {
                            content::install_mod(project, game, report)
                                .await
                                .map(Completion::Imported)
                        });
                    }
                    Kind::Pack => self.start_pack(runtime, PackSource::Catalog(project)),
                    Kind::ResourcePack | Kind::Shader => {
                        let Some(game) = game.map(Path::to_owned) else {
                            return action;
                        };
                        self.start(runtime, move |report| async move {
                            content::install_file_content(project, kind, game, report)
                                .await
                                .map(Completion::Imported)
                        });
                    }
                }
            }
        } else {
            if self.packs.is_empty() {
                ui.label(RichText::new("Browse or import a modpack to add it here.").color(MUTED));
            }
            for pack in &self.packs {
                theme::glass_card(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new(&pack.name).size(18.0).strong());
                    let loader = if pack.loader.is_some() {
                        format!("Fabric {}", pack.loader_name())
                    } else {
                        pack.loader_name().to_owned()
                    };
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  Minecraft 1.21.1  ·  {loader}",
                            pack.release
                        ))
                        .color(MUTED),
                    );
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
                });
            }
            if self.viewed_game.as_deref() != game {
                self.refresh_mods(game);
            }
            ui.add_space(13.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Main installation mods").strong());
                    ui.label(RichText::new(format!("({})", self.mods_list.len())).color(MUTED));
                    if ui
                        .add_enabled(game.is_some(), Button::new("Refresh"))
                        .clicked()
                    {
                        self.refresh_mods(game);
                    }
                    if ui
                        .add_enabled(game.is_some(), Button::new("Open folder"))
                        .clicked()
                        && let Some(game) = game
                    {
                        crate::launcher::open_folder(&game.join("mods"));
                    }
                });
                if self.mods_list.is_empty() {
                    ui.label(RichText::new("Installed Fabric mods will appear here.").color(MUTED));
                }
                for name in &self.mods_list {
                    ui.label(name);
                }
            });

            ui.add_space(13.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Installed resource packs").strong());
                    ui.label(
                        RichText::new(format!("({})", self.resource_packs_list.len())).color(MUTED),
                    );
                    if ui
                        .add_enabled(game.is_some(), Button::new("Open folder"))
                        .clicked()
                        && let Some(game) = game
                    {
                        crate::launcher::open_folder(&game.join("resourcepacks"));
                    }
                });
                if self.resource_packs_list.is_empty() {
                    ui.label(
                        RichText::new("Installed resource packs will appear here.").color(MUTED),
                    );
                }
                for name in &self.resource_packs_list {
                    ui.label(name);
                }
            });

            ui.add_space(13.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Installed shader packs").strong());
                    ui.label(RichText::new(format!("({})", self.shaders_list.len())).color(MUTED));
                    if ui
                        .add_enabled(game.is_some(), Button::new("Open folder"))
                        .clicked()
                        && let Some(game) = game
                    {
                        crate::launcher::open_folder(&game.join("shaderpacks"));
                    }
                });
                if self.shaders_list.is_empty() {
                    ui.label(
                        RichText::new("Installed shader packs will appear here.").color(MUTED),
                    );
                }
                for name in &self.shaders_list {
                    ui.label(name);
                }
            });
        }
        action
    }

    fn refresh_mods(&mut self, game: Option<&Path>) {
        self.viewed_game = game.map(Path::to_owned);
        self.mods_list = game.map(content::installed_mods).unwrap_or_default();
        self.resource_packs_list = game
            .map(|game| content::installed_files(content::Kind::ResourcePack, game))
            .unwrap_or_default();
        self.shaders_list = game
            .map(|game| content::installed_files(content::Kind::Shader, game))
            .unwrap_or_default();
    }

    fn pick(&mut self, runtime: &Runtime, kind: Kind) {
        let (label, extension) = match kind {
            Kind::Mod => ("Fabric mod", "jar"),
            Kind::Pack => ("Modrinth modpack", "mrpack"),
            Kind::ResourcePack => ("Resource pack", "zip"),
            Kind::Shader => ("Shader pack", "zip"),
        };
        self.picker = Some((
            kind,
            runtime.spawn(async move {
                rfd::AsyncFileDialog::new()
                    .add_filter(label, &[extension])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_owned())
            }),
        ));
    }

    fn start_pack(&mut self, runtime: &Runtime, source: PackSource) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.start(runtime, move |report| async move {
            content::install_pack(root, source, report)
                .await
                .map(Completion::Pack)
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
    ) -> Option<Result<String>> {
        self.mods.poll(ctx, runtime);
        self.modpacks.poll(ctx, runtime);
        self.resource_packs.poll(ctx, runtime);
        self.shaders.poll(ctx, runtime);
        if let Some((_, picker)) = &self.picker {
            if !picker.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
                return None;
            }
            let (kind, picker) = self.picker.take().expect("open content picker");
            match runtime.block_on(picker) {
                Ok(Some(path)) => match kind {
                    Kind::Mod => {
                        let game = game?.to_owned();
                        self.start(runtime, |_| async move {
                            content::import_mod(path, game)
                                .await
                                .map(Completion::Imported)
                        });
                    }
                    Kind::Pack => self.start_pack(runtime, PackSource::Local(path)),
                    Kind::ResourcePack | Kind::Shader => {
                        let game = game?.to_owned();
                        self.start(runtime, |_| async move {
                            content::import_file_content_local(path, kind, game)
                                .await
                                .map(Completion::Imported)
                        });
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
        Some(result.map(|completion| {
            self.tab = Tab::Installed;
            match completion {
                Completion::Imported(message) => {
                    self.refresh_mods(game);
                    message
                }
                Completion::Pack(pack) => {
                    let message = format!("Installed {}. Select it to play.", pack.name);
                    self.packs.push(pack);
                    self.packs.sort_by(|first, second| {
                        first
                            .name
                            .cmp(&second.name)
                            .then(first.release.cmp(&second.release))
                    });
                    message
                }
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
        enabled: bool,
    ) -> Option<Project> {
        if self.results.is_none() && self.error.is_none() && self.task.is_none() {
            self.request(runtime, kind, 0);
        }
        ui.add_space(12.0);
        let hint = match kind {
            Kind::Mod => "Search Modrinth mods",
            Kind::Pack => "Search Modrinth modpacks",
            Kind::ResourcePack => "Search Modrinth resource packs",
            Kind::Shader => "Search Modrinth shaders",
        };
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            let input = ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text(hint)
                    .desired_width((ui.available_width() - 170.0).clamp(165.0, 340.0))
                    .char_limit(100),
            );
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
                self.request(runtime, kind, 0);
            }
        });
        ui.label(
            RichText::new("Showing Minecraft 1.21.1 results from Modrinth.")
                .small()
                .color(MUTED),
        );
        if submit {
            self.request(runtime, kind, 0);
        }
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(ERROR));
        }
        if self.task.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Searching Modrinth…").color(MUTED));
            });
        }
        let results = self.results.as_ref()?;
        if results.hits.is_empty() {
            ui.label(
                RichText::new("No compatible Minecraft 1.21.1 results. Try a different search.")
                    .color(MUTED),
            );
            return None;
        }
        let mut selected = None;
        for project in &results.hits {
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(&project.title).strong().size(17.0));
                ui.label(RichText::new(&project.description).color(MUTED));
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(enabled, primary_button("Install")).clicked() {
                        selected = Some(project.clone());
                    }
                    if let Some(slug) = &project.slug {
                        let segment = match kind {
                            Kind::Mod => "mod",
                            Kind::Pack => "modpack",
                            Kind::ResourcePack => "resourcepack",
                            Kind::Shader => "shader",
                        };
                        let url = format!("https://modrinth.com/{segment}/{slug}");
                        ui.hyperlink_to("Modrinth", url);
                    }
                    ui.label(
                        RichText::new(format!("by {}", project.author))
                            .small()
                            .color(MUTED),
                    );
                });
            });
        }
        let mut page = None;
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
            self.request(runtime, kind, page);
        }
        selected
    }
}
