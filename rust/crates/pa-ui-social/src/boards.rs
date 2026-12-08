//! Kiosk boards: the scuffle board, the meeting-room manager (list, create, link ready), and the routing of `actionReady` kinds that
//! open another area's panel (`timeClock`).
//!
//! Ports: OfficeScene.ts `openPetScores`,
//! `openMeetingRoomManageDialog`…`onMeetingRoomCreated`; ui.md §3.15 (UI-69, UI-70).
//!
//! The timing board (`raceRecords`/`raceSeason`) is pa-ui-panels' race module.
//!
//! Handles `petScores`, `actionReady` (`meetingManager`, `timeClock`),
//! `meetingRoomList`, `meetingRoomCreated`, `meetingRoomDeleted`. Sends `meetingRoomList` (no
//! payload), `meetingRoomCreate {col,row,ttlDays,password?}`, `meetingRoomDelete {slug}`.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use pa_client_core::egui::{self, Color32, Margin, RichText, Ui};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, ServerMsg};
use pa_client_core::{Endpoints, Panels};
use serde_json::{Value, json};

use crate::common::{self, DialogSlot, Primitives, ids, js_arr, js_num, js_str, num_to_string};

/// `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// The meeting-room expiry choices (label, days).
pub const TTL_CHOICES: &[(&str, u32)] = &[
    ("1 day", 1),
    ("7 days", 7),
    ("14 days", 14),
    ("30 days", 30),
    ("3 months", 90),
    ("6 months", 180),
];
/// `MIN_MEETING_ROOM_PASSWORD_LEN`.
pub const MIN_MEETING_PASSWORD: usize = 8;

/// The `meetingRoomCreate` payload; `password` only when non-empty.
pub fn create_payload(col: i64, row: i64, ttl_days: u32, password: &str) -> Value {
    let mut v = json!({ "col": col, "row": row, "ttlDays": ttl_days });
    if !password.is_empty() {
        v["password"] = json!(password);
    }
    v
}

/// One owned meeting room as listed.
#[derive(Debug, Clone)]
struct Room {
    slug: String,
    label: String,
    expiry: String,
    locked: bool,
    armed: bool,
    deleting: bool,
    copied_until: f64,
}

enum Meeting {
    /// `meetingRoomList` sent from this kiosk; waiting for the answer.
    Waiting {
        col: i64,
        row: i64,
    },
    Manage {
        col: i64,
        row: i64,
        rooms: Vec<Room>,
    },
    Create {
        col: i64,
        row: i64,
        ttl: u32,
        password: String,
        show: bool,
        error: Option<String>,
    },
    Ready {
        link: String,
        copied: Option<(String, Color32)>,
    },
}

/// What the boards module has open.
#[derive(Resource, Default)]
pub struct BoardsUi {
    scuffle: Option<Vec<(String, String, String)>>,
    meeting: Option<Meeting>,
}

pub struct BoardsPlugin;

impl Plugin for BoardsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BoardsUi>()
            .add_systems(Update, receive)
            .add_systems(EguiPrimaryContextPass, (draw_scuffle, draw_meeting));
    }
}

fn receive(
    mut rx: MessageReader<ServerMsg>,
    mut st: ResMut<BoardsUi>,
    mut out: ResMut<Outbox>,
    mut panels: ResMut<Panels>,
    mut slot: ResMut<DialogSlot>,
    mut prims: ResMut<Primitives>,
    endpoints: Option<Res<Endpoints>>,
) {
    for m in rx.read() {
        let b = &m.body;
        match m.ty.as_str() {
            "petScores" => {
                let rows = js_arr(b, "rows")
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        (
                            format!("{}.", i + 1),
                            js_str(r, "name"),
                            format!(
                                "{} : {}",
                                num_to_string(js_num(r, "wins")),
                                num_to_string(js_num(r, "losses"))
                            ),
                        )
                    })
                    .collect();
                st.scuffle = Some(rows);
                slot.0 = Some("scuffle");
            }
            "actionReady" => match js_str(b, "kind").as_str() {
                "meetingManager" => {
                    let (col, row) = (js_num(b, "col") as i64, js_num(b, "row") as i64);
                    st.meeting = Some(Meeting::Waiting { col, row });
                    out.send("meetingRoomList", Value::Null);
                }
                "timeClock" => panels.open(ids::TIME),
                _ => {}
            },
            "meetingRoomList" => {
                let Some(Meeting::Waiting { col, row }) = st.meeting else {
                    continue;
                };
                let rooms = js_arr(b, "rooms")
                    .iter()
                    .filter(|r| r.is_object())
                    .map(|r| {
                        let slug = js_str(r, "slug");
                        let label = js_str(r, "label");
                        let label = if label.is_empty() {
                            slug.chars().take(8).collect()
                        } else {
                            label
                        };
                        let expired = r.get("expired").and_then(Value::as_bool).unwrap_or(false);
                        Room {
                            expiry: if expired {
                                "expired".into()
                            } else {
                                format!("expires {}", common::local_date(js_num(r, "expiresAt")))
                            },
                            locked: r.get("hasPassword").and_then(Value::as_bool).unwrap_or(false),
                            slug,
                            label,
                            armed: false,
                            deleting: false,
                            copied_until: 0.0,
                        }
                    })
                    .collect();
                st.meeting = Some(Meeting::Manage { col, row, rooms });
                slot.0 = Some("meeting");
            }
            "meetingRoomDeleted" => {
                let slug = js_str(b, "slug");
                if let Some(Meeting::Manage { rooms, .. }) = &mut st.meeting {
                    if b.get("error").is_some_and(Value::is_string) {
                        if let Some(r) = rooms.iter_mut().find(|r| r.slug == slug) {
                            r.armed = false;
                            r.deleting = false;
                        }
                    } else {
                        rooms.retain(|r| r.slug != slug);
                    }
                }
            }
            "meetingRoomCreated" => {
                if let Some(e) = b.get("error").and_then(Value::as_str) {
                    prims.alert(format!("Could not create the meeting room: {e}."));
                    continue;
                }
                let slug = js_str(b, "slug");
                if slug.is_empty() {
                    continue;
                }
                let origin = endpoints.as_ref().map_or_else(String::new, |e| e.http.clone());
                st.meeting = Some(Meeting::Ready {
                    link: meet_link(&origin, &slug),
                    copied: None,
                });
                slot.0 = Some("meeting");
            }
            _ => {}
        }
    }
}

fn dim(ui: &mut Ui, text: &str) {
    common::note(ui, text, tok::DIM);
}

/// A `.pa-list-row` of cells: (text, colour, min width or flexible).
fn row(ui: &mut Ui, cells: &[(&str, Color32, Option<f32>)]) {
    kit::list_row(ui, false, |ui| {
        ui.horizontal(|ui| {
            let fixed: f32 = cells.iter().filter_map(|c| c.2).sum();
            let flex = (ui.available_width() - fixed - 8.0 * cells.len() as f32).max(30.0);
            for (text, color, w) in cells {
                let w = w.unwrap_or(flex);
                ui.allocate_ui(egui::vec2(w, 18.0), |ui| {
                    ui.set_width(w);
                    ui.add(egui::Label::new(RichText::new(*text).color(*color)).truncate());
                });
            }
        });
    });
}

fn draw_scuffle(mut contexts: EguiContexts, mut st: ResMut<BoardsUi>, mut slot: ResMut<DialogSlot>) -> Result {
    if st.scuffle.is_some() && slot.0 != Some("scuffle") {
        st.scuffle = None;
    }
    let Some(rows) = &st.scuffle else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    let o = common::pa_dialog(
        ctx,
        "scuffle",
        "Scuffle board",
        22.0 * tok::REM,
        |ui| {
            if rows.is_empty() {
                dim(ui, "No scuffles here yet.");
            }
            for (rank, name, score) in rows {
                row(
                    ui,
                    &[
                        (rank, tok::DIM, Some(1.6 * tok::REM)),
                        (name, tok::TEXT, None),
                        (score, tok::TEXT, Some(4.0 * tok::REM)),
                    ],
                );
            }
        },
        |_| {},
    );
    if o.cancelled {
        st.scuffle = None;
        slot.0 = None;
    }
    Ok(())
}

fn draw_meeting(
    mut contexts: EguiContexts,
    mut st: ResMut<BoardsUi>,
    mut slot: ResMut<DialogSlot>,
    mut out: ResMut<Outbox>,
    time: Res<Time<Real>>,
    endpoints: Option<Res<Endpoints>>,
) -> Result {
    let origin = endpoints.as_ref().map_or_else(String::new, |e| e.http.clone());
    let shown = matches!(
        st.meeting,
        Some(Meeting::Manage { .. } | Meeting::Create { .. } | Meeting::Ready { .. })
    );
    if shown && slot.0 != Some("meeting") {
        st.meeting = None;
    }
    let now = time.elapsed_secs_f64() * 1000.0;
    let ctx = contexts.ctx_mut()?;
    let mut next: Option<Option<Meeting>> = None;
    match &mut st.meeting {
        Some(Meeting::Manage { col, row, rooms }) => {
            let title = if rooms.is_empty() {
                "Your meeting rooms".to_owned()
            } else {
                format!("Your meeting rooms ({})", rooms.len())
            };
            let (col, row) = (*col, *row);
            let mut new_room = false;
            let o = common::pa_dialog(
                ctx,
                "meeting",
                &title,
                24.0 * tok::REM,
                |ui| {
                    if rooms.is_empty() {
                        common::note(ui, "You have no meeting rooms yet.", tok::MUTED);
                        return;
                    }
                    kit::pa_scroll(ui, "pa-meeting-rooms", 16.0 * tok::REM, [true, true], 0.0, false, |ui| {
                        for r in rooms.iter_mut() {
                            kit::list_row(ui, false, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(ui.available_width() - 11.0 * tok::REM);
                                        let lock = if r.locked { " \u{1F512}" } else { "" };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("{}{lock}", r.label)).color(tok::TEXT),
                                            )
                                            .truncate(),
                                        );
                                        ui.label(RichText::new(&r.expiry).size(12.0).color(tok::MUTED));
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let (label, tone) = if r.armed {
                                            ("Confirm?", Tone::Danger)
                                        } else {
                                            ("Delete", Tone::Plain)
                                        };
                                        if ui
                                            .add_enabled_ui(!r.deleting, |ui| kit::button(ui, label, tone))
                                            .inner
                                            .clicked()
                                        {
                                            if r.armed {
                                                r.deleting = true;
                                                out.send("meetingRoomDelete", json!({ "slug": r.slug }));
                                            } else {
                                                r.armed = true;
                                            }
                                        }
                                        let copy = if now < r.copied_until {
                                            "\u{2713} Copied"
                                        } else {
                                            "Copy link"
                                        };
                                        if kit::button(ui, copy, Tone::Plain).clicked() {
                                            ui.ctx().copy_text(meet_link(&origin, &r.slug));
                                            r.copied_until = now + 1500.0;
                                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(1600));
                                        }
                                    });
                                });
                            });
                        }
                    });
                },
                |ui| {
                    if kit::button(ui, "+ New room", Tone::Primary).clicked() {
                        new_room = true;
                    }
                },
            );
            if new_room {
                next = Some(Some(Meeting::Create {
                    col,
                    row,
                    ttl: 7,
                    password: String::new(),
                    show: false,
                    error: None,
                }));
            } else if o.cancelled {
                next = Some(None);
            }
        }
        Some(Meeting::Create {
            col,
            row,
            ttl,
            password,
            show,
            error,
        }) => {
            let mut create = false;
            let o = common::pa_dialog(
                ctx,
                "meeting",
                "Create a meeting room",
                24.0 * tok::REM,
                |ui| {
                    common::field_label(ui, "Expires after");
                    let current = TTL_CHOICES.iter().find(|c| c.1 == *ttl).map_or("7 days", |c| c.0);
                    egui::ComboBox::from_id_salt("meeting-ttl")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (label, days) in TTL_CHOICES {
                                ui.selectable_value(ttl, *days, *label);
                            }
                        });
                    ui.add_space(8.0);
                    common::field_label(ui, &format!("Password (optional, min {MIN_MEETING_PASSWORD} chars)"));
                    ui.horizontal(|ui| {
                        let r = ui.add(
                            egui::TextEdit::singleline(password)
                                .password(!*show)
                                .hint_text(RichText::new("leave empty for no password").color(tok::DIM))
                                .desired_width(ui.available_width() - 7.5 * tok::REM)
                                .background_color(tok::DEEP_INSET)
                                .margin(Margin::symmetric(8, 6)),
                        );
                        let cut = common::truncate_utf16(password, 128).len();
                        password.truncate(cut);
                        if r.changed() {
                            *error = None;
                        }
                        let (eye, tip) = if *show {
                            ("\u{1F648}", "Hide password")
                        } else {
                            ("\u{1F441}", "Show password")
                        };
                        if kit::button(ui, eye, if *show { Tone::Primary } else { Tone::Plain })
                            .on_hover_text(tip)
                            .clicked()
                        {
                            *show = !*show;
                        }
                        if kit::button(ui, "\u{1F3B2} Generate", Tone::Plain)
                            .on_hover_text("Generate a password")
                            .clicked()
                        {
                            *password = common::generate_password();
                            *error = None;
                            *show = true;
                        }
                    });
                    if let Some(e) = error {
                        common::note(ui, e, Color32::from_rgb(0xf1, 0xb0, 0xba));
                    }
                },
                |ui| {
                    if kit::button(ui, "Create", Tone::Primary).clicked() {
                        create = true;
                    }
                },
            );
            if create {
                if !password.is_empty() && password.chars().count() < MIN_MEETING_PASSWORD {
                    *error = Some(format!(
                        "Password must be at least {MIN_MEETING_PASSWORD} characters (or leave it empty)."
                    ));
                } else {
                    out.send("meetingRoomCreate", create_payload(*col, *row, *ttl, password));
                    next = Some(None);
                }
            } else if o.cancelled {
                next = Some(None);
            }
        }
        Some(Meeting::Ready { link, copied }) => {
            let mut copy = false;
            let shown = copied.clone();
            let o = common::pa_dialog(
                ctx,
                "meeting",
                "Meeting room ready",
                24.0 * tok::REM,
                |ui| {
                    common::field_label(ui, "Share this link");
                    let mut l = link.clone();
                    ui.add(
                        egui::TextEdit::singleline(&mut l)
                            .desired_width(f32::INFINITY)
                            .background_color(tok::DEEP_INSET),
                    );
                    if let Some((t, c)) = &shown {
                        common::note(ui, t, *c);
                    }
                },
                |ui| {
                    if kit::button(ui, "Copy link", Tone::Primary).clicked() {
                        ui.ctx().copy_text(link.clone());
                        copy = true;
                    }
                },
            );
            if copy {
                *copied = Some(("\u{2713} Copied to clipboard.".into(), tok::LIVE));
            }
            if o.cancelled {
                next = Some(None);
            }
        }
        _ => {}
    }
    if let Some(n) = next {
        if n.is_none() {
            slot.0 = None;
        }
        st.meeting = n;
    }
    Ok(())
}

/// `<server origin>/meet/<slug>` — the SERVER's origin (the TS used `location.origin`, which is
/// `app://` in the desktop build; ui.md §6.3 item 7).
pub fn meet_link(origin: &str, slug: &str) -> String {
    format!("{origin}/meet/{}", encode_uri_component(slug))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_payload_omits_empty_password() {
        assert_eq!(create_payload(1, 2, 7, ""), json!({"col": 1, "row": 2, "ttlDays": 7}));
        assert_eq!(create_payload(1, 2, 30, "secret12")["password"], "secret12");
        assert_eq!(encode_uri_component("a b/c"), "a%20b%2Fc");
    }
}
