//! The meeting-room kiosk dialogs (CONFERENCE-20..24, 31..34, UI-69) and the join confirmation
//! (CONFERENCE-01). Built on the kit's modal stack: one panel dialog at a time, the create dialog
//! REPLACES the list dialog.

use std::sync::{Arc, Mutex, MutexGuard};

use egui::{Color32, Context, TextEdit, Ui};
use pa_kit::dialogs::{
    self, DialogResult, HIDE_PASSWORD, Outcome, SHOW_PASSWORD, generate_password,
};
use pa_kit::tokens::*;
use pa_kit::{
    ButtonKind, KitIntent, ModalStack, PaDialog, PaDialogButton, RichText, TextField, btn,
    house_label, icon_btn, open_pa_dialog, user_text,
};
use pa_wire::{ClientMsg, Tile};
use serde_json::Value;

use crate::Intent;

/// Minimum password length the client checks (CONFERENCE-33; the server's own rule is 8..128).
pub const MIN_PASSWORD_LEN: usize = 8;
/// `ttlDays` choices of the create dialog (CONFERENCE-33), with their labels.
pub const TTL_CHOICES: [(u32, &str); 6] = [
    (1, "1 day"),
    (7, "7 days"),
    (14, "14 days"),
    (30, "30 days"),
    (90, "3 months"),
    (180, "6 months"),
];
/// The `✓ Copied` flash of a manage row, seconds.
pub const COPIED_FLASH_SEC: f64 = 1.5;

/// `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The share link `<origin>/meet/<encodeURIComponent(slug)>`, built from the SERVER origin
/// (HTTP-40, DEV-08), never from an `app://` origin (CONFERENCE-24).
pub fn share_link(server_origin: &str, slug: &str) -> String {
    format!(
        "{}/meet/{}",
        server_origin.trim_end_matches('/'),
        encode_uri_component(slug)
    )
}

/// The `ttlDays` a create dialog sends for the selected index: `Number(value) || 7`.
pub fn ttl_for(index: usize) -> u32 {
    TTL_CHOICES.get(index).map_or(7, |c| c.0)
}

/// One row of the manage dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct Room {
    /// Slug.
    pub slug: String,
    /// Label (empty -> the first 8 characters of the slug).
    pub label: String,
    /// Expiry, epoch ms.
    pub expires_at: f64,
    /// Password protected.
    pub has_password: bool,
    /// Expired.
    pub expired: bool,
    /// The Delete button was pressed once (`Confirm?`).
    pub armed: bool,
    /// The delete request is in flight (button disabled).
    pub in_flight: bool,
    /// egui time (s) of the last Copy press, for the flash.
    pub copied_at: Option<f64>,
}

impl Room {
    fn from_json(r: &Value) -> Room {
        let slug = r
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        Room {
            label: r
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            expires_at: r.get("expiresAt").and_then(Value::as_f64).unwrap_or(0.0),
            has_password: r.get("hasPassword").is_some_and(pa_shared::js::truthy),
            expired: r.get("expired").is_some_and(pa_shared::js::truthy),
            slug,
            armed: false,
            in_flight: false,
            copied_at: None,
        }
    }

    /// The row's first line: the label (else 8 characters of the slug) and ` 🔒`.
    pub fn title(&self) -> String {
        let base: String = if self.label.is_empty() {
            self.slug.chars().take(8).collect()
        } else {
            self.label.clone()
        };
        if self.has_password {
            format!("{base} 🔒")
        } else {
            base
        }
    }

    /// The second line: `expired` or `expires <date>`.
    pub fn expiry_text(&self) -> String {
        if self.expired {
            "expired".to_owned()
        } else {
            format!("expires {}", local_date(self.expires_at))
        }
    }
}

/// The viewer's local short date (`toLocaleDateString`, as `YYYY-MM-DD`; DEV-CALL-1: the
/// browser's locale pattern has no native equivalent here, an unambiguous one replaces it).
pub fn local_date(epoch_ms: f64) -> String {
    jiff::Timestamp::from_millisecond(epoch_ms as i64)
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Default)]
struct CreateForm {
    ttl: usize,
    password: String,
    shown: bool,
    error: String,
}

#[derive(Default)]
struct Link {
    link: String,
    feedback: Feedback,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Feedback {
    #[default]
    None,
    Copied,
    Failed,
}

#[derive(Default)]
struct Shared {
    events: Vec<Intent>,
    open_create: bool,
    rooms: Vec<Room>,
    form: CreateForm,
    link: Link,
    origin: String,
    kiosk: Option<Tile>,
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Meeting kiosk dialogs (list/manage, create with TTL and password, result, delete arming).
pub struct MeetingDialogs {
    /// Kiosk anchor remembered between arrival and the list reply (CONFERENCE-31).
    pub kiosk: Option<Tile>,
    stack: ModalStack,
    shared: Arc<Mutex<Shared>>,
    confirms: Vec<(Outcome, Tile, String)>,
    /// Ask for a repaint after this many ms (the `✓ Copied` flash).
    pending_open: Vec<Open>,
}

enum Open {
    List(usize),
    Alert(String),
    Link(String),
}

impl Default for MeetingDialogs {
    fn default() -> Self {
        MeetingDialogs {
            kiosk: None,
            stack: ModalStack::default(),
            shared: Arc::new(Mutex::new(Shared::default())),
            confirms: Vec::new(),
            pending_open: Vec::new(),
        }
    }
}

impl std::fmt::Debug for MeetingDialogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeetingDialogs")
            .field("kiosk", &self.kiosk)
            .field("open", &self.stack.len())
            .finish()
    }
}

impl MeetingDialogs {
    /// Whether any dialog is up (the world then gets no keyboard).
    pub fn is_open(&self) -> bool {
        self.stack.is_open() || !self.pending_open.is_empty()
    }

    /// `Join the conference “<label>”?` with confirm label `Join` (CONFERENCE-01).
    pub fn ask_join(&mut self, at: Tile, label: &str) {
        let outcome = dialogs::outcome();
        let label = crate::state::conference_label(label, at.col, at.row);
        self.stack.push(dialogs::confirm(
            "Join the conference",
            &format!("Join the conference “{label}”?"),
            "Join",
            false,
            outcome.clone(),
        ));
        self.confirms.push((outcome, at, label));
    }

    /// The kiosk list answer. Consumes the remembered kiosk; with none the reply is stale and
    /// dropped (CONFERENCE-31).
    pub fn on_list(&mut self, v: &Value) {
        let Some(kiosk) = self.kiosk.take() else {
            return;
        };
        let rooms: Vec<Room> = v
            .get("rooms")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(Room::from_json).collect())
            .unwrap_or_default();
        let n = rooms.len();
        {
            let mut s = lock(&self.shared);
            s.rooms = rooms;
            s.kiosk = Some(kiosk);
        }
        self.pending_open.push(Open::List(n));
    }

    /// `meetingRoomCreated`: an alert on `error`, the link dialog on a slug, else ignored.
    pub fn on_created(&mut self, v: &Value) {
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            self.pending_open.push(Open::Alert(format!(
                "Could not create the meeting room: {e}."
            )));
            return;
        }
        let slug = v.get("slug").and_then(Value::as_str).unwrap_or("");
        if slug.is_empty() {
            return;
        }
        self.pending_open.push(Open::Link(slug.to_owned()));
    }

    /// `meetingRoomDeleted`: drops the row, or resets its armed state on error; a row that is no
    /// longer on screen is a no-op (CONFERENCE-32).
    pub fn on_deleted(&mut self, v: &Value) {
        let Some(slug) = v
            .get("slug")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let mut s = lock(&self.shared);
        let Some(i) = s.rooms.iter().position(|r| r.slug == slug) else {
            return;
        };
        if v.get("error").is_some_and(|e| e.is_string()) {
            s.rooms[i].armed = false;
            s.rooms[i].in_flight = false;
        } else {
            s.rooms.remove(i);
        }
    }

    /// The clipboard refused the link of the result dialog (the app calls this when its copy fails).
    pub fn copy_failed(&mut self) {
        lock(&self.shared).link.feedback = Feedback::Failed;
    }

    /// The rows of the manage dialog as they stand (for tests and the app).
    pub fn rooms(&self) -> Vec<Room> {
        lock(&self.shared).rooms.clone()
    }

    fn open_list(&mut self, n: usize) {
        let shared = self.shared.clone();
        let title = if n > 0 {
            format!("Your meeting rooms ({n})")
        } else {
            "Your meeting rooms".to_owned()
        };
        let body_shared = shared.clone();
        let mut dlg = PaDialog::new(title, move |ui, out| list_body(ui, &body_shared, out));
        let on = shared.clone();
        dlg.buttons.push(PaDialogButton::new(
            "+ New room",
            Some(ButtonKind::Primary),
            move |_| {
                lock(&on).open_create = true;
                false
            },
        ));
        open_pa_dialog(&mut self.stack, dlg);
    }

    fn open_create(&mut self) {
        {
            let mut s = lock(&self.shared);
            s.form = CreateForm {
                ttl: 1,
                ..CreateForm::default()
            };
        }
        let shared = self.shared.clone();
        let body = shared.clone();
        let mut dlg = PaDialog::new("Create a meeting room", move |ui, _| create_body(ui, &body));
        let on = shared.clone();
        dlg.buttons.push(PaDialogButton::new(
            "Create",
            Some(ButtonKind::Primary),
            move |_| {
                let mut s = lock(&on);
                let pw = s.form.password.clone();
                if !pw.is_empty() && pa_shared::js::utf16_len(&pw) < MIN_PASSWORD_LEN {
                    s.form.error = format!(
                        "Password must be at least {MIN_PASSWORD_LEN} characters (or leave it empty)."
                    );
                    return false;
                }
                let Some(at) = s.kiosk else { return true };
                let ttl = ttl_for(s.form.ttl);
                s.events.push(Intent::Send(ClientMsg::MeetingRoomCreate {
                    at,
                    ttl_days: Some(ttl),
                    password: (!pw.is_empty()).then_some(pw),
                }));
                true
            },
        ));
        open_pa_dialog(&mut self.stack, dlg);
    }

    fn open_link(&mut self, slug: &str) {
        let link = share_link(&lock(&self.shared).origin, slug);
        lock(&self.shared).link = Link {
            link: link.clone(),
            feedback: Feedback::None,
        };
        let body = self.shared.clone();
        let mut dlg = PaDialog::new("Meeting room ready", move |ui, _| link_body(ui, &body));
        let on = self.shared.clone();
        dlg.buttons.push(PaDialogButton::new(
            "Copy link",
            Some(ButtonKind::Primary),
            move |_| {
                let mut s = lock(&on);
                let link = s.link.link.clone();
                s.events.push(Intent::Kit(KitIntent::Copy(link)));
                s.link.feedback = Feedback::Copied;
                false // keep the dialog open
            },
        ));
        open_pa_dialog(&mut self.stack, dlg);
    }

    /// Draws; returns what the dialogs ask for.
    pub fn show(&mut self, ctx: &Context, server_origin: &str) -> Vec<Intent> {
        lock(&self.shared).origin = server_origin.to_owned();
        for o in std::mem::take(&mut self.pending_open) {
            match o {
                Open::List(n) => self.open_list(n),
                Open::Alert(msg) => {
                    self.stack
                        .push(dialogs::alert("Meeting room", &msg, dialogs::outcome()));
                }
                Open::Link(slug) => self.open_link(&slug),
            }
        }
        let mut kit = Vec::new();
        self.stack.show(ctx, &mut kit);
        if std::mem::take(&mut lock(&self.shared).open_create) {
            self.open_create();
            ctx.request_repaint();
        }
        let mut out: Vec<Intent> = kit.into_iter().map(Intent::Kit).collect();
        out.append(&mut lock(&self.shared).events);
        let mut i = 0;
        while i < self.confirms.len() {
            let res = self.confirms[i]
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            match res {
                Some(r) => {
                    let (_, at, label) = self.confirms.remove(i);
                    if matches!(r, DialogResult::Ok(_)) {
                        out.push(Intent::JoinConfirmed { at, label });
                    }
                }
                None => i += 1,
            }
        }
        // The `✓ Copied` flash needs a repaint when it ends.
        if lock(&self.shared)
            .rooms
            .iter()
            .any(|r| r.copied_at.is_some())
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        out
    }
}

fn list_body(ui: &mut Ui, shared: &Arc<Mutex<Shared>>, out: &mut Vec<KitIntent>) {
    let now = ui.input(|i| i.time);
    let mut s = lock(shared);
    if s.rooms.is_empty() {
        house_label(ui, "You have no meeting rooms yet.", 18.0, MUTED);
        ui.add_space(0.8 * REM);
        return;
    }
    let origin = s.origin.clone();
    let mut requests: Vec<Intent> = Vec::new();
    egui::ScrollArea::vertical()
        .max_height(16.0 * REM)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for r in &mut s.rooms {
                if r.copied_at.is_some_and(|t| now - t >= COPIED_FLASH_SEC) {
                    r.copied_at = None;
                }
                egui::Frame::new()
                    .fill(INSET)
                    .corner_radius(0.4 * REM)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_max_width(ui.available_width() - 11.0 * REM);
                                user_text(ui, &RichText::plain(r.title()), out);
                                house_label(ui, &r.expiry_text(), 16.0, MUTED);
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Right to left: Delete first.
                                    let (label, kind) = if r.armed {
                                        ("Confirm?", ButtonKind::Danger)
                                    } else {
                                        ("Delete", ButtonKind::Normal)
                                    };
                                    let del = ui.add_enabled_ui(!r.in_flight, |ui| {
                                        btn(ui, label, kind, false)
                                    });
                                    if del.inner.clicked() {
                                        if !r.armed {
                                            r.armed = true;
                                        } else {
                                            r.in_flight = true;
                                            requests.push(Intent::Send(
                                                ClientMsg::MeetingRoomDelete(r.slug.clone()),
                                            ));
                                        }
                                    }
                                    let copy_label = if r.copied_at.is_some() {
                                        "✓ Copied"
                                    } else {
                                        "Copy link"
                                    };
                                    if btn(ui, copy_label, ButtonKind::Normal, false).clicked() {
                                        r.copied_at = Some(now);
                                        requests.push(Intent::Kit(KitIntent::Copy(share_link(
                                            &origin, &r.slug,
                                        ))));
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(0.5 * REM);
            }
        });
    s.events.extend(requests);
}

fn create_body(ui: &mut Ui, shared: &Arc<Mutex<Shared>>) {
    let mut s = lock(shared);
    let f = &mut s.form;
    let ttl_lbl = house_label(ui, "Expires after", 17.0, MUTED);
    let combo = egui::ComboBox::from_id_salt("pa-call/ttl")
        .selected_text(TTL_CHOICES[f.ttl.min(TTL_CHOICES.len() - 1)].1)
        .width(ui.available_width() - 8.0)
        .show_ui(ui, |ui| {
            for (i, (_, label)) in TTL_CHOICES.iter().enumerate() {
                ui.selectable_value(&mut f.ttl, i, *label);
            }
        });
    combo.response.labelled_by(ttl_lbl.id);
    ui.add_space(0.6 * REM);
    let label = format!("Password (optional, min {MIN_PASSWORD_LEN} chars)");
    let lbl = house_label(ui, &label, 17.0, MUTED);
    ui.horizontal(|ui| {
        let field = TextField {
            placeholder: "leave empty for no password".to_owned(),
            max_utf16: Some(128),
            password: !f.shown,
            label: label.clone(),
        };
        let w = ui.available_width() - 2.0 * 60.0 - 130.0;
        let (resp, _) = field.show_with(
            ui,
            &mut f.password,
            pa_kit::FieldLayout {
                id: None,
                width: Some(w.max(80.0)),
            },
        );
        resp.clone().labelled_by(lbl.id);
        if resp.changed() {
            f.error.clear();
        }
        let (glyph, name) = if f.shown {
            ("🙈", HIDE_PASSWORD)
        } else {
            ("👁\u{FE0F}", SHOW_PASSWORD)
        };
        if icon_btn(ui, glyph, name, f.shown).clicked() {
            f.shown = !f.shown;
        }
        if btn(ui, "🎲 Generate", ButtonKind::Normal, false).clicked() {
            f.password = generate_password();
            f.error.clear();
            f.shown = true; // just generated it: masked would be pointless
        }
    });
    ui.allocate_ui(egui::vec2(ui.available_width(), 1.1 * REM), |ui| {
        if !f.error.is_empty() {
            let e = f.error.clone();
            house_label(ui, &e, 17.0, Color32::from_rgb(0xf1, 0xb0, 0xba));
        }
    });
}

fn link_body(ui: &mut Ui, shared: &Arc<Mutex<Shared>>) {
    let s = lock(shared);
    let lbl = house_label(ui, "Share this link", 17.0, MUTED);
    let mut shown = s.link.link.clone();
    let r = ui.add(TextEdit::singleline(&mut shown).desired_width(f32::INFINITY));
    r.labelled_by(lbl.id);
    let (text, color) = match s.link.feedback {
        Feedback::None => ("", MUTED),
        Feedback::Copied => ("✓ Copied to clipboard.", LIVE),
        Feedback::Failed => (
            "Could not copy automatically — the text above is selected, copy it manually.",
            Color32::from_rgb(0xf0, 0xa6, 0xa2),
        ),
    };
    ui.allocate_ui(egui::vec2(ui.available_width(), 1.1 * REM), |ui| {
        if !text.is_empty() {
            pa_kit::house_paragraph(ui, text, 17.0, color);
        }
    });
}
