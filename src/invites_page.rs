use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Button, Layout, RichText, Stroke, Ui};

use crate::{
    friends::protocol::format_time,
    launcher::{LaunchMode, Profile},
    primary_button, theme,
};

#[derive(Clone, Debug)]
pub struct LiveInvite {
    pub peer: String,
    pub from_name: String,
    pub world: String,
    pub code: String,
    pub invited_username: String,
    pub received_unix: u64,
    pub received_at: Instant,
    pub unread: bool,
    pub seen_in_game: bool,
    pub setup: Option<crate::friends::protocol::InviteSetupInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteAction {
    Join(String),
    Dismiss(String),
    SwitchSetup(String),
    InstallPack(String),
    SyncMods(String),
    CancelJoin,
    DisconnectGuest,
    OpenFriends,
    OpenWorlds,
}

pub struct InvitesView<'a> {
    pub invites: &'a [LiveInvite],
    pub profile: &'a Profile,
    pub search: &'a str,
    pub active_mc_version: &'a str,
    pub active_loader: &'a str,
    pub active_pack_project_id: Option<&'a str>,
    pub available_setups: &'a [(String, String)],
    pub installed_pack_projects: &'a [(String, String, String)],
    pub can_launch: bool,
    pub busy: bool,
    pub is_joining: bool,
    pub joining_peer: Option<&'a str>,
    pub joining_world: Option<&'a str>,
    pub guest_status: Option<&'a str>,
}

pub fn show(ui: &mut Ui, view: InvitesView<'_>) -> Option<InviteAction> {
    let InvitesView {
        invites,
        profile,
        search,
        active_mc_version,
        active_loader,
        active_pack_project_id,
        available_setups,
        installed_pack_projects,
        can_launch,
        busy,
        is_joining,
        joining_peer,
        joining_world,
        guest_status,
    } = view;
    let p = theme::palette(ui.ctx());
    let mut action = None;

    if let Some(status) = guest_status {
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::badge_pill(ui, "CONNECTED", p.online);
                let world = joining_world.unwrap_or("Friend's world");
                ui.label(theme::semibold(format!("{world} · {status}")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Disconnect").clicked() {
                        action = Some(InviteAction::DisconnectGuest);
                    }
                });
            });
        });
        ui.add_space(10.0);
    } else if is_joining {
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                theme::badge_pill(ui, "CONNECTING", p.accent_icon);
                let world = joining_world.unwrap_or("friend's world");
                ui.label(theme::semibold(format!("Joining {world}…")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        action = Some(InviteAction::CancelJoin);
                    }
                });
            });
        });
        ui.add_space(10.0);
    }

    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading("Invite Box", 20.0));
            if !invites.is_empty() {
                theme::badge_pill(ui, &format!("{} LIVE", invites.len()), p.online);
            }
        });
        ui.label(
            RichText::new(
                "Live world invites from your friends appear here automatically. Click an invite to join.",
            )
            .color(p.muted),
        );
    });
    ui.add_space(10.0);

    let filter = search.trim().to_ascii_lowercase();
    let visible: Vec<&LiveInvite> = invites
        .iter()
        .filter(|invite| {
            filter.is_empty()
                || invite.from_name.to_ascii_lowercase().contains(&filter)
                || invite.world.to_ascii_lowercase().contains(&filter)
                || invite
                    .invited_username
                    .to_ascii_lowercase()
                    .contains(&filter)
        })
        .collect();

    if visible.is_empty() {
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let headline = if invites.is_empty() {
                "No live invites right now"
            } else {
                "No invites match your search"
            };
            ui.label(theme::semibold(headline).size(16.0));
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Ask a friend to open a world and click Invite, or add friends to receive live world invites here.",
                )
                .color(p.muted),
            );
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(primary_button("Open Friends")).clicked() {
                    action = Some(InviteAction::OpenFriends);
                }
                if ui.button("Paste code in Worlds").clicked() {
                    action = Some(InviteAction::OpenWorlds);
                }
            });
        });
        return action;
    }

    let join_ready = can_launch && !busy && guest_status.is_none();
    for invite in visible {
        let is_this_joining = is_joining && joining_peer == Some(invite.peer.as_str());
        let mut info_clicked = false;
        let mut join_clicked = false;
        let mut dismiss_clicked = false;
        let mut switch_clicked = false;
        let mut install_pack_clicked = false;
        let mut sync_clicked = false;
        let invite_pack_pid = invite
            .setup
            .as_ref()
            .and_then(|s| s.pack_project_id.as_deref());
        let pack_installed = invite_pack_pid.is_some_and(|pid| {
            let setup_ref = invite.setup.as_ref();
            installed_pack_projects.iter().any(|(p, mc, loader)| {
                p == pid
                    && setup_ref.is_none_or(|s| {
                        mc.eq_ignore_ascii_case(&s.mc_version)
                            && loader.eq_ignore_ascii_case(&s.loader)
                    })
            })
        });
        let pack_mismatch = invite_pack_pid.is_some_and(|pid| active_pack_project_id != Some(pid));
        let setup_mismatch = invite.setup.as_ref().is_some_and(|s| {
            !s.mc_version.eq_ignore_ascii_case(active_mc_version)
                || !s.loader.eq_ignore_ascii_case(active_loader)
                || pack_mismatch
        });
        let has_matching_setup = pack_installed
            || invite.setup.as_ref().is_some_and(|s| {
                available_setups.iter().any(|(mc, loader)| {
                    mc.eq_ignore_ascii_case(&s.mc_version) && loader.eq_ignore_ascii_case(&s.loader)
                })
            });
        let can_install_pack = invite_pack_pid.is_some() && !pack_installed;
        let can_sync_mods = invite
            .setup
            .as_ref()
            .is_some_and(|s| s.setup_json.is_some() && !setup_mismatch);
        theme::interactive_card(
            ui,
            ("live_invite_card", &invite.peer),
            is_this_joining,
            |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let info_resp = ui
                        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let (dot, _) = ui.allocate_exact_size(
                                    egui::vec2(10.0, 10.0),
                                    egui::Sense::hover(),
                                );
                                let pulse = if !profile.reduce_motion {
                                    let t = ui.ctx().input(|i| i.time) as f32;
                                    ui.ctx().request_repaint_after(Duration::from_millis(120));
                                    0.55 + 0.45 * (t * 3.5).sin()
                                } else {
                                    1.0
                                };
                                ui.painter().circle_filled(
                                    dot.center(),
                                    4.0,
                                    p.online.gamma_multiply(pulse),
                                );
                                if ui
                                    .add(
                                        egui::Label::new(theme::bold(&invite.world).size(17.0))
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_cursor(if join_ready {
                                        egui::CursorIcon::PointingHand
                                    } else {
                                        egui::CursorIcon::Default
                                    })
                                    .clicked()
                                {
                                    info_clicked = true;
                                }
                                theme::badge_pill(ui, "LIVE", p.online);
                                if let Some(info) = &invite.setup {
                                    let badge = if info.mod_count > 0 {
                                        format!(
                                            "{} · {} · {} mods",
                                            info.mc_version, info.loader, info.mod_count
                                        )
                                    } else {
                                        format!("{} · {}", info.mc_version, info.loader)
                                    };
                                    theme::badge_pill(
                                        ui,
                                        &badge,
                                        if setup_mismatch { p.warn } else { p.accent_icon },
                                    );
                                }
                            });
                            let sent_time = format_time(invite.received_unix);
                            let subtitle = if sent_time.is_empty() {
                                format!("Invited by {}", invite.from_name)
                            } else {
                                format!("Invited by {} · {sent_time}", invite.from_name)
                            };
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(subtitle).color(p.muted))
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_cursor(if join_ready {
                                    egui::CursorIcon::PointingHand
                                } else {
                                    egui::CursorIcon::Default
                                })
                                .clicked()
                            {
                                info_clicked = true;
                            }

                            if let Some(info) = &invite.setup
                                && setup_mismatch
                            {
                                let msg = if can_install_pack {
                                    let pack_label =
                                        info.pack_name.as_deref().unwrap_or("a Modrinth modpack");
                                    format!(
                                        "Modpack required: host uses {pack_label} ({} {}). Click Install & Join to download, switch, and join.",
                                        info.mc_version, info.loader
                                    )
                                } else {
                                    let pack_hint = info
                                        .pack_name
                                        .as_deref()
                                        .map(|name| format!(" ({name})"))
                                        .unwrap_or_default();
                                    let auto_hint = if info.setup_json.is_some() {
                                        " Click Sync & Join to auto-download matching setup & mods."
                                    } else {
                                        ""
                                    };
                                    format!(
                                        "Setup mismatch: host uses {} {}{pack_hint}; you have {} {active_loader}.{auto_hint}",
                                        info.mc_version, info.loader, active_mc_version
                                    )
                                };
                                ui.label(RichText::new(msg).color(p.warn).size(12.0));
                            }

                            if profile.mode == LaunchMode::Offline
                                && profile.offline.username.trim() != invite.invited_username
                            {
                                ui.label(
                                    RichText::new(format!(
                                        "Requires offline username \"{}\" in Settings",
                                        invite.invited_username
                                    ))
                                    .color(p.error)
                                    .size(12.0),
                                );
                            }
                        })
                        .response
                        .on_hover_cursor(if join_ready {
                            egui::CursorIcon::PointingHand
                        } else {
                            egui::CursorIcon::Default
                        });
                    if info_resp.clicked() {
                        info_clicked = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let dismiss_btn = Button::new(RichText::new("Dismiss").color(p.muted))
                            .fill(p.elevated)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(8);
                        if ui.add(dismiss_btn).clicked() {
                            dismiss_clicked = true;
                        }
                        if can_install_pack {
                            let install_btn =
                                Button::new(RichText::new("Install & Join").color(p.text))
                                    .fill(p.elevated)
                                    .stroke(Stroke::new(1.0_f32, p.accent_icon))
                                    .corner_radius(8);
                            if ui.add_enabled(!busy, install_btn).clicked() {
                                install_pack_clicked = true;
                            }
                        } else if setup_mismatch && has_matching_setup {
                            let switch_btn = Button::new(RichText::new("Switch setup").color(p.text))
                                .fill(p.elevated)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(8);
                            if ui.add_enabled(!busy, switch_btn).clicked() {
                                switch_clicked = true;
                            }
                        } else if can_sync_mods {
                            let sync_btn = Button::new(RichText::new("Sync mods").color(p.text))
                                .fill(p.elevated)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(8);
                            if ui.add_enabled(!busy, sync_btn).clicked() {
                                sync_clicked = true;
                            }
                        }
                        let can_auto_sync_join = setup_mismatch
                            && !can_install_pack
                            && invite
                                .setup
                                .as_ref()
                                .is_some_and(|s| s.setup_json.is_some());
                        let join_label = if is_this_joining {
                            "Joining…"
                        } else if can_auto_sync_join {
                            "Sync & Join"
                        } else {
                            "Join World"
                        };
                        if ui
                            .add_enabled(join_ready, primary_button(join_label))
                            .on_disabled_hover_text(
                                "Close any running game and finish setup before joining.",
                            )
                            .clicked()
                        {
                            join_clicked = true;
                        }
                    });
                });
            },
        );

        if dismiss_clicked {
            action = Some(InviteAction::Dismiss(invite.peer.clone()));
        } else if install_pack_clicked {
            action = Some(InviteAction::InstallPack(invite.peer.clone()));
        } else if switch_clicked {
            action = Some(InviteAction::SwitchSetup(invite.peer.clone()));
        } else if sync_clicked {
            action = Some(InviteAction::SyncMods(invite.peer.clone()));
        } else if join_clicked || (info_clicked && join_ready) {
            action = Some(InviteAction::Join(invite.peer.clone()));
        }
        ui.add_space(8.0);
    }

    action
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn sample_invite() -> LiveInvite {
        LiveInvite {
            peer: "peer-alice".to_owned(),
            from_name: "Alice".to_owned(),
            world: "Survival Valley".to_owned(),
            code: "nebula1:test".to_owned(),
            invited_username: "PlayerOne".to_owned(),
            received_unix: 1_700_000_000,
            received_at: Instant::now(),
            unread: true,
            seen_in_game: true,
            setup: None,
        }
    }

    #[test]
    fn renders_empty_state_with_navigation_actions() {
        let profile = Profile {
            mode: LaunchMode::Offline,
            offline: crate::offline::OfflineProfile {
                username: "PlayerOne".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        let action = Rc::new(RefCell::new(None));
        let captured = action.clone();
        let mut fonts_ready = false;
        let mut harness = Harness::new_ui(move |ui| {
            if !fonts_ready {
                theme::install_fonts(ui.ctx());
                fonts_ready = true;
                ui.ctx().request_repaint();
                return;
            }
            if let Some(a) = show(
                ui,
                InvitesView {
                    invites: &[],
                    profile: &profile,
                    search: "",
                    active_mc_version: "1.21.1",
                    active_loader: "Fabric",
                    active_pack_project_id: None,
                    available_setups: &[],
                    installed_pack_projects: &[],
                    can_launch: true,
                    busy: false,
                    is_joining: false,
                    joining_peer: None,
                    joining_world: None,
                    guest_status: None,
                },
            ) {
                *captured.borrow_mut() = Some(a);
            }
        });
        harness.run();
        assert!(harness.query_by_label_contains("No live invites").is_some());
        harness.get_by_label("Open Friends").click();
        harness.run();
        assert_eq!(*action.borrow(), Some(InviteAction::OpenFriends));
    }

    #[test]
    fn clicking_join_and_dismiss_emit_invite_actions() {
        let profile = Profile {
            mode: LaunchMode::Offline,
            offline: crate::offline::OfflineProfile {
                username: "PlayerOne".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        let invite = sample_invite();
        let last_action = Rc::new(RefCell::new(None));
        let captured = last_action.clone();
        let mut fonts_ready = false;
        let mut harness = Harness::new_ui(move |ui| {
            if !fonts_ready {
                theme::install_fonts(ui.ctx());
                fonts_ready = true;
                ui.ctx().request_repaint();
                return;
            }
            if let Some(a) = show(
                ui,
                InvitesView {
                    invites: std::slice::from_ref(&invite),
                    profile: &profile,
                    search: "",
                    active_mc_version: "1.21.1",
                    active_loader: "Fabric",
                    active_pack_project_id: None,
                    available_setups: &[],
                    installed_pack_projects: &[],
                    can_launch: true,
                    busy: false,
                    is_joining: false,
                    joining_peer: None,
                    joining_world: None,
                    guest_status: None,
                },
            ) {
                *captured.borrow_mut() = Some(a);
            }
        });
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("Survival Valley").is_some());
        assert!(
            harness
                .query_by_label_contains("Invited by Alice")
                .is_some()
        );

        harness.get_by_label("Join World").click();
        harness.run_steps(2);
        assert_eq!(
            *last_action.borrow(),
            Some(InviteAction::Join("peer-alice".to_owned()))
        );

        *last_action.borrow_mut() = None;
        harness.get_by_label("Survival Valley").click();
        harness.run_steps(2);
        assert_eq!(
            *last_action.borrow(),
            Some(InviteAction::Join("peer-alice".to_owned()))
        );

        harness.get_by_label("Dismiss").click();
        harness.run_steps(2);
        assert_eq!(
            *last_action.borrow(),
            Some(InviteAction::Dismiss("peer-alice".to_owned()))
        );
    }

    #[test]
    fn setup_mismatch_shows_warning_and_switch_button() {
        let profile = Profile {
            mode: LaunchMode::Offline,
            offline: crate::offline::OfflineProfile {
                username: "PlayerOne".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut invite = sample_invite();
        invite.setup = Some(crate::friends::protocol::InviteSetupInfo {
            mc_version: "1.20.1".to_owned(),
            loader: "Forge".to_owned(),
            loader_version: Some("47.3.0".to_owned()),
            pack_name: Some("Better MC".to_owned()),
            pack_project_id: None,
            pack_version_id: None,
            mod_count: 140,
            setup_json: None,
        });
        let available = vec![("1.20.1".to_owned(), "Forge".to_owned())];
        let action = Rc::new(RefCell::new(None));
        let captured = action.clone();
        let mut fonts_ready = false;
        let mut harness = Harness::new_ui(move |ui| {
            if !fonts_ready {
                theme::install_fonts(ui.ctx());
                fonts_ready = true;
                ui.ctx().request_repaint();
                return;
            }
            if let Some(a) = show(
                ui,
                InvitesView {
                    invites: std::slice::from_ref(&invite),
                    profile: &profile,
                    search: "",
                    active_mc_version: "1.21.1",
                    active_loader: "Fabric",
                    active_pack_project_id: None,
                    available_setups: &available,
                    installed_pack_projects: &[],
                    can_launch: true,
                    busy: false,
                    is_joining: false,
                    joining_peer: None,
                    joining_world: None,
                    guest_status: None,
                },
            ) {
                *captured.borrow_mut() = Some(a);
            }
        });
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("Setup mismatch").is_some());
        harness.get_by_label("Switch setup").click();
        harness.run_steps(2);
        assert_eq!(
            *action.borrow(),
            Some(InviteAction::SwitchSetup("peer-alice".to_owned()))
        );
    }

    #[test]
    fn missing_modrinth_pack_shows_install_pack_button() {
        let profile = Profile {
            mode: LaunchMode::Offline,
            offline: crate::offline::OfflineProfile {
                username: "PlayerOne".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut invite = sample_invite();
        invite.setup = Some(crate::friends::protocol::InviteSetupInfo {
            mc_version: "1.21.1".to_owned(),
            loader: "Fabric".to_owned(),
            loader_version: Some("0.16.14".to_owned()),
            pack_name: Some("Fabulously Optimized".to_owned()),
            pack_project_id: Some("1KVo5zza".to_owned()),
            pack_version_id: Some("ver123".to_owned()),
            mod_count: 52,
            setup_json: None,
        });
        let action = Rc::new(RefCell::new(None));
        let captured = action.clone();
        let mut fonts_ready = false;
        let mut harness = Harness::new_ui(move |ui| {
            if !fonts_ready {
                theme::install_fonts(ui.ctx());
                fonts_ready = true;
                ui.ctx().request_repaint();
                return;
            }
            if let Some(a) = show(
                ui,
                InvitesView {
                    invites: std::slice::from_ref(&invite),
                    profile: &profile,
                    search: "",
                    active_mc_version: "1.21.1",
                    active_loader: "Fabric",
                    active_pack_project_id: None,
                    available_setups: &[],
                    installed_pack_projects: &[],
                    can_launch: true,
                    busy: false,
                    is_joining: false,
                    joining_peer: None,
                    joining_world: None,
                    guest_status: None,
                },
            ) {
                *captured.borrow_mut() = Some(a);
            }
        });
        harness.run_steps(2);
        assert!(
            harness
                .query_by_label_contains("Modpack required")
                .is_some()
        );
        harness.get_by_label("Install & Join").click();
        harness.run_steps(2);
        assert_eq!(
            *action.borrow(),
            Some(InviteAction::InstallPack("peer-alice".to_owned()))
        );
    }
}
