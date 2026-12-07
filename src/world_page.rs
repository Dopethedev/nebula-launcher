use std::time::Duration;

use anyhow::Result;
use eframe::egui::{self, Context, Margin, RichText, TextEdit, Ui};
use tokio::{runtime::Runtime, task::JoinHandle};

use crate::{
    MUTED,
    launcher::{LaunchMode, Profile},
    primary_button, theme,
    worlds::{Guest, Host, Invite},
};

enum Work {
    Starting(JoinHandle<Result<Host>>),
    Joining(JoinHandle<Result<Guest>>),
}

impl Work {
    fn cancel(self) {
        match self {
            Self::Starting(task) => task.abort(),
            Self::Joining(task) => task.abort(),
        }
    }
}

#[derive(Default)]
pub struct WorldPage {
    port: String,
    manual_port: bool,
    friend: String,
    code: String,
    host: Option<Host>,
    guest: Option<Guest>,
    pending: Option<Work>,
    /// World name shown on both sides of a session (from the host's save).
    world_name: Option<String>,
    /// Exact offline username the current invite was made for / belongs to.
    invited: Option<String>,
    /// Short, actionable recovery step after a failed invite or disconnect.
    recovery: Option<String>,
    /// Set by a Quick action so the paste field is focused on the Worlds page.
    focus_join: bool,
}

pub enum Event {
    Message(String, bool),
    Connected(String),
    Revoked(String),
    AutoHost(bool),
}

/// A quick action requested from the Play or Friends page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickAction {
    Share(u16),
    FocusJoin,
}

/// Turn a world/networking failure into a short step the user can actually take.
pub fn recovery_hint(error: &str) -> Option<&'static str> {
    let lower = error.to_ascii_lowercase();
    if lower.contains("exact offline username") || lower.contains("different minecraft usernames") {
        Some(
            "Open Settings → Offline username, set the exact name shown in the invite, then paste the code again.",
        )
    } else if lower.contains("expired")
        || lower.contains("did not verify")
        || lower.contains("invite")
        || lower.contains("connection lost")
    {
        Some(
            "Ask the host to copy a fresh invite (Worlds → Copy invite). Old codes stop working when an invite is revoked or sharing stops.",
        )
    } else if lower.contains("world did not respond")
        || lower.contains("open your world")
        || lower.contains("world is closed")
        || lower.contains("host did not respond")
    {
        Some(
            "On the host: open the single-player world, Esc → Open to LAN → Start LAN World, then Worlds → Host world. Send a new invite.",
        )
    } else if lower.contains("close the running game") {
        Some("Close the Minecraft game, then paste the invite code again.")
    } else {
        None
    }
}

impl WorldPage {
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn is_joining(&self) -> bool {
        matches!(self.pending, Some(Work::Joining(_)))
    }

    pub fn is_sharing(&self) -> bool {
        self.host.is_some()
    }

    pub fn is_guest_connected(&self) -> bool {
        self.guest.is_some()
    }

    pub fn guest_status(&self) -> Option<String> {
        self.guest.as_ref().map(Guest::connection_status)
    }

    pub fn world_name(&self) -> Option<&str> {
        self.world_name.as_deref()
    }

    pub fn set_invited(&mut self, name: String) {
        self.invited = Some(name);
    }

    pub fn cancel_pending(&mut self) -> bool {
        if let Some(work) = self.pending.take() {
            work.cancel();
            true
        } else {
            false
        }
    }

    /// Build a Nebula world invite (`nebula1:...`) for `name`, if sharing.
    pub fn make_world_invite(&self, name: &str) -> Option<Result<String>> {
        self.host.as_ref().map(|host| host.make_invite(name))
    }

    /// Join a Nebula world invite code using the existing private-world flow.
    pub fn join_code(
        &mut self,
        runtime: &Runtime,
        code: &str,
        profile: &Profile,
    ) -> Result<(), String> {
        let invite = Self::check_invite(code, profile)?;
        self.invited = Some(invite.name().to_owned());
        self.recovery = None;
        self.pending = Some(Work::Joining(
            runtime.spawn(crate::worlds::Guest::connect(invite)),
        ));
        Ok(())
    }

    /// Alias used by Quick actions and friend invite cards.
    pub fn begin_join(
        &mut self,
        runtime: &Runtime,
        code: &str,
        profile: &Profile,
    ) -> Result<(), String> {
        self.join_code(runtime, code, profile)
    }

    /// Start hosting from a quick action (Play/Friends) with the world's name.
    pub fn share(&mut self, runtime: &Runtime, port: u16, world_name: Option<String>) {
        self.world_name = world_name;
        self.recovery = None;
        self.pending = Some(Work::Starting(runtime.spawn(Host::start(port))));
    }

    /// Copy an invite for an exact offline username (also used by Friends).
    pub fn share_invite(
        &mut self,
        name: &str,
        ctx: &Context,
        profile: &Profile,
    ) -> Result<String, String> {
        let host = self
            .host
            .as_ref()
            .ok_or_else(|| "Start sharing in Worlds first.".to_owned())?;
        if profile.mode == LaunchMode::Offline
            && name.eq_ignore_ascii_case(profile.offline.username.trim())
        {
            return Err("The host and guest need different Minecraft usernames.".to_owned());
        }
        let code = host.make_invite(name).map_err(|error| error.to_string())?;
        ctx.copy_text(code.clone());
        self.invited = Some(name.to_owned());
        self.recovery = None;
        Ok(code)
    }

    /// Set the world name received in a friend's invite card.
    pub fn set_world_name(&mut self, name: String) {
        self.world_name = Some(name);
    }

    /// Focus the paste field on the Worlds page (from a Quick action).
    pub fn focus_join(&mut self) {
        self.focus_join = true;
    }

    /// Record an actionable recovery step after an error or disconnect.
    pub fn set_recovery(&mut self, error: &str) {
        self.recovery = recovery_hint(error).map(str::to_owned);
    }

    /// Latest world/session summary for the status bar and quick panels.
    pub fn session_summary(&self) -> String {
        let world = self.world_name.as_deref().unwrap_or("your world");
        if let Some(guest) = &self.guest {
            format!("{world} · {}", guest.connection_status())
        } else if self.host.is_some() {
            format!("{world} · Hosting")
        } else if let Some(name) = &self.invited {
            format!("{world} · Invite for {name}")
        } else {
            "No active world session".to_owned()
        }
    }

    /// Compact "Share World / Join Invite" strip used on Play and Friends.
    pub fn show_quick(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        profile: &Profile,
        detected_port: Option<u16>,
        can_launch: bool,
        busy: bool,
    ) -> Option<QuickAction> {
        let mut action = None;
        crate::theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("World session").strong());
                ui.label(RichText::new(self.session_summary()).color(MUTED));
            });
            if let Some(hint) = &self.recovery {
                ui.label(RichText::new(hint).color(theme::ERROR).size(12.0));
            }
            ui.horizontal_wrapped(|ui| {
                if self.host.is_some() {
                    if ui.button("Copy invite").clicked()
                        && let Some(friend) = profile.friends.first().map(|f| f.name.clone())
                    {
                        match self.share_invite(&friend, ui.ctx(), profile) {
                            Ok(_) => action = None,
                            Err(error) => self.set_recovery(&error),
                        }
                    }
                    if ui.button("Stop sharing").clicked() {
                        self.stop_sharing();
                    }
                } else if detected_port.is_some()
                    && ui
                        .add_enabled(!busy, primary_button("Share World"))
                        .on_disabled_hover_text(
                            "Open a single-player world in Minecraft, Esc → Open to LAN → Start LAN World, then come back here.",
                        )
                        .clicked()
                {
                    action = detected_port.map(QuickAction::Share);
                }
                if self.guest.is_none() && ui.button("Join Invite").clicked() {
                    self.focus_join();
                    action = Some(QuickAction::FocusJoin);
                }
            });
            if self.guest.is_none() && !self.host.is_some() {
                ui.horizontal_wrapped(|ui| {
                    let join_size = egui::vec2(64.0, 34.0);
                    let input_width =
                        (ui.available_width() - join_size.x - ui.spacing().item_spacing.x)
                            .clamp(120.0, 340.0);
                    ui.add(
                        TextEdit::singleline(&mut self.code)
                            .hint_text("Paste invite code")
                            .desired_width(input_width)
                            .margin(Margin::symmetric(8, 6))
                            .char_limit(4110),
                    );
                    if ui
                        .add_enabled(
                            can_launch && !busy,
                            primary_button("Join").min_size(join_size),
                        )
                        .clicked()
                    {
                        let code = self.code.clone();
                        if let Err(error) = self.begin_join(runtime, &code, profile) {
                            self.set_recovery(&error);
                        }
                    }
                });
            }
        });
        action
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        profile: &Profile,
        detected_lan: Option<(u16, bool)>,
        can_launch: bool,
        setup_busy: bool,
    ) -> Option<Event> {
        let mut event = None;
        let busy = self.pending.is_some() || setup_busy;
        crate::theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Host a world").size(22.0).strong());
            if self.host.is_some() {
                ui.label(
                    RichText::new(
                        "Sharing is on. Send an invite from Friends or copy a code here.",
                    )
                    .color(MUTED),
                );
                let world = self.world_name.as_deref().unwrap_or("your world");
                ui.label(RichText::new(format!("World: {world}")).strong());
                if let Some(name) = &self.invited {
                    ui.label(RichText::new(format!("Invited username: {name}")).color(MUTED));
                }
                self.friend_picker(ui, profile, &mut event);
                if ui
                    .add(
                        egui::Button::new("Stop sharing")
                            .fill(crate::theme::PANEL_BASE)
                            .stroke(egui::Stroke::new(1.0_f32, crate::theme::GLASS_BORDER))
                            .corner_radius(8),
                    )
                    .clicked()
                {
                    self.host = None;
                    event = Some(Event::Message(
                        "Sharing stopped. All invite codes ended.".to_owned(),
                        false,
                    ));
                }
            } else {
                let detected = detected_lan.map(|(port, _)| port);
                let from_logs = detected_lan.is_some_and(|(_, companion)| !companion);
                ui.label(
                    RichText::new(if let Some(port) = detected {
                        if from_logs {
                            format!("LAN world detected on port {port} from game logs. Start hosting to invite a friend.")
                        } else {
                            format!("Minecraft world detected (port {port}). Start hosting to invite a friend.")
                        }
                    } else {
                        "Open any single-player world to LAN in Minecraft, then return here."
                            .to_owned()
                    })
                    .color(MUTED),
                );
                if from_logs {
                    ui.label(
                        RichText::new(
                            "Tip: Non-Fabric / non-1.21.1 setups bind all local interfaces when opened to LAN.",
                        )
                        .color(MUTED)
                        .size(11.5),
                    );
                }
                if detected.is_none() {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                let mut auto_host = profile.auto_host_lan;
                if ui
                    .checkbox(&mut auto_host, "Auto-host when Open to LAN is detected")
                    .changed()
                {
                    event = Some(Event::AutoHost(auto_host));
                }
                ui.horizontal_wrapped(|ui| {
                    if self.manual_port {
                        ui.add(
                            TextEdit::singleline(&mut self.port)
                                .hint_text("LAN port from chat")
                                .desired_width(150.0)
                                .margin(Margin::symmetric(8, 6))
                                .char_limit(5),
                        );
                    }
                    let port = if self.manual_port {
                        self.port
                            .trim()
                            .parse::<u16>()
                            .ok()
                            .filter(|port| *port != 0)
                    } else {
                        detected
                    };
                    if ui
                        .add_enabled(!busy && port.is_some(), primary_button("Host world"))
                        .clicked()
                        && let Some(port) = port
                    {
                        self.pending = Some(Work::Starting(runtime.spawn(Host::start(port))));
                        event = Some(Event::Message(
                            "Starting private sharing…".to_owned(),
                            false,
                        ));
                    }
                    ui.toggle_value(&mut self.manual_port, "Enter port manually");
                });
            }
        });

        ui.add_space(8.0);
        crate::theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Join a friend").size(22.0).strong());
            if let Some(world) = &self.world_name {
                ui.label(RichText::new(format!("World: {world}")).strong());
            }
            if let Some(name) = &self.invited {
                ui.label(RichText::new(format!("Your username: {name}")).color(MUTED));
            }
            if let Some(guest) = &self.guest {
                ui.label(RichText::new(guest.connection_status()).color(MUTED));
                if ui
                    .add(
                        egui::Button::new("Disconnect")
                            .fill(crate::theme::PANEL_BASE)
                            .stroke(egui::Stroke::new(1.0_f32, crate::theme::GLASS_BORDER))
                            .corner_radius(8),
                    )
                    .clicked()
                {
                    self.guest = None;
                    event = Some(Event::Message(
                        "Disconnected from your friend.".to_owned(),
                        false,
                    ));
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut self.code)
                            .hint_text("Paste a nebula1: invite")
                            .desired_width(320.0)
                            .margin(Margin::symmetric(8, 6))
                            .char_limit(4110),
                    );
                    if self.focus_join {
                        field.request_focus();
                        self.focus_join = false;
                    }
                    if ui
                        .add_enabled(can_launch && !busy, primary_button("Join world"))
                        .on_disabled_hover_text(
                            "Configure your profile in Settings and close any running game.",
                        )
                        .clicked()
                    {
                        let code = self.code.clone();
                        match self.begin_join(runtime, &code, profile) {
                            Ok(()) => {
                                event = Some(Event::Message(
                                    "Connecting to your friend's world…".to_owned(),
                                    false,
                                ))
                            }
                            Err(error) => {
                                self.set_recovery(&error);
                                event = Some(Event::Message(error, true));
                            }
                        }
                    }
                });
                if let Some(hint) = &self.recovery {
                    ui.add_space(6.0);
                    ui.label(RichText::new(hint).color(theme::ERROR).size(12.0));
                }
            }
        });

        if self.pending.is_some()
            && ui.button("Cancel").clicked()
            && let Some(work) = self.pending.take()
        {
            work.cancel();
            event = Some(Event::Message("Connection cancelled.".to_owned(), false));
        }
        event
    }

    fn friend_picker(&mut self, ui: &mut Ui, profile: &Profile, event: &mut Option<Event>) {
        if profile.friends.is_empty() {
            ui.label(RichText::new("Add a Minecraft username under Friends → Saved world addresses to copy a code here.").color(MUTED));
            return;
        }

        ui.horizontal_wrapped(|ui| {
            let selected = profile
                .friends
                .iter()
                .any(|friend| friend.name == self.friend);
            egui::ComboBox::from_id_salt("invite_friend")
                .selected_text(if selected {
                    &self.friend
                } else {
                    "Choose friend"
                })
                .show_ui(ui, |ui| {
                    for friend in &profile.friends {
                        ui.selectable_value(&mut self.friend, friend.name.clone(), &friend.name);
                    }
                });
            let selected = profile
                .friends
                .iter()
                .any(|friend| friend.name == self.friend);
            if ui
                .add_enabled(selected, primary_button("Copy invite"))
                .clicked()
                && let Some(host) = &self.host
            {
                if profile.mode == LaunchMode::Offline
                    && self
                        .friend
                        .eq_ignore_ascii_case(profile.offline.username.trim())
                {
                    *event = Some(Event::Message(
                        "The host and guest need different Minecraft usernames.".to_owned(),
                        true,
                    ));
                    return;
                }
                *event = match host.make_invite(&self.friend) {
                    Ok(code) => {
                        ui.ctx().copy_text(code);
                        Some(Event::Message(
                            format!("Invite copied for {}. Send the code to them.", self.friend),
                            false,
                        ))
                    }
                    Err(error) => Some(Event::Message(error.to_string(), true)),
                };
            }
            if ui
                .add_enabled(selected, egui::Button::new("Revoke invite"))
                .clicked()
                && let Some(host) = &self.host
            {
                host.revoke(&self.friend);
                *event = Some(Event::Revoked(self.friend.clone()));
            }
        });
    }

    fn check_invite(code: &str, profile: &Profile) -> Result<Invite, String> {
        let invite = Invite::parse(code).map_err(|error| error.to_string())?;
        if profile.mode == LaunchMode::Offline && profile.offline.username.trim() != invite.name() {
            return Err(format!(
                "This invite is for {}. Use that exact offline username in Settings.",
                invite.name()
            ));
        }
        Ok(invite)
    }

    pub fn remove_friend(&self, name: &str) {
        if let Some(host) = &self.host {
            host.revoke(name);
        }
    }

    pub fn disconnect(&mut self) {
        self.guest = None;
    }

    /// Stop hosting/sharing; ends all invite codes. (Stop button.)
    pub fn stop_sharing(&mut self) {
        self.host = None;
    }

    pub fn poll(&mut self, ctx: &Context, runtime: &Runtime) -> Option<Event> {
        if let Some(host) = &self.host {
            if host.world_closed() {
                self.host = None;
                return Some(Event::Message(
                    "World closed. Sharing ended.".to_owned(),
                    false,
                ));
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(guest) = &self.guest {
            if guest.is_closed() {
                self.guest = None;
                return Some(Event::Message(
                    "Disconnected from the host.".to_owned(),
                    false,
                ));
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        let finished = match self.pending.as_ref()? {
            Work::Starting(task) => task.is_finished(),
            Work::Joining(task) => task.is_finished(),
        };
        if !finished {
            ctx.request_repaint_after(Duration::from_millis(120));
            return None;
        }

        match self.pending.take().expect("pending world action") {
            Work::Starting(task) => match runtime.block_on(task) {
                Ok(Ok(host)) => {
                    self.host = Some(host);
                    Some(Event::Message(
                        "Private sharing is ready.".to_owned(),
                        false,
                    ))
                }
                result => Some(work_error(result)),
            },
            Work::Joining(task) => match runtime.block_on(task) {
                Ok(Ok(guest)) => {
                    let address = guest.address().to_string();
                    self.guest = Some(guest);
                    self.code.clear();
                    Some(Event::Connected(address))
                }
                result => Some(work_error(result)),
            },
        }
    }
}

fn work_error<T>(result: Result<Result<T>, tokio::task::JoinError>) -> Event {
    let error = match result {
        Ok(Err(error)) => error.to_string(),
        Err(error) => format!("Nebula networking stopped. {error}"),
        Ok(Ok(_)) => unreachable!("success is handled before reporting errors"),
    };
    Event::Message(error, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn quick_join_card_stays_inside_its_column() {
        for width in [280.0, 420.0] {
            let runtime = Runtime::new().expect("tokio runtime");
            let profile = Profile::default();
            let mut page = WorldPage {
                world_name: Some("A long name for a world shared between friends".to_owned()),
                invited: Some("PlayerOne".to_owned()),
                code: format!("nebula1:{}", "a".repeat(512)),
                ..Default::default()
            };
            let mut fonts_ready = false;
            let mut harness = Harness::new_ui(move |ui| {
                if !fonts_ready {
                    crate::theme::install_fonts(ui.ctx());
                    fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                ui.set_width(width);
                let right = ui.max_rect().right();
                page.show_quick(ui, &runtime, &profile, None, true, false);
                assert!(
                    ui.min_rect().right() <= right + 0.5,
                    "card exceeded its {width}-point column"
                );
            });
            harness.run();
            assert!(harness.query_by_label("Join").is_some());
        }
    }
}
