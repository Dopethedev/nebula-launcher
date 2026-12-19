use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Button, Color32, Frame, Layout, Margin, RichText, Stroke, TextEdit, TextureHandle,
    Ui, Vec2, epaint::RectShape, vec2,
};

use crate::{friends, launcher, primary_button, theme, truncate_id};

/// Ephemeral UI state for the Friends page.
#[derive(Default)]
pub struct FriendsPageState {
    pub editing_own_name: bool,
    pub show_mc_override: bool,
    pub editing_friend_mc: Option<(String, String)>,
    pub confirm_remove: Option<String>,
    pub copied_code_until: Option<Instant>,
    pub copied_id_until: Option<Instant>,
    pub add_error: Option<String>,
}

/// Read-only snapshot + mutable form buffers passed into [`show`].
pub struct FriendsView<'a> {
    pub friend_id: Option<String>,
    pub incoming: &'a [friends::model::FriendRequest],
    pub friends: &'a [friends::model::Friend],
    pub messages: &'a [friends::protocol::ChatMessage],
    pub unread_counts: &'a HashMap<String, usize>,
    pub total_unread: usize,
    pub skin_head: Option<&'a TextureHandle>,
    pub default_display_name: &'a str,
    pub search: &'a str,
    pub is_sharing: bool,
    pub is_guest_connected: bool,
    pub world_session_summary: &'a str,
    pub detected_lan_port: Option<u16>,
    pub invited_peers: &'a HashMap<String, String>,
    pub typing_peers: &'a HashMap<String, Instant>,
    pub live_invite_count: usize,
    pub busy: bool,
    pub friend_name: &'a mut String,
    pub friend_add: &'a mut String,
    pub friend_mc: &'a mut String,
    pub chat_open: &'a mut Option<String>,
    pub chat_input: &'a mut String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FriendsAction {
    CopyFriendCode(String),
    CopyFriendId(String),
    AddFriend {
        code_or_id: String,
        own_name: String,
        mc_username: String,
    },
    AcceptRequest(String),
    DeclineRequest(String),
    OpenChat(String),
    CloseChat,
    SendTyping(String),
    SendChat {
        peer: String,
        text: String,
    },
    InviteToWorld(String),
    UpdateFriendMcName {
        peer: String,
        mc_username: String,
    },
    RemoveFriend(String),
    ShareLanWorld(u16),
    StopSharing,
    DisconnectGuest,
    OpenWorlds,
    OpenInvites,
}

pub fn left_column_width(available_width: f32) -> f32 {
    let gap = 16.0;
    if available_width >= 780.0 {
        let right_w = ((available_width - gap) * 0.40).clamp(300.0, 420.0);
        (available_width - gap - right_w).max(360.0)
    } else {
        available_width
    }
}

pub fn show(
    ui: &mut Ui,
    state: &mut FriendsPageState,
    mut view: FriendsView<'_>,
) -> Option<FriendsAction> {
    let p = theme::palette(ui.ctx());
    let mut action = None;

    // 1. Contextual world strip — ONLY shown when actively hosting, connected, or a LAN world is open.
    if view.is_sharing || view.is_guest_connected || view.detected_lan_port.is_some() {
        show_active_world_strip(ui, &view, p, &mut action);
        ui.add_space(12.0);
    }

    let Some(my_id) = view.friend_id.clone() else {
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(theme::semibold("Friends network is off").size(17.0));
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Turn on Nebula Friends in Settings to add friends, chat, and share private worlds.",
                )
                .color(p.muted),
            );
        });
        return action;
    };

    let width = ui.available_width();
    let gap = 16.0;
    if width >= 780.0 {
        let right_w = ((width - gap) * 0.40).clamp(300.0, 420.0);
        let left_w = (width - gap - right_w).max(360.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    show_left_column(ui, state, &mut view, &my_id, p, &mut action);
                },
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    show_right_column(ui, &mut view, p, &mut action);
                },
            );
        });
    } else {
        show_left_column(ui, state, &mut view, &my_id, p, &mut action);
        ui.add_space(12.0);
        show_right_column(ui, &mut view, p, &mut action);
    }

    action
}

fn show_active_world_strip(
    ui: &mut Ui,
    view: &FriendsView<'_>,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(
            1.2_f32,
            if view.is_sharing || view.is_guest_connected {
                p.online.gamma_multiply(0.65)
            } else {
                p.border_glow
            },
        ))
        .corner_radius(theme::CARD_RADIUS)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if view.is_sharing {
                    theme::badge_pill(ui, "HOSTING LIVE", p.online);
                    ui.label(theme::semibold(view.world_session_summary));
                    ui.label(
                        RichText::new("Click Invite next to any friend below")
                            .color(p.muted)
                            .size(12.5),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Stop").clicked() {
                            *action = Some(FriendsAction::StopSharing);
                        }
                        if ui.button("Manage in Worlds").clicked() {
                            *action = Some(FriendsAction::OpenWorlds);
                        }
                    });
                } else if view.is_guest_connected {
                    theme::badge_pill(ui, "IN WORLD", p.online);
                    ui.label(theme::semibold(view.world_session_summary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Disconnect").clicked() {
                            *action = Some(FriendsAction::DisconnectGuest);
                        }
                    });
                } else if let Some(port) = view.detected_lan_port {
                    theme::badge_pill(ui, "LAN READY", p.accent_icon);
                    ui.label(theme::semibold(format!(
                        "Minecraft LAN world open on port {port}"
                    )));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(!view.busy, primary_button("Share with Friends"))
                            .clicked()
                        {
                            *action = Some(FriendsAction::ShareLanWorld(port));
                        }
                    });
                }
            });
        });
}

fn show_left_column(
    ui: &mut Ui,
    state: &mut FriendsPageState,
    view: &mut FriendsView<'_>,
    my_id: &str,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    show_your_card(ui, state, view, my_id, p, action);
    ui.add_space(12.0);
    show_add_friend_card(ui, state, view, p, action);
    ui.add_space(12.0);

    if !view.incoming.is_empty() {
        show_requests_card(ui, view.incoming, p, action);
        ui.add_space(12.0);
    }

    show_friends_list_card(ui, state, view, p, action);
}

fn show_your_card(
    ui: &mut Ui,
    state: &mut FriendsPageState,
    view: &mut FriendsView<'_>,
    my_id: &str,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    let effective_name = if !view.friend_name.trim().is_empty() {
        view.friend_name.trim().to_owned()
    } else if !view.default_display_name.trim().is_empty() {
        view.default_display_name.trim().to_owned()
    } else {
        "Player".to_owned()
    };

    let now = Instant::now();
    let code_copied = state.copied_code_until.is_some_and(|t| now < t);
    let id_copied = state.copied_id_until.is_some_and(|t| now < t);
    if code_copied || id_copied {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading("Your Friend Card", 18.0));
            theme::badge_pill(ui, "P2P · NO SERVER", p.accent_icon);
        });
        ui.add_space(6.0);

        // Identity + Primary Share CTA row
        Frame::new()
            .fill(p.elevated)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(12)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    paint_avatar(ui, &effective_name, view.skin_head, Some(p.online), p, 36.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(theme::semibold(&effective_name).size(15.5));
                            let rename_label = if state.editing_own_name {
                                "Done"
                            } else {
                                "Rename"
                            };
                            if ui
                                .scope(|ui| {
                                    ui.spacing_mut().button_padding = vec2(7.0, 2.0);
                                    ui.add(
                                        Button::new(
                                            RichText::new(rename_label).size(11.0).color(p.muted),
                                        )
                                        .fill(p.panel)
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .corner_radius(6),
                                    )
                                })
                                .inner
                                .on_hover_text("Change the display name shared in your friend code")
                                .clicked()
                            {
                                state.editing_own_name = !state.editing_own_name;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("ID: {}", truncate_id(my_id)))
                                    .monospace()
                                    .size(11.5)
                                    .color(p.muted),
                            );
                            let id_label = if id_copied { "Copied" } else { "Copy ID" };
                            if ui
                                .scope(|ui| {
                                    ui.spacing_mut().button_padding = vec2(7.0, 2.0);
                                    ui.add(
                                        Button::new(
                                            RichText::new(id_label).size(11.0).color(p.muted),
                                        )
                                        .fill(p.panel)
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .corner_radius(6),
                                    )
                                })
                                .inner
                                .on_hover_text("Copy your raw Nebula Peer ID")
                                .clicked()
                            {
                                state.copied_id_until = Some(now + Duration::from_secs(2));
                                *action = Some(FriendsAction::CopyFriendId(my_id.to_owned()));
                            }
                        });
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let code_label = if code_copied {
                            "Copied Friend Code ✓"
                        } else {
                            "Copy Friend Code"
                        };
                        if ui
                            .add(primary_button(code_label).min_size(vec2(146.0, 36.0)))
                            .on_hover_text(
                                "Copy your shareable nebula-friend1: code so friends can add you",
                            )
                            .clicked()
                        {
                            state.copied_code_until = Some(now + Duration::from_secs(2));
                            *action = Some(FriendsAction::CopyFriendCode(effective_name.clone()));
                        }
                    });
                });

                if state.editing_own_name {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Display name:").size(12.0).color(p.muted));
                        ui.add(
                            TextEdit::singleline(view.friend_name)
                                .hint_text(&effective_name)
                                .desired_width(180.0)
                                .margin(Margin::symmetric(8, 5))
                                .char_limit(24),
                        );
                    });
                }
            });

        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Send your Friend Code to someone so they can add you, chat, and join your Minecraft worlds.",
            )
            .size(12.0)
            .color(p.muted),
        );
    });
}

fn show_add_friend_card(
    ui: &mut Ui,
    state: &mut FriendsPageState,
    view: &mut FriendsView<'_>,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    let effective_name = if !view.friend_name.trim().is_empty() {
        view.friend_name.trim().to_owned()
    } else if !view.default_display_name.trim().is_empty() {
        view.default_display_name.trim().to_owned()
    } else {
        "Player".to_owned()
    };

    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(theme::heading("Add a Friend", 17.0));
        ui.label(
            RichText::new("Paste a Friend Code (nebula-friend1:…) or raw Friend ID.")
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            let btn_w = 122.0;
            let input_w = (ui.available_width() - btn_w - ui.spacing().item_spacing.x).max(150.0);
            let input_resp = ui.add(
                TextEdit::singleline(view.friend_add)
                    .hint_text("Paste friend code or ID…")
                    .desired_width(input_w)
                    .margin(Margin::symmetric(10, 7))
                    .char_limit(8300),
            );
            if input_resp.changed() {
                state.add_error = None;
            }
            let add_trimmed = view.friend_add.trim().to_owned();
            let enter_submit = input_resp.lost_focus()
                && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter))
                && !add_trimmed.is_empty();
            let clicked = ui
                .add_enabled(
                    !add_trimmed.is_empty(),
                    primary_button("Send Request").min_size(vec2(btn_w, 34.0)),
                )
                .clicked();
            if clicked || enter_submit {
                state.add_error = None;
                let mc = view.friend_mc.trim().to_owned();
                view.friend_add.clear();
                view.friend_mc.clear();
                *action = Some(FriendsAction::AddFriend {
                    code_or_id: add_trimmed,
                    own_name: effective_name,
                    mc_username: mc,
                });
            }
        });

        ui.add_space(4.0);
        ui.checkbox(
            &mut state.show_mc_override,
            RichText::new("Set their Minecraft username manually (optional)")
                .size(12.0)
                .color(p.muted),
        );
        if state.show_mc_override {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(view.friend_mc)
                        .hint_text("Their Minecraft username (if different)")
                        .desired_width(240.0)
                        .margin(Margin::symmetric(8, 6))
                        .char_limit(16),
                );
                ui.label(
                    RichText::new("Only needed if their Friend Code uses a different nickname.")
                        .size(11.5)
                        .color(p.muted),
                );
            });
        }
        if let Some(err) = &state.add_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(12.0).color(p.error));
        }
    });
}

fn show_requests_card(
    ui: &mut Ui,
    incoming: &[friends::model::FriendRequest],
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.2_f32, p.border_glow))
        .corner_radius(theme::CARD_RADIUS)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(theme::heading("Friend Requests", 17.0));
                theme::badge_pill(ui, &format!("{} NEW", incoming.len()), p.online);
            });
            ui.add_space(6.0);
            for request in incoming {
                Frame::new()
                    .fill(p.elevated)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            paint_avatar(ui, &request.name, None, Some(p.accent_icon), p, 30.0);
                            ui.vertical(|ui| {
                                ui.label(theme::semibold(&request.name));
                                ui.label(
                                    RichText::new(truncate_id(&request.id))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.muted),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Decline").clicked() {
                                    *action =
                                        Some(FriendsAction::DeclineRequest(request.id.clone()));
                                }
                                if ui.add(primary_button("Accept")).clicked() {
                                    *action =
                                        Some(FriendsAction::AcceptRequest(request.id.clone()));
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        });
}

fn show_friends_list_card(
    ui: &mut Ui,
    state: &mut FriendsPageState,
    view: &mut FriendsView<'_>,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    let filter = view.search.trim().to_ascii_lowercase();
    let visible: Vec<&friends::model::Friend> = view
        .friends
        .iter()
        .filter(|f| {
            filter.is_empty()
                || f.name.to_ascii_lowercase().contains(&filter)
                || f.mc_username.to_ascii_lowercase().contains(&filter)
        })
        .collect();
    let online_count = view
        .friends
        .iter()
        .filter(|f| f.presence != friends::model::Presence::Offline)
        .count();

    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading("Friends", 17.0));
            let count_label = if view.friends.is_empty() {
                "0".to_owned()
            } else if online_count > 0 {
                format!("{online_count} online · {} total", view.friends.len())
            } else {
                format!("{} total", view.friends.len())
            };
            theme::badge_pill(
                ui,
                &count_label,
                if online_count > 0 { p.online } else { p.muted },
            );
            if view.total_unread > 0 {
                theme::badge_pill(ui, &format!("{} unread", view.total_unread), p.accent_icon);
            }
        });
        ui.add_space(6.0);

        if visible.is_empty() {
            Frame::new()
                .fill(p.elevated.gamma_multiply(0.5))
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(12)
                .inner_margin(Margin::symmetric(14, 16))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let msg = if view.friends.is_empty() {
                        "No friends added yet"
                    } else {
                        "No friends match your search"
                    };
                    ui.label(theme::semibold(msg));
                    ui.label(
                        RichText::new(
                            "Copy your Friend Code above and send it to a friend, or paste theirs in Add a Friend.",
                        )
                        .size(12.5)
                        .color(p.muted),
                    );
                });
            return;
        }

        for friend in visible {
            let dot_color = match friend.presence {
                friends::model::Presence::InGame => p.online,
                friends::model::Presence::Online => p.accent_icon,
                friends::model::Presence::Offline => p.muted.gamma_multiply(0.55),
            };
            let unread = view.unread_counts.get(&friend.id).copied().unwrap_or(0);
            let is_chat_active = view.chat_open.as_deref() == Some(friend.id.as_str());
            let mc_name = if friend.mc_username.trim().is_empty() {
                friend.name.trim()
            } else {
                friend.mc_username.trim()
            };

            Frame::new()
                .fill(p.elevated)
                .stroke(Stroke::new(
                    if is_chat_active { 1.4_f32 } else { 1.0_f32 },
                    if is_chat_active { p.accent_icon } else { p.border },
                ))
                .corner_radius(12)
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        paint_avatar(ui, &friend.name, None, Some(dot_color), p, 34.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(theme::semibold(&friend.name).size(15.0));
                                theme::badge_pill(ui, friend.presence.label(), dot_color);
                                if unread > 0 {
                                    theme::badge_pill(
                                        ui,
                                        &format!("{unread} new"),
                                        p.accent_icon,
                                    );
                                }
                            });
                            ui.horizontal(|ui| {
                                let mc_label = if mc_name.is_empty() {
                                    "MC: not set".to_owned()
                                } else {
                                    format!("MC: {mc_name}")
                                };
                                ui.label(RichText::new(mc_label).size(12.0).color(p.muted));
                                if ui
                                    .scope(|ui| {
                                        ui.spacing_mut().button_padding = vec2(7.0, 2.0);
                                        ui.add(
                                            Button::new(
                                                RichText::new("Edit").size(11.0).color(p.muted),
                                            )
                                            .fill(p.panel)
                                            .stroke(Stroke::new(1.0_f32, p.border))
                                            .corner_radius(6),
                                        )
                                    })
                                    .inner
                                    .on_hover_text("Change their Minecraft username used for world invites")
                                    .clicked()
                                {
                                    let is_same = state
                                        .editing_friend_mc
                                        .as_ref()
                                        .is_some_and(|(id, _)| id == &friend.id);
                                    if is_same {
                                        state.editing_friend_mc = None;
                                    } else {
                                        state.editing_friend_mc =
                                            Some((friend.id.clone(), mc_name.to_owned()));
                                    }
                                }
                            });
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // Remove (2-step confirm so nobody deletes by accident)
                            let confirming = state.confirm_remove.as_deref() == Some(&friend.id);
                            if confirming {
                                if ui
                                    .add(
                                        Button::new(RichText::new("Confirm").size(12.0).color(p.error))
                                            .fill(p.panel)
                                            .stroke(Stroke::new(1.0_f32, p.error))
                                            .corner_radius(8),
                                    )
                                    .clicked()
                                {
                                    state.confirm_remove = None;
                                    *action = Some(FriendsAction::RemoveFriend(friend.id.clone()));
                                }
                                if ui.small_button("Cancel").clicked() {
                                    state.confirm_remove = None;
                                }
                            } else if ui
                                .add(
                                    Button::new(RichText::new("×").size(14.0).color(p.muted))
                                        .fill(p.panel)
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .corner_radius(8)
                                        .min_size(vec2(28.0, 30.0)),
                                )
                                .on_hover_text("Remove friend")
                                .clicked()
                            {
                                state.confirm_remove = Some(friend.id.clone());
                            }

                            // Invite to World
                            let invite_ready =
                                view.is_sharing && launcher::valid_username(mc_name);
                            let already_invited =
                                view.is_sharing && view.invited_peers.contains_key(&friend.id);
                            let invite_label = if already_invited {
                                "Invite again"
                            } else if view.is_sharing {
                                "Invite to World"
                            } else {
                                "Invite"
                            };
                            let invite_btn = if view.is_sharing {
                                primary_button(invite_label).min_size(vec2(0.0, 30.0))
                            } else {
                                Button::new(RichText::new(invite_label).color(p.muted))
                                    .fill(p.panel)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .corner_radius(8)
                                    .min_size(vec2(0.0, 30.0))
                            };
                            if ui
                                .add_enabled(invite_ready, invite_btn)
                                .on_disabled_hover_text(
                                    "Start hosting a world (Worlds tab) and make sure their MC username is set.",
                                )
                                .clicked()
                            {
                                *action = Some(FriendsAction::InviteToWorld(friend.id.clone()));
                            }

                            // Chat button
                            let chat_label = if unread > 0 {
                                format!("Chat ({unread})")
                            } else if is_chat_active {
                                "Chatting".to_owned()
                            } else {
                                "Chat".to_owned()
                            };
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(chat_label).color(if is_chat_active {
                                            p.accent_icon
                                        } else {
                                            p.text
                                        }),
                                    )
                                    .fill(p.panel)
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if is_chat_active {
                                            p.accent_icon
                                        } else {
                                            p.border
                                        },
                                    ))
                                    .corner_radius(8)
                                    .min_size(vec2(0.0, 30.0)),
                                )
                                .clicked()
                            {
                                *action = Some(FriendsAction::OpenChat(friend.id.clone()));
                            }
                        });
                    });

                    // Optional inline MC username editor for this friend
                    let mut clear_mc_edit = false;
                    if let Some((edit_id, buf)) = &mut state.editing_friend_mc
                        && edit_id == &friend.id
                    {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Minecraft username:")
                                    .size(12.0)
                                    .color(p.muted),
                            );
                            ui.add(
                                TextEdit::singleline(buf)
                                    .desired_width(150.0)
                                    .margin(Margin::symmetric(8, 4))
                                    .char_limit(16),
                            );
                            let valid = launcher::valid_username(buf.trim());
                            if ui
                                .add_enabled(valid, primary_button("Save").min_size(vec2(0.0, 26.0)))
                                .clicked()
                            {
                                let updated = buf.trim().to_owned();
                                clear_mc_edit = true;
                                *action = Some(FriendsAction::UpdateFriendMcName {
                                    peer: friend.id.clone(),
                                    mc_username: updated,
                                });
                            }
                        });
                    }
                    if clear_mc_edit {
                        state.editing_friend_mc = None;
                    }
                });
            ui.add_space(6.0);
        }
    });
}

fn show_right_column(
    ui: &mut Ui,
    view: &mut FriendsView<'_>,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    if let Some(peer) = view.chat_open.clone() {
        show_chat_panel(ui, view, &peer, p, action);
    } else {
        show_how_it_works_panel(ui, view, p, action);
    }
}

fn show_chat_panel(
    ui: &mut Ui,
    view: &mut FriendsView<'_>,
    peer: &str,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    let friend = view.friends.iter().find(|f| f.id == peer);
    let peer_name = friend
        .map(|f| f.name.as_str())
        .filter(|n| !n.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| truncate_id(peer));
    let presence = friend
        .map(|f| f.presence)
        .unwrap_or(friends::model::Presence::Offline);
    let dot_color = match presence {
        friends::model::Presence::InGame => p.online,
        friends::model::Presence::Online => p.accent_icon,
        friends::model::Presence::Offline => p.muted.gamma_multiply(0.55),
    };

    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            paint_avatar(ui, &peer_name, None, Some(dot_color), p, 30.0);
            ui.vertical(|ui| {
                ui.label(theme::semibold(&peer_name).size(15.5));
                ui.label(RichText::new(presence.label()).size(11.5).color(dot_color));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    *action = Some(FriendsAction::CloseChat);
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt(("friends_chat", peer))
            .max_height(280.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if view.messages.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(format!("Say hi to {peer_name}!"))
                                .color(p.muted)
                                .size(13.0),
                        );
                    });
                    ui.add_space(24.0);
                } else {
                    for message in view.messages {
                        let (align, fill, stroke_color) = if message.from_me {
                            (
                                Align::Max,
                                p.accent.gamma_multiply(0.32),
                                p.accent_icon.gamma_multiply(0.45),
                            )
                        } else {
                            (Align::Min, p.elevated, p.border)
                        };
                        ui.with_layout(Layout::top_down(align), |ui| {
                            Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0_f32, stroke_color))
                                .corner_radius(12.0)
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(&message.text).color(p.text));
                                    ui.label(
                                        RichText::new(friends::protocol::format_time(message.unix))
                                            .color(p.muted)
                                            .size(10.0),
                                    );
                                });
                        });
                        ui.add_space(4.0);
                    }
                }
            });

        let typing = view
            .typing_peers
            .get(peer)
            .is_some_and(|t| t.elapsed().as_secs() < 4);
        if typing {
            ui.label(
                RichText::new(format!("{peer_name} is typing…"))
                    .color(p.accent_icon)
                    .size(11.5),
            );
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }

        ui.separator();
        ui.horizontal(|ui| {
            let send_w = 72.0;
            let input_w = (ui.available_width() - send_w - ui.spacing().item_spacing.x).max(140.0);
            let response = ui.add(
                TextEdit::singleline(view.chat_input)
                    .hint_text(format!("Message {peer_name}…"))
                    .char_limit(1000)
                    .desired_width(input_w)
                    .margin(Margin::symmetric(10, 7)),
            );
            if response.changed() && !view.chat_input.trim().is_empty() {
                let typing_id = egui::Id::new("nebula_last_typing_sent").with(peer);
                let now = std::time::Instant::now();
                let should_send = ui.ctx().data(|d| {
                    d.get_temp::<std::time::Instant>(typing_id)
                        .is_none_or(|prev| now.duration_since(prev) >= Duration::from_secs(2))
                });
                if should_send {
                    ui.ctx().data_mut(|d| d.insert_temp(typing_id, now));
                    *action = Some(FriendsAction::SendTyping(peer.to_owned()));
                }
            }
            let send = ui
                .add_enabled(
                    !view.chat_input.trim().is_empty(),
                    primary_button("Send").min_size(vec2(send_w, 34.0)),
                )
                .clicked()
                || (response.lost_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)));
            if send && !view.chat_input.trim().is_empty() {
                let text = view.chat_input.trim().to_owned();
                view.chat_input.clear();
                *action = Some(FriendsAction::SendChat {
                    peer: peer.to_owned(),
                    text,
                });
            }
        });
    });
}

fn show_how_it_works_panel(
    ui: &mut Ui,
    view: &FriendsView<'_>,
    p: theme::Palette,
    action: &mut Option<FriendsAction>,
) {
    theme::glass_card(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading("How Friends & Co-op Work", 17.0));
            theme::badge_pill(ui, "SIMPLE GUIDE", p.accent_icon);
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Play Minecraft together directly — no Realms, servers, or port-forwarding.",
            )
            .size(12.5)
            .color(p.muted),
        );
        ui.add_space(10.0);

        for (num, title, desc) in [
            (
                "1",
                "Exchange Friend Codes",
                "Click Copy Friend Code and send it to a friend. Paste theirs in Add a Friend.",
            ),
            (
                "2",
                "Open a World to LAN",
                "Launch Minecraft, open any world, and press Esc → Open to LAN.",
            ),
            (
                "3",
                "1-Click Invite & Play",
                "Start hosting in Worlds (or turn on Auto-host), then click Invite next to your friend.",
            ),
        ] {
            Frame::new()
                .fill(p.elevated)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(11)
                .inner_margin(Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let (badge_rect, _) =
                            ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
                        ui.painter().circle_filled(
                            badge_rect.center(),
                            11.0,
                            p.accent.gamma_multiply(0.32),
                        );
                        ui.painter().circle_stroke(
                            badge_rect.center(),
                            11.0,
                            Stroke::new(1.0_f32, p.accent_icon),
                        );
                        ui.painter().text(
                            badge_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            num,
                            egui::FontId::new(12.0, egui::FontFamily::Name("bold".into())),
                            p.accent_icon,
                        );
                        ui.vertical(|ui| {
                            ui.label(theme::semibold(title).size(13.5));
                            ui.label(RichText::new(desc).size(12.0).color(p.muted));
                        });
                    });
                });
            ui.add_space(6.0);
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open Worlds →").clicked() {
                *action = Some(FriendsAction::OpenWorlds);
            }
            if view.live_invite_count > 0
                && ui
                    .add(primary_button(&format!(
                        "View Invites ({}) →",
                        view.live_invite_count
                    )))
                    .clicked()
            {
                *action = Some(FriendsAction::OpenInvites);
            }
        });
    });
}

fn paint_avatar(
    ui: &mut Ui,
    name: &str,
    skin_head: Option<&TextureHandle>,
    status_dot: Option<Color32>,
    p: theme::Palette,
    size: f32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let painter = ui.painter();
    if let Some(head) = skin_head {
        painter.add(RectShape::filled(rect, 8, Color32::WHITE).with_texture(
            head.id(),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        ));
        painter.rect_stroke(
            rect,
            8,
            Stroke::new(1.0_f32, p.border_glow),
            egui::StrokeKind::Inside,
        );
    } else {
        painter.rect_filled(rect, 8, p.accent.gamma_multiply(0.28));
        painter.rect_stroke(
            rect,
            8,
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );
        let initial = name
            .trim()
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::new(size * 0.44, egui::FontFamily::Name("bold".into())),
            p.accent_icon,
        );
    }
    if let Some(dot) = status_dot {
        let dot_pos = egui::pos2(rect.right() - 2.0, rect.bottom() - 2.0);
        painter.circle_filled(dot_pos, 5.2, p.panel);
        painter.circle_filled(dot_pos, 3.6, dot);
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn sample_friend() -> friends::model::Friend {
        friends::model::Friend {
            id: "b289dc9900112233445566778899aabbccddeeff00112233c52f2455".to_owned(),
            name: "dondai".to_owned(),
            mc_username: "dondai".to_owned(),
            presence: friends::model::Presence::Online,
            added_unix: 1_700_000_000,
        }
    }

    #[test]
    fn renders_simple_friend_card_guide_and_send_request() {
        let friend = sample_friend();
        let captured = Rc::new(RefCell::new(None));
        let cap = captured.clone();
        let mut fonts_ready = false;
        let mut state = FriendsPageState::default();
        let mut friend_name = String::new();
        let mut friend_add = "nebula-friend1:abc".to_owned();
        let mut friend_mc = String::new();
        let mut chat_open = None;
        let mut chat_input = String::new();
        let unread = HashMap::new();
        let invited = HashMap::new();
        let typing = HashMap::new();

        let mut harness = Harness::new_ui(move |ui| {
            if !fonts_ready {
                theme::install_fonts(ui.ctx());
                fonts_ready = true;
                ui.ctx().request_repaint();
                return;
            }
            ui.set_width(920.0);
            if let Some(a) = show(
                ui,
                &mut state,
                FriendsView {
                    friend_id: Some(
                        "b289dc9900112233445566778899aabbccddeeff00112233c52f2455".to_owned(),
                    ),
                    incoming: &[],
                    friends: std::slice::from_ref(&friend),
                    messages: &[],
                    unread_counts: &unread,
                    total_unread: 0,
                    skin_head: None,
                    default_display_name: "Dopeyt",
                    search: "",
                    is_sharing: false,
                    is_guest_connected: false,
                    world_session_summary: "No active world session",
                    detected_lan_port: None,
                    invited_peers: &invited,
                    typing_peers: &typing,
                    live_invite_count: 0,
                    busy: false,
                    friend_name: &mut friend_name,
                    friend_add: &mut friend_add,
                    friend_mc: &mut friend_mc,
                    chat_open: &mut chat_open,
                    chat_input: &mut chat_input,
                },
            ) {
                *cap.borrow_mut() = Some(a);
            }
        });
        harness.run_steps(2);
        assert!(
            harness
                .query_by_label_contains("Your Friend Card")
                .is_some()
        );
        assert!(
            harness
                .query_by_label_contains("How Friends & Co-op Work")
                .is_some()
        );
        assert!(harness.query_by_label("Join Invite").is_none());

        harness.get_by_label("Copy Friend Code").click();
        harness.run_steps(1);
        assert_eq!(
            *captured.borrow(),
            Some(FriendsAction::CopyFriendCode("Dopeyt".to_owned()))
        );

        harness.get_by_label("Send Request").click();
        harness.run_steps(1);
        assert_eq!(
            *captured.borrow(),
            Some(FriendsAction::AddFriend {
                code_or_id: "nebula-friend1:abc".to_owned(),
                own_name: "Dopeyt".to_owned(),
                mc_username: String::new(),
            })
        );
    }

    #[test]
    fn chat_panel_displays_friend_name_instead_of_raw_id() {
        let friend = sample_friend();
        let peer_id = friend.id.clone();
        let mut fonts_ready = false;
        let mut state = FriendsPageState::default();
        let mut friend_name = String::new();
        let mut friend_add = String::new();
        let mut friend_mc = String::new();
        let mut chat_open = Some(peer_id);
        let mut chat_input = String::new();
        let unread = HashMap::new();
        let invited = HashMap::new();
        let typing = HashMap::new();

        let mut harness = Harness::new_ui(move |ui| {
            if !fonts_ready {
                theme::install_fonts(ui.ctx());
                fonts_ready = true;
                ui.ctx().request_repaint();
                return;
            }
            ui.set_width(920.0);
            show(
                ui,
                &mut state,
                FriendsView {
                    friend_id: Some("selfid12345678901234567890".to_owned()),
                    incoming: &[],
                    friends: std::slice::from_ref(&friend),
                    messages: &[],
                    unread_counts: &unread,
                    total_unread: 0,
                    skin_head: None,
                    default_display_name: "Dopeyt",
                    search: "",
                    is_sharing: false,
                    is_guest_connected: false,
                    world_session_summary: "No active world session",
                    detected_lan_port: None,
                    invited_peers: &invited,
                    typing_peers: &typing,
                    live_invite_count: 0,
                    busy: false,
                    friend_name: &mut friend_name,
                    friend_add: &mut friend_add,
                    friend_mc: &mut friend_mc,
                    chat_open: &mut chat_open,
                    chat_input: &mut chat_input,
                },
            );
        });
        harness.run_steps(2);
        assert!(
            harness
                .query_by_label_contains("Say hi to dondai!")
                .is_some()
        );
        assert!(harness.query_by_label_contains("b289dc99").is_none());
    }
}
