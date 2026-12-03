use std::time::Duration;

use anyhow::Result;
use eframe::egui::{self, Context, Margin, RichText, TextEdit, Ui};
use tokio::{runtime::Runtime, task::JoinHandle};

use crate::{
    MUTED,
    launcher::{LaunchMode, Profile},
    primary_button,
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
}

pub enum Event {
    Message(String, bool),
    Connected(String),
}

impl WorldPage {
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn is_sharing(&self) -> bool {
        self.host.is_some()
    }

    pub fn status(&self) -> Option<String> {
        if self.host.is_some() {
            Some("Hosting a private world".to_owned())
        } else if let Some(guest) = &self.guest {
            Some(guest.connection_status())
        } else if self.is_busy() {
            Some("Connecting…".to_owned())
        } else {
            None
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
        let invite = crate::worlds::Invite::parse(code).map_err(|error| error.to_string())?;
        if profile.mode == LaunchMode::Offline && profile.offline.username.trim() != invite.name() {
            return Err(format!(
                "This world invite is for {}. Use that exact offline username.",
                invite.name()
            ));
        }
        self.pending = Some(Work::Joining(
            runtime.spawn(crate::worlds::Guest::connect(invite)),
        ));
        Ok(())
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        profile: &Profile,
        active_pack: Option<&crate::offline::OfflineProfile>,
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
                let detected = if profile.mode == LaunchMode::Offline {
                    active_pack.unwrap_or(&profile.offline).shared_port()
                } else {
                    None
                };
                ui.label(
                    RichText::new(if detected.is_some() {
                        "Minecraft world detected. Start hosting to invite a friend."
                    } else {
                        "Open a Fabric world to LAN in Minecraft, then return here."
                    })
                    .color(MUTED),
                );
                if detected.is_none() && profile.mode == LaunchMode::Offline {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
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
                    ui.add(
                        TextEdit::singleline(&mut self.code)
                            .hint_text("Paste your Nebula invite code")
                            .desired_width(320.0)
                            .margin(Margin::symmetric(8, 6))
                            .char_limit(4110),
                    );
                    if ui
                        .add_enabled(can_launch && !busy, primary_button("Join world"))
                        .on_disabled_hover_text(
                            "Configure your profile in Settings and close any running game.",
                        )
                        .clicked()
                    {
                        match Self::check_invite(&self.code, profile) {
                            Ok(invite) => {
                                self.pending =
                                    Some(Work::Joining(runtime.spawn(Guest::connect(invite))));
                                event = Some(Event::Message(
                                    "Connecting to your friend's world…".to_owned(),
                                    false,
                                ));
                            }
                            Err(error) => event = Some(Event::Message(error, true)),
                        }
                    }
                });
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
                *event = Some(Event::Message(
                    format!("Invite revoked for {}.", self.friend),
                    false,
                ));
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
