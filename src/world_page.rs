use std::time::Duration;

use anyhow::Result;
use eframe::egui::{self, Context, Margin, RichText, TextEdit, Ui};
use tokio::{runtime::Runtime, task::JoinHandle};

use crate::{
    MUTED,
    launcher::{LaunchMode, Profile, valid_username},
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
    /// Ad-hoc Minecraft username input for generating invite codes in Host Controls.
    custom_invite_name: String,
}

/// Nebula friend summary passed to Host Controls for quick world inviting.
#[derive(Clone, Debug)]
pub struct HostFriendOption {
    pub peer_id: String,
    pub display_name: String,
    pub mc_username: String,
    pub online: bool,
    pub already_invited: bool,
}

/// Read-only launcher context passed into `WorldPage::show`.
pub struct WorldView<'a> {
    pub runtime: &'a Runtime,
    pub profile: &'a Profile,
    pub detected_lan: Option<(u16, bool)>,
    pub nebula_friends: &'a [HostFriendOption],
    pub can_launch: bool,
    pub setup_busy: bool,
}

pub enum Event {
    Message(String, bool),
    Connected(String),
    Revoked(String),
    Kicked(String),
    InvitedCustom(String),
    InviteFriend(String),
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

    pub fn invited_usernames(&self) -> Vec<String> {
        self.host
            .as_ref()
            .map(Host::invited_usernames)
            .unwrap_or_default()
    }

    /// Join a Nebula world invite code using the existing private-world flow.
    pub fn join_code(
        &mut self,
        runtime: &Runtime,
        code: &str,
        profile: &Profile,
    ) -> Result<(), String> {
        let invite = Self::check_invite(code, profile)?;
        if let Some(work) = self.pending.take() {
            work.cancel();
        }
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
        if let Some(work) = self.pending.take() {
            work.cancel();
        }
        self.invited = None;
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
        } else if let Some(host) = &self.host {
            let count = host.connected_count();
            let lock_tag = if host.is_locked() { " · Locked" } else { "" };
            match count {
                0 => format!("{world} · Hosting{lock_tag}"),
                1 => format!("{world} · Hosting (1 player{lock_tag})"),
                n => format!("{world} · Hosting ({n} players{lock_tag})"),
            }
        } else if let Some(name) = &self.invited {
            format!("{world} · Invite for {name}")
        } else {
            "No active world session".to_owned()
        }
    }

    /// Compact "Co-op World" card used on the Play right-rail.
    pub fn show_quick(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        profile: &Profile,
        detected_port: Option<u16>,
        can_launch: bool,
        busy: bool,
    ) -> Option<QuickAction> {
        let p = theme::palette(ui.ctx());
        let mut action = None;
        crate::theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(theme::semibold("Co-op World").size(16.0));
                if self.host.is_some() {
                    theme::badge_pill(ui, "HOSTING", p.online);
                } else if self.guest.is_some() {
                    theme::badge_pill(ui, "CONNECTED", p.online);
                } else if detected_port.is_some() {
                    theme::badge_pill(ui, "LAN READY", p.accent_icon);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Worlds →").small().color(p.muted))
                                .fill(p.elevated)
                                .stroke(egui::Stroke::new(1.0_f32, p.border))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        self.focus_join();
                        action = Some(QuickAction::FocusJoin);
                    }
                });
            });
            if self.host.is_some() || self.guest.is_some() {
                ui.label(
                    RichText::new(self.session_summary())
                        .color(MUTED)
                        .size(12.5),
                );
            } else {
                ui.label(
                    RichText::new(
                        "Paste a world invite code to join, or open a world to LAN to host.",
                    )
                    .color(MUTED)
                    .size(12.0),
                );
            }
            if let Some(hint) = &self.recovery {
                let err_color = crate::theme::palette(ui.ctx()).error;
                ui.label(RichText::new(hint).color(err_color).size(12.0));
            }
            if self.host.is_some() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Copy invite").clicked() {
                        if let Some(friend) = self
                            .invited
                            .clone()
                            .or_else(|| profile.friends.first().map(|f| f.name.clone()))
                        {
                            match self.share_invite(&friend, ui.ctx(), profile) {
                                Ok(_) => action = None,
                                Err(error) => self.set_recovery(&error),
                            }
                        } else {
                            self.recovery = Some(
                                "Open Worlds → Host controls to choose or enter a friend's username first."
                                    .to_owned(),
                            );
                        }
                    }
                    if ui.button("Stop sharing").clicked() {
                        self.stop_sharing();
                    }
                });
            } else if detected_port.is_some() {
                ui.add_space(4.0);
                if ui
                    .add_enabled(!busy, primary_button("Share World"))
                    .on_disabled_hover_text(
                        "Open a single-player world in Minecraft, Esc → Open to LAN → Start LAN World, then come back here.",
                    )
                    .clicked()
                {
                    action = detected_port.map(QuickAction::Share);
                }
            }
            if self.guest.is_none() && self.host.is_none() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let join_size = egui::vec2(64.0, 34.0);
                    let input_width =
                        (ui.available_width() - join_size.x - ui.spacing().item_spacing.x)
                            .clamp(120.0, 340.0);
                    ui.add(
                        TextEdit::singleline(&mut self.code)
                            .hint_text("Paste nebula1: invite code")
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

    pub fn show(&mut self, ui: &mut Ui, view: WorldView<'_>) -> Option<Event> {
        let runtime = view.runtime;
        let profile = view.profile;
        let detected_lan = view.detected_lan;
        let nebula_friends = view.nebula_friends;
        let can_launch = view.can_launch;
        let setup_busy = view.setup_busy;
        let mut event = None;
        let busy = self.pending.is_some() || setup_busy;
        crate::theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Host a world").size(22.0).strong());
            if self.host.is_some() {
                self.show_host_controls(ui, profile, nebula_friends, &mut event);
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
                if crate::theme::toggle_switch(
                    ui,
                    &mut auto_host,
                    "Auto-host when Open to LAN is detected",
                )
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
                        if let Some(work) = self.pending.take() {
                            work.cancel();
                        }
                        self.world_name = None;
                        self.invited = None;
                        self.recovery = None;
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
                let p = crate::theme::palette(ui.ctx());
                ui.label(RichText::new(guest.connection_status()).color(p.muted));
                if ui
                    .add(
                        egui::Button::new(RichText::new("Disconnect").color(p.text))
                            .fill(p.elevated)
                            .stroke(egui::Stroke::new(1.0_f32, p.subtle_border()))
                            .corner_radius(p.widget_radius()),
                    )
                    .clicked()
                {
                    self.disconnect();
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

    fn show_host_controls(
        &mut self,
        ui: &mut Ui,
        profile: &Profile,
        nebula_friends: &[HostFriendOption],
        event: &mut Option<Event>,
    ) {
        let p = theme::palette(ui.ctx());
        let (connected_guests, invited_names, is_locked, net_info) = {
            let Some(host) = &self.host else {
                return;
            };
            let guests = host.connected_guests();
            let net = host.network_info(&guests);
            (guests, host.invited_usernames(), host.is_locked(), net)
        };
        let world = self.world_name.as_deref().unwrap_or("your world");
        let player_badge = match connected_guests.len() {
            0 => "Waiting for players".to_owned(),
            1 => "1 player connected".to_owned(),
            n => format!("{n} players connected"),
        };

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("World: {world}")).strong());
            theme::badge_pill(
                ui,
                &player_badge,
                if connected_guests.len() >= 8 {
                    p.warn
                } else if connected_guests.is_empty() {
                    p.muted
                } else {
                    p.online
                },
            );
            theme::badge_pill(
                ui,
                &format!("{}/16 slots", connected_guests.len()),
                if connected_guests.len() >= 16 {
                    p.error
                } else if connected_guests.len() >= 5 {
                    p.warn
                } else {
                    p.accent_icon
                },
            );
            if connected_guests.len() >= 5 {
                theme::badge_pill(ui, "HIGH LOAD", p.warn);
            }
            if is_locked {
                theme::badge_pill(ui, "Locked", p.warn);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let mut net_parts = vec![
                format!("Direct endpoints: {}", net_info.direct_addrs),
                format!("Relays: {}", net_info.relay_count),
            ];
            if let Some(avg) = net_info.avg_rtt_ms {
                net_parts.push(format!("Avg RTT: {avg} ms"));
            }
            ui.label(RichText::new(net_parts.join(" · ")).small().color(p.muted));
            if net_info.relayed_guests > 0 {
                theme::badge_pill(
                    ui,
                    &format!("{} relayed (NAT)", net_info.relayed_guests),
                    p.warn,
                );
            }
        });
        if let Some((critical, warning)) =
            host_load_warning(connected_guests.len(), cached_free_ram_mb(ui.ctx()), 16)
        {
            let tone = if critical { p.error } else { p.warn };
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(tone.gamma_multiply(0.11))
                .stroke(egui::Stroke::new(1.0_f32, tone.gamma_multiply(0.45)))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.label(RichText::new(warning).small().color(tone));
                });
        }
        ui.label(
            RichText::new(
                "Manage connected players, lock new joins, or invite friends with 1 click.",
            )
            .color(MUTED)
            .size(12.5),
        );

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let lock_label = if is_locked {
                "Unlock world"
            } else {
                "Lock world"
            };
            let lock_hint = if is_locked {
                "Allow new invited players to join again."
            } else {
                "Pause new joins while keeping connected players in-game."
            };
            if ui
                .add(
                    egui::Button::new(lock_label)
                        .fill(p.panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(8),
                )
                .on_hover_text(lock_hint)
                .clicked()
                && let Some(host) = &self.host
            {
                let next = !is_locked;
                host.set_locked(next);
                *event = Some(Event::Message(
                    if next {
                        "World locked. New joins are paused; connected players stay in-game."
                    } else {
                        "World unlocked. Invited friends can join again."
                    }
                    .to_owned(),
                    false,
                ));
            }
            if ui
                .add(
                    egui::Button::new("Stop sharing")
                        .fill(p.panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(8),
                )
                .clicked()
            {
                self.stop_sharing();
                *event = Some(Event::Message(
                    "Sharing stopped. All invite codes ended.".to_owned(),
                    false,
                ));
            }
        });
        if self.host.is_none() {
            return;
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label(theme::semibold("Connected players").color(p.text));
        if connected_guests.is_empty() {
            ui.label(
                RichText::new("No friends connected yet. Send an invite below.")
                    .color(MUTED)
                    .size(12.0),
            );
        } else {
            let mut kick_target: Option<String> = None;
            for guest in &connected_guests {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&guest.username).strong());
                    let route_color = match (guest.is_relay, guest.rtt_ms) {
                        (_, Some(ms)) if ms >= 150 => p.error,
                        (true, _) => p.warn,
                        (false, Some(_)) => p.online,
                        (false, None) => p.muted,
                    };
                    theme::badge_pill(ui, &guest.route, route_color);
                    ui.label(
                        RichText::new(format_duration(guest.connected_secs))
                            .color(MUTED)
                            .size(12.0),
                    );
                    if ui
                        .small_button("Kick")
                        .on_hover_text("Disconnect this player and revoke their invite")
                        .clicked()
                    {
                        kick_target = Some(guest.username.clone());
                    }
                });
            }
            if let Some(name) = kick_target
                && let Some(host) = &self.host
            {
                host.kick(&name);
                *event = Some(Event::Kicked(name));
            }
        }

        if !nebula_friends.is_empty() {
            ui.add_space(6.0);
            ui.separator();
            ui.label(theme::semibold("Nebula friends").color(p.text));
            for friend in nebula_friends {
                ui.horizontal_wrapped(|ui| {
                    let status_color = if friend.online { p.online } else { p.muted };
                    ui.label(RichText::new("\u{25CF}").color(status_color).size(10.0));
                    ui.label(RichText::new(&friend.display_name).color(p.text));
                    if !friend.mc_username.is_empty()
                        && !friend
                            .mc_username
                            .eq_ignore_ascii_case(&friend.display_name)
                    {
                        ui.label(
                            RichText::new(format!("({})", friend.mc_username))
                                .color(MUTED)
                                .size(12.0),
                        );
                    }
                    let ready = valid_username(&friend.mc_username)
                        && !(profile.mode == LaunchMode::Offline
                            && friend
                                .mc_username
                                .eq_ignore_ascii_case(profile.offline.username.trim()));
                    let label = if friend.already_invited {
                        "Invite again"
                    } else {
                        "Send invite"
                    };
                    if ui
                        .add_enabled(ready, egui::Button::new(label).small())
                        .on_disabled_hover_text(
                            "Friend needs a valid Minecraft username distinct from yours.",
                        )
                        .clicked()
                    {
                        *event = Some(Event::InviteFriend(friend.peer_id.clone()));
                    }
                });
            }
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label(theme::semibold("Invite codes").color(p.text));
        if !invited_names.is_empty() {
            let mut copy_for: Option<String> = None;
            let mut revoke_for: Option<String> = None;
            for name in &invited_names {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(name).color(p.text));
                    if ui.small_button("Copy code").clicked() {
                        copy_for = Some(name.clone());
                    }
                    if ui.small_button("Revoke").clicked() {
                        revoke_for = Some(name.clone());
                    }
                });
            }
            if let Some(name) = copy_for {
                self.copy_invite_for(ui.ctx(), profile, &name, event);
            }
            if let Some(name) = revoke_for
                && let Some(host) = &self.host
            {
                host.revoke(&name);
                *event = Some(Event::Revoked(name));
            }
        }

        if !profile.friends.is_empty() {
            self.friend_picker(ui, profile, event);
        }
        ui.horizontal_wrapped(|ui| {
            let resp = ui.add(
                TextEdit::singleline(&mut self.custom_invite_name)
                    .hint_text("Guest Minecraft username")
                    .desired_width(175.0)
                    .margin(Margin::symmetric(8, 5))
                    .char_limit(16),
            );
            let candidate = self.custom_invite_name.trim().to_owned();
            let submit = ui
                .add_enabled(valid_username(&candidate), primary_button("Copy code"))
                .clicked()
                || (resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && valid_username(&candidate));
            if submit {
                self.copy_invite_for(ui.ctx(), profile, &candidate, event);
                if matches!(event, Some(Event::InvitedCustom(_))) {
                    self.custom_invite_name.clear();
                }
            }
        });
    }

    fn copy_invite_for(
        &mut self,
        ctx: &Context,
        profile: &Profile,
        username: &str,
        event: &mut Option<Event>,
    ) {
        let Some(host) = &self.host else {
            return;
        };
        if profile.mode == LaunchMode::Offline
            && username.eq_ignore_ascii_case(profile.offline.username.trim())
        {
            *event = Some(Event::Message(
                "The host and guest need different Minecraft usernames.".to_owned(),
                true,
            ));
            return;
        }
        match host.make_invite(username) {
            Ok(code) => {
                ctx.copy_text(code);
                self.invited = Some(username.to_owned());
                *event = Some(Event::InvitedCustom(username.to_owned()));
            }
            Err(error) => {
                *event = Some(Event::Message(error.to_string(), true));
            }
        }
    }

    fn friend_picker(&mut self, ui: &mut Ui, profile: &Profile, event: &mut Option<Event>) {
        if profile.friends.is_empty() {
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
                    "Saved world address"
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
            {
                let name = self.friend.clone();
                self.copy_invite_for(ui.ctx(), profile, &name, event);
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
        if self.host.is_none() {
            self.world_name = None;
            self.invited = None;
        }
    }

    /// Stop hosting/sharing; ends all invite codes. (Stop button.)
    pub fn stop_sharing(&mut self) {
        self.host = None;
        if self.guest.is_none() {
            self.world_name = None;
            self.invited = None;
        }
    }

    pub fn poll(&mut self, ctx: &Context, runtime: &Runtime) -> Option<Event> {
        if let Some(host) = &self.host {
            if host.world_closed() {
                self.stop_sharing();
                return Some(Event::Message(
                    "World closed. Sharing ended.".to_owned(),
                    false,
                ));
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(guest) = &self.guest {
            if guest.is_closed() {
                self.disconnect();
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
                result => {
                    self.world_name = None;
                    Some(work_error(result))
                }
            },
            Work::Joining(task) => match runtime.block_on(task) {
                Ok(Ok(guest)) => {
                    let address = guest.address().to_string();
                    self.guest = Some(guest);
                    self.code.clear();
                    Some(Event::Connected(address))
                }
                result => {
                    self.invited = None;
                    Some(work_error(result))
                }
            },
        }
    }
}

/// Returns an optional capacity/performance warning `(is_critical, message)` when
/// hosting a world over Iroh.
pub fn host_load_warning(
    guest_count: usize,
    free_ram_mb: Option<u32>,
    max_peers: usize,
) -> Option<(bool, String)> {
    if guest_count >= max_peers {
        return Some((
            true,
            format!(
                "Host tunnel is full ({guest_count}/{max_peers} players). New joins are blocked until someone leaves."
            ),
        ));
    }
    if guest_count >= 8 {
        return Some((
            true,
            format!(
                "{guest_count} players connected — Open to LAN shares one JVM thread with your client. Use Dedicated Server Mode below for smoother TPS."
            ),
        ));
    }
    if guest_count >= 5 {
        return Some((
            false,
            format!(
                "{guest_count} players connected — lower Simulation Distance (5–6) or switch to Dedicated Server Mode if the world starts to lag."
            ),
        ));
    }
    if let Some(free) = free_ram_mb
        && free < 1536
    {
        return Some((
            false,
            format!(
                "Low free RAM ({free} MB left). Close background apps or reduce allocated memory while hosting."
            ),
        ));
    }
    None
}

fn cached_free_ram_mb(ctx: &Context) -> Option<u32> {
    let key = egui::Id::new("nebula_free_ram_cache");
    let now = ctx.input(|i| i.time);
    if let Some((at, mb)) = ctx.data(|d| d.get_temp::<(f64, Option<u32>)>(key))
        && now - at < 2.5
    {
        return mb;
    }
    let mb = sysinfo::System::new().ok().map(|mut sys| {
        sys.refresh_memory();
        (sys.available_memory() / (1024 * 1024)) as u32
    });
    ctx.data_mut(|d| d.insert_temp(key, (now, mb)));
    mb
}

fn format_duration(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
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
    fn host_load_warning_triggers_at_capacity_thresholds() {
        assert!(host_load_warning(2, Some(4096), 16).is_none());
        let (crit_low_ram, msg_ram) = host_load_warning(1, Some(1024), 16).unwrap();
        assert!(!crit_low_ram);
        assert!(msg_ram.contains("1024 MB"));

        let (crit_5, msg_5) = host_load_warning(5, Some(4096), 16).unwrap();
        assert!(!crit_5);
        assert!(msg_5.contains("5 players"));

        let (crit_8, msg_8) = host_load_warning(8, Some(4096), 16).unwrap();
        assert!(crit_8);
        assert!(msg_8.contains("Dedicated Server Mode"));

        let (crit_16, msg_16) = host_load_warning(16, Some(4096), 16).unwrap();
        assert!(crit_16);
        assert!(msg_16.contains("full"));
    }

    #[test]
    fn format_duration_formats_seconds_minutes_hours() {
        assert_eq!(format_duration(0), "0s");
        assert_eq!(format_duration(45), "45s");
        assert_eq!(format_duration(125), "2m 05s");
        assert_eq!(format_duration(3725), "1h 02m");
    }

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
