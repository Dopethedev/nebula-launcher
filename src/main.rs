#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "microsoft_login")]
mod auth;
#[cfg(not(feature = "microsoft_login"))]
mod auth {
    //! Disabled stub. Real official Microsoft flow is in `src/auth.rs`, gated by `microsoft_login`.
    use anyhow::{Result, bail};
    pub struct MicrosoftAccount {
        pub username: String,
        pub uuid: String,
    }
    pub fn client_id() -> Result<String> {
        bail!("microsoft_login feature disabled")
    }
    pub fn minecraft_token() -> Result<String> {
        bail!("microsoft_login feature disabled")
    }
    pub async fn refresh(_client: &reqwest::Client) -> Result<MicrosoftAccount> {
        bail!("microsoft_login feature disabled")
    }
}
mod background;
mod console;
mod content;
mod dashboard;
mod first_run;
mod friends;
mod friends_page;
mod i18n;
mod instances;
mod invites_page;
mod launcher;
mod library;
mod logging;
mod mods_page;
mod offline;
mod overlay;
mod paths;
mod regression_tests;
mod server;
mod setup;
mod setup_page;
mod skin;
mod skin_server;
mod splash;
mod theme;
mod update;
mod world_backup;
mod world_page;
mod worlds;

use std::{collections::HashSet, path::Path, process::Child, time::Duration};

use anyhow::Context as _;

use eframe::egui::{
    self, Align, Button, Color32, Context, Frame, Layout, Margin, RichText, Stroke, TextEdit, Ui,
    Vec2,
};
use launcher::{LaunchMode, Profile, valid_address};
use setup_page::{Event as SetupEvent, SetupPage};
use tokio::{runtime::Runtime, sync::oneshot};
use world_page::{Event as WorldEvent, WorldPage};

const MUTED: Color32 = theme::MUTED;
const PRIMARY: Color32 = theme::ACCENT;
const ERROR: Color32 = theme::ERROR;

/// Install the rustls crypto provider before any HTTP clients are created.
/// Required when reqwest is built with "rustls-no-provider".
/// Using the ring provider which is already a transitive dependency via rustls.
/// Called by `main()` and by the regression test, so TLS setup lives in one place.
pub fn init_tls() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn main() -> eframe::Result {
    // Reliability: rotating tracing log + crash report to logs folder.
    let _log_guard = logging::init_logging();
    logging::install_crash_handler();

    // Single instance: hold an exclusive advisory lock on a data-dir file for
    // the whole process lifetime. A second launch refuses to start.
    let _instance_lock = match acquire_single_instance() {
        Ok(lock) => lock,
        Err(message) => {
            // No console in release on Windows; use a native dialog.
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title(paths::APP_NAME)
                .set_description(&message)
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            return Ok(());
        }
    };

    for dir in [
        paths::data_dir(),
        paths::config_dir(),
        paths::cache_dir(),
        paths::temp_dir(),
        paths::logs_dir(),
    ] {
        if let Err(error) = std::fs::create_dir_all(&dir) {
            eprintln!("Could not create {}: {error}", dir.display());
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1150.0, 740.0])
            .with_min_inner_size([680.0, 470.0])
            .with_app_id("com.nebula.launcher")
            .with_icon(app_icon()),
        // Use our `dirs`-based data dir instead of eframe's own defaults.
        persistence_path: Some(paths::app_state_file()),
        ..Default::default()
    };

    // Install the rustls crypto provider before any HTTP clients are created.
    init_tls();

    eframe::run_native(
        paths::APP_NAME,
        options,
        Box::new(|creation| Ok(Box::new(Nebula::new(creation)?))),
    )
}

/// Try to take an exclusive OS advisory lock; keep the file open on success.
fn acquire_single_instance() -> Result<std::fs::File, String> {
    let path = paths::instance_lock_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err("Nebula is already running".to_owned()),
        Err(std::fs::TryLockError::Error(e)) => {
            Err(format!("Could not lock {}: {e}", path.display()))
        }
    }
}

/// App icon (PNG bytes embedded in the binary; not Mojang/Microsoft art).
fn app_icon() -> egui::IconData {
    const ICON: &[u8] = include_bytes!("../assets/app-icon.png");
    match image::load_from_memory(ICON) {
        Ok(image) => {
            let rgba = image.to_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width,
                height,
            }
        }
        Err(_) => egui::IconData {
            rgba: vec![0; 4],
            width: 1,
            height: 1,
        },
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Play,
    Mods,
    Worlds,
    Invites,
    Friends,
    Console,
    Settings,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Mods => "Mods & Modpacks",
            Self::Worlds => "Worlds",
            Self::Invites => "Invites",
            Self::Friends => "Friends",
            Self::Console => "Console",
            Self::Settings => "Settings",
        }
    }

    /// Short 1-line subtitle under the page title so every page is self-explanatory.
    fn subtitle(self) -> &'static str {
        match self {
            Self::Play => "Launch your setups, modpacks, and recent worlds",
            Self::Mods => "Browse Modrinth and manage mods for your active setup",
            Self::Worlds => "Host a private co-op world or join with an invite code",
            Self::Invites => "Live world invites from your Nebula friends",
            Self::Friends => {
                "Connect with friends peer-to-peer to chat and 1-click invite to worlds"
            }
            Self::Console => "Live Minecraft output and crash diagnostics",
            Self::Settings => "Appearance, profiles, skins, memory, and updates",
        }
    }

    /// Header search placeholder, matching the page.
    fn search_hint(self) -> &'static str {
        match self {
            Self::Play => "Find a world or setup",
            Self::Mods => "Use Modrinth search below",
            Self::Worlds => "Find a world",
            Self::Invites => "Filter live invites",
            Self::Friends => "Search friends",
            Self::Console => "Use console filter below",
            Self::Settings => "Filter settings",
        }
    }
}

enum PendingInviteSync {
    WaitingInstance {
        peer: String,
        instance_id: String,
        setup_json: Option<String>,
    },
    SyncingMods {
        peer: String,
        task: tokio::task::JoinHandle<anyhow::Result<content::setup_share::SyncSummary>>,
        progress: tokio::sync::watch::Receiver<setup::Progress>,
    },
}

struct PendingUnverifiedModPrompt {
    peer: String,
    from_name: String,
    world: String,
    custom_jars: Vec<String>,
    setup_json: String,
    destination: content::setup_share::Destination,
}

fn parse_invite_loader(label: &str) -> setup::loaders::LoaderKind {
    match label.trim().to_ascii_lowercase().as_str() {
        "fabric" => setup::loaders::LoaderKind::Fabric,
        "quilt" => setup::loaders::LoaderKind::Quilt,
        "forge" => setup::loaders::LoaderKind::Forge,
        "neoforge" => setup::loaders::LoaderKind::NeoForge,
        _ => setup::loaders::LoaderKind::Vanilla,
    }
}

type FriendsStartupResult = anyhow::Result<(
    friends::protocol::FriendsService,
    tokio::sync::mpsc::UnboundedReceiver<friends::protocol::FriendEvent>,
)>;

struct Nebula {
    profile: Profile,
    page: Page,
    name: String,
    address: String,
    editing: Option<usize>,
    message: Option<(String, bool)>,
    child: Option<Child>,
    worlds: WorldPage,
    setup: SetupPage,
    mods: mods_page::ModsPage,
    instances: instances::InstanceManager,
    console_buf: console::LogBuffer,
    console_state: console::ConsoleState,
    skin_preview: skin::SkinPreview,
    skin_picker: Option<tokio::task::JoinHandle<Option<std::path::PathBuf>>>,
    skin_server: Option<skin_server::SkinServer>,
    egui_ctx: Option<Context>,
    runtime: Runtime,
    /// Persistent Iroh identity for Friends (no accounts).
    identity: Option<friends::identity::Identity>,
    friends_service: Option<std::sync::Arc<friends::protocol::FriendsService>>,
    friends_startup: Option<oneshot::Receiver<FriendsStartupResult>>,
    friend_events: tokio::sync::mpsc::UnboundedReceiver<friends::protocol::FriendEvent>,
    friend_name: String,
    friend_add: String,
    friend_mc: String,
    friends_page_state: friends_page::FriendsPageState,
    friend_add_tx: tokio::sync::mpsc::UnboundedSender<Result<(), String>>,
    friend_add_rx: tokio::sync::mpsc::UnboundedReceiver<Result<(), String>>,
    chat_open: Option<String>,
    chat_input: String,
    typing: std::collections::HashMap<String, std::time::Instant>,
    toasts: std::collections::VecDeque<Toast>,
    toast_seq: u64,
    live_invites: Vec<invites_page::LiveInvite>,
    joining_invite_peer: Option<String>,
    pending_invite_pack_peer: Option<String>,
    pending_invite_sync: Option<PendingInviteSync>,
    pending_unverified_mod_prompt: Option<PendingUnverifiedModPrompt>,
    last_shared_mods_dir: Option<std::path::PathBuf>,
    last_shared_invited_peers: HashSet<String>,
    last_overlay_state: Option<overlay::OverlayState>,
    overlay_token: Option<String>,
    invited_peers: std::collections::HashMap<String, String>,
    pending_invite_meta: std::collections::HashMap<String, friends::protocol::InviteSetupInfo>,
    was_sharing: bool,
    auto_hosted_port: Option<u16>,
    invite_send_tx: tokio::sync::mpsc::UnboundedSender<(String, Result<(), String>)>,
    invite_send_rx: tokio::sync::mpsc::UnboundedReceiver<(String, Result<(), String>)>,
    friends_dir: std::path::PathBuf,
    artwork: Option<egui::TextureHandle>,
    world_shelf: dashboard::WorldShelf,
    world_backups: world_backup::WorldBackupManager,
    server: server::ServerManager,
    screenshots: instances::ScreenshotGallery,
    session_started: Option<(std::time::Instant, Option<String>)>,
    confirm_close_host: bool,
    force_close: bool,
    world_search: String,
    new_account_name: String,
    first_run: first_run::FirstRun,
    library: library::Library,
    /// Friendly error dialog (Copy details + Open logs).
    error_dialog: Option<logging::FriendlyError>,
    /// Phase 7: update available banner.
    update_available: Option<update::UpdateInfo>,
    update_check: Option<oneshot::Receiver<anyhow::Result<Option<update::UpdateInfo>>>>,
    update_download: Option<tokio::task::JoinHandle<anyhow::Result<std::path::PathBuf>>>,
    verified_update_path: Option<std::path::PathBuf>,
    update_checked: bool,
    splash: splash::SplashScreen,
    #[cfg(feature = "microsoft_login")]
    ms_signin: Option<tokio::task::JoinHandle<anyhow::Result<auth::MicrosoftAccount>>>,
}

impl Nebula {
    fn new(creation: &eframe::CreationContext<'_>) -> std::io::Result<Self> {
        let mut profile: Profile = creation
            .storage
            .and_then(|storage| eframe::get_value(storage, eframe::APP_KEY))
            .unwrap_or_else(|| Profile {
                mode: LaunchMode::Offline,
                ..Default::default()
            });
        theme::install_fonts(&creation.egui_ctx);
        theme::apply_visuals_with_style(
            &creation.egui_ctx,
            profile.theme_preset,
            profile.accent_preset,
            profile.corner_style,
            profile.reduce_motion,
        );
        let setup = SetupPage::new(&profile.offline);
        let mut mods = mods_page::ModsPage::new(Some(paths::minecraft_dir()));
        let instances = instances::InstanceManager::new(instances::default_root());
        if mods.pack(profile.active_pack.as_deref()).is_none() {
            profile.active_pack = None;
        }
        if instances.find(profile.active_instance.as_deref()).is_none() {
            profile.active_instance = None;
        }
        // persistent Iroh friend identity (no server, no accounts)
        let friends_dir = paths::friends_dir();
        let identity = friends::identity::Identity::load_or_create(&friends_dir).ok();

        // Build tokio runtime with enough workers so P2P game tunnel traffic isn't
        // starved by background downloads, friend presence probes, or skin sync.
        let worker_threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(4, 8))
            .unwrap_or(4);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(worker_threads)
            .enable_all()
            .build()?;
        let own_name = profile.offline.username.trim().to_owned();
        let (_, friend_events) = tokio::sync::mpsc::unbounded_channel();
        let friends_startup = if profile.friends_enabled
            && let Some(identity) = &identity
        {
            let secret = identity.secret_key();
            let dir = friends_dir.clone();
            let (tx, rx) = oneshot::channel();
            runtime.spawn(async move {
                let res = friends::protocol::FriendsService::start(secret, dir, own_name).await;
                let _ = tx.send(res);
            });
            Some(rx)
        } else {
            None
        };
        let splash_enabled = profile.show_opening_animation
            && !profile.reduce_motion
            && std::env::var_os("NEBULA_SKIP_SPLASH").is_none();

        let skin_server = skin_server::SkinServer::start(&runtime).ok();
        if let Some(server) = &skin_server {
            server.set_self_skin(
                &profile.offline.username,
                &profile.offline.skin_path,
                profile.offline.skin_slim,
            );
        }

        let (invite_send_tx, invite_send_rx) = tokio::sync::mpsc::unbounded_channel();
        let (friend_add_tx, friend_add_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut start_page = match std::env::var("NEBULA_PAGE").ok().as_deref() {
            Some("worlds") => Page::Worlds,
            Some("invites") => Page::Invites,
            Some("friends") => Page::Friends,
            Some("mods") => Page::Mods,
            Some("console") => Page::Console,
            Some("settings") => Page::Settings,
            _ => Page::Play,
        };
        if let Some((kind, query)) = std::env::args()
            .skip(1)
            .find_map(|arg| parse_modrinth_uri(&arg))
        {
            mods.open_deep_link(kind, query, &runtime);
            start_page = Page::Mods;
        }
        Ok(Self {
            profile,
            page: start_page,
            name: String::new(),
            address: String::new(),
            editing: None,
            message: None,
            child: None,
            worlds: WorldPage::default(),
            setup,
            mods,
            instances,
            console_buf: console::LogBuffer::default(),
            console_state: console::ConsoleState::default(),
            skin_preview: skin::SkinPreview::default(),
            skin_picker: None,
            skin_server,
            egui_ctx: Some(creation.egui_ctx.clone()),
            identity,
            friends_service: None,
            friends_startup,
            friend_events,
            friend_name: String::new(),
            friend_add: String::new(),
            friend_mc: String::new(),
            friends_page_state: friends_page::FriendsPageState::default(),
            friend_add_tx,
            friend_add_rx,
            chat_open: None,
            chat_input: String::new(),
            typing: std::collections::HashMap::new(),
            toasts: std::collections::VecDeque::new(),
            toast_seq: 1,
            live_invites: Vec::new(),
            joining_invite_peer: None,
            pending_invite_pack_peer: None,
            pending_invite_sync: None,
            pending_unverified_mod_prompt: None,
            last_shared_mods_dir: None,
            last_shared_invited_peers: HashSet::new(),
            last_overlay_state: None,
            overlay_token: None,
            invited_peers: std::collections::HashMap::new(),
            pending_invite_meta: std::collections::HashMap::new(),
            was_sharing: false,
            auto_hosted_port: None,
            invite_send_tx,
            invite_send_rx,
            friends_dir,
            artwork: background::load(&creation.egui_ctx),
            world_shelf: dashboard::WorldShelf::default(),
            world_backups: world_backup::WorldBackupManager::default(),
            server: server::ServerManager::default(),
            screenshots: instances::ScreenshotGallery::default(),
            session_started: None,
            confirm_close_host: false,
            force_close: false,
            world_search: String::new(),
            new_account_name: String::new(),
            first_run: first_run::FirstRun::new(),
            library: library::Library,
            error_dialog: None,
            update_available: None,
            update_check: None,
            update_download: None,
            verified_update_path: None,
            update_checked: false,
            splash: splash::SplashScreen::new(splash_enabled),
            #[cfg(feature = "microsoft_login")]
            ms_signin: None,
            runtime,
        })
    }

    fn navigate(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.message = None;
        }
        if page == Page::Invites {
            for invite in &mut self.live_invites {
                invite.unread = false;
            }
        }
    }

    fn friend_form(&mut self, ui: &mut Ui) {
        ui.push_id("friend_form", |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.editing.is_none() {
                    ui.add(
                        TextEdit::singleline(&mut self.name)
                            .hint_text("Minecraft username")
                            .desired_width(160.0)
                            .margin(Margin::symmetric(8, 6))
                            .char_limit(16),
                    );
                }
                ui.add(
                    TextEdit::singleline(&mut self.address)
                        .hint_text("World address (optional)")
                        .desired_width(220.0)
                        .margin(Margin::symmetric(8, 6))
                        .char_limit(260),
                );
                let label = if self.editing.is_some() {
                    "Save address"
                } else {
                    "Save server"
                };
                if ui.add(primary_button(label)).clicked() {
                    self.save_friend();
                }
                if self.editing.is_some() && ui.button("Cancel").clicked() {
                    self.clear_friend_fields();
                }
            });
        });
    }

    fn save_friend(&mut self) {
        if let Some(index) = self.editing {
            let address = self.address.trim();
            if !address.is_empty() && !valid_address(address) {
                self.set_message(
                    "Enter a server address such as play.example.net:25565.",
                    true,
                );
                return;
            }
            self.profile.friends[index].address = address.to_owned();
        } else if let Err(error) = self.profile.add_friend(&self.name, &self.address) {
            self.set_message(error, true);
            return;
        }
        self.clear_friend_fields();
        self.message = None;
    }

    fn clear_friend_fields(&mut self) {
        self.editing = None;
        self.name.clear();
        self.address.clear();
    }

    fn friend_list(&mut self, ui: &mut Ui) {
        let mut edit = None;
        let mut remove = None;
        let mut join = None;

        for (index, friend) in self.profile.friends.iter().enumerate() {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&friend.name).strong());
                    let address = if friend.address.is_empty() {
                        "No saved world address"
                    } else {
                        &friend.address
                    };
                    ui.label(RichText::new(address).color(MUTED));
                });

                let can_join =
                    !friend.address.is_empty() && self.can_launch() && !self.worlds.is_busy();
                if ui
                    .add_enabled(can_join, Button::new("Join world"))
                    .on_disabled_hover_text(
                        "Add a world address and configure your Minecraft profile.",
                    )
                    .clicked()
                {
                    join = Some(friend.address.clone());
                }
                if ui.button("Edit").clicked() {
                    edit = Some(index);
                }
                if ui.button("Remove").clicked() {
                    remove = Some(index);
                }
            });
        }

        if let Some(index) = edit {
            self.editing = Some(index);
            self.address
                .clone_from(&self.profile.friends[index].address);
            self.message = None;
        }
        if let Some(index) = remove {
            let friend = self.profile.friends.remove(index);
            self.worlds.remove_friend(&friend.name);
            self.clear_friend_fields();
            self.message = None;
        }
        if let Some(address) = join {
            self.launch(Some(&address));
        }
    }

    /// Open the chat panel with a friend on the Friends page.
    pub fn open_chat_with(&mut self, id: &str) {
        if let Some(service) = &self.friends_service {
            service.mark_read(id);
        }
        self.chat_open = Some(id.to_owned());
        self.chat_input.clear();
        self.navigate(Page::Friends);
    }

    /// Send a world invite to a friend, reusing the private-world flow.
    pub fn invite_friend_to_world(&mut self, id: &str) {
        let Some(service) = self.friends_service.clone() else {
            self.set_message("Friends network is unavailable.".to_owned(), true);
            return;
        };
        if !self.worlds.is_sharing() {
            self.set_message(
                "Open a world to LAN and start sharing before inviting a friend.".to_owned(),
                false,
            );
            return;
        }
        let id = id.to_owned();
        let Some((friend_name, mc_name)) = service.data.read().ok().and_then(|d| {
            d.friends.iter().find(|f| f.id == id).map(|f| {
                let mc = if f.mc_username.trim().is_empty() {
                    f.name.trim().to_owned()
                } else {
                    f.mc_username.trim().to_owned()
                };
                (f.name.clone(), mc)
            })
        }) else {
            return;
        };
        if !launcher::valid_username(&mc_name) {
            self.set_message(
                format!("Set a valid Minecraft username for {friend_name} before inviting."),
                true,
            );
            return;
        }
        if self.profile.mode == LaunchMode::Offline
            && mc_name.eq_ignore_ascii_case(self.profile.offline.username.trim())
        {
            self.set_message(
                "The host and guest need different Minecraft usernames.".to_owned(),
                true,
            );
            return;
        }
        let my_name = match self.profile.mode {
            LaunchMode::Microsoft if !self.profile.microsoft_username.trim().is_empty() => {
                self.profile.microsoft_username.trim().to_owned()
            }
            _ => {
                let offline = self.profile.offline.username.trim();
                if !offline.is_empty() {
                    offline.to_owned()
                } else if !self.friend_name.trim().is_empty() {
                    self.friend_name.trim().to_owned()
                } else {
                    "Friend".to_owned()
                }
            }
        };
        let Some(result) = self.worlds.make_world_invite(&mc_name) else {
            return;
        };
        let code = match result {
            Ok(code) => code,
            Err(error) => {
                self.set_message(error.to_string(), true);
                return;
            }
        };
        self.worlds.set_invited(mc_name.clone());
        self.invited_peers.insert(id.clone(), mc_name);
        let world = self
            .worlds
            .world_name()
            .map(str::to_owned)
            .or_else(|| self.world_shelf.latest_name())
            .unwrap_or_else(|| "your world".to_owned());
        self.message = Some((format!("Sending invite to {friend_name}…"), false));
        let setup_info = self.invite_setup_info();
        self.sync_skin_server();
        self.broadcast_skin_to_peer(&id);
        let tx = self.invite_send_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let res = service
                .send_world_invite_with_meta(&id, &code, &my_name, &world, Some(setup_info))
                .await
                .map_err(|error| error.to_string());
            let _ = tx.send((friend_name, res));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    fn sync_skin_server(&self) {
        let Some(server) = &self.skin_server else {
            return;
        };
        server.set_self_skin(
            &self.profile.offline.username,
            &self.profile.offline.skin_path,
            self.profile.offline.skin_slim,
        );
        let mut allowed = vec![self.profile.offline.username.clone()];
        if let Some(service) = &self.friends_service
            && let Ok(data) = service.data.read()
        {
            for friend in &data.friends {
                let mc = if friend.mc_username.trim().is_empty() {
                    friend.name.trim()
                } else {
                    friend.mc_username.trim()
                };
                if !mc.is_empty() {
                    allowed.push(mc.to_owned());
                }
            }
        }
        allowed.extend(self.invited_peers.values().cloned());
        allowed.extend(self.worlds.invited_usernames());
        allowed.extend(self.live_invites.iter().map(|i| i.invited_username.clone()));
        server.set_allowed_sessions(allowed);
    }

    fn can_switch_offline_account(&self) -> bool {
        self.child.is_none() && !self.worlds.is_busy() && !self.worlds.is_sharing()
    }

    fn on_offline_account_changed(&mut self, toast_msg: Option<String>) {
        if let Some(service) = &self.friends_service {
            service.set_own_name(self.profile.offline.username.trim());
        }
        self.sync_skin_server();
        self.broadcast_skin_to_friends();
        if let Some(msg) = toast_msg {
            self.set_message(msg.clone(), false);
            self.toast(msg);
        }
    }

    fn sync_current_account_if_saved(&mut self) {
        let name = self.profile.offline.username.trim().to_owned();
        if self
            .profile
            .saved_accounts
            .iter()
            .any(|acc| acc.username.eq_ignore_ascii_case(&name))
        {
            let _ = self.profile.save_current_offline_account();
        }
    }

    fn render_saved_accounts_section(&mut self, ui: &mut Ui, can_switch: bool) {
        let p = theme::palette(ui.ctx());
        ui.separator();
        ui.add_space(4.0);
        ui.label(theme::semibold("Saved offline profiles").color(p.text));
        let _ = self.render_saved_accounts_list(ui, can_switch);
    }

    fn render_saved_accounts_list(&mut self, ui: &mut Ui, can_switch: bool) -> bool {
        let p = theme::palette(ui.ctx());
        let active_name = self.profile.offline.username.trim().to_owned();
        let accounts = self.profile.saved_accounts.clone();
        let mut switch_to: Option<String> = None;
        let mut remove_name: Option<String> = None;

        if accounts.is_empty() {
            ui.label(
                RichText::new(
                    "Save your current profile or add another username to swap in 1 click.",
                )
                .color(p.muted)
                .size(12.0),
            );
        } else {
            for acc in &accounts {
                let is_active = self.profile.mode == LaunchMode::Offline
                    && acc.username.eq_ignore_ascii_case(&active_name);
                let skin_tag = match (acc.skin_path.is_empty(), acc.skin_slim) {
                    (true, _) => "Default",
                    (false, true) => "Slim skin",
                    (false, false) => "Classic skin",
                };
                ui.horizontal(|ui| {
                    let label_text = if is_active {
                        format!("\u{2713} {}", acc.username)
                    } else {
                        acc.username.clone()
                    };
                    let btn = Button::new(RichText::new(label_text).color(if is_active {
                        Color32::WHITE
                    } else {
                        p.text
                    }))
                    .fill(if is_active { p.accent } else { p.elevated })
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8);
                    if ui
                        .add_enabled(can_switch && !is_active, btn)
                        .on_disabled_hover_text(if is_active {
                            "Currently active profile"
                        } else {
                            "Close running game and stop world sharing before switching profiles."
                        })
                        .clicked()
                    {
                        switch_to = Some(acc.username.clone());
                    }
                    ui.label(RichText::new(skin_tag).color(p.muted).size(11.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !is_active
                            && ui
                                .add_enabled(can_switch, Button::new("\u{00d7}").small())
                                .on_hover_text("Remove saved profile")
                                .clicked()
                        {
                            remove_name = Some(acc.username.clone());
                        }
                    });
                });
            }
        }

        let mut switched = false;
        if let Some(name) = switch_to
            && self.profile.select_offline_account(&name)
        {
            self.on_offline_account_changed(Some(format!("Switched profile to {name}.")));
            switched = true;
        }
        if let Some(name) = remove_name {
            self.profile.remove_saved_offline_account(&name);
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let current_valid = launcher::valid_username(self.profile.offline.username.trim());
            let already_saved_exact = current_valid
                && self.profile.saved_accounts.iter().any(|acc| {
                    acc.username
                        .eq_ignore_ascii_case(self.profile.offline.username.trim())
                        && acc.skin_path == self.profile.offline.skin_path
                        && acc.skin_slim == self.profile.offline.skin_slim
                });
            if current_valid
                && !already_saved_exact
                && ui
                    .add_enabled(can_switch, Button::new("+ Save current"))
                    .clicked()
            {
                match self.profile.save_current_offline_account() {
                    Ok(name) => {
                        self.on_offline_account_changed(Some(format!("Saved profile {name}.")))
                    }
                    Err(err) => self.set_message(err, true),
                }
            }
        });
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.new_account_name)
                    .hint_text("New username")
                    .desired_width(130.0)
                    .char_limit(16),
            );
            let submit = ui
                .add_enabled(
                    can_switch && !self.new_account_name.trim().is_empty(),
                    primary_button("Add & use"),
                )
                .clicked()
                || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if submit && can_switch && !self.new_account_name.trim().is_empty() {
                let candidate = self.new_account_name.clone();
                match self.profile.add_and_select_offline_account(&candidate) {
                    Ok(name) => {
                        self.new_account_name.clear();
                        self.on_offline_account_changed(Some(format!("Switched to {name}.")));
                        switched = true;
                    }
                    Err(err) => self.set_message(err, true),
                }
            }
        });
        switched
    }

    fn validated_own_skin(&self) -> Option<(String, bool, Vec<u8>)> {
        if !self.profile.friends_enabled {
            return None;
        }
        let skin_path = self.profile.offline.skin_path.trim();
        let username = self.profile.offline.username.trim().to_owned();
        if skin_path.is_empty() || !launcher::valid_username(&username) {
            return None;
        }
        let png_bytes = skin::read_validated_skin_png(Path::new(skin_path)).ok()?;
        if png_bytes.len() > skin::MAX_SHARED_SKIN_BYTES {
            return None;
        }
        Some((username, self.profile.offline.skin_slim, png_bytes))
    }

    fn broadcast_skin_to_peer(&self, peer_id: &str) {
        let Some(service) = self.friends_service.clone() else {
            return;
        };
        let Some((username, slim, png_bytes)) = self.validated_own_skin() else {
            return;
        };
        let target = peer_id.to_owned();
        self.runtime.spawn(async move {
            service
                .send_profile_skin(&target, &username, slim, png_bytes)
                .await;
        });
    }

    fn broadcast_skin_to_friends(&self) {
        let Some(service) = self.friends_service.clone() else {
            return;
        };
        let Some((username, slim, png_bytes)) = self.validated_own_skin() else {
            return;
        };
        let peer_ids: Vec<String> = service
            .data
            .read()
            .ok()
            .map(|data| {
                data.friends
                    .iter()
                    .filter(|f| f.presence != friends::model::Presence::Offline)
                    .map(|f| f.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        if peer_ids.is_empty() {
            return;
        }
        self.runtime.spawn(async move {
            for peer_id in peer_ids {
                service
                    .send_profile_skin(&peer_id, &username, slim, png_bytes.clone())
                    .await;
            }
        });
    }

    fn invite_setup_info(&self) -> friends::protocol::InviteSetupInfo {
        let (target, _, game_dir) = self.active_modrinth_target();
        let mod_count = game_dir
            .as_deref()
            .map(|g| content::installed_mods(g).len() as u32)
            .unwrap_or(0);
        let loader_version = if let Some(inst) = self.active_instance() {
            inst.loader_version.clone()
        } else if let Some(pack) = self.active_pack() {
            pack.loader.clone()
        } else {
            self.profile.offline.loader_version.clone()
        };
        let active_pack = self.active_pack();
        let pack_name = active_pack
            .map(|p| p.name.clone())
            .or_else(|| self.active_instance().map(|i| i.name.clone()));
        let pack_project_id = active_pack.and_then(|p| p.modrinth_project_id.clone());
        let pack_version_id = active_pack.and_then(|p| p.modrinth_version_id.clone());
        let setup_json = self
            .sharing_destination()
            .and_then(|dest| content::setup_share::export_manifest_bytes(&dest).ok())
            .and_then(|(_, bytes)| {
                (bytes.len() <= 48 * 1024)
                    .then(|| String::from_utf8(bytes).ok())
                    .flatten()
            });
        friends::protocol::InviteSetupInfo {
            mc_version: target.mc_version,
            loader: target.loader.label().to_owned(),
            loader_version,
            pack_name,
            pack_project_id,
            pack_version_id,
            mod_count,
            setup_json,
        }
    }

    fn available_setup_tags(&self) -> Vec<(String, String)> {
        let mut tags = Vec::new();
        let main_loader = match self.profile.offline.managed_edition {
            Some(setup::Edition::Fabric) => setup::loaders::LoaderKind::Fabric,
            Some(setup::Edition::Vanilla) => setup::loaders::LoaderKind::Vanilla,
            None if self.profile.offline.version.starts_with("fabric") => {
                setup::loaders::LoaderKind::Fabric
            }
            None => self.profile.offline.loader,
        };
        tags.push((
            self.profile.offline.base_mc_version().into_owned(),
            main_loader.label().to_owned(),
        ));
        for inst in &self.instances.instances {
            tags.push((inst.mc_version.clone(), inst.loader.label().to_owned()));
        }
        for pack in self.mods.packs() {
            tags.push((
                pack.mc_version.clone(),
                pack.effective_loader().label().to_owned(),
            ));
        }
        tags
    }

    fn switch_to_invite_setup(&mut self, peer: &str) {
        let Some(info) = self
            .live_invites
            .iter()
            .find(|i| i.peer == peer)
            .and_then(|i| i.setup.clone())
        else {
            return;
        };
        self.profile.mode = LaunchMode::Offline;
        // 1) If the invite specifies a Modrinth modpack project ID, prefer an installed matching pack.
        if let Some(pid) = info.pack_project_id.as_deref()
            && let Some(pack) = self
                .mods
                .packs()
                .iter()
                .filter(|p| {
                    p.modrinth_project_id.as_deref() == Some(pid)
                        && p.mc_version.eq_ignore_ascii_case(&info.mc_version)
                        && p.effective_loader()
                            .label()
                            .eq_ignore_ascii_case(&info.loader)
                })
                .max_by_key(|p| {
                    info.pack_name
                        .as_deref()
                        .is_some_and(|name| p.name.eq_ignore_ascii_case(name))
                        as u8
                })
        {
            self.profile.active_pack = Some(pack.id.clone());
            self.profile.active_instance = None;
            let msg = format!(
                "Switched to {} ({} · {}).",
                pack.name,
                pack.mc_version,
                pack.effective_loader().label()
            );
            self.set_message(msg.clone(), false);
            self.toast(msg);
            return;
        }
        // 2) Otherwise prefer an isolated instance matching MC version + loader (and pack name if given).
        if let Some(inst) = self
            .instances
            .instances
            .iter()
            .filter(|i| {
                i.mc_version.eq_ignore_ascii_case(&info.mc_version)
                    && i.loader.label().eq_ignore_ascii_case(&info.loader)
            })
            .max_by_key(|i| {
                info.pack_name
                    .as_deref()
                    .is_some_and(|name| i.name.eq_ignore_ascii_case(name)) as u8
            })
        {
            self.profile.active_instance = Some(inst.id.clone());
            self.profile.active_pack = None;
            let msg = format!(
                "Switched to {} ({} · {}).",
                inst.name,
                inst.mc_version,
                inst.loader.label()
            );
            self.set_message(msg.clone(), false);
            self.toast(msg);
            return;
        }
        // 3) Otherwise check any installed modpack matching MC version + loader.
        if let Some(pack) = self
            .mods
            .packs()
            .iter()
            .filter(|p| {
                p.mc_version.eq_ignore_ascii_case(&info.mc_version)
                    && p.effective_loader()
                        .label()
                        .eq_ignore_ascii_case(&info.loader)
            })
            .max_by_key(|p| {
                info.pack_name
                    .as_deref()
                    .is_some_and(|name| p.name.eq_ignore_ascii_case(name)) as u8
            })
        {
            self.profile.active_pack = Some(pack.id.clone());
            self.profile.active_instance = None;
            let msg = format!(
                "Switched to {} ({} · {}).",
                pack.name,
                pack.mc_version,
                pack.effective_loader().label()
            );
            self.set_message(msg.clone(), false);
            self.toast(msg);
            return;
        }
        self.profile.active_instance = None;
        self.profile.active_pack = None;
        let msg = format!(
            "Switched to Main installation ({} · {}).",
            info.mc_version, info.loader
        );
        self.set_message(msg.clone(), false);
        self.toast(msg);
    }

    fn install_invite_pack(&mut self, peer: &str) {
        if self.mods.is_busy() || self.setup.is_busy() {
            self.set_message(
                "Finish the current installation before installing an invite modpack.".to_owned(),
                true,
            );
            return;
        }
        let Some(info) = self
            .live_invites
            .iter()
            .find(|i| i.peer == peer)
            .and_then(|i| i.setup.clone())
        else {
            return;
        };
        let Some(project_id) = info.pack_project_id.clone() else {
            self.set_message(
                "This invite does not carry a Modrinth modpack ID.".to_owned(),
                true,
            );
            return;
        };
        if let Some(existing) = self.mods.packs().iter().find(|p| {
            p.modrinth_project_id.as_deref() == Some(project_id.as_str())
                && p.mc_version.eq_ignore_ascii_case(&info.mc_version)
                && p.effective_loader()
                    .label()
                    .eq_ignore_ascii_case(&info.loader)
        }) {
            self.profile.mode = LaunchMode::Offline;
            self.profile.active_pack = Some(existing.id.clone());
            self.profile.active_instance = None;
            let msg = format!("Switched to installed modpack {}.", existing.name);
            self.set_message(msg.clone(), false);
            self.toast(msg);
            return;
        }
        let pack_label = info
            .pack_name
            .clone()
            .unwrap_or_else(|| "modpack".to_owned());
        self.pending_invite_pack_peer = Some(peer.to_owned());
        self.mods.start_pack_by_id(
            &self.runtime,
            project_id,
            info.pack_version_id,
            Some(info.mc_version),
        );
        let msg = format!("Installing {pack_label} from invite…");
        self.set_message(msg.clone(), false);
        self.toast(msg);
    }

    fn sync_invite_mods(&mut self, peer: &str) {
        let Some((setup_json, host_mc, host_loader)) = self
            .live_invites
            .iter()
            .find(|i| i.peer == peer)
            .and_then(|i| i.setup.as_ref())
            .and_then(|s| {
                s.setup_json
                    .clone()
                    .map(|json| (json, s.mc_version.clone(), s.loader.clone()))
            })
        else {
            self.set_message(
                "This invite does not carry a shareable mod list.".to_owned(),
                true,
            );
            return;
        };
        let Some(destination) = self.sharing_destination() else {
            self.set_message(
                format!(
                    "Switch to a {host_mc} ({host_loader}) setup before syncing this friend's mod list."
                ),
                true,
            );
            return;
        };
        self.mods
            .start_share_preview_bytes(&self.runtime, setup_json.into_bytes(), destination);
        self.navigate(Page::Mods);
        self.set_message(
            "Review the friend's mod list and click Apply to sync.".to_owned(),
            false,
        );
    }

    fn friends_page(&mut self, ui: &mut Ui) {
        let detected_port = self.detected_lan_port().map(|(port, _)| port);
        let busy = self.setup.is_busy() || self.mods.is_busy() || self.worlds.is_busy();
        let world_session_summary = self.worlds.session_summary();
        let default_display_name = match self.profile.mode {
            LaunchMode::Microsoft if !self.profile.microsoft_username.trim().is_empty() => {
                self.profile.microsoft_username.trim().to_owned()
            }
            _ => self.profile.offline.username.trim().to_owned(),
        };

        let service = self.friends_service.clone();
        let (friend_id, incoming, friends, messages, unread_counts, total_unread) =
            if let Some(svc) = &service {
                let mut data = svc.data.read().unwrap_or_else(|e| e.into_inner()).clone();
                data.online_first();
                let mut unread_counts = std::collections::HashMap::new();
                for f in &data.friends {
                    let count = svc.unread(&f.id);
                    if count > 0 {
                        unread_counts.insert(f.id.clone(), count);
                    }
                }
                let messages = self
                    .chat_open
                    .as_deref()
                    .map(|peer| svc.messages(peer))
                    .unwrap_or_default();
                (
                    Some(svc.id_string()),
                    data.incoming,
                    data.friends,
                    messages,
                    unread_counts,
                    svc.total_unread(),
                )
            } else {
                (
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    std::collections::HashMap::new(),
                    0,
                )
            };

        let left_w = friends_page::left_column_width(ui.available_width());
        let action = friends_page::show(
            ui,
            &mut self.friends_page_state,
            friends_page::FriendsView {
                friend_id,
                incoming: &incoming,
                friends: &friends,
                messages: &messages,
                unread_counts: &unread_counts,
                total_unread,
                skin_head: self.skin_preview.head.as_ref(),
                default_display_name: &default_display_name,
                search: &self.world_search,
                is_sharing: self.worlds.is_sharing(),
                is_guest_connected: self.worlds.is_guest_connected(),
                world_session_summary: &world_session_summary,
                detected_lan_port: detected_port,
                invited_peers: &self.invited_peers,
                typing_peers: &self.typing,
                live_invite_count: self.live_invites.len(),
                busy,
                friend_name: &mut self.friend_name,
                friend_add: &mut self.friend_add,
                friend_mc: &mut self.friend_mc,
                chat_open: &mut self.chat_open,
                chat_input: &mut self.chat_input,
            },
        );

        let has_service = service.is_some();
        if let Some(action) = action {
            self.handle_friends_action(ui.ctx(), action, service);
        }

        let addr_w = if !has_service {
            ui.available_width()
        } else {
            left_w
        };
        ui.allocate_ui_with_layout(Vec2::new(addr_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(addr_w);
            ui.set_width(addr_w);
            self.saved_addresses(ui);
        });
    }

    fn handle_friends_action(
        &mut self,
        ctx: &Context,
        action: friends_page::FriendsAction,
        service: Option<std::sync::Arc<friends::protocol::FriendsService>>,
    ) {
        use friends_page::FriendsAction::*;
        match action {
            CopyFriendCode(name) => {
                if let Some(svc) = service {
                    svc.set_own_name(name.trim());
                    match svc.friend_invite(name.trim()) {
                        Ok(code) => {
                            ctx.copy_text(code);
                            self.set_message(
                                "Friend Code copied — send it to a friend to connect.".to_owned(),
                                false,
                            );
                        }
                        Err(err) => self.set_message(err.to_string(), true),
                    }
                }
            }
            CopyFriendId(id) => {
                ctx.copy_text(id);
                self.set_message("Friend ID copied.".to_owned(), false);
            }
            AddFriend {
                code_or_id,
                own_name,
                mc_username,
            } => {
                if let Some(svc) = service {
                    svc.set_own_name(own_name.trim());
                    let tx = self.friend_add_tx.clone();
                    let egui_ctx = self.egui_ctx.clone();
                    self.set_message("Sending friend request…".to_owned(), false);
                    self.runtime.spawn(async move {
                        let res = svc
                            .add_friend(&code_or_id, &own_name, &mc_username)
                            .await
                            .map_err(|e| e.to_string());
                        let _ = tx.send(res);
                        if let Some(egui_ctx) = egui_ctx {
                            egui_ctx.request_repaint();
                        }
                    });
                }
            }
            AcceptRequest(id) => {
                if let Some(svc) = service {
                    self.runtime.spawn(async move {
                        let _ = svc.accept(&id).await;
                    });
                }
            }
            DeclineRequest(id) => {
                if let Some(svc) = service {
                    self.runtime.spawn(async move {
                        let _ = svc.decline(&id).await;
                    });
                }
            }
            OpenChat(id) => {
                if let Some(svc) = service {
                    svc.mark_read(&id);
                }
                self.chat_open = Some(id);
                self.chat_input.clear();
            }
            CloseChat => {
                self.chat_open = None;
            }
            SendTyping(peer) => {
                if let Some(svc) = service {
                    self.runtime.spawn(async move {
                        svc.send_typing(&peer).await;
                    });
                }
            }
            SendChat { peer, text } => {
                if let Some(svc) = service {
                    self.runtime.spawn(async move {
                        let _ = svc.send_chat(&peer, &text).await;
                    });
                }
            }
            InviteToWorld(id) => {
                self.invite_friend_to_world(&id);
            }
            UpdateFriendMcName { peer, mc_username } => {
                if let Some(svc) = service {
                    {
                        let mut data = svc.data.write().unwrap_or_else(|e| e.into_inner());
                        if let Some(friend) = data.friends.iter_mut().find(|f| f.id == peer) {
                            friend.mc_username = mc_username.clone();
                        }
                    }
                    let snapshot = svc.data.read().unwrap_or_else(|e| e.into_inner()).clone();
                    let _ = snapshot.save(&self.friends_dir);
                    self.set_message(
                        format!("Updated Minecraft username to {mc_username}."),
                        false,
                    );
                }
            }
            RemoveFriend(id) => {
                if let Some(svc) = service {
                    svc.data
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove_friend(&id);
                    let _ = svc
                        .data
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        .save(&self.friends_dir);
                    if self.chat_open.as_deref() == Some(id.as_str()) {
                        self.chat_open = None;
                    }
                }
            }
            ShareLanWorld(port) => {
                self.worlds
                    .share(&self.runtime, port, self.world_shelf.latest_name());
                self.set_message("Starting private sharing…".to_owned(), false);
            }
            StopSharing => {
                self.worlds.stop_sharing();
                self.set_message("Sharing stopped. All invite codes ended.".to_owned(), false);
            }
            DisconnectGuest => {
                self.worlds.disconnect();
                self.set_message("Disconnected from your friend.".to_owned(), false);
            }
            OpenWorlds => self.navigate(Page::Worlds),
            OpenInvites => self.navigate(Page::Invites),
        }
    }

    fn saved_addresses(&mut self, ui: &mut Ui) {
        ui.add_space(12.0);
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::CollapsingHeader::new("Saved server addresses").show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Optional: save a regular multiplayer server IP (e.g. play.example.net:25565) for quick joining.",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
                ui.add_space(4.0);
                self.friend_form(ui);
                self.friend_list(ui);
            });
        });
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        let search = self.world_search.trim().to_ascii_lowercase();
        let show_section = |keywords: &str| search.is_empty() || keywords.contains(&search);
        let can_change = self.child.is_none()
            && !self.worlds.is_busy()
            && !self.worlds.is_sharing()
            && !self.setup.is_busy()
            && !self.mods.is_busy()
            && !self.instances.is_busy();

        if show_section(
            "theme appearance colors accent oled light smash ender nether moss twilight obsidian paper pixel motion animation font",
        ) {
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(theme::heading("Appearance & Themes", 18.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        theme::badge_pill(ui, self.profile.theme_preset.label(), p.highlight);
                    });
                });
                ui.label(
                    RichText::new("Each theme updates the whole palette and pixel-art hero scene.")
                        .size(12.0)
                        .color(p.muted),
                );
                ui.add_space(6.0);

                // Responsive grid of live miniature theme preview cards.
                let gap = 8.0;
                let avail = ui.available_width().max(260.0);
                let cols = if avail >= 660.0 { 4 } else { 2 };
                let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(120.0);
                for row in theme::ThemePreset::ALL.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &preset in row {
                            let selected = self.profile.theme_preset == preset;
                            if theme::theme_card(ui, preset, selected, card_w).clicked() {
                                self.profile.theme_preset = preset;
                                self.profile.accent_preset = theme::AccentPreset::ThemeDefault;
                            }
                        }
                    });
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::semibold("UI Style").size(12.5));
                    for style in theme::CornerStyle::ALL {
                        let selected = self.profile.corner_style == style;
                        let btn = Button::new(RichText::new(style.label()).size(12.0).color(
                            if selected {
                                theme::on_accent_color(p.accent)
                            } else {
                                p.text
                            },
                        ))
                        .fill(if selected { p.accent } else { p.elevated })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if selected {
                                p.highlight
                            } else {
                                p.subtle_border()
                            },
                        ))
                        .corner_radius(p.widget_radius());
                        if ui.add(btn).clicked() {
                            self.profile.corner_style = style;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::semibold("Accent Override").size(12.5));
                    for preset in theme::AccentPreset::PRESETS {
                        let selected = self.profile.accent_preset == preset;
                        let [r, g, b] = preset.rgb_for(self.profile.theme_preset);
                        let swatch = Color32::from_rgb(r, g, b);
                        let (sr, sresp) =
                            ui.allocate_exact_size(Vec2::new(24.0, 22.0), egui::Sense::click());
                        ui.painter().rect_filled(sr, p.widget_radius(), swatch);
                        if selected {
                            ui.painter().rect_stroke(
                                sr.expand(2.0),
                                p.widget_radius(),
                                Stroke::new(2.0_f32, p.text),
                                egui::StrokeKind::Outside,
                            );
                            ui.painter().rect_stroke(
                                sr,
                                p.widget_radius(),
                                Stroke::new(1.5_f32, theme::on_accent_color(swatch)),
                                egui::StrokeKind::Inside,
                            );
                        } else {
                            ui.painter().rect_stroke(
                                sr,
                                p.widget_radius(),
                                Stroke::new(1.0_f32, p.subtle_border()),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if sresp.on_hover_text(preset.label()).clicked() {
                            self.profile.accent_preset = preset;
                        }
                    }
                    let mut custom_rgb = self
                        .profile
                        .accent_preset
                        .rgb_for(self.profile.theme_preset);
                    if ui.color_edit_button_srgb(&mut custom_rgb).changed() {
                        self.profile.accent_preset = theme::AccentPreset::Custom(custom_rgb);
                    }
                });

                ui.add_space(8.0);
                theme::toggle_switch(
                    ui,
                    &mut self.profile.reduce_motion,
                    i18n::tr(&self.profile.language, "settings.reduce_motion"),
                );
                ui.horizontal(|ui| {
                    theme::toggle_switch(
                        ui,
                        &mut self.profile.show_opening_animation,
                        i18n::tr(&self.profile.language, "settings.opening_animation"),
                    );
                    if ui
                        .add_enabled(!self.profile.reduce_motion, Button::new("Replay intro"))
                        .on_disabled_hover_text("Disabled while Reduce motion is enabled.")
                        .clicked()
                    {
                        self.splash.restart();
                    }
                });
            });
            ui.add_space(10.0);
        }

        if show_section("skin avatar offline png steve alex") {
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("Offline Skin & Avatar", 20.0));
                ui.label(
                    RichText::new(
                        "Choose a 64x64 or 64x32 Minecraft skin PNG. Rendered in-game and synced to friends in Nebula worlds.",
                    )
                    .color(p.muted),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if let Some(body) = &self.skin_preview.body {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(48.0, 96.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect.expand(4.0), 8, p.sidebar);
                        egui::Image::from_texture(body).paint_at(ui, rect);
                    }
                    ui.vertical(|ui| {
                        let picking = self.skin_picker.is_some();
                        if ui
                            .add_enabled(!picking, primary_button("Choose skin PNG…"))
                            .clicked()
                        {
                            self.skin_picker = Some(self.runtime.spawn(async {
                                rfd::AsyncFileDialog::new()
                                    .add_filter("Minecraft Skin PNG", &["png"])
                                    .pick_file()
                                    .await
                                    .map(|f| f.path().to_owned())
                            }));
                        }
                        if theme::toggle_switch(
                            ui,
                            &mut self.profile.offline.skin_slim,
                            "Slim (Alex) arm model",
                        )
                        .changed()
                        {
                            self.sync_current_account_if_saved();
                            self.on_offline_account_changed(None);
                        }
                        if !self.profile.offline.skin_path.is_empty()
                            && ui.button("Clear custom skin").clicked()
                        {
                            self.profile.offline.skin_path.clear();
                            self.sync_current_account_if_saved();
                            self.sync_skin_server();
                        }
                        if let Some(err) = &self.skin_preview.error {
                            ui.label(RichText::new(err).color(p.error).size(12.0));
                        } else if !self.profile.offline.skin_path.is_empty() {
                            ui.label(
                                RichText::new(&self.profile.offline.skin_path)
                                    .color(p.muted)
                                    .size(12.0),
                            );
                        }
                    });
                });
                ui.add_space(10.0);
                self.render_saved_accounts_section(ui, can_change);
            });
            ui.add_space(10.0);
        }

        if show_section(
            "profile account ram java directory language updates logs reset friends prism microsoft",
        ) {
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("Minecraft profile & general", 20.0));
                ui.add_enabled_ui(can_change, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let modes = vec![
                            (LaunchMode::Prism, "Prism Launcher"),
                            (LaunchMode::Offline, "Offline profile"),
                        ];
                        // Keep Microsoft UI hidden unless `microsoft_login` feature is enabled.
                        #[cfg(feature = "microsoft_login")]
                        let modes = {
                            let mut modes = modes;
                            modes.push((LaunchMode::Microsoft, "Microsoft account"));
                            modes
                        };
                        for (mode, label) in modes {
                            let selected = self.profile.mode == mode;
                            let pill = Button::new(RichText::new(label).color(if selected {
                                Color32::WHITE
                            } else {
                                p.muted
                            }))
                            .fill(if selected { p.accent } else { p.elevated })
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(255);
                            if ui.add(pill).clicked() {
                                self.profile.mode = mode;
                            }
                        }
                    });
                    ui.add_space(theme::SPACING);

                    // Language-ready string key; `en` default. Full translations later.
                    ui.horizontal(|ui| {
                        ui.label(i18n::tr(&self.profile.language, "settings.language"));
                        ui.add(egui::TextEdit::singleline(&mut self.profile.language).desired_width(80.0));
                    });
                    // RAM (Minecraft `-Xmx`) shown in GB; stored in MB internally.
                    ui.label(i18n::tr(&self.profile.language, "settings.ram"));
                    crate::first_run::render_ram_slider(ui, &mut self.profile.offline.ram_mb);
                    // Java path override (empty = auto-detect / managed).
                    field(
                        ui,
                        i18n::tr(&self.profile.language, "settings.java_path"),
                        &mut self.profile.offline.java,
                        "auto-detect Java",
                    );
                    // Game directory (separate from Minecraft install; real saves untouched).
                    let prev_game_dir = self.profile.offline.game_directory.clone();
                    field(
                        ui,
                        i18n::tr(&self.profile.language, "settings.game_dir"),
                        &mut self.profile.offline.game_directory,
                        "default",
                    );
                    if self.profile.offline.game_directory != prev_game_dir {
                        self.profile.offline.managed_edition = None;
                    }
                    // Phase 7: check for updates on start + from Settings.
                    theme::toggle_switch(
                        ui,
                        &mut self.profile.check_for_updates,
                        i18n::tr(&self.profile.language, "settings.check_updates"),
                    );
                    let checking = self.update_check.is_some();
                    let label = if checking { "settings.checking_updates" } else { "settings.check_updates" };
                    if ui.add_enabled(!checking, Button::new(i18n::tr(&self.profile.language, label))).clicked() {
                        self.start_update_check(ui.ctx());
                    }
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(i18n::tr(&self.profile.language, "settings.open_logs"))).clicked() {
                            open_folder(&crate::paths::logs_dir());
                        }
                        if ui.add_enabled(!self.mods.is_busy(), Button::new(i18n::tr(&self.profile.language, "settings.reset"))).clicked() {
                            self.reset_launcher();
                        }
                    });

                    // Friends transparency + opt-out.
                    ui.add_space(theme::SPACING);
                    ui.label(RichText::new(i18n::tr(&self.profile.language, "friends.note")).color(p.muted).size(13.0));
                    if theme::toggle_switch(
                        ui,
                        &mut self.profile.friends_enabled,
                        i18n::tr(&self.profile.language, "friends.disable"),
                    )
                    .changed()
                    {
                        if self.profile.friends_enabled {
                            if self.friends_service.is_none()
                                && self.friends_startup.is_none()
                                && let Some(identity) = &self.identity
                            {
                                let secret = identity.secret_key();
                                let dir = self.friends_dir.clone();
                                let own_name = if !self.friend_name.trim().is_empty() {
                                    self.friend_name.trim().to_owned()
                                } else {
                                    self.profile.offline.username.trim().to_owned()
                                };
                                match self.runtime.block_on(
                                    friends::protocol::FriendsService::start(secret, dir, own_name),
                                ) {
                                    Ok((service, receiver)) => {
                                        self.friends_service = Some(std::sync::Arc::new(service));
                                        self.friend_events = receiver;
                                    }
                                    Err(err) => {
                                        self.profile.friends_enabled = false;
                                        self.set_message(
                                            format!("Could not start Nebula Friends: {err:#}"),
                                            true,
                                        );
                                    }
                                }
                            }
                        } else {
                            self.friends_startup = None;
                            self.friends_service = None;
                            self.chat_open = None;
                        }
                    }
                    match self.profile.mode {
                        LaunchMode::Prism => {
                            ui.label(RichText::new("Use a Minecraft account and instance already set up in Prism.").color(p.muted));
                            field(ui, "Executable path", &mut self.profile.prism_path, "prismlauncher");
                            #[cfg(target_os = "linux")]
                            ui.label(RichText::new("Enter flatpak for a Flatpak installation.").color(p.muted));
                            field(ui, "Instance ID", &mut self.profile.instance, "Instance folder name");
                            ui.hyperlink_to(
                                "Find your Prism instance ID",
                                "https://prismlauncher.org/wiki/getting-started/command-line-interface/",
                            );
                        }
                        LaunchMode::Microsoft => {
                            // Microsoft sign-in UI is hidden unless `microsoft_login` is enabled.
                            #[cfg(feature = "microsoft_login")]
                            {
                                ui.label(RichText::new("Sign in with Microsoft to play on online servers. Tokens are stored in your OS keychain; offline mode still works.").color(p.muted));
                                ui.label(RichText::new(if self.profile.microsoft_username.is_empty() {
                                    "Not signed in".to_owned()
                                } else {
                                    format!("Signed in as {}", self.profile.microsoft_username)
                                }).color(p.muted));
                                ui.horizontal(|ui| {
                                    if ui.add(primary_button("Sign in with Microsoft")).clicked() {
                                        self.sign_in_microsoft();
                                    }
                                    if ui.add(Button::new("Sign out")).clicked() {
                                        let _ = auth::logout();
                                        self.profile.microsoft_username.clear();
                                        self.profile.microsoft_uuid.clear();
                                    }
                                });
                                ui.label(RichText::new("Requires a registered Azure app id (NEBULA_MS_CLIENT_ID) and an owned Minecraft license.").color(p.muted).size(13.0));
                                let offline = &mut self.profile.offline;
                                field(ui, "Minecraft installation directory", &mut offline.install_directory, "Folder containing versions, libraries, and assets");
                            }
                        }
                        LaunchMode::Offline => {
                            ui.label(RichText::new("Manage installations from Play or create custom instances.").color(p.muted));
                            let username_changed = {
                                let offline = &mut self.profile.offline;
                                let username_changed = field(
                                    ui,
                                    "Minecraft username",
                                    &mut offline.username,
                                    "Your offline username",
                                );
                                ui.add_space(4.0);
                                ui.checkbox(
                                    &mut offline.low_end_mode,
                                    "Low-End Performance Mode (tuned G1GC flags)",
                                );
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("JVM GC preset:");
                                    egui::ComboBox::from_id_salt("jvm_gc_preset_combo")
                                        .selected_text(offline.jvm_preset.label())
                                        .show_ui(ui, |ui| {
                                            for &preset in offline::JvmPreset::ALL {
                                                ui.selectable_value(
                                                    &mut offline.jvm_preset,
                                                    preset,
                                                    preset.label(),
                                                );
                                            }
                                        });
                                });
                                ui.label(
                                    RichText::new(
                                        "Matches -Xms and -Xmx to eliminate heap-resize stutters. Auto selects Low-End G1GC (≤4 GB), Standard G1GC (4–8 GB), or Gen ZGC (10 GB+), and enables Compact Object Headers on Java 25+.",
                                    )
                                    .small()
                                    .color(p.muted),
                                );
                                egui::CollapsingHeader::new("Advanced paths & JVM args").show(ui, |ui| {
                                    let mut changed = field(ui, "Minecraft installation directory", &mut offline.install_directory, "Folder containing versions, libraries, and assets");
                                    changed |= field(ui, "Version folder name", &mut offline.version, "1.21.1");
                                    changed |= field(ui, "Java executable", &mut offline.java, "java");
                                    changed |= field(ui, "Game directory (optional)", &mut offline.game_directory, "Uses the installation directory by default");
                                    let _ = field(ui, "Extra JVM arguments", &mut offline.jvm_args, "-XX:+UseG1GC");
                                    let _ = field(ui, "Wrapper command", &mut offline.wrapper_command, "e.g. gamemoderun mangohud");
                                    if changed {
                                        offline.managed_edition = None;
                                    }
                                });
                                username_changed
                            };
                            if username_changed {
                                self.sync_skin_server();
                            }
                        }
                    }
                });
            });
            ui.add_space(12.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(theme::heading("Playtime, Screenshots & Sync", 18.0));
                let total_secs = self.instances.total_playtime_secs();
                ui.horizontal_wrapped(|ui| {
                    theme::badge_pill(
                        ui,
                        &format!("Total tracked: {}", instances::format_playtime(total_secs)),
                        p.accent_icon,
                    );
                    if let Some(inst) = self.active_instance() {
                        theme::badge_pill(
                            ui,
                            &format!(
                                "{}: {}",
                                inst.name,
                                instances::format_playtime(inst.playtime_secs)
                            ),
                            p.online,
                        );
                    }
                });
                ui.add_space(6.0);
                if ui
                    .button("Sync options.txt & resource packs to all instances")
                    .on_hover_text(
                        "Copies the active setup's options.txt and hardlinks missing resource packs into every other instance/pack.",
                    )
                    .clicked()
                {
                    if let Some(src) = self.active_game_dir() {
                        let mut targets: Vec<std::path::PathBuf> = self
                            .instances
                            .instances
                            .iter()
                            .map(|i| i.game_dir(&self.instances.root))
                            .collect();
                        targets.extend(self.mods.packs().iter().map(|pk| pk.game_dir()));
                        if let Some(main_dir) = self.profile.offline.game_dir() {
                            targets.push(main_dir.to_owned());
                        }
                        let src_clone = src.clone();
                        let res = self
                            .runtime
                            .block_on(tokio::task::spawn_blocking(move || {
                                content::sync_options_and_resourcepacks(&src_clone, &targets)
                            }));
                        match res {
                            Ok(Ok(rep)) => self.set_message(
                                format!(
                                    "Synced {} instance(s): {} options.txt, {} resource pack(s) linked.",
                                    rep.targets, rep.options_synced, rep.packs_linked
                                ),
                                false,
                            ),
                            Ok(Err(err)) => self.set_message(format!("Sync failed: {err:#}"), true),
                            Err(err) => self.set_message(format!("Sync failed: {err}"), true),
                        }
                    } else {
                        self.set_message("Set up or select an active instance first.".to_owned(), true);
                    }
                }
                ui.add_space(6.0);
                let active_dir = self.active_game_dir();
                egui::CollapsingHeader::new("Screenshots Gallery")
                    .default_open(false)
                    .show(ui, |ui| {
                        self.screenshots.show(ui, active_dir.as_deref());
                    });
            });
        }
    }

    #[cfg(feature = "microsoft_login")]
    fn sign_in_microsoft(&mut self) {
        if self.ms_signin.is_some() {
            return;
        }
        let client = match reqwest::Client::builder().https_only(true).build() {
            Ok(c) => c,
            Err(e) => {
                self.set_message(format!("HTTP client error: {e}"), true);
                return;
            }
        };
        let device = match self.runtime.block_on(auth::begin_device(&client)) {
            Ok(d) => d,
            Err(error) => {
                self.set_message(format!("Microsoft sign-in failed: {error:#}"), true);
                return;
            }
        };
        self.set_message(
            format!(
                "{} (go to {}, enter code {})",
                device.message, device.verification_uri, device.user_code
            ),
            false,
        );
        let _ = webbrowser_open(&device.verification_uri);
        self.ms_signin = Some(
            self.runtime
                .spawn(async move { auth::complete_device(&client, &device).await }),
        );
    }

    fn show_error_dialog(&mut self, ctx: &egui::Context) {
        let Some(error) = self.error_dialog.clone() else {
            return;
        };
        let mut close = false;
        egui::Window::new(error.title.clone())
            .collapsible(false)
            .resizable(true)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_size([460.0, 240.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&error.message).strong());
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&error.details)
                                .color(MUTED)
                                .size(13.0)
                                .monospace(),
                        );
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(Button::new("Copy details")).clicked() {
                        ctx.copy_text(error.details.clone());
                    }
                    if ui.add(Button::new("Open logs")).clicked() {
                        open_folder(&error.log_path);
                    }
                    if let Some(game_log) = &error.game_log
                        && ui.add(Button::new("Open game log")).clicked()
                    {
                        let _ = std::process::Command::new(if cfg!(target_os = "windows") {
                            "notepad"
                        } else if cfg!(target_os = "macos") {
                            "open"
                        } else {
                            "xdg-open"
                        })
                        .arg(game_log)
                        .spawn();
                    }
                    if ui.add(Button::new("Close")).clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.error_dialog = None;
        }
    }

    fn show_unverified_mod_prompt(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.pending_unverified_mod_prompt.take() else {
            return;
        };
        let mut decision: Option<bool> = None;
        egui::Window::new("Trust Custom Mods from Friend?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} invited you to \"{}\" with custom mod JARs not verified by Modrinth:",
                        prompt.from_name, prompt.world
                    ))
                    .strong(),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for jar in &prompt.custom_jars {
                            ui.label(RichText::new(format!("• {jar}")).monospace());
                        }
                    });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Custom JARs run arbitrary code on your computer when Minecraft starts. Only download them from friends you trust.",
                    )
                    .color(MUTED)
                    .size(12.5),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button("Trust & Download")).clicked() {
                        decision = Some(true);
                    }
                    if ui.add(Button::new("Cancel")).clicked() {
                        decision = Some(false);
                    }
                });
            });
        match decision {
            Some(true) => {
                self.start_auto_sync_mods(&prompt.peer, prompt.setup_json, prompt.destination);
            }
            Some(false) => {
                self.set_message("Cancelled downloading unverified custom mods.", false);
            }
            None => {
                self.pending_unverified_mod_prompt = Some(prompt);
            }
        }
    }

    fn start_update_check(&mut self, ctx: &Context) {
        let (sender, receiver) = oneshot::channel();
        self.update_check = Some(receiver);
        ctx.request_repaint();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let result = update::check_for_updates().await;
            let _ = sender.send(result);
            ctx.request_repaint();
        });
    }

    fn poll_update_check(&mut self) {
        let Some(receiver) = &mut self.update_check else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(info)) => {
                if self.update_available.as_ref().map(|u| &u.tag) != info.as_ref().map(|u| &u.tag) {
                    self.verified_update_path = None;
                }
                self.update_available = info;
            }
            Ok(Err(error)) => tracing::debug!(%error, "Update check failed"),
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => {}
        }
        self.update_check = None;
    }

    fn show_update_banner(&mut self, ui: &mut Ui) {
        let Some(info) = self.update_available.clone() else {
            return;
        };
        egui::Panel::top("nebula_update_banner").show_inside(ui, |ui| {
            egui::Frame::new()
                .fill(PRIMARY)
                .corner_radius(8)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Update available: {}", info.tag))
                                .strong()
                                .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            RichText::new("never updated silently").color(egui::Color32::WHITE),
                        );
                        if !info.notes.trim().is_empty() {
                            ui.label(
                                RichText::new(
                                    info.notes.lines().take(3).collect::<Vec<_>>().join(" "),
                                )
                                .color(egui::Color32::WHITE)
                                .size(13.0),
                            );
                        }
                        if let Some(path) = self.verified_update_path.clone() {
                            if ui.add(Button::new("Launch update")).clicked() {
                                match update::launch_verified_update(&path) {
                                    Ok(()) => self.set_message(
                                        format!("Launched verified update {}.", info.tag),
                                        false,
                                    ),
                                    Err(err) => self.set_message(
                                        format!("Could not launch update: {err:#}"),
                                        true,
                                    ),
                                }
                            }
                            if ui.add(Button::new("Open folder")).clicked()
                                && let Some(folder) = path.parent()
                            {
                                open_folder(folder);
                            }
                        } else {
                            let downloading = self.update_download.is_some();
                            let dl_label = if downloading {
                                "Downloading…"
                            } else {
                                "Download"
                            };
                            if ui
                                .add_enabled(!downloading, Button::new(dl_label))
                                .clicked()
                            {
                                self.download_update(info.clone());
                            }
                        }
                        if ui.add(Button::new("View release")).clicked()
                            && update::is_allowed_external_url(&info.html_url)
                        {
                            let _ = webbrowser_open(&info.html_url);
                        }
                        if ui.add(Button::new("Dismiss")).clicked() {
                            self.update_available = None;
                            self.verified_update_path = None;
                        }
                    });
                });
        });
    }

    /// One-click download + verify SHA-256; never install silently.
    fn download_update(&mut self, info: update::UpdateInfo) {
        if self.update_download.is_some() {
            return;
        }
        let client = match update::update_client() {
            Ok(c) => c,
            Err(e) => {
                self.set_message(format!("Download failed: {e}"), true);
                return;
            }
        };
        self.set_message(format!("Downloading {}…", info.asset_name), false);
        self.update_download = Some(
            self.runtime
                .spawn(async move { update::download_and_verify(&client, &info).await }),
        );
    }

    fn poll_update_download(&mut self, ctx: &Context) {
        let Some(task) = &self.update_download else {
            return;
        };
        if !task.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(120));
            return;
        }
        let task = self.update_download.take().expect("active update download");
        match self.runtime.block_on(task) {
            Ok(Ok(path)) => {
                let folder = path.parent().map(|p| p.to_path_buf());
                self.verified_update_path = Some(path.clone());
                self.set_message(
                    format!(
                        "Update verified (SHA-256). Saved {}. Click Launch update to install.",
                        path.display()
                    ),
                    false,
                );
                if let Some(folder) = folder {
                    open_folder(&folder);
                }
            }
            Ok(Err(error)) => self.set_message(format!("Update not installed: {error:#}"), true),
            Err(error) => self.set_message(format!("Update download stopped: {error}"), true),
        }
    }

    fn reset_launcher(&mut self) {
        if self.child.is_some() || self.server.is_running() {
            self.set_message(
                "Close Minecraft and stop the dedicated server before resetting the launcher."
                    .to_owned(),
                true,
            );
            return;
        }
        #[cfg(feature = "microsoft_login")]
        let _ = auth::logout();
        self.worlds.stop_sharing();
        self.profile = launcher::Profile {
            mode: LaunchMode::Offline,
            ..Default::default()
        };
        self.profile.first_run_complete = false;
        self.first_run = first_run::FirstRun::new();
        self.editing = None;
        self.name.clear();
        self.address.clear();
        self.chat_open = None;
        self.chat_input.clear();
        self.console_buf.clear();
        self.console_state.last_crash = None;
        self.live_invites.clear();
        self.invited_peers.clear();
        self.pending_invite_sync = None;
        self.update_available = None;
        self.verified_update_path = None;
        self.page = Page::Play;
        self.child = None;
        self.session_started = None;
        self.confirm_close_host = false;
        self.message = None;
        self.set_message("Launcher reset.", false);
    }

    fn can_launch(&self) -> bool {
        self.child.is_none()
            && !self.setup.is_busy()
            && !self.mods.is_busy()
            && !self.instances.is_busy()
            && !self.world_backups.is_busy()
            && !self.worlds.is_busy()
            && self.pending_invite_sync.is_none()
            && if let Some(inst) = self.active_instance() {
                launcher::valid_username(self.profile.offline.username.trim())
                    && !inst.needs_install(&self.instances.root)
            } else if self.active_pack().is_some() {
                launcher::valid_username(self.profile.offline.username.trim())
            } else {
                self.profile.is_configured()
                    && !(self.profile.mode == LaunchMode::Offline
                        && self.setup.needs_repair(&self.profile.offline))
            }
    }

    fn active_instance(&self) -> Option<&instances::InstanceConfig> {
        if self.profile.mode == LaunchMode::Offline {
            self.instances.find(self.profile.active_instance.as_deref())
        } else {
            None
        }
    }

    fn active_pack(&self) -> Option<&content::Pack> {
        if self.profile.mode == LaunchMode::Offline && self.active_instance().is_none() {
            self.mods.pack(self.profile.active_pack.as_deref())
        } else {
            None
        }
    }

    fn active_mc_version_label(&self) -> String {
        if let Some(inst) = self.active_instance() {
            format!("{} · {}", inst.mc_version, inst.loader.label())
        } else if let Some(pack) = self.active_pack() {
            format!("{} · {}", pack.mc_version, pack.loader_display())
        } else {
            format!("Java {}", self.profile.offline.base_mc_version())
        }
    }

    fn active_game_dir(&self) -> Option<std::path::PathBuf> {
        if let Some(inst) = self.active_instance() {
            Some(inst.game_dir(&self.instances.root))
        } else if let Some(pack) = self.active_pack() {
            Some(pack.game_dir())
        } else {
            self.profile.offline.game_dir().map(Path::to_path_buf)
        }
    }

    fn active_modrinth_target(
        &self,
    ) -> (content::ModrinthTarget, String, Option<std::path::PathBuf>) {
        if let Some(inst) = self.active_instance() {
            (
                content::ModrinthTarget {
                    mc_version: inst.mc_version.clone(),
                    loader: inst.loader,
                },
                inst.name.clone(),
                Some(inst.game_dir(&self.instances.root)),
            )
        } else if let Some(pack) = self.active_pack() {
            (
                content::ModrinthTarget {
                    mc_version: pack.mc_version.clone(),
                    loader: pack.effective_loader(),
                },
                pack.name.clone(),
                Some(pack.game_dir()),
            )
        } else {
            let loader = match self.profile.offline.managed_edition {
                Some(setup::Edition::Fabric) => setup::loaders::LoaderKind::Fabric,
                Some(setup::Edition::Vanilla) => setup::loaders::LoaderKind::Vanilla,
                None if self.profile.offline.version.starts_with("fabric") => {
                    setup::loaders::LoaderKind::Fabric
                }
                None => self.profile.offline.loader,
            };
            (
                content::ModrinthTarget {
                    mc_version: self.profile.offline.base_mc_version().into_owned(),
                    loader,
                },
                "Main installation".to_owned(),
                self.profile.offline.game_dir().map(Path::to_path_buf),
            )
        }
    }

    fn pack_profile(&self) -> anyhow::Result<Option<offline::OfflineProfile>> {
        if let Some(inst) = self.active_instance() {
            return Ok(Some(
                inst.to_offline_profile(&self.instances.root, &self.profile.offline),
            ));
        }
        self.active_pack()
            .map(|pack| {
                let mut profile = pack.profile(&self.profile.offline.username)?;
                // Per-setup RAM override from the Installed library.
                if let Some(ram) = self
                    .profile
                    .setups
                    .get(&pack.id)
                    .and_then(|prefs| prefs.ram_mb)
                {
                    profile.ram_mb = ram;
                }
                profile.low_end_mode = self.profile.offline.low_end_mode;
                profile.jvm_preset = self.profile.offline.jvm_preset;
                profile.wrapper_command = self.profile.offline.wrapper_command.clone();
                Ok(profile)
            })
            .transpose()
    }

    fn sharing_destination(&self) -> Option<content::setup_share::Destination> {
        if self.profile.mode != LaunchMode::Offline {
            return None;
        }
        let (target, name, game) = self.active_modrinth_target();
        if !target.loader.is_modded() {
            return None;
        }
        let game = game?.canonicalize().ok().filter(|path| path.is_dir())?;
        Some(content::setup_share::Destination {
            name,
            game,
            mc_version: target.mc_version,
            loader: target.loader,
        })
    }

    fn can_change_content(&self) -> bool {
        self.child.is_none()
            && !self.worlds.is_busy()
            && !self.worlds.is_sharing()
            && !self.setup.is_busy()
            && !self.instances.is_busy()
            && !self.world_backups.is_busy()
            && self.pending_invite_sync.is_none()
    }

    fn mods_page(&mut self, ui: &mut Ui) {
        let can_change = self.can_change_content();
        let (target, target_label, game) = self.active_modrinth_target();
        let active = self.active_pack().map(|pack| pack.id.clone());
        let destination = self.sharing_destination();
        match self.mods.show(
            ui,
            &self.runtime,
            game.as_deref(),
            &target,
            &target_label,
            active.as_deref(),
            destination.as_ref(),
            can_change,
        ) {
            Some(mods_page::Action::SetupFabric) => {
                self.profile.mode = LaunchMode::Offline;
                self.profile.active_pack = None;
                self.profile.active_instance = None;
                if let Some(event) = self.setup.start_fabric(&self.runtime) {
                    self.setup_event(event);
                }
            }
            Some(mods_page::Action::SelectPack(id)) => {
                self.profile.mode = LaunchMode::Offline;
                self.profile.active_instance = None;
                self.profile.active_pack = id;
                self.navigate(Page::Play);
            }
            None => {}
        }
    }

    fn setup_event(&mut self, event: SetupEvent) {
        match event {
            SetupEvent::Play => {
                self.launch(None);
            }
            SetupEvent::Started => self.message = None,
            SetupEvent::Ready(message) => self.set_message(message, false),
            SetupEvent::Error(message) => self.set_message(message, true),
        }
    }

    fn world_event(&mut self, event: WorldEvent) {
        match event {
            WorldEvent::Message(message, error) => {
                if error
                    && !self.worlds.is_joining()
                    && let Some(peer) = self.joining_invite_peer.take()
                {
                    let lower = message.to_ascii_lowercase();
                    if lower.contains("no longer valid")
                        || lower.contains("world is closed")
                        || lower.contains("did not respond")
                        || lower.contains("did not verify")
                    {
                        self.live_invites.retain(|invite| invite.peer != peer);
                    }
                }
                self.set_message(message, error);
            }
            WorldEvent::Connected(address) => {
                let accepted_peer = self.joining_invite_peer.take();
                if !self.can_launch() {
                    self.worlds.disconnect();
                    self.set_message("Close the running game before joining an invite.", true);
                } else if !self.launch(Some(&address)) {
                    self.worlds.disconnect();
                } else if let Some(peer) = accepted_peer {
                    self.live_invites.retain(|invite| invite.peer != peer);
                }
            }
            WorldEvent::Revoked(mc_name) => {
                self.revoke_invited_peers_for(&mc_name);
                self.sync_skin_server();
                self.set_message(format!("Invite revoked for {mc_name}."), false);
            }
            WorldEvent::Kicked(mc_name) => {
                self.revoke_invited_peers_for(&mc_name);
                self.sync_skin_server();
                self.set_message(format!("Kicked {mc_name} and revoked their invite."), false);
            }
            WorldEvent::InvitedCustom(mc_name) => {
                self.sync_skin_server();
                self.set_message(
                    format!("Invite copied for {mc_name}. Send the code to them."),
                    false,
                );
            }
            WorldEvent::InviteFriend(peer_id) => {
                self.invite_friend_to_world(&peer_id);
            }
            WorldEvent::AutoHost(enabled) => {
                self.profile.auto_host_lan = enabled;
                self.auto_hosted_port = None;
            }
        }
    }

    fn host_friend_options(&self) -> Vec<world_page::HostFriendOption> {
        let Some(service) = &self.friends_service else {
            return Vec::new();
        };
        let Ok(data) = service.data.read() else {
            return Vec::new();
        };
        let mut options: Vec<world_page::HostFriendOption> = data
            .friends
            .iter()
            .map(|friend| {
                let mc_username = if friend.mc_username.trim().is_empty() {
                    friend.name.trim().to_owned()
                } else {
                    friend.mc_username.trim().to_owned()
                };
                world_page::HostFriendOption {
                    peer_id: friend.id.clone(),
                    display_name: friend.name.clone(),
                    mc_username,
                    online: friend.presence != friends::model::Presence::Offline,
                    already_invited: self.invited_peers.contains_key(&friend.id),
                }
            })
            .collect();
        options.sort_by(|a, b| {
            b.online.cmp(&a.online).then_with(|| {
                a.display_name
                    .to_lowercase()
                    .cmp(&b.display_name.to_lowercase())
            })
        });
        options
    }

    fn revoke_invited_peers_for(&mut self, mc_name: &str) {
        let targets: Vec<String> = self
            .invited_peers
            .iter()
            .filter(|(_, name)| name.eq_ignore_ascii_case(mc_name))
            .map(|(peer, _)| peer.clone())
            .collect();
        for peer in &targets {
            self.invited_peers.remove(peer);
        }
        self.notify_invites_revoked(targets);
    }

    fn notify_invites_revoked(&mut self, peers: Vec<String>) {
        if peers.is_empty() {
            return;
        }
        let Some(service) = self.friends_service.clone() else {
            return;
        };
        self.runtime.spawn(async move {
            for peer in peers {
                let _ = service.send_world_invite_revoked(&peer).await;
            }
        });
    }

    fn poll_friends_startup(&mut self) {
        let Some(rx) = &mut self.friends_startup else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((service, receiver))) => {
                self.friends_startup = None;
                self.friends_service = Some(std::sync::Arc::new(service));
                self.friend_events = receiver;
            }
            Ok(Err(err)) => {
                self.friends_startup = None;
                tracing::warn!("Could not start Nebula Friends: {err:#}");
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                self.friends_startup = None;
            }
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
    }

    fn render_splash(&mut self, ctx: &Context) {
        self.splash.show(
            ctx,
            splash::SplashStatus {
                friends_ready: self.friends_service.is_some(),
                friends_enabled: self.profile.friends_enabled,
                skin_server_ready: self.skin_server.is_some(),
                reduce_motion: self.profile.reduce_motion,
                show_opening_animation: self.profile.show_opening_animation,
                version: env!("CARGO_PKG_VERSION"),
            },
        );
    }

    fn poll_friend_events(&mut self, ctx: &Context) {
        if !self.profile.friends_enabled {
            return; // Friends network turned off
        }
        if let Some(service) = &self.friends_service {
            service.set_in_game(
                self.worlds.is_sharing() || self.child.is_some() || self.worlds.is_busy(),
            );
        }
        let mut repaint = false;
        while let Ok(event) = self.friend_events.try_recv() {
            repaint = true;
            self.friend_event(event);
        }
        while let Ok(result) = self.friend_add_rx.try_recv() {
            repaint = true;
            match result {
                Ok(()) => {
                    self.friends_page_state.add_error = None;
                    self.message = Some(("Friend added & request sent!".to_owned(), false));
                    self.toast("Friend added & request sent".to_owned());
                }
                Err(error) => {
                    self.friends_page_state.add_error = Some(error.clone());
                    self.message = Some((error, true));
                }
            }
        }
        while let Ok((friend_name, result)) = self.invite_send_rx.try_recv() {
            repaint = true;
            match result {
                Ok(()) => {
                    self.message = Some((format!("Invite sent to {friend_name}."), false));
                    self.toast(format!("Invite sent to {friend_name}"));
                }
                Err(error) => {
                    self.message = Some((
                        format!("Could not deliver invite to {friend_name}: {error}"),
                        true,
                    ));
                    self.toast(format!("Could not reach {friend_name}"));
                }
            }
        }
        if repaint {
            ctx.request_repaint();
        }
    }

    fn friend_event(&mut self, event: friends::protocol::FriendEvent) {
        use friends::protocol::FriendEvent::*;
        match event {
            RequestAdded { name } => self.toast(format!("{name} wants to be friends")),
            RequestAccepted { name } => self.toast(format!("{name} accepted your request")),
            RequestDeclined => {}
            PresenceChanged => self.prune_offline_invites(),
            Typing { peer } => {
                self.typing.insert(peer, std::time::Instant::now());
            }
            Chat { peer, message } => {
                if !message.from_me {
                    let chat_visible = self.page == Page::Friends
                        && self.chat_open.as_deref() == Some(peer.as_str());
                    if chat_visible {
                        if let Some(svc) = &self.friends_service {
                            svc.mark_read(&peer);
                        }
                    } else {
                        let who = self
                            .friends_service
                            .as_ref()
                            .and_then(|s| {
                                s.data.read().ok().and_then(|d| {
                                    d.friends
                                        .iter()
                                        .find(|f| f.id == peer)
                                        .map(|f| f.name.clone())
                                })
                            })
                            .unwrap_or_else(|| truncate_id(&peer));
                        self.toast(format!("New message from {who}"));
                    }
                }
            }
            WorldInvite {
                peer,
                name,
                world,
                code,
                unix,
            } => {
                let Ok(parsed) = worlds::Invite::parse(&code) else {
                    tracing::warn!(peer = %peer, "Ignored invalid world invite");
                    return;
                };
                let friend_info = self.friends_service.as_ref().and_then(|service| {
                    service.data.read().ok().and_then(|data| {
                        data.friends
                            .iter()
                            .find(|f| f.id == peer)
                            .map(|f| (f.name.clone(), f.presence))
                    })
                });
                let from_name = if !name.trim().is_empty() {
                    name.trim().to_owned()
                } else if let Some((saved_name, _)) = &friend_info {
                    saved_name.clone()
                } else {
                    truncate_id(&peer)
                };
                let world_name = if world.trim().is_empty() {
                    "Friend's world".to_owned()
                } else {
                    world.trim().to_owned()
                };
                let seen_in_game = friend_info
                    .map(|(_, presence)| presence == friends::model::Presence::InGame)
                    .unwrap_or(false);

                self.live_invites.retain(|invite| invite.peer != peer);
                let setup = self.pending_invite_meta.remove(&peer);
                self.live_invites.insert(
                    0,
                    invites_page::LiveInvite {
                        peer: peer.clone(),
                        from_name: from_name.clone(),
                        world: world_name.clone(),
                        code,
                        invited_username: parsed.name().to_owned(),
                        received_unix: unix,
                        received_at: std::time::Instant::now(),
                        unread: self.page != Page::Invites,
                        seen_in_game,
                        setup,
                    },
                );
                self.invite_toast(peer, from_name, world_name);
                if let Some(ctx) = &self.egui_ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
                }
            }
            WorldInviteMeta { peer, setup } => {
                if let Some(invite) = self.live_invites.iter_mut().find(|i| i.peer == peer) {
                    let badge = if setup.mod_count > 0 {
                        format!(
                            "{} · {} ({} mods) — click Join to enter.",
                            setup.mc_version, setup.loader, setup.mod_count
                        )
                    } else {
                        format!(
                            "{} · {} — click Join to enter.",
                            setup.mc_version, setup.loader
                        )
                    };
                    if let Some(toast) = self.toasts.iter_mut().find(
                        |t| matches!(&t.action, Some(ToastAction::JoinInvite(p)) if p == &peer),
                    ) {
                        toast.detail = Some(badge);
                    }
                    invite.setup = Some(setup);
                } else {
                    self.pending_invite_meta.insert(peer, setup);
                }
            }
            WorldInviteRevoked { peer } => {
                self.pending_invite_meta.remove(&peer);
                self.live_invites.retain(|invite| invite.peer != peer);
                self.toasts.retain(|toast| {
                    !matches!(&toast.action, Some(ToastAction::JoinInvite(p)) if p == &peer)
                });
                if self.joining_invite_peer.as_deref() == Some(peer.as_str())
                    && self.worlds.cancel_pending()
                {
                    self.joining_invite_peer = None;
                    self.set_message("The host closed or revoked that invite.", false);
                }
            }
            SkinReceived {
                peer,
                mc_username,
                slim,
                png_bytes,
            } => {
                let is_self_name = mc_username
                    .trim()
                    .eq_ignore_ascii_case(self.profile.offline.username.trim());
                if !is_self_name && let Some(server) = &self.skin_server {
                    if let Err(err) = server.set_friend_skin(&mc_username, png_bytes, slim) {
                        tracing::warn!(peer = %peer, error = %err, "Ignored invalid friend skin");
                    } else {
                        tracing::info!(peer = %peer, mc_username = %mc_username, "Synced friend skin");
                    }
                }
            }
        }
    }

    fn prune_offline_invites(&mut self) {
        let Some(service) = &self.friends_service else {
            return;
        };
        let Ok(data) = service.data.read() else {
            return;
        };
        self.live_invites.retain(|invite| {
            let Some(friend) = data.friends.iter().find(|f| f.id == invite.peer) else {
                return true;
            };
            match friend.presence {
                friends::model::Presence::InGame => true,
                friends::model::Presence::Online => {
                    !(invite.seen_in_game && invite.received_at.elapsed().as_secs() > 5)
                }
                friends::model::Presence::Offline => invite.received_at.elapsed().as_secs() <= 3,
            }
        });
        for invite in &mut self.live_invites {
            if let Some(friend) = data.friends.iter().find(|f| f.id == invite.peer)
                && friend.presence == friends::model::Presence::InGame
            {
                invite.seen_in_game = true;
            }
        }
    }

    fn toast(&mut self, text: String) {
        let id = self.toast_seq;
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.toasts.push_back(Toast {
            id,
            text,
            detail: None,
            created: std::time::Instant::now(),
            ttl_secs: 5,
            action: None,
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_front();
        }
    }

    fn invite_toast(&mut self, peer: String, from_name: String, world: String) {
        self.toasts.retain(
            |toast| !matches!(&toast.action, Some(ToastAction::JoinInvite(p)) if p == &peer),
        );
        let id = self.toast_seq;
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.toasts.push_back(Toast {
            id,
            text: format!("{from_name} invited you to {world}"),
            detail: Some("Live in your Invite Box — click Join to enter.".to_owned()),
            created: std::time::Instant::now(),
            ttl_secs: 12,
            action: Some(ToastAction::JoinInvite(peer)),
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_front();
        }
    }

    pub fn join_live_invite(&mut self, peer: &str) {
        if !self.can_launch() {
            self.set_message(
                "Finish the current task or close the game before joining an invite.".to_owned(),
                true,
            );
            return;
        }
        if self.worlds.is_busy() || self.worlds.is_guest_connected() {
            self.set_message(
                "Finish or disconnect the current world connection first.",
                false,
            );
            return;
        }
        let Some(invite) = self.live_invites.iter().find(|i| i.peer == peer).cloned() else {
            return;
        };

        if let Some(info) = &invite.setup {
            // 1) If host is running a Modrinth modpack, install or switch to it automatically.
            if let Some(pid) = info.pack_project_id.as_deref() {
                let active_pid = self
                    .active_pack()
                    .and_then(|p| p.modrinth_project_id.as_deref());
                if active_pid != Some(pid) {
                    self.switch_to_invite_setup(peer);
                    let active_pid_after = self
                        .active_pack()
                        .and_then(|p| p.modrinth_project_id.as_deref());
                    if active_pid_after != Some(pid) {
                        self.install_invite_pack(peer);
                        return;
                    }
                }
            }

            // 2) Ensure our active setup matches host's MC version and mod loader.
            let host_loader = parse_invite_loader(&info.loader);
            let (current_target, _, _) = self.active_modrinth_target();
            if !current_target
                .mc_version
                .eq_ignore_ascii_case(&info.mc_version)
                || current_target.loader != host_loader
            {
                self.switch_to_invite_setup(peer);
            }
            let (after_target, _, _) = self.active_modrinth_target();
            if !after_target
                .mc_version
                .eq_ignore_ascii_case(&info.mc_version)
                || after_target.loader != host_loader
            {
                let inst_name = format!(
                    "{} ({} {})",
                    invite.world.trim(),
                    info.mc_version,
                    host_loader.label()
                );
                match self.instances.create_and_install(
                    &self.runtime,
                    &inst_name,
                    &info.mc_version,
                    host_loader,
                    info.loader_version.clone(),
                ) {
                    Ok(id) => {
                        self.profile.mode = LaunchMode::Offline;
                        self.profile.active_instance = Some(id.clone());
                        self.profile.active_pack = None;
                        self.pending_invite_sync = Some(PendingInviteSync::WaitingInstance {
                            peer: peer.to_owned(),
                            instance_id: id,
                            setup_json: info.setup_json.clone(),
                        });
                        let msg = format!(
                            "Setting up Minecraft {} ({}) and downloading host mods…",
                            info.mc_version,
                            host_loader.label()
                        );
                        self.set_message(msg.clone(), false);
                        self.toast(msg);
                        return;
                    }
                    Err(err) => {
                        self.set_message(format!("Could not create host setup: {err:#}"), true);
                        return;
                    }
                }
            }

            // 3) Auto-download any missing Modrinth mods (or prompt before custom P2P JARs).
            if let Some(json) = info.setup_json.as_deref()
                && let Some(destination) = self.sharing_destination()
                && !content::setup_share::mods_in_sync_with_bytes(
                    json.as_bytes(),
                    &destination.game,
                )
                .unwrap_or(false)
            {
                self.begin_invite_mod_sync(
                    peer,
                    &invite.from_name,
                    &invite.world,
                    json.to_owned(),
                    destination,
                );
                return;
            }
        }

        self.connect_live_invite(peer);
    }

    fn begin_invite_mod_sync(
        &mut self,
        peer: &str,
        from_name: &str,
        world: &str,
        setup_json: String,
        destination: content::setup_share::Destination,
    ) {
        match content::setup_share::missing_local_mods_in_bytes(
            setup_json.as_bytes(),
            &destination.game,
        ) {
            Ok(custom_jars) if !custom_jars.is_empty() => {
                self.pending_unverified_mod_prompt = Some(PendingUnverifiedModPrompt {
                    peer: peer.to_owned(),
                    from_name: from_name.to_owned(),
                    world: world.to_owned(),
                    custom_jars,
                    setup_json,
                    destination,
                });
            }
            Ok(_) => {
                self.start_auto_sync_mods(peer, setup_json, destination);
            }
            Err(err) => {
                self.set_message(format!("Invalid host mod list: {err:#}"), true);
            }
        }
    }

    fn start_auto_sync_mods(
        &mut self,
        peer: &str,
        setup_json: String,
        destination: content::setup_share::Destination,
    ) {
        let (tx, progress) =
            tokio::sync::watch::channel(setup::Progress::phase("Downloading friend's mods"));
        let service = self.friends_service.clone();
        let peer_id = peer.to_owned();
        let task = self.runtime.spawn(async move {
            content::setup_share::auto_sync_bytes(
                setup_json.as_bytes(),
                destination,
                move |filename, dest_path| {
                    let service = service.clone();
                    let peer_id = peer_id.clone();
                    async move {
                        let svc = service.as_ref().context(
                            "Enable Friends in Settings to download custom mods from host.",
                        )?;
                        svc.request_mod_file(&peer_id, &filename, &dest_path).await
                    }
                },
                tx,
            )
            .await
        });
        self.pending_invite_sync = Some(PendingInviteSync::SyncingMods {
            peer: peer.to_owned(),
            task,
            progress,
        });
        let msg = "Downloading host mods before joining…".to_owned();
        self.set_message(msg.clone(), false);
        self.toast(msg);
    }

    fn connect_live_invite(&mut self, peer: &str) {
        let Some(invite) = self.live_invites.iter_mut().find(|i| i.peer == peer) else {
            return;
        };
        invite.unread = false;
        let code = invite.code.clone();
        let world = invite.world.clone();
        self.worlds.set_world_name(world.clone());
        match self.worlds.join_code(&self.runtime, &code, &self.profile) {
            Ok(()) => {
                self.joining_invite_peer = Some(peer.to_owned());
                self.set_message(format!("Connecting to {world}…"), false);
            }
            Err(error) => {
                self.worlds.set_recovery(&error);
                self.set_message(error, true);
            }
        }
    }

    fn render_toasts(&mut self, ctx: &Context) {
        let now = std::time::Instant::now();
        self.toasts
            .retain(|toast| now.duration_since(toast.created).as_secs() < toast.ttl_secs);
        if self.toasts.is_empty() {
            return;
        }
        let p = theme::palette(ctx);
        let can_join_now =
            self.can_launch() && !self.worlds.is_busy() && !self.worlds.is_guest_connected();
        let toasts: Vec<Toast> = self.toasts.iter().cloned().collect();
        let mut join_peer = None;
        let mut open_invites = false;
        let mut dismiss_idx = None;

        egui::Area::new(egui::Id::new("toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -50.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for (idx, toast) in toasts.iter().enumerate() {
                    theme::glass_card(ui, |ui| {
                        ui.set_max_width(340.0);
                        ui.horizontal(|ui| {
                            if toast.action.is_some() {
                                theme::badge_pill(ui, "INVITE", p.online);
                            }
                            ui.label(theme::semibold(&toast.text).color(p.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("×").clicked() {
                                    dismiss_idx = Some(idx);
                                }
                            });
                        });
                        if let Some(detail) = &toast.detail {
                            ui.label(RichText::new(detail).color(p.muted).size(12.0));
                        }
                        if let Some(ToastAction::JoinInvite(peer)) = &toast.action {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(can_join_now, primary_button("Join"))
                                    .clicked()
                                {
                                    join_peer = Some(peer.clone());
                                    dismiss_idx = Some(idx);
                                }
                                if ui.button("Open Invites").clicked() {
                                    open_invites = true;
                                    dismiss_idx = Some(idx);
                                }
                            });
                        }
                    });
                    ui.add_space(4.0);
                }
            });

        if let Some(idx) = dismiss_idx
            && idx < self.toasts.len()
        {
            self.toasts.remove(idx);
        }
        if open_invites {
            self.navigate(Page::Invites);
        }
        if let Some(peer) = join_peer {
            self.join_live_invite(&peer);
        }
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    fn set_message(&mut self, message: impl Into<String>, error: bool) {
        let message = message.into();
        self.message = Some((message.clone(), error));
        if error {
            tracing::error!(message = %message, "user-facing error");
            let mut err = logging::FriendlyError::new(
                "Something went wrong",
                friendly_summary(&message),
                message.clone(),
            );
            err.log_path = logging::logs_dir();
            self.error_dialog = Some(err);
        }
    }

    fn launch(&mut self, address: Option<&str>) -> bool {
        if self.mods.is_busy() {
            self.set_message(
                "Wait for the current content operation to finish.".to_owned(),
                true,
            );
            return false;
        }
        // Refresh Microsoft token before launching online (keychain; no plaintext).
        if self.profile.mode == LaunchMode::Microsoft
            && let Ok(client) = reqwest::Client::builder().https_only(true).build()
            && let Ok(account) = self.runtime.block_on(auth::refresh(&client))
        {
            self.profile.microsoft_username = account.username;
            self.profile.microsoft_uuid = account.uuid;
        }
        self.sync_skin_server();
        self.broadcast_skin_to_friends();
        let skin_port = (self.profile.mode == LaunchMode::Offline)
            .then(|| self.skin_server.as_ref().map(skin_server::SkinServer::port))
            .flatten();
        if self.profile.mode == LaunchMode::Offline {
            let (target, _, game_dir) = self.active_modrinth_target();
            if matches!(
                target.loader,
                setup::loaders::LoaderKind::Fabric | setup::loaders::LoaderKind::Quilt
            ) && target.mc_version == offline::VANILLA_ID
                && let Some(game_dir) = game_dir
            {
                let _ = setup::sync_companion(&game_dir);
            }
        }
        let overlay_token = overlay::generate_session_token().ok();
        if let Some(dir) = self.active_game_dir() {
            overlay::clear_state(&dir);
        }
        let pack = self.pack_profile();
        let result = pack
            .as_ref()
            .map_err(|error| format!("{error:#}"))
            .and_then(|pack| {
                self.profile
                    .launch(address, pack.as_ref(), skin_port, overlay_token.as_deref())
            });
        match result {
            Ok(mut child) => {
                self.overlay_token = overlay_token;
                self.console_buf.clear();
                self.console_state.last_crash = None;
                self.console_buf.push_launcher("Launching Minecraft…");
                console::attach_child_logs(&mut child, &self.console_buf, self.egui_ctx.clone());
                self.child = Some(child);
                self.session_started = Some((
                    std::time::Instant::now(),
                    self.profile.active_instance.clone(),
                ));
                self.set_message("Minecraft launch started.", false);
                true
            }
            Err(error) => {
                if self.profile.mode == LaunchMode::Offline
                    && self.active_pack().is_none()
                    && self.active_instance().is_none()
                    && self.profile.offline.managed_edition.is_some()
                {
                    self.setup.mark_for_repair();
                }
                self.set_message(error, true);
                false
            }
        }
    }

    fn launch_world(&mut self, world: &str) {
        if !self.can_launch() || self.profile.mode != LaunchMode::Offline {
            return;
        }
        self.sync_skin_server();
        self.broadcast_skin_to_friends();
        if self.profile.active_pack.is_none()
            && self.profile.active_instance.is_none()
            && self.profile.offline.managed_edition.is_some()
            && let Some(dir) = self.profile.offline.game_dir()
        {
            let _ = setup::sync_companion(dir);
        }
        let skin_port = self.skin_server.as_ref().map(skin_server::SkinServer::port);
        let overlay_token = overlay::generate_session_token().ok();
        if let Some(dir) = self.active_game_dir() {
            overlay::clear_state(&dir);
        }
        let command = self.pack_profile().and_then(|pack| {
            pack.as_ref()
                .unwrap_or(&self.profile.offline)
                .world_command(world, skin_port)
        });
        match command.and_then(|mut command| {
            if let Some(token) = overlay_token.as_deref() {
                command.env(overlay::OVERLAY_TOKEN_ENV, token);
            }
            Ok(command.spawn()?)
        }) {
            Ok(mut child) => {
                self.overlay_token = overlay_token;
                self.console_buf.clear();
                self.console_state.last_crash = None;
                self.console_buf
                    .push_launcher(&format!("Opening world {world}…"));
                console::attach_child_logs(&mut child, &self.console_buf, self.egui_ctx.clone());
                self.child = Some(child);
                self.session_started = Some((
                    std::time::Instant::now(),
                    self.profile.active_instance.clone(),
                ));
                self.set_message(format!("Opening {world}…"), false);
            }
            Err(error) => self.set_message(format!("{error:#}"), true),
        }
    }

    fn game_log_path(&self) -> Option<std::path::PathBuf> {
        self.active_game_dir()
            .map(|g| g.join("logs").join("latest.log"))
            .filter(|p| p.is_file())
    }

    fn detected_lan_port(&self) -> Option<(u16, bool)> {
        if self.profile.mode == LaunchMode::Offline {
            let pack = self.pack_profile().ok().flatten();
            if let Some(port) = pack
                .as_ref()
                .or(Some(&self.profile.offline))
                .and_then(|profile| profile.shared_port())
            {
                return Some((port, true));
            }
        }
        self.child
            .as_ref()
            .and_then(|_| self.console_buf.detected_lan_port())
            .map(|port| (port, false))
    }

    fn poll_overlay(&mut self) {
        let Some(game_dir) = self.active_game_dir() else {
            return;
        };
        for action in overlay::poll_actions(&game_dir, self.overlay_token.as_deref()) {
            match action {
                overlay::OverlayAction::InviteFriend { peer_id } => {
                    self.invite_friend_to_world(&peer_id);
                }
                overlay::OverlayAction::SendChat { peer_id, text } => {
                    let trimmed = text.trim();
                    if let Some(svc) = self.friends_service.clone()
                        && !trimmed.is_empty()
                    {
                        let body = trimmed.to_owned();
                        self.runtime.spawn(async move {
                            let _ = svc.send_chat(&peer_id, &body).await;
                        });
                    }
                }
                overlay::OverlayAction::DismissInvite { peer_id } => {
                    self.live_invites.retain(|invite| invite.peer != peer_id);
                }
                overlay::OverlayAction::MarkChatRead { peer_id } => {
                    if let Some(svc) = &self.friends_service {
                        svc.mark_read(&peer_id);
                    }
                }
            }
        }

        let self_name = match self.profile.mode {
            LaunchMode::Microsoft if !self.profile.microsoft_username.trim().is_empty() => {
                self.profile.microsoft_username.trim().to_owned()
            }
            _ => self.profile.offline.username.trim().to_owned(),
        };
        let mut friends = Vec::new();
        if let Some(svc) = &self.friends_service
            && let Ok(mut data) = svc.data.read().map(|d| d.clone())
        {
            data.online_first();
            for f in data.friends {
                let status = match f.presence {
                    friends::model::Presence::InGame => "in_game",
                    friends::model::Presence::Online => "online",
                    friends::model::Presence::Offline => "offline",
                }
                .to_owned();
                let last_messages = svc
                    .messages(&f.id)
                    .into_iter()
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .map(|m| overlay::OverlayChatLine {
                        from_me: m.from_me,
                        text: m.text,
                        time_label: friends::protocol::format_time(m.unix),
                    })
                    .collect();
                friends.push(overlay::OverlayFriend {
                    invited: self.invited_peers.contains_key(&f.id),
                    unread: svc.unread(&f.id),
                    id: f.id,
                    name: f.name,
                    mc_username: f.mc_username,
                    status,
                    last_messages,
                });
            }
        }
        let invites = self
            .live_invites
            .iter()
            .map(|invite| {
                let summary = invite
                    .setup
                    .as_ref()
                    .map(|s| format!("{} · {} ({} mods)", s.mc_version, s.loader, s.mod_count))
                    .unwrap_or_else(|| "Co-op world".to_owned());
                overlay::OverlayInvite {
                    peer: invite.peer.clone(),
                    from_name: invite.from_name.clone(),
                    world: invite.world.clone(),
                    summary,
                }
            })
            .collect();
        let toasts = self
            .toasts
            .iter()
            .map(|t| overlay::OverlayToast {
                id: t.id,
                title: t.text.clone(),
                detail: t.detail.clone().unwrap_or_default(),
            })
            .collect();
        let state = overlay::OverlayState {
            self_name,
            hosting: self.worlds.is_sharing(),
            guest_connected: self.worlds.is_guest_connected(),
            session_summary: self.worlds.session_summary(),
            friends,
            invites,
            toasts,
        };
        if self.last_overlay_state.as_ref() != Some(&state) {
            self.last_overlay_state = Some(state.clone());
            let _ = overlay::write_state(&game_dir, &state);
        }
    }

    fn poll_launcher(&mut self, ctx: &Context) {
        if self.child.is_none() {
            self.auto_hosted_port = None;
            return;
        }
        self.poll_overlay();
        if self.profile.auto_host_lan
            && self.profile.friends_enabled
            && !self.worlds.is_sharing()
            && !self.worlds.is_busy()
            && !self.worlds.is_guest_connected()
            && let Some((port, _)) = self.detected_lan_port()
            && self.auto_hosted_port != Some(port)
        {
            self.auto_hosted_port = Some(port);
            self.worlds
                .share(&self.runtime, port, self.world_shelf.latest_name());
            self.set_message(format!("Auto-hosting LAN world on port {port}…"), false);
            self.toast("LAN world detected — hosting started".to_owned());
        } else if self.detected_lan_port().is_none() {
            self.auto_hosted_port = None;
        }
        let Some(child) = self.child.as_mut() else {
            return;
        };

        match child.try_wait() {
            Ok(None) => ctx.request_repaint_after(Duration::from_millis(350)),
            Ok(Some(status)) => {
                self.child = None;
                if let Some((started, Some(inst_id))) = self.session_started.take() {
                    self.instances
                        .record_session(&inst_id, started.elapsed().as_secs());
                } else {
                    self.session_started = None;
                }
                self.auto_hosted_port = None;
                self.last_overlay_state = None;
                self.overlay_token = None;
                if let Some(dir) = self.active_game_dir() {
                    overlay::clear_state(&dir);
                }
                self.console_buf.clear_lan_port();
                self.worlds.disconnect();
                if !status.success() {
                    let exit_str = console::format_exit_code(status);
                    let snapshot = self.console_buf.snapshot();
                    let diagnoses = console::analyze_crash(&snapshot);
                    self.console_buf
                        .push_launcher(&format!("Minecraft exited with {exit_str}"));
                    self.console_state.last_crash = Some((exit_str.clone(), diagnoses.clone()));
                    let hint = diagnoses
                        .first()
                        .map(|d| format!("\n\n{} — {}", d.title, d.suggestion))
                        .unwrap_or_default();
                    self.set_message(
                        format!(
                            "Minecraft crashed or exited with {exit_str}. Check the Console or game log.{hint}"
                        ),
                        true,
                    );
                    let game_log = self.game_log_path();
                    if let Some(err) = &mut self.error_dialog {
                        err.game_log = game_log;
                    }
                } else {
                    self.console_buf.push_launcher("Minecraft exited normally.");
                }
            }
            Err(error) => {
                self.child = None;
                self.set_message(format!("Could not check the launch process. {error}"), true);
            }
        }
    }
}

impl eframe::App for Nebula {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let hosting_active = self.worlds.is_sharing() || self.server.is_running();
        if !self.force_close && hosting_active && ui.ctx().input(|i| i.viewport().close_requested())
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close_host = true;
        }
        let reduce_motion = self.profile.reduce_motion;
        self.egui_ctx = Some(ui.ctx().clone());
        theme::apply_visuals_with_style(
            ui.ctx(),
            self.profile.theme_preset,
            self.profile.accent_preset,
            self.profile.corner_style,
            reduce_motion,
        );
        self.poll_friends_startup();
        if !self.splash.should_render_underlay() {
            self.render_splash(ui.ctx());
            return;
        }
        let p = theme::palette(ui.ctx());
        self.skin_preview.ensure(
            ui.ctx(),
            &self.profile.offline.skin_path,
            &self.profile.offline.username,
        );
        if let Some(picker) = &self.skin_picker {
            if picker.is_finished() {
                if let Ok(Some(path)) = self.runtime.block_on(self.skin_picker.take().unwrap()) {
                    self.profile.offline.skin_path = path.display().to_string();
                    self.sync_current_account_if_saved();
                    self.on_offline_account_changed(None);
                }
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        }
        self.show_error_dialog(ui.ctx());
        self.show_unverified_mod_prompt(ui.ctx());

        // Start the optional release check without waiting for the network.
        if !self.update_checked {
            self.update_checked = true;
            if self.profile.check_for_updates {
                self.start_update_check(ui.ctx());
            }
        }
        self.poll_update_check();
        self.poll_update_download(ui.ctx());
        #[cfg(feature = "microsoft_login")]
        if let Some(task) = &self.ms_signin {
            if task.is_finished() {
                let task = self.ms_signin.take().expect("active ms signin");
                match self.runtime.block_on(task) {
                    Ok(Ok(account)) => {
                        self.profile.microsoft_username = account.username;
                        self.profile.microsoft_uuid = account.uuid;
                        self.set_message("Signed in with Microsoft.", false);
                    }
                    Ok(Err(error)) => {
                        self.set_message(format!("Microsoft sign-in failed: {error:#}"), true);
                    }
                    Err(error) => {
                        self.set_message(format!("Microsoft sign-in stopped: {error}"), true);
                    }
                }
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        }
        if let Some(service) = &self.friends_service {
            let custom = self.friend_name.trim();
            let name = if !custom.is_empty() {
                custom
            } else {
                self.profile.offline.username.trim()
            };
            if !name.is_empty() {
                service.set_own_name(name);
            }
            let current_mods_dir = self.active_game_dir().map(|g| g.join("mods"));
            if current_mods_dir != self.last_shared_mods_dir {
                self.last_shared_mods_dir = current_mods_dir.clone();
                service.set_active_mods_dir(current_mods_dir);
            }
            let peers: HashSet<String> = self.invited_peers.keys().cloned().collect();
            if peers != self.last_shared_invited_peers {
                self.last_shared_invited_peers = peers.clone();
                service.set_invited_peers(&peers);
            }
        }
        self.show_update_banner(ui);

        // First-run welcome wizard (offline default; Microsoft not included).
        if !self.profile.first_run_complete {
            // drive installer polling while in first-run
            if let Some(event) = self
                .setup
                .poll(ui.ctx(), &self.runtime, &mut self.profile.offline)
            {
                self.setup_event(event);
            }
            let margin = if ui.ctx().content_rect().height() < 530.0 {
                14
            } else {
                24
            };
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(p.background)
                        .inner_margin(Margin::same(margin)),
                )
                .show_inside(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width().min(710.0), 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    if let Some(event) = self.first_run.show(
                                        ui,
                                        &mut self.profile,
                                        &mut self.setup,
                                        &self.runtime,
                                        self.artwork.as_ref(),
                                    ) {
                                        self.setup_event(event);
                                    }
                                },
                            );
                        });
                    });
                });
            self.render_splash(ui.ctx());
            return;
        }
        egui::Panel::left("nebula_navigation")
            .exact_size(194.0)
            .resizable(false)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(12, 16)),
            )
            .show_inside(ui, |ui| self.navigation(ui));
        egui::Panel::bottom("nebula_status")
            .resizable(false)
            .exact_size(28.0)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(14, 5)),
            )
            .show_inside(ui, |ui| self.status_bar(ui));

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(24, 18))
                    .fill(p.background),
            )
            .show_inside(ui, |ui| {
                let width = if self.page == Page::Play {
                    ui.available_width()
                } else {
                    ui.available_width().min(1280.0)
                };
                let height = ui.available_height();
                ui.vertical_centered(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(width, height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width);
                            self.header(ui);
                            ui.add_space(9.0);
                            let page_anim_id = egui::Id::new("nebula_page_transition");
                            let now = ui.ctx().input(|i| i.time);
                            let (prev_page, changed_at) = ui
                                .ctx()
                                .data(|d| d.get_temp::<(&'static str, f64)>(page_anim_id))
                                .unwrap_or((self.page.label(), now - 1.0));
                            let changed_at = if prev_page != self.page.label() {
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(page_anim_id, (self.page.label(), now))
                                });
                                now
                            } else {
                                changed_at
                            };
                            let page_ease = if reduce_motion {
                                1.0_f32
                            } else {
                                let raw = ((now - changed_at) / 0.22).clamp(0.0, 1.0) as f32;
                                if raw < 1.0 {
                                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                                }
                                theme::ease_out_quint(raw)
                            };
                            egui::ScrollArea::vertical()
                                .id_salt(self.page.label())
                                .show(ui, |ui| {
                                    if page_ease < 1.0 {
                                        ui.add_space(10.0 * (1.0 - page_ease));
                                        ui.set_opacity(0.25 + 0.75 * page_ease);
                                    }
                                    match self.page {
                                        Page::Play => self.play_page(ui),
                                        Page::Mods => self.mods_page(ui),
                                        Page::Worlds => {
                                            let can_launch = self.can_launch();
                                            let detected = self.detected_lan_port();
                                            let nebula_friends = self.host_friend_options();
                                            if let Some(event) = self.worlds.show(
                                                ui,
                                                world_page::WorldView {
                                                    runtime: &self.runtime,
                                                    profile: &self.profile,
                                                    detected_lan: detected,
                                                    nebula_friends: &nebula_friends,
                                                    can_launch,
                                                    setup_busy: self.setup.is_busy()
                                                        || self.mods.is_busy(),
                                                },
                                            ) {
                                                self.world_event(event);
                                            }
                                            ui.add_space(10.0);
                                            let sharing = self.worlds.is_sharing();
                                            if let Some(action) =
                                                self.server.show(ui, &self.runtime, sharing)
                                            {
                                                match action {
                                                    server::ServerAction::SharePort(port, motd) => {
                                                        self.worlds.share(
                                                            &self.runtime,
                                                            port,
                                                            Some(motd),
                                                        );
                                                    }
                                                    server::ServerAction::Message(msg, err) => {
                                                        self.set_message(msg, err);
                                                    }
                                                }
                                            }
                                        }
                                        Page::Invites => {
                                            let can_launch = self.can_launch();
                                            let busy = self.setup.is_busy()
                                                || self.mods.is_busy()
                                                || self.worlds.is_busy()
                                                || self.pending_invite_sync.is_some()
                                                || self.pending_unverified_mod_prompt.is_some();
                                            let is_joining = self.worlds.is_joining();
                                            let guest_status = self.worlds.guest_status();
                                            let (active_target, _, _) =
                                                self.active_modrinth_target();
                                            let active_loader =
                                                active_target.loader.label().to_owned();
                                            let active_pack_project_id = self
                                                .active_pack()
                                                .and_then(|p| p.modrinth_project_id.clone());
                                            let available_setups = self.available_setup_tags();
                                            let installed_pack_projects: Vec<(
                                                String,
                                                String,
                                                String,
                                            )> = self
                                                .mods
                                                .packs()
                                                .iter()
                                                .filter_map(|p| {
                                                    p.modrinth_project_id.clone().map(|pid| {
                                                        (
                                                            pid,
                                                            p.mc_version.clone(),
                                                            p.effective_loader().label().to_owned(),
                                                        )
                                                    })
                                                })
                                                .collect();
                                            if let Some(action) = invites_page::show(
                                                ui,
                                                invites_page::InvitesView {
                                                    invites: &self.live_invites,
                                                    profile: &self.profile,
                                                    search: &self.world_search,
                                                    active_mc_version: &active_target.mc_version,
                                                    active_loader: &active_loader,
                                                    active_pack_project_id: active_pack_project_id
                                                        .as_deref(),
                                                    available_setups: &available_setups,
                                                    installed_pack_projects:
                                                        &installed_pack_projects,
                                                    can_launch,
                                                    busy,
                                                    is_joining,
                                                    joining_peer: self
                                                        .joining_invite_peer
                                                        .as_deref(),
                                                    joining_world: self.worlds.world_name(),
                                                    guest_status: guest_status.as_deref(),
                                                },
                                            ) {
                                                match action {
                                                    invites_page::InviteAction::Join(peer) => {
                                                        self.join_live_invite(&peer);
                                                    }
                                                    invites_page::InviteAction::Dismiss(peer) => {
                                                        self.live_invites
                                                            .retain(|invite| invite.peer != peer);
                                                    }
                                                    invites_page::InviteAction::SwitchSetup(
                                                        peer,
                                                    ) => {
                                                        self.switch_to_invite_setup(&peer);
                                                    }
                                                    invites_page::InviteAction::InstallPack(
                                                        peer,
                                                    ) => {
                                                        self.install_invite_pack(&peer);
                                                    }
                                                    invites_page::InviteAction::SyncMods(peer) => {
                                                        self.sync_invite_mods(&peer);
                                                    }
                                                    invites_page::InviteAction::CancelJoin => {
                                                        if self.worlds.cancel_pending() {
                                                            self.joining_invite_peer = None;
                                                            self.set_message(
                                                                "Connection cancelled.".to_owned(),
                                                                false,
                                                            );
                                                        }
                                                    }
                                                    invites_page::InviteAction::DisconnectGuest => {
                                                        self.worlds.disconnect();
                                                        self.set_message(
                                                            "Disconnected from your friend."
                                                                .to_owned(),
                                                            false,
                                                        );
                                                    }
                                                    invites_page::InviteAction::OpenFriends => {
                                                        self.navigate(Page::Friends);
                                                    }
                                                    invites_page::InviteAction::OpenWorlds => {
                                                        self.navigate(Page::Worlds);
                                                    }
                                                }
                                            }
                                        }
                                        Page::Friends => self.friends_page(ui),
                                        Page::Console => {
                                            let log = self.game_log_path();
                                            if let Some(fix) = self.console_state.show(
                                                ui,
                                                &self.runtime,
                                                &self.console_buf,
                                                self.child.is_some(),
                                                log.as_deref(),
                                            ) {
                                                match fix {
                                                    console::CrashFixAction::BumpRam4Gb => {
                                                        let bumped = if let Some(id) = self
                                                            .profile
                                                            .active_instance
                                                            .as_deref()
                                                        {
                                                            let cur = self
                                                                .instances
                                                                .instances
                                                                .iter()
                                                                .find(|i| i.id == id)
                                                                .and_then(|i| i.ram_mb)
                                                                .unwrap_or(
                                                                    self.profile.offline.ram_mb,
                                                                );
                                                            let next = offline::clamp_ram_mb(
                                                                cur.max(4096),
                                                            );
                                                            self.instances.update_ram(id, next);
                                                            next
                                                        } else if let Some(pack_id) =
                                                            self.profile.active_pack.clone()
                                                        {
                                                            let entry = self
                                                                .profile
                                                                .setups
                                                                .entry(pack_id)
                                                                .or_default();
                                                            let cur = entry.ram_mb.unwrap_or(
                                                                self.profile.offline.ram_mb,
                                                            );
                                                            let next = offline::clamp_ram_mb(
                                                                cur.max(4096),
                                                            );
                                                            entry.ram_mb = Some(next);
                                                            next
                                                        } else {
                                                            let next = offline::clamp_ram_mb(
                                                                self.profile
                                                                    .offline
                                                                    .ram_mb
                                                                    .max(4096),
                                                            );
                                                            self.profile.offline.ram_mb = next;
                                                            next
                                                        };
                                                        self.set_message(
                                                            format!(
                                                                "Allocated RAM set to {bumped} MB. Try launching again."
                                                            ),
                                                            false,
                                                        );
                                                    }
                                                    console::CrashFixAction::OpenSettings => {
                                                        self.navigate(Page::Settings);
                                                    }
                                                    console::CrashFixAction::OpenMods => {
                                                        self.navigate(Page::Mods);
                                                    }
                                                    console::CrashFixAction::EnableLowEnd => {
                                                        self.profile.offline.low_end_mode = true;
                                                        self.set_message(
                                                            "Low-End Performance Mode enabled."
                                                                .to_owned(),
                                                            false,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                        Page::Settings => self.settings_page(ui),
                                    }
                                });
                        },
                    );
                });
            });
        self.instances
            .show_modals(ui.ctx(), &self.runtime, &mut self.profile.active_instance);
        if self.confirm_close_host {
            let hosting_desc = match (self.worlds.is_sharing(), self.server.is_running()) {
                (true, true) => "a shared Iroh world and a dedicated server",
                (true, false) => "a shared Iroh world",
                (false, true) => "a dedicated server",
                (false, false) => "",
            };
            if hosting_desc.is_empty() {
                self.confirm_close_host = false;
            } else {
                let mut open = true;
                let p = theme::palette(ui.ctx());
                egui::Window::new("Keep hosting?")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                    .show(ui.ctx(), |ui| {
                        ui.set_width(360.0);
                        ui.label(
                            RichText::new(format!(
                                "You are currently hosting {hosting_desc}. Closing Nebula will disconnect connected players."
                            ))
                            .color(p.text),
                        );
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.add(primary_button("Minimize & keep hosting")).clicked() {
                                self.confirm_close_host = false;
                                ui.ctx()
                                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                            }
                            if ui.button("Stop & exit").clicked() {
                                self.confirm_close_host = false;
                                self.force_close = true;
                                self.worlds.stop_sharing();
                                self.server.stop();
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm_close_host = false;
                            }
                        });
                    });
                if !open {
                    self.confirm_close_host = false;
                }
            }
        }
        let backup_game_dir = self.active_game_dir();
        let can_modify_backups = self.child.is_none()
            && !self.setup.is_busy()
            && !self.mods.is_busy()
            && !self.instances.is_busy()
            && !self.worlds.is_busy();
        self.world_backups.show_modal(
            ui.ctx(),
            &self.runtime,
            backup_game_dir.as_deref(),
            can_modify_backups,
        );
        if let Some(event) =
            self.world_backups
                .poll(ui.ctx(), &self.runtime, backup_game_dir.as_deref())
        {
            match event {
                world_backup::BackupEvent::Created { world, filename } => {
                    self.world_shelf = dashboard::WorldShelf::default();
                    self.set_message(format!("Backed up '{world}' ({filename})."), false);
                }
                world_backup::BackupEvent::Restored { world, filename } => {
                    self.world_shelf = dashboard::WorldShelf::default();
                    self.set_message(format!("Restored '{world}' from {filename}."), false);
                }
                world_backup::BackupEvent::Error(err) => self.set_message(err, true),
            }
        }
        if let Some(event) = self.instances.poll(ui.ctx(), &self.runtime) {
            match event {
                instances::InstanceEvent::Ready(msg) => {
                    if let Some(PendingInviteSync::WaitingInstance {
                        peer,
                        instance_id,
                        setup_json,
                    }) = self.pending_invite_sync.take()
                    {
                        self.profile.mode = LaunchMode::Offline;
                        self.profile.active_instance = Some(instance_id);
                        self.profile.active_pack = None;
                        if let Some(json) = setup_json
                            && let Some(destination) = self.sharing_destination()
                        {
                            let (from_name, world) = self
                                .live_invites
                                .iter()
                                .find(|i| i.peer == peer)
                                .map(|i| (i.from_name.clone(), i.world.clone()))
                                .unwrap_or_else(|| ("Friend".to_owned(), "World".to_owned()));
                            self.begin_invite_mod_sync(
                                &peer,
                                &from_name,
                                &world,
                                json,
                                destination,
                            );
                        } else {
                            self.set_message(format!("{msg} Joining world…"), false);
                            self.connect_live_invite(&peer);
                        }
                    } else {
                        self.set_message(msg, false);
                    }
                }
                instances::InstanceEvent::Error(err) => {
                    if matches!(
                        self.pending_invite_sync,
                        Some(PendingInviteSync::WaitingInstance { .. })
                    ) {
                        self.pending_invite_sync = None;
                    }
                    self.set_message(err, true);
                }
            }
        }
        if matches!(
            self.pending_invite_sync,
            Some(PendingInviteSync::SyncingMods { .. })
        ) {
            let finished = matches!(
                &self.pending_invite_sync,
                Some(PendingInviteSync::SyncingMods { task, .. }) if task.is_finished()
            );
            if !finished {
                if let Some(PendingInviteSync::SyncingMods { progress, .. }) =
                    &self.pending_invite_sync
                {
                    let prog = *progress.borrow();
                    let label = if prog.total > 0 {
                        format!("{} ({}/{})…", prog.label, prog.done, prog.total)
                    } else {
                        format!("{}…", prog.label)
                    };
                    self.set_message(label, false);
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            } else if let Some(PendingInviteSync::SyncingMods { peer, task, .. }) =
                self.pending_invite_sync.take()
            {
                match self.runtime.block_on(task) {
                    Ok(Ok(summary)) => {
                        if !summary.missing_local.is_empty() {
                            self.set_message(
                                format!(
                                    "Downloaded {} mods, {} local mods, but host could not send: {}. Add those manually.",
                                    summary.modrinth_mods,
                                    summary.local_mods,
                                    summary.missing_local.join(", ")
                                ),
                                true,
                            );
                        } else {
                            let synced_total = summary.modrinth_mods + summary.local_mods;
                            let note = if synced_total > 0 {
                                format!("Synced {synced_total} host mod(s) — joining world…")
                            } else {
                                "Host mods are ready — joining world…".to_owned()
                            };
                            self.set_message(note.clone(), false);
                            self.toast(note);
                            self.connect_live_invite(&peer);
                        }
                    }
                    Ok(Err(err)) => {
                        self.set_message(format!("Auto-sync mods failed: {err:#}"), true);
                    }
                    Err(err) => {
                        self.set_message(format!("Auto-sync stopped: {err}"), true);
                    }
                }
                ui.ctx().request_repaint();
            }
        }
        self.poll_launcher(ui.ctx());
        if let Some(event) = self
            .setup
            .poll(ui.ctx(), &self.runtime, &mut self.profile.offline)
        {
            self.setup_event(event);
            ui.ctx().request_repaint();
        }
        if let Some(event) = self.worlds.poll(ui.ctx(), &self.runtime) {
            self.world_event(event);
            ui.ctx().request_repaint();
        }
        if let Some(action) = self
            .server
            .poll(ui.ctx(), &self.runtime, &self.profile.offline.java)
        {
            match action {
                server::ServerAction::SharePort(port, motd) => {
                    self.worlds.share(&self.runtime, port, Some(motd));
                }
                server::ServerAction::Message(msg, err) => self.set_message(msg, err),
            }
            ui.ctx().request_repaint();
        }
        let is_sharing_now = self.worlds.is_sharing();
        if self.was_sharing && !is_sharing_now {
            let peers: Vec<String> = self.invited_peers.drain().map(|(peer, _)| peer).collect();
            self.notify_invites_revoked(peers);
        }
        self.was_sharing = is_sharing_now;
        let (_, _, content_game) = self.active_modrinth_target();
        let destination = self.sharing_destination();
        if let Some(result) = self.mods.poll(
            ui.ctx(),
            &self.runtime,
            content_game.as_deref(),
            destination.as_ref(),
        ) {
            if self.mods.take_pending_low_end() {
                self.profile.offline.low_end_mode = true;
            }
            match result {
                Ok(message) => {
                    if let Some((pack_id, pack_name)) = self.mods.take_last_installed_pack()
                        && let Some(peer) = self.pending_invite_pack_peer.take()
                    {
                        self.profile.mode = LaunchMode::Offline;
                        self.profile.active_pack = Some(pack_id);
                        self.profile.active_instance = None;
                        self.navigate(Page::Invites);
                        if self.live_invites.iter().any(|i| i.peer == peer)
                            && self.can_launch()
                            && !self.worlds.is_busy()
                            && !self.worlds.is_guest_connected()
                        {
                            let msg = format!("Installed {pack_name} — joining friend's world…");
                            self.set_message(msg.clone(), false);
                            self.toast(msg);
                            self.join_live_invite(&peer);
                        } else {
                            let msg = format!(
                                "Installed {pack_name} and selected it. Click Join World to play!"
                            );
                            self.set_message(msg.clone(), false);
                            self.toast(msg);
                        }
                    } else {
                        self.set_message(message, false);
                    }
                }
                Err(error) => {
                    self.pending_invite_pack_peer = None;
                    self.set_message(format!("{error:#}"), true);
                }
            }
        }
        self.poll_friend_events(ui.ctx());
        self.render_toasts(ui.ctx());
        self.render_splash(ui.ctx());
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.profile);
    }
}

fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> bool {
    ui.label(label);
    ui.add(
        TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(ui.available_width().min(470.0))
            .margin(Margin::symmetric(8, 6)),
    )
    .changed()
}

fn primary_button(label: &str) -> Button<'_> {
    let fill = theme::live_accent();
    Button::new(theme::semibold(label).color(theme::on_accent_color(fill)))
        .fill(fill)
        .stroke(Stroke::new(
            1.0_f32,
            theme::live_border_glow().gamma_multiply(0.6),
        ))
        .corner_radius(theme::live_button_radius())
        .min_size(Vec2::new(0.0, 32.0))
}

fn truncate_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() > 18 {
        let first: String = chars[..8].iter().collect();
        let last: String = chars[chars.len() - 8..].iter().collect();
        format!("{first}…{last}")
    } else {
        id.to_owned()
    }
}

#[derive(Clone)]
enum ToastAction {
    JoinInvite(String),
}

#[derive(Clone)]
struct Toast {
    id: u64,
    text: String,
    detail: Option<String>,
    created: std::time::Instant,
    ttl_secs: u64,
    action: Option<ToastAction>,
}

/// Best-effort open a URL in the default browser. Cross-platform; no extra crate.
fn webbrowser_open(url: &str) -> std::io::Result<()> {
    let basic_valid = reqwest::Url::parse(url).is_ok_and(|parsed| parsed.scheme() == "https")
        && !url.chars().any(|c| c.is_control() || c.is_whitespace());
    let windows_safe = !cfg!(target_os = "windows")
        || !url.chars().any(|c| {
            matches!(
                c,
                '&' | '|' | '>' | '<' | '^' | '%' | '"' | '\'' | '`' | ';'
            )
        });
    if !basic_valid || !windows_safe {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing to open non-HTTPS or unsafe URL",
        ));
    }
    let (cmd, args): (&str, Vec<String>) = if cfg!(target_os = "windows") {
        (
            "cmd",
            vec!["/C".into(), "start".into(), "".into(), url.to_owned()],
        )
    } else if cfg!(target_os = "macos") {
        ("open", vec![url.to_owned()])
    } else {
        ("xdg-open", vec![url.to_owned()])
    };
    std::process::Command::new(cmd)
        .args(args)
        .spawn()
        .map(|_| ())
}

/// Open a folder in the OS file manager. Cross-platform.
fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    let cmd = if cfg!(target_os = "windows") {
        ("explorer", vec![path.display().to_string()])
    } else if cfg!(target_os = "macos") {
        ("open", vec![path.display().to_string()])
    } else {
        ("xdg-open", vec![path.display().to_string()])
    };
    let _ = std::process::Command::new(cmd.0).args(cmd.1).spawn();
}

/// Parse a `modrinth://<kind>/<id-or-slug>` deep link URI safely.
fn parse_modrinth_uri(raw: &str) -> Option<(content::Kind, String)> {
    let trimmed = raw.trim();
    let prefix = "modrinth://";
    let rest =
        if trimmed.len() >= prefix.len() && trimmed[..prefix.len()].eq_ignore_ascii_case(prefix) {
            &trimmed[prefix.len()..]
        } else {
            return None;
        };
    let clean = rest.split(['?', '#']).next()?;
    let (kind_str, slug) = clean.split_once('/')?;
    let slug = slug.trim_matches('/');
    if slug.is_empty()
        || slug.len() > 80
        || slug.contains("..")
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let kind = match kind_str.to_ascii_lowercase().as_str() {
        "mod" | "mods" => content::Kind::Mod,
        "modpack" | "modpacks" | "pack" => content::Kind::Pack,
        "resourcepack" | "resourcepacks" => content::Kind::ResourcePack,
        "shader" | "shaders" => content::Kind::Shader,
        "datapack" | "datapacks" => content::Kind::DataPack,
        _ => return None,
    };
    Some((kind, slug.to_owned()))
}

/// Convert technical error text into a short readable summary for dialogs.
fn friendly_summary(message: &str) -> String {
    let first = message.lines().next().unwrap_or(message).trim();
    let lower = first.to_ascii_lowercase();
    if lower.contains("could not start java")
        || lower.contains("not found") && lower.contains("java")
    {
        format!("Minecraft could not start Java. {first}")
    } else if lower.contains("missing minecraft")
        || lower.contains("damaged")
        || lower.contains("corrupt")
    {
        format!("Game files are missing or damaged. {first} Use Repair installation.")
    } else if lower.contains("mod") {
        format!("A mod or modpack problem occurred. {first} Check the game log.")
    } else if lower.contains("no internet") || lower.contains("timed out") {
        format!("Network problem. {first}")
    } else {
        first.to_owned()
    }
}

#[cfg(test)]
mod deep_link_tests {
    use super::*;

    #[test]
    fn parses_valid_modrinth_uris_and_rejects_traversal() {
        assert_eq!(
            parse_modrinth_uri("modrinth://mod/sodium"),
            Some((content::Kind::Mod, "sodium".to_owned()))
        );
        assert_eq!(
            parse_modrinth_uri("modrinth://modpack/fabulously-optimized?ref=web"),
            Some((content::Kind::Pack, "fabulously-optimized".to_owned()))
        );
        assert_eq!(
            parse_modrinth_uri("modrinth://shader/complementary-reimagined"),
            Some((content::Kind::Shader, "complementary-reimagined".to_owned()))
        );
        assert_eq!(parse_modrinth_uri("modrinth://mod/../evil"), None);
        assert_eq!(parse_modrinth_uri("https://modrinth.com/mod/sodium"), None);
        assert_eq!(parse_modrinth_uri("modrinth://unknown/sodium"), None);
    }
}
