//! The Mumble panel (MUMBLE-01, 02, 17, 18, 20, 21, 23, 24, 35, 36, 41-45, 48-51, 54, 58, 59).

use std::collections::{BTreeMap, BTreeSet};

use egui::{
    Align, Color32, Layout, Pos2, Rect, Response, Role, ScrollArea, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, vec2,
};
use pa_audio::Devices;
use pa_kit::{
    Dock, KitIntent, MUMBLE_DOCK, RichText, SelectLook, TextField, UserTextOpts, compact_btn,
    house_label, mini_btn, seg_sized, tokens::*, user_text_ext,
};
use pa_mumble::model::locale_compare;
use pa_mumble::service::VoiceState;
use pa_mumble::{PrefStore, Roster, Settings, User};

use crate::Intent;
use crate::activity::{ActivityLog, format_hhmm};
use crate::channel_menu::{self, MenuEntry};
use crate::settings_form::SettingsDraft;
use crate::widgets::{
    RowMetrics, device_picker, form_row, level_meter, slider_row, switch, to_fixed,
};

/// MUMBLE-01: voice exists only where an Opus encoder and decoder exist (pa-audio always builds
/// them; `false` means no panel, no toolbar button, no network activity).
pub fn available(opus_encoder_and_decoder: bool) -> bool {
    opus_encoder_and_decoder
}

/// The header's status line (MUMBLE-45, mumble.md 6.29): the error while not connected, else
/// `Connected — <host>`, `Connecting…`, `Off` (a host is set), `Not configured — open ⚙`.
pub fn status_line(s: &VoiceState) -> String {
    if let Some(e) = s.error.as_deref().filter(|e| !e.is_empty() && !s.connected) {
        e.to_owned()
    } else if s.connected {
        format!("Connected — {}", s.host)
    } else if s.connecting {
        "Connecting…".to_owned()
    } else if !s.host.is_empty() {
        "Off".to_owned()
    } else {
        "Not configured — open ⚙".to_owned()
    }
}

/// The boost readout and its tooltip (MUMBLE-54): `off` at 0, else `<g.toFixed(g<10 ? 1 : 0)>x`
/// with `±<20·log10 g, 1 dp> dB`.
pub fn boost_readout(g: f64) -> (String, String) {
    if g <= 0.0 {
        return ("off".to_owned(), String::new());
    }
    let text = format!("{}x", to_fixed(g, usize::from(g < 10.0)));
    let db = 20.0 * g.log10();
    let sign = if db < 0.0 { '-' } else { '+' };
    (text, format!("{sign}{} dB", to_fixed(db.abs(), 1)))
}

/// A server the account's server suggests (`GET /mumble/config`, MUMBLE-49).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Host.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Channel, if one is named.
    pub channel: Option<String>,
}

/// The two views of the panel's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// The channel tree and the controls.
    #[default]
    Channels,
    /// The activity log.
    Activity,
}

/// Docked-window persistence (MUMBLE-51): open flag and width, `pa-mb-win-open` / `pa-mb-win-w`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DockPrefs {
    /// The window is open.
    pub open: bool,
    /// Its desired width, px, if one was stored.
    pub width: Option<f32>,
    /// A change the owner has not been told to save yet (a drag in progress).
    unsaved: bool,
}

impl DockPrefs {
    /// Reads the stored flag and width.
    pub fn load(store: &dyn PrefStore) -> Self {
        let width = store
            .get("pa-mb-win-w")
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|w| w.is_finite() && *w > 0.0);
        Self {
            open: store.get("pa-mb-win-open").as_deref() == Some("1"),
            width,
            unsaved: false,
        }
    }

    /// Prefs with these values and nothing to save.
    pub fn new(open: bool, width: Option<f32>) -> Self {
        Self {
            open,
            width,
            unsaved: false,
        }
    }

    /// Writes both.
    pub fn save(&self, store: &dyn PrefStore) {
        store.set("pa-mb-win-open", if self.open { "1" } else { "0" });
        if let Some(w) = self.width {
            store.set(
                "pa-mb-win-w",
                &pa_mumble::prefs::js_format(f64::from(w.round())),
            );
        }
    }

    /// The right dock's desired width for these prefs (`None` = closed).
    pub fn right(&self) -> Option<f32> {
        self.open
            .then(|| self.width.unwrap_or(MUMBLE_DOCK.default_rem * REM))
    }

    /// Takes the open flag and the width back from a dock after a frame; true when the owner
    /// should [`save`](Self::save): something changed, and no grip is being dragged any more.
    ///
    /// A drag changes the width on every frame it moves and on none after it, so "changed in
    /// this frame and not dragging" was never true for one: the change is remembered until the
    /// grip is let go. Without that a resized window was only saved by accident, when the
    /// window was next closed with its button, and a quit lost it.
    pub fn update_from(&mut self, dock: &Dock) -> bool {
        let (open, width) = (dock.right.is_some(), dock.right.or(self.width));
        if open != self.open || width != self.width {
            self.open = open;
            self.width = width;
            self.unsaved = true;
        }
        if self.unsaved && !dock.dragging {
            self.unsaved = false;
            return true;
        }
        false
    }
}

/// What the Mumble panel draws.
pub struct MumbleView<'a> {
    /// The voice state.
    pub state: &'a VoiceState,
    /// The roster.
    pub roster: &'a Roster,
    /// The activity log.
    pub log: &'a ActivityLog,
    /// The stored settings (for the form).
    pub settings: &'a Settings,
    /// Local per-user volumes by display name, 0..2.
    pub user_volumes: &'a BTreeMap<String, f32>,
    /// Local mutes by display name.
    pub muted: &'a BTreeSet<String>,
    /// Devices.
    pub devices: &'a Devices,
    /// The chosen input id (what was picked, `""` = default).
    pub chosen_input: &'a str,
    /// The chosen output id.
    pub chosen_output: &'a str,
    /// The input level 0..1.
    pub level: f32,
    /// The platform has a secret store; without it a warning shows in the form.
    pub keychain_available: bool,
    /// A server password is stored.
    pub password_stored: bool,
    /// An identity passphrase is stored.
    pub passphrase_stored: bool,
    /// The server's suggested Mumble address.
    pub suggestion: Option<&'a Suggestion>,
    /// Local time zone offset, minutes east of UTC, for the log's times.
    pub utc_offset_min: i32,
}

/// The panel's own state.
#[derive(Debug, Clone)]
pub struct MumblePanelState {
    /// The body's tab.
    pub tab: Tab,
    /// The settings view is showing.
    pub settings_open: bool,
    /// The form.
    pub draft: SettingsDraft,
    /// The channel whose menu is open.
    pub menu: Option<u32>,
    /// The window is in its `.pa-compact` state (below 21 rem): the host sets it every frame from
    /// the dock, and the panel then spends less on padding and gaps, never on type size.
    pub compact: bool,
    menu_anchor: Rect,
    /// The panel's own rectangle (`#pa-mb`), which a row menu is placed inside.
    container: Rect,
    seen_seq: u64,
    watching: bool,
    settings_scroll: Option<f32>,
}

impl Default for MumblePanelState {
    fn default() -> Self {
        Self {
            tab: Tab::Channels,
            settings_open: false,
            draft: SettingsDraft::default(),
            menu: None,
            compact: false,
            menu_anchor: Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)),
            container: Rect::EVERYTHING,
            seen_seq: 0,
            watching: false,
            settings_scroll: None,
        }
    }
}

impl MumblePanelState {
    /// The identity picker's answer.
    pub fn set_identity_path(&mut self, path: Option<String>) {
        if path.is_some() {
            self.draft.cert_path = path;
        }
    }

    /// Scrolls the settings form to `px` from its top on the next frame (it clamps to the end).
    pub fn scroll_settings_to(&mut self, px: f32) {
        self.settings_scroll = Some(px);
    }

    /// Opens the row menu of a channel, as its `⋯` does.
    pub fn open_menu(&mut self, channel: u32) {
        self.menu = Some(channel);
    }

    /// The panel stops being drawn (the window closed): the intents that release what it asked for.
    pub fn hidden(&mut self) -> Vec<Intent> {
        self.menu = None;
        if std::mem::take(&mut self.watching) {
            vec![Intent::WatchLevel(false)]
        } else {
            Vec::new()
        }
    }
}

/// The Mumble panel.
pub struct MumblePanel;

impl MumblePanel {
    /// Draws the panel body (header, tabs, controls, tree or log, or the settings form).
    pub fn show(ui: &mut Ui, view: &MumbleView, st: &mut MumblePanelState) -> Vec<Intent> {
        let mut out = Vec::new();
        let mut kit = Vec::new();
        let connected = view.state.connected;
        st.container = ui.max_rect();

        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        header(ui, view, st, &mut out, &mut kit);
        if st.settings_open {
            ui.add_space(13.0);
            settings_view(ui, view, st, &mut out);
        } else {
            main_view(ui, view, st, &mut out, &mut kit);
        }

        let want = connected && !st.settings_open;
        if want != st.watching {
            st.watching = want;
            out.push(Intent::WatchLevel(want));
        }
        out.extend(kit.into_iter().map(Intent::Kit));
        out
    }
}

fn plain(ui: &mut Ui, text: &str, size: f32, color: Color32, wrap: bool) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            color,
            wrap,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// One line of text somebody else wrote (a status, a channel, a name) in a row of fixed height:
/// the line box is the type size whatever fonts the text pulls in, so a gear or an emoji in it
/// cannot push it out of its row.
pub(crate) fn line(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            line_height: size.round(),
            color,
            wrap: false,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// A child confined to `rect`, laid out left to right and centred. The original's rows are flex
/// boxes with exact paddings (`#pa-mb` in `MumbleUI.ts`), and placing by rectangle is how those
/// numbers survive: every size below is that stylesheet's, at 1 rem = 20 px.
fn at(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, rect: Rect) -> Ui {
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.set_clip_rect(rect.intersect(ui.clip_rect()));
    c.spacing_mut().item_spacing = vec2(0.0, 0.0);
    c
}

/// `.off{opacity:.4;pointer-events:none}`: what a dead connection does to its controls.
fn dim_unless(ui: &mut Ui, live: bool) {
    if !live {
        ui.visuals_mut().disabled_alpha = 0.4;
        ui.disable();
    }
}

/// `#pa-mb-master`: the deep-inset card with the status dot, the name, the status line under it,
/// the settings button and the toggle.
fn header(
    ui: &mut Ui,
    view: &MumbleView,
    st: &mut MumblePanelState,
    out: &mut Vec<Intent>,
    _kit: &mut Vec<KitIntent>,
) {
    let s = view.state;
    // padding 0.7 by 0.8 rem and 0.75 rem of gap; 0.5 by 0.55 and 0.5 in a compact column.
    let (pad, gap) = if st.compact {
        (vec2(11.0, 10.0), 10.0)
    } else {
        (vec2(16.0, 14.0), 15.0)
    };
    let w = ui.available_width();
    let h = 40.0 + 2.0 * (pad.y + BORDER_WIDTH);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect(
        rect,
        0.5 * REM,
        DEEP_INSET,
        Stroke::new(BORDER_WIDTH, BORDER),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(pad + vec2(BORDER_WIDTH, BORDER_WIDTH));

    let track = Rect::from_min_size(
        Pos2::new(inner.right() - 72.0, inner.center().y - 19.5),
        vec2(72.0, 39.0),
    );
    let mut c = at(ui, "pa-voice-ui/track", track);
    if switch(&mut c, s.enabled, "Mumble voice").clicked() {
        out.push(Intent::Enable(!s.enabled));
    }
    let cfg = Rect::from_min_size(
        Pos2::new(track.left() - gap - 42.0, inner.center().y - 18.0),
        vec2(42.0, 36.0),
    );
    let mut c = at(ui, "pa-voice-ui/cfg", cfg);
    let r = mini_btn(&mut c, "⚙", "Mumble settings", st.settings_open)
        .on_hover_text("Server, identity and connection settings");
    if r.clicked() {
        st.settings_open = !st.settings_open;
        if st.settings_open {
            st.draft = SettingsDraft::from_settings(view.settings);
        }
    }

    let title = Rect::from_min_max(inner.min, Pos2::new(cfg.left() - gap, inner.top() + 20.0));
    let dot = Pos2::new(title.left() + 5.0, title.center().y);
    if s.connected {
        ui.painter()
            .circle_filled(dot, 8.0, LIVE_DARK.gamma_multiply(0.3));
        ui.painter().circle_filled(dot, 5.0, LIVE_DARK);
    } else {
        ui.painter()
            .circle_filled(dot, 5.0, Color32::from_rgb(0x52, 0x55, 0x56));
    }
    let mut c = at(ui, "pa-voice-ui/title", title);
    c.add_space(10.0 + 0.45 * REM);
    house_label(&mut c, "Mumble", REM, TEXT);
    let hint = Rect::from_min_max(
        Pos2::new(inner.left(), inner.top() + 24.0),
        Pos2::new(cfg.left() - gap, inner.bottom()),
    );
    let bad = s.error.as_deref().is_some_and(|e| !e.is_empty()) && !s.connected;
    let mut c = at(ui, "pa-voice-ui/hint", hint);
    // The status is the server's text when it is an error: user text.
    let status = status_line(s);
    line(
        &mut c,
        &status,
        0.78 * REM,
        if bad {
            Color32::from_rgb(0xe0, 0x88, 0x94)
        } else {
            DIM
        },
    )
    .on_hover_text(status.as_str());
}

fn main_view(
    ui: &mut Ui,
    view: &MumbleView,
    st: &mut MumblePanelState,
    out: &mut Vec<Intent>,
    kit: &mut Vec<KitIntent>,
) {
    let s = view.state;
    let connected = s.connected;
    let compact = st.compact;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

    // `#pa-mb-sub`: everything that needs the connection, the noise filter included.
    ui.add_space(if compact { 10.0 } else { 13.0 });
    ui.scope(|ui| {
        dim_unless(ui, connected);
        controls_block(ui, view, out, compact);
        ui.add_space(12.0);
        let mut noise = s.noise_filter;
        if check_row(ui, &mut noise, "Noise filter").changed() {
            out.push(Intent::NoiseFilter(noise));
        }
    });

    // The unseen counter: the newest seq below what was seen means a new sync, which restarts it.
    let newest = view.log.newest_seq();
    if newest < st.seen_seq {
        st.seen_seq = 0;
    }
    if st.tab == Tab::Activity {
        st.seen_seq = newest;
    }
    let unseen = view.log.unseen(st.seen_seq);
    let activity_label = if unseen > 0 {
        format!("Activity ({unseen})")
    } else {
        "Activity".to_owned()
    };
    let idx = usize::from(st.tab == Tab::Activity);
    // `#pa-mb-tabs`: the segmented strip, a little tighter than a form's.
    ui.add_space(if compact { 10.0 } else { 14.0 });
    let (font, seg_h) = if compact {
        (0.82 * REM, 28.0)
    } else {
        (0.88 * REM, 31.0)
    };
    let new: &[usize] = if unseen > 0 { &[1] } else { &[] };
    if let Some(i) = seg_sized(ui, &["Channels", &activity_label], idx, font, seg_h, new) {
        st.tab = if i == 0 { Tab::Channels } else { Tab::Activity };
        st.menu = None;
    }
    ui.add_space(if compact { 6.0 } else { 8.0 });

    // The well takes what the alerts row and the note below it do not need (`flex:1 1 auto;
    // min-height:7rem`).
    let note = s.notice.as_deref().map(|n| match s.notice_hint.as_deref() {
        Some(h) if !h.is_empty() => format!("{n} — {h}."),
        _ => n.to_owned(),
    });
    // `#pa-mb-note`: 0.78 rem on a 1.45 line, `margin-top:0.4rem`; it takes as many lines as it needs.
    let note_h = note.as_deref().map_or(0.0, |n| {
        let host = pa_kit::TextHost::of(ui.ctx());
        let layout = host.layout(
            ui.ctx(),
            &RichText::plain(n),
            NOTE_SIZE,
            NOTE_LINE,
            NOTE_COLOR,
            Some(ui.available_width().max(1.0)),
            pa_text::Align::Start,
        );
        8.0 + layout.size().1.ceil()
    });
    let below = 12.0 + 25.0 + note_h;
    let well_h = (ui.available_height() - below).max(7.0 * REM);
    let (well_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), well_h), Sense::hover());
    ui.scope(|ui| {
        // The tree is a live picture of a server we no longer talk to; the log is a record.
        dim_unless(ui, connected || st.tab == Tab::Activity);
        pa_kit::well(ui, well_rect);
        // The padding is part of what scrolls (`overflow-y:auto` on the padded well), so the
        // viewport is the whole inside of the border: the scroll bar sits against the border, and
        // content that ends inside the bottom padding makes one.
        let viewport = well_rect.shrink(BORDER_WIDTH);
        let pad = if compact { 5.0 } else { 6.0 };
        let mut c = ui.new_child(
            UiBuilder::new()
                .id_salt("pa-voice-ui/well")
                .max_rect(viewport)
                .layout(Layout::top_down(Align::Min)),
        );
        c.set_clip_rect(viewport.intersect(ui.clip_rect()));
        c.spacing_mut().item_spacing = vec2(0.0, 0.0);
        match st.tab {
            Tab::Channels => {
                ScrollArea::vertical()
                    .id_salt("pa-voice-ui/tree")
                    .auto_shrink([false, false])
                    .show(&mut c, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::same(pad as i8))
                            .show(ui, |ui| tree(ui, view, st, out, kit));
                    });
            }
            Tab::Activity => activity(&mut c, view, compact, pad),
        }
    });

    // Outside the sub-panel on purpose: a preference stays settable while the connection is off.
    ui.add_space(12.0);
    let mut alerts = s.join_alerts;
    if check_row(ui, &mut alerts, "Join/leave alerts")
        .on_hover_text("System notification when someone joins or leaves your channel")
        .changed()
    {
        out.push(Intent::JoinAlerts(alerts));
    }
    if let Some(text) = note {
        ui.add_space(8.0);
        let mut sink = Vec::new();
        user_text_ext(
            ui,
            &RichText::plain(&text),
            &UserTextOpts {
                size: NOTE_SIZE,
                line_height: NOTE_LINE,
                color: NOTE_COLOR,
                wrap: true,
                selectable: false,
                ..UserTextOpts::default()
            },
            &mut sink,
        );
    }
}

/// `.pa-input` of the settings form (0.95 rem, 39 px tall).
const FORM_FIELD: pa_kit::FieldLook = pa_kit::FieldLook::SKIN;

/// `#pa-mb-note` and the settings form's `.warn`: 0.78 rem, line height 1.45.
const NOTE_SIZE: f32 = 0.78 * REM;
const NOTE_LINE: f32 = 23.0;
/// `#e0b062`, the note's and the warning's amber.
const NOTE_COLOR: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x62);

/// `.chk`: a 25 px row, the box 4 px in (Chromium's own margin around a checkbox).
fn check_row(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    let mut c = at(ui, ("pa-voice-ui/chk", label), rect);
    c.add_space(4.0);
    pa_kit::checkbox(&mut c, checked, label)
}

fn controls_block(ui: &mut Ui, view: &MumbleView, out: &mut Vec<Intent>, compact: bool) {
    let s = view.state;
    let m = RowMetrics::mumble(compact);
    // `#pa-mb-btns{margin:0.5rem 0;gap:0.4rem}`.
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let tip = if s.mic_on {
            "Mute your microphone"
        } else if s.deafened {
            "Unmute — this also un-silences everyone"
        } else {
            "Your microphone is muted"
        };
        if mini_btn(ui, "🎤 Mic", "🎤 Mic", !s.mic_on)
            .on_hover_text(tip)
            .clicked()
        {
            out.push(Intent::Mic(!s.mic_on));
        }
        let tip = if s.deafened {
            "Everyone is silenced, and your mic with them"
        } else {
            "Silence everyone — this also mutes your mic"
        };
        if mini_btn(ui, "🔊 Sound", "🔊 Sound", s.deafened)
            .on_hover_text(tip)
            .clicked()
        {
            out.push(Intent::Deaf(!s.deafened));
        }
        if !s.registered
            && mini_btn(ui, "Register me", "Register me", false)
                .on_hover_text("Ask the server to register this identity")
                .clicked()
        {
            out.push(Intent::Register);
        }
    });
    // `.row{margin:0.45rem 0}`; the button strip's own margin is the larger one above the first.
    let row_gap = if compact { 7.0 } else { 9.0 };
    ui.add_space(10.0);
    let (mut input, mut output) = (None, None);
    if let Some(id) = device_picker(ui, "Mic", &view.devices.inputs, view.chosen_input, false, m) {
        input = Some(id);
    }
    ui.add_space(row_gap);
    if let Some(id) = device_picker(
        ui,
        "Speaker",
        &view.devices.outputs,
        view.chosen_output,
        false,
        m,
    ) {
        output = Some(id);
    }
    if input.is_some() || output.is_some() {
        out.push(Intent::Devices { input, output });
    }
    ui.add_space(row_gap);
    let g = f64::from(s.mic_gain);
    let (ro, tip) = boost_readout(g);
    if let Some(v) = slider_row(
        ui,
        "Mic boost",
        s.mic_gain * 100.0,
        0.0..=2000.0,
        5.0,
        Some(&ro),
        (!tip.is_empty()).then_some(tip.as_str()),
        m,
    ) {
        out.push(Intent::MicGain((v / 100.0).clamp(0.0, 20.0)));
    }
    ui.add_space(row_gap);
    if let Some(v) = slider_row(
        ui,
        "Volume",
        s.master * 100.0,
        0.0..=200.0,
        1.0,
        None,
        None,
        m,
    ) {
        out.push(Intent::Master((v / 100.0).clamp(0.0, 2.0)));
    }
    ui.add_space(row_gap);
    if let Some(v) = slider_row(
        ui,
        "Threshold",
        s.mic_threshold * 100.0,
        0.0..=100.0,
        1.0,
        None,
        None,
        m,
    ) {
        out.push(Intent::Threshold((v / 100.0).clamp(0.0, 1.0)));
    }
    ui.add_space(row_gap);
    form_row(ui, "Level", 18.0, m, |ui, _| {
        level_meter(ui, view.level, s.mic_threshold);
    });
}

/// The rows of the volume dropdown: 0 % to 200 % in quarters, plus the current value if between.
fn volume_options(current: f32) -> Vec<f32> {
    let mut v: Vec<f32> = (0..=8).map(|i| i as f32 * 0.25).collect();
    if !v.iter().any(|x| (x - current).abs() < 0.005) {
        v.push(current);
        v.sort_by(f32::total_cmp);
    }
    v
}

fn pct(v: f32) -> String {
    format!("{}%", (v * 100.0).round())
}

/// The left edge a tree row starts at for its depth: `0.4rem + depth * 0.8rem`, or `0.3rem +
/// depth * 0.5rem` in a compact column.
fn indent(depth: usize, compact: bool) -> f32 {
    if compact {
        6.0 + depth as f32 * 10.0
    } else {
        8.0 + depth as f32 * 16.0
    }
}

fn tree(
    ui: &mut Ui,
    view: &MumbleView,
    st: &mut MumblePanelState,
    out: &mut Vec<Intent>,
    kit: &mut Vec<KitIntent>,
) {
    let roster = view.roster;
    let my = view.state.channel;
    let compact = st.compact;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    if roster.channels.is_empty() {
        let t = if view.state.connected {
            "No channels."
        } else {
            "Not connected."
        };
        plain(ui, t, 0.85 * REM, DIM, true);
        return;
    }
    let mut open_menu: Option<(u32, Rect)> = None;
    // A user row has `margin:0.15rem 0`, which collapses against its neighbours.
    let mut after_user = false;
    for (ch, depth) in roster.walk() {
        let members: Vec<&User> = {
            let mut m: Vec<&User> = roster.users.iter().filter(|u| u.channel == ch.id).collect();
            m.sort_by(|a, b| locale_compare(&a.name, &b.name));
            m
        };
        let is_mine = ch.id == my;
        let can_join = !is_mine;
        let can_listen = roster.can_listen(ch.id, my);
        let listening = roster.is_listening(ch.id);
        let menu_has_items = can_join || can_listen || listening;
        if after_user {
            ui.add_space(3.0);
            after_user = false;
        }

        // `.ch`: padding 0.28 by 0.4 rem around a 17 px line, or around the 25 px `⋯` it holds.
        let pad_y = if compact { 5.0 } else { 5.6 };
        let content_h = if menu_has_items { 25.0 } else { 17.0 };
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, content_h + 2.0 * pad_y), Sense::click());
        resp.widget_info(|| {
            let mut i = WidgetInfo::labeled(Role::Button, true, ch.name.as_str());
            i.selected = Some(is_mine);
            i
        });
        let menu_open = st.menu == Some(ch.id);
        let hot = resp.hovered() || menu_open || ui.rect_contains_pointer(rect);
        if ui.is_rect_visible(rect) {
            let fill = if is_mine {
                INSET
            } else if hot {
                Color32::from_rgb(0x1c, 0x1a, 0x18)
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, 0.3 * REM, fill);
        }
        let right_pad = if compact { 6.0 } else { 8.0 };
        let mut right = rect.right() - right_pad;
        // The menu hangs from the `⋯` button whichever way it was asked for.
        let mut button_rect = rect;
        if menu_has_items {
            // Space is always reserved; the button shows on hover, focus or while its menu is open.
            let mn = Rect::from_min_size(
                Pos2::new(right - 32.0, rect.center().y - 12.5),
                vec2(32.0, 25.0),
            );
            button_rect = mn;
            let mut c = at(ui, ("pa-voice-ui/mn", ch.id), mn);
            if !hot {
                c.set_opacity(0.0);
            }
            let r = compact_btn(
                &mut c,
                "⋯",
                &format!("Options for {}", ch.name),
                0.78 * REM,
                vec2(0.3 * REM, 2.5),
                false,
            );
            if r.clicked() {
                open_menu = Some((ch.id, mn));
            }
            right = mn.left() - 8.0;
        }
        if !members.is_empty() {
            let c_rect = Rect::from_min_max(
                Pos2::new(right - 40.0, rect.top()),
                Pos2::new(right, rect.bottom()),
            );
            let mut c = ui.new_child(
                UiBuilder::new()
                    .id_salt(("pa-voice-ui/count", ch.id))
                    .max_rect(c_rect)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            let r = house_label(&mut c, &members.len().to_string(), 0.75 * REM, DIM);
            right = r.rect.left() - 8.0;
        }
        let name = Rect::from_min_max(
            Pos2::new(rect.left() + indent(depth, compact), rect.top()),
            Pos2::new(right, rect.bottom()),
        );
        let mut c = at(ui, ("pa-voice-ui/ch", ch.id), name);
        line(
            &mut c,
            &ch.name,
            0.88 * REM,
            if is_mine {
                TEXT
            } else {
                Color32::from_rgb(0xca, 0xc8, 0xc3)
            },
        );
        if menu_has_items && resp.secondary_clicked() {
            open_menu = Some((ch.id, button_rect));
        }
        if menu_open {
            // The menu follows its row when the tree scrolls under it.
            st.menu_anchor = button_rect;
        }
        if resp.clicked() && can_join && open_menu.is_none() {
            out.push(Intent::Join(ch.id));
        }

        for u in &members {
            ui.add_space(3.0);
            user_row(ui, view, u, depth + 1, compact, out);
            after_user = true;
        }
        // Ears: dashed rows under the channel somebody listens in from elsewhere.
        let mut ears: Vec<&User> = roster
            .users
            .iter()
            .filter(|u| u.listening.contains(&ch.id) && u.channel != ch.id)
            .collect();
        ears.sort_by(|a, b| locale_compare(&a.name, &b.name));
        for u in ears {
            ui.add_space(3.0);
            ear_row(ui, view, u, ch.id, depth + 1, compact, out);
            after_user = true;
        }
    }
    let _ = kit;

    if let Some((id, anchor)) = open_menu {
        st.menu = if st.menu == Some(id) { None } else { Some(id) };
        if st.menu.is_some() {
            st.menu_anchor = anchor;
        }
    }
    if let Some(id) = st.menu {
        let can_join = id != my;
        let can_listen = roster.can_listen(id, my);
        let listening = roster.is_listening(id);
        let name = roster.channel(id).map_or("", |c| c.name.as_str());
        #[derive(Clone, Copy)]
        enum Pick {
            Join,
            Listen,
            StopListening,
        }
        let mut entries = Vec::new();
        if can_join {
            entries.push(MenuEntry {
                label: "→ Join",
                tip: format!("Join {name}"),
                value: Pick::Join,
            });
        }
        if listening {
            entries.push(MenuEntry {
                label: "👂 Stop listening",
                tip: format!("Stop listening to {name}"),
                value: Pick::StopListening,
            });
        } else if can_listen {
            entries.push(MenuEntry {
                label: "👂 Listen",
                tip: format!("Hear {name} as well as your own channel, without leaving it"),
                value: Pick::Listen,
            });
        }
        let answer = channel_menu::show(
            ui.ctx(),
            ui.make_persistent_id("pa-voice-ui/menu"),
            st.menu_anchor,
            st.container,
            name,
            &format!("{name} actions"),
            &entries,
        );
        match answer.picked {
            Some(Pick::Join) => out.push(Intent::Join(id)),
            Some(Pick::Listen) => out.push(Intent::Listen(id, true)),
            Some(Pick::StopListening) => out.push(Intent::Listen(id, false)),
            None => {}
        }
        // A menu with nothing to offer is not opened: the `⋯` is gone with its entries.
        if answer.picked.is_some() || answer.dismissed || entries.is_empty() {
            st.menu = None;
        }
    }
}

/// The card of one person in the tree (`.us`): `#141312`, the 2 px border, radius 0.4 rem,
/// padding 0.22 by 0.4 rem. Returns the content rectangle.
fn user_card(
    ui: &mut Ui,
    depth: usize,
    content_h: f32,
    compact: bool,
    dashed: bool,
    sense: Sense,
) -> (Rect, Response) {
    let pad = if compact {
        vec2(6.0, 4.0)
    } else {
        vec2(8.0, 4.4)
    };
    let left = indent(depth, compact);
    let w = ui.available_width();
    let (full, resp) =
        ui.allocate_exact_size(vec2(w, content_h + 2.0 * (pad.y + BORDER_WIDTH)), sense);
    let rect = Rect::from_min_max(Pos2::new(full.left() + left, full.top()), full.max);
    if ui.is_rect_visible(rect) {
        if dashed {
            // `.us.ln`: the same card, dashed and quieter, because they are not in the channel.
            let hot = resp.hovered() && sense.senses_click();
            let fill = if hot {
                Color32::from_rgb(0x22, 0x1f, 0x1d)
            } else {
                Color32::from_rgb(0x18, 0x17, 0x16)
            };
            ui.painter().rect_filled(rect, 0.4 * REM, fill);
            let stroke = Stroke::new(
                BORDER_WIDTH,
                if hot {
                    BEVEL_TOP
                } else {
                    Color32::from_rgb(0x2c, 0x2a, 0x26)
                },
            );
            // Chromium's 2 px dashes: 6 on, 4 off, running round the rounded corners.
            let path = rounded_outline(rect.shrink(1.0), 0.4 * REM - 1.0);
            ui.painter()
                .extend(Shape::dashed_line(&path, stroke, 6.0, 4.0));
        } else {
            ui.painter().rect(
                rect,
                0.4 * REM,
                DEEP_INSET,
                Stroke::new(BORDER_WIDTH, BORDER),
                StrokeKind::Inside,
            );
        }
    }
    (rect.shrink2(pad + vec2(BORDER_WIDTH, BORDER_WIDTH)), resp)
}

/// The closed outline of `rect` with corners of `radius`, from the end of the top-left corner round
/// to where it started: the line a dashed border follows.
fn rounded_outline(rect: Rect, radius: f32) -> Vec<Pos2> {
    use std::f32::consts::FRAC_PI_2;
    const STEPS: usize = 6;
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    // Corner centres, clockwise from the top-left, with the angle each arc starts at.
    let corners = [
        (Pos2::new(rect.left() + r, rect.top() + r), 2.0 * FRAC_PI_2),
        (Pos2::new(rect.right() - r, rect.top() + r), 3.0 * FRAC_PI_2),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0),
        (Pos2::new(rect.left() + r, rect.bottom() - r), FRAC_PI_2),
    ];
    let mut out = Vec::with_capacity(4 * (STEPS + 1) + 1);
    for (centre, start) in corners {
        for i in 0..=STEPS {
            let a = start + FRAC_PI_2 * i as f32 / STEPS as f32;
            out.push(centre + vec2(a.cos(), a.sin()) * r);
        }
    }
    // The top-left arc comes first; the path starts at its end so the dashes begin where the
    // straight top edge does.
    out.rotate_left(STEPS);
    out.push(out[0]);
    out
}

/// Text in the oblique Chromium synthesises for `font-style:italic` over a face that has none
/// (FS Pixel Sans): the glyphs `text` paints are sheared 0.25 to the right about their baseline.
fn italic(ui: &mut Ui, size: f32, text: impl FnOnce(&mut Ui) -> Response) -> Response {
    let painter = ui.painter().clone();
    let first = painter.add(Shape::Noop).0 + 1;
    let r = text(ui);
    let last = painter.add(Shape::Noop).0;
    let baseline = r.rect.top() + 0.8 * size;
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(painter.layer_id());
        for i in first..last {
            list.mutate_shape(egui::layers::ShapeIdx(i), |clipped| {
                if let Shape::Mesh(mesh) = &mut clipped.shape {
                    for v in &mut std::sync::Arc::make_mut(mesh).vertices {
                        v.pos.x += (baseline - v.pos.y) * 0.25;
                    }
                }
            });
        }
    });
    r
}

fn user_row(
    ui: &mut Ui,
    view: &MumbleView,
    u: &User,
    depth: usize,
    compact: bool,
    out: &mut Vec<Intent>,
) {
    let me = u.session == view.roster.me;
    // The volume dropdown is the tallest thing on the row; our own row has none.
    let (inner, resp) = user_card(
        ui,
        depth,
        if me { 17.0 } else { 26.0 },
        compact,
        false,
        Sense::hover(),
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, u.name.as_str()));
    let gap = if compact { 6.0 } else { 8.0 };
    let cy = inner.center().y;

    let talking = view.roster.talking.contains(&u.session);
    let dot = Pos2::new(inner.left() + 4.5, cy);
    if talking {
        ui.painter()
            .circle_filled(dot, 7.0, LIVE_DARK.gamma_multiply(0.3));
    }
    ui.painter().circle_filled(
        dot,
        4.5,
        if talking {
            LIVE_DARK
        } else {
            Color32::from_rgb(0x42, 0x3f, 0x3b)
        },
    );

    let mut right = inner.right();
    let mut name_resp = None;
    if !me {
        let vol_w = if compact { 70.0 } else { 88.0 };
        let vol = Rect::from_min_size(Pos2::new(right - vol_w, cy - 13.0), vec2(vol_w, 26.0));
        let cur = view.user_volumes.get(&u.name).copied().unwrap_or(1.0);
        let mut c = at(ui, ("pa-voice-ui/vol", u.session), vol);
        let r = pa_kit::select(
            &mut c,
            ("pa-voice-ui/uservol", u.session),
            &pct(cur),
            vol_w,
            SelectLook::ROW,
            |ui| {
                for v in volume_options(cur) {
                    if pa_kit::select_item(ui, (v - cur).abs() < 0.005, &pct(v)) {
                        out.push(Intent::UserVolume(u.name.clone(), v));
                    }
                }
            },
        )
        .on_hover_text(format!("Volume for {}", u.name));
        name_resp = Some(r);
        right = vol.left() - gap;

        let muted = view.muted.contains(&u.name);
        let mu = Rect::from_min_size(Pos2::new(right - 36.0, cy - 12.0), vec2(36.0, 24.0));
        let mut c = at(ui, ("pa-voice-ui/mu", u.session), mu);
        let name = if muted {
            format!("Unmute {} for me", u.name)
        } else {
            format!("Mute {} for me", u.name)
        };
        let r = compact_btn(&mut c, "🔊", &name, 0.8 * REM, vec2(0.3 * REM, 2.0), muted)
            .on_hover_text(if muted {
                "Unmute this user for you"
            } else {
                "Mute this user for you"
            });
        if muted {
            slash(
                ui,
                Rect::from_center_size(r.rect.center(), vec2(20.0, 16.0)),
                SLASH_RED,
            );
        }
        if r.clicked() {
            out.push(Intent::UserMute(u.name.clone(), !muted));
        }
        right = mu.left() - gap;
    }
    // Mic and headphones: always there, struck through when off (red by choice, yellow when an
    // admin forced it).
    for (glyph, off, forced, tip) in state_icons(u).into_iter().rev() {
        let r = Rect::from_min_size(Pos2::new(right - 20.0, cy - 8.0), vec2(20.0, 16.0));
        let mut c = at(ui, ("pa-voice-ui/st", u.session, glyph), r);
        if !off {
            c.set_opacity(0.75);
        }
        house_label(&mut c, glyph, 0.8 * REM, TEXT).on_hover_text(tip);
        if off {
            slash(ui, r, if forced { HIGHLIGHT } else { SLASH_RED });
        }
        right = r.left() - gap;
    }
    let name = Rect::from_min_max(
        Pos2::new(inner.left() + 9.0 + gap, inner.top()),
        Pos2::new(right - if compact { 5.0 } else { 8.0 }, inner.bottom()),
    );
    let mut c = at(ui, ("pa-voice-ui/nm", u.session), name);
    let tip = if u.user_id.is_some() {
        format!("{} — registered on the server", u.name)
    } else {
        u.name.clone()
    };
    let label = line(
        &mut c,
        &u.name,
        0.86 * REM,
        if me {
            Color32::from_rgb(0x9f, 0xd2, 0xff)
        } else {
            Color32::from_rgb(0xf0, 0xee, 0xea)
        },
    )
    .on_hover_text(tip);
    if let Some(v) = name_resp {
        v.labelled_by(label.id);
    }
}

/// `#ff5b6b`, the stroke through a muted icon.
const SLASH_RED: Color32 = Color32::from_rgb(0xff, 0x5b, 0x6b);

/// The stroke through an icon that is off: 124 % of its width, 0.16 em thick, tilted 24 degrees,
/// on a dark outline so it reads on any glyph.
fn slash(ui: &Ui, icon: Rect, color: Color32) {
    let c = Pos2::new(icon.center().x, icon.top() + icon.height() * 0.52);
    let half = icon.width() * 0.62;
    let (sin, cos) = 24.0_f32.to_radians().sin_cos();
    let d = vec2(half * cos, -half * sin);
    ui.painter().line_segment(
        [c - d, c + d],
        Stroke::new(4.5, Color32::from_black_alpha(140)),
    );
    ui.painter()
        .line_segment([c - d, c + d], Stroke::new(2.5, color));
}

/// The two state icons of a row: glyph, off, forced by an admin, tooltip (`applyStateIcon`).
fn state_icons(u: &User) -> [(&'static str, bool, bool, &'static str); 2] {
    let mic = if u.mute {
        (true, true, "Muted by an admin")
    } else if u.suppress {
        (true, true, "Suppressed — not allowed to speak here")
    } else if u.self_deaf {
        (true, false, "Deafened, so not transmitting")
    } else if u.self_mute {
        (true, false, "Microphone muted")
    } else {
        (false, false, "Microphone live")
    };
    let spk = if u.deaf {
        (true, true, "Deafened by an admin")
    } else if u.self_deaf {
        (true, false, "Deafened — hears no one")
    } else {
        (false, false, "Hearing everyone")
    };
    [("🎤", mic.0, mic.1, mic.2), ("🎧", spk.0, spk.1, spk.2)]
}

fn ear_row(
    ui: &mut Ui,
    view: &MumbleView,
    u: &User,
    channel: u32,
    depth: usize,
    compact: bool,
    out: &mut Vec<Intent>,
) {
    let me = u.session == view.roster.me;
    let from_txt = view
        .roster
        .channel(u.channel)
        .map(|c| format!(" from {}", c.name))
        .unwrap_or_default();
    let tip = if me {
        format!("You are listening in here{from_txt} — click to stop")
    } else {
        format!("{} is listening in here{from_txt}", u.name)
    };
    let sense = if me { Sense::click() } else { Sense::hover() };
    let (inner, resp) = user_card(ui, depth, 17.0, compact, true, sense);
    resp.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, format!("👂 {}", u.name)));
    let gap = if compact { 6.0 } else { 8.0 };
    let mut c = at(ui, ("pa-voice-ui/ear", channel, u.session), inner);
    c.set_opacity(0.85);
    house_label(&mut c, "👂", 0.78 * REM, TEXT);
    c.set_opacity(1.0);
    c.add_space(gap);
    // `.us.ln .nm{font-style:italic}`.
    italic(&mut c, 0.86 * REM, |ui| {
        line(
            ui,
            &u.name,
            0.86 * REM,
            if me {
                Color32::from_rgb(0x9f, 0xd2, 0xff)
            } else {
                MUTED
            },
        )
    });
    if me && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let resp = resp.on_hover_text(tip);
    if me && resp.clicked() {
        out.push(Intent::Listen(channel, false));
    }
}

/// The colour of an activity line's verdict (`.ev.in`, `.out`, `.mv`, `.off`, `.on`).
fn activity_color(kind: crate::activity::ActivityKind) -> Color32 {
    use crate::activity::ActivityKind as K;
    match kind {
        K::Joined => LIVE_DARK,
        K::Left => DIM,
        K::Moved => Color32::from_rgb(0x7e, 0xa9, 0xc4),
        K::Muted | K::Deafened => WARN,
        K::Unmuted | K::Undeafened => MUTED,
    }
}

fn activity(ui: &mut Ui, view: &MumbleView, compact: bool, well_pad: f32) {
    let entries = view.log.newest_first();
    if entries.is_empty() {
        let t = if view.state.connected {
            "Nothing has happened yet."
        } else {
            "Not connected."
        };
        egui::Frame::new()
            .inner_margin(egui::Margin::same(well_pad as i8))
            .show(ui, |ui| plain(ui, t, 0.85 * REM, DIM, true));
        return;
    }
    // `.ev`: one line per event, padding 0.22 by 0.4 rem around a 17 px line.
    let (pad, gap) = if compact {
        (vec2(6.0, 4.0), 7.0)
    } else {
        (vec2(8.0, 4.4), 9.0)
    };
    let row_h = 17.0 + 2.0 * pad.y;
    ScrollArea::vertical()
        .id_salt("pa-voice-ui/log")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            // The rows sit inside the well's padding, which scrolls with them; only those in view
            // are drawn.
            let total = 2.0 * well_pad + entries.len() as f32 * row_h;
            let (content, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
            let first = (((viewport.min.y - well_pad) / row_h).floor().max(0.0)) as usize;
            let last = ((((viewport.max.y - well_pad) / row_h).ceil()).max(0.0) as usize)
                .min(entries.len());
            for (i, e) in entries.iter().copied().enumerate().take(last).skip(first) {
                let rect = Rect::from_min_size(
                    Pos2::new(
                        content.left() + well_pad,
                        content.top() + well_pad + i as f32 * row_h,
                    ),
                    vec2(content.width() - 2.0 * well_pad, row_h),
                );
                let inner = rect.shrink2(pad);
                let mut c = at(ui, ("pa-voice-ui/ev", e.seq), inner);
                let t = house_label(
                    &mut c,
                    &format_hhmm(e.ts, view.utc_offset_min),
                    0.78 * REM,
                    DIM,
                );
                t.on_hover_text(crate::activity::format_full(e.ts, view.utc_offset_min));
                c.add_space(gap);
                let n = line(
                    &mut c,
                    &e.name,
                    0.85 * REM,
                    Color32::from_rgb(0xca, 0xc8, 0xc3),
                );
                // The verdict sits at the row's right edge, as `flex:1` on the name puts it.
                let mut r = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("pa-voice-ui/ev-a", e.seq))
                        .max_rect(inner)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                let what = line(&mut r, &e.text(), 0.78 * REM, activity_color(e.kind));
                if e.kind == crate::activity::ActivityKind::Moved {
                    what.on_hover_text(e.tooltip(view.utc_offset_min));
                    n.on_hover_text(e.tooltip(view.utc_offset_min));
                }
            }
        });
}

/// `#pa-mb-settings` (`MumbleSettingsUI.ts`): the back strip, then the form in the window's one
/// scroller, ending in the full-width save button. Leaving without saving is the back button.
fn settings_view(ui: &mut Ui, view: &MumbleView, st: &mut MumblePanelState, out: &mut Vec<Intent>) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // `.subhead`: the back button, the title, and a rule under them.
    let w = ui.available_width();
    let (head, _) = ui.allocate_exact_size(vec2(w, 39.0), Sense::hover());
    let mut c = at(ui, "pa-voice-ui/subhead", head);
    if compact_btn(
        &mut c,
        "◀",
        "Back to the channel tree",
        0.85 * REM,
        vec2(0.55 * REM, 9.0),
        false,
    )
    .on_hover_text("Back to the channel tree")
    .clicked()
    {
        st.settings_open = false;
    }
    c.add_space(0.5 * REM);
    house_label(&mut c, "Mumble settings", REM, TEXT);
    ui.add_space(0.5 * REM - 1.0);
    let (rule, _) = ui.allocate_exact_size(vec2(w, 1.0 + BORDER_WIDTH), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_min_size(rule.min, vec2(w, 1.0)),
        0.0,
        pa_kit::SEPARATOR,
    );
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(rule.left(), rule.top() + 1.0), rule.max),
        0.0,
        BORDER,
    );

    let mut save = false;
    let mut area = ScrollArea::vertical()
        .id_salt("pa-voice-ui/settings")
        .auto_shrink([false, false]);
    if let Some(px) = st.settings_scroll.take() {
        area = area.vertical_scroll_offset(px);
    }
    area.show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            // `.fields{padding-top:0.3rem}`; a label's own margin is 0.55 rem above, 0.15 below.
            ui.add_space(6.0);
            let label = |ui: &mut Ui, text: &str| {
                ui.add_space(11.0);
                house_label(ui, text, 0.85 * REM, DIM);
                ui.add_space(3.0);
            };
            let hint = |ui: &mut Ui, text: &str, color: Color32| {
                let mut sink = Vec::new();
                user_text_ext(
                    ui,
                    &RichText::plain(text),
                    &UserTextOpts {
                        size: 0.8 * REM,
                        line_height: (0.8 * REM * 1.45).round(),
                        color,
                        wrap: true,
                        selectable: false,
                        ..UserTextOpts::default()
                    },
                    &mut sink,
                );
            };
            let d = &mut st.draft;
            let field = |ui: &mut Ui, name: &str, value: &mut String, ph: &str, max: usize, pw: bool| {
                label(ui, name);
                // The placeholder is Chromium's own grey (`#757575`); egui paints a hint in the
                // weak text colour, which is what is set here for the field only.
                ui.scope(|ui| {
                    ui.visuals_mut().weak_text_color = Some(Color32::from_rgb(0x75, 0x75, 0x75));
                    TextField {
                        placeholder: ph.to_owned(),
                        max_utf16: Some(max),
                        password: pw,
                        label: name.to_owned(),
                    }
                    .show_look(ui, value, pa_kit::FieldLayout::default(), FORM_FIELD);
                });
            };
            field(ui, "Server", &mut d.host, "mumble.example.com", 255, false);
            if d.host.trim().is_empty()
                && let Some(sg) = view.suggestion
            {
                // `.suggest`: a line of dim text with the address as a link.
                ui.add_space(5.0);
                // `.suggest`: one 16 px line.
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                let mut c = at(ui, "pa-voice-ui/suggest", row);
                house_label(&mut c, "Suggested: ", 0.8 * REM, DIM);
                let name = format!("{}:{}", sg.host, sg.port);
                let r = house_label(&mut c, &name, 0.8 * REM, LINK);
                ui.painter().line_segment(
                    [r.rect.left_bottom(), r.rect.right_bottom()],
                    Stroke::new(1.0, LINK),
                );
                let click = ui.interact(r.rect, r.id.with("link"), Sense::click());
                click.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("Use {name}")));
                if click.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if click.clicked() {
                    d.apply_suggestion(&sg.host, sg.port, sg.channel.as_deref());
                }
            }
            field(ui, "Port", &mut d.port, "64738", 5, false);
            field(ui, "Your name", &mut d.username, "(your display name)", 64, false);
            field(ui, "Channel", &mut d.channel, "(stay where you land)", 128, false);
            let pw_ph = if view.password_stored { "••••••••" } else { "(none)" };
            field(ui, "Server password", &mut d.password, pw_ph, 128, true);

            // The identity is a read-only field: the path, or what having none means.
            label(ui, "Identity");
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::hover());
            let shown = d.cert_path.as_deref().unwrap_or("(none — connect as a guest)");
            resp.widget_info(|| {
                let mut i = WidgetInfo::labeled(Role::TextInput, true, "Identity");
                i.current_text_value = Some(d.cert_path.clone().unwrap_or_default());
                i
            });
            pa_kit::input_box(ui.painter(), r, false);
            let mut c = at(ui, "pa-voice-ui/cert", r.shrink2(vec2(13.0, 2.0)));
            line(
                &mut c,
                shown,
                0.95 * REM,
                if d.cert_path.is_some() { TEXT } else { Color32::from_rgb(0x75, 0x75, 0x75) },
            );

            // `.btns{margin:0.5rem 0;gap:0.4rem}`, the two buttons sharing the row.
            ui.add_space(10.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 33.0), Sense::hover());
            let half = (row.width() - 8.0) / 2.0;
            let mut c = at(ui, "pa-voice-ui/pick", Rect::from_min_size(row.min, vec2(half, 33.0)));
            if wide_mini(&mut c, "Choose .p12…", half).clicked() {
                out.push(Intent::PickIdentity);
            }
            let mut c = at(
                ui,
                "pa-voice-ui/clear",
                Rect::from_min_size(Pos2::new(row.left() + half + 8.0, row.top()), vec2(half, 33.0)),
            );
            if wide_mini(&mut c, "Clear", half).clicked() {
                d.clear_identity();
            }
            let pp_ph = if view.passphrase_stored { "••••••••" } else { "(none)" };
            field(ui, "Passphrase", &mut d.passphrase, pp_ph, 128, true);
            ui.add_space(7.0);
            hint(
                ui,
                "Use the certificate your Mumble client exports (Configure → Certificate Wizard → Export). Without one you connect as an unregistered guest.",
                DIM,
            );
            let ph = "(none — click, then press keys)";
            label(ui, "Mute-mic hotkey");
            d.rec_mic.show(ui, "Mute-mic hotkey", &mut d.hotkey_mic, ph, false);
            label(ui, "Silence-everyone hotkey");
            d.rec_deafen
                .show(ui, "Silence-everyone hotkey", &mut d.hotkey_deafen, ph, false);
            ui.add_space(7.0);
            hint(
                ui,
                "Press a combination with Ctrl, Alt or Super (or an F-key alone); Backspace clears, Esc keeps the current one. Works system-wide where the OS allows global shortcuts; elsewhere (e.g. Wayland) only while this window is focused.",
                DIM,
            );
            ui.add_space(12.0);
            check_row(ui, &mut d.auto_connect, "Connect on start");
            if !view.keychain_available {
                ui.add_space(10.0);
                hint(
                    ui,
                    "No system keychain — the password and passphrase can't be saved and will be asked for each time.",
                    NOTE_COLOR,
                );
            }
            // `.save`: full width, 0.95 rem, padding 0.5 rem, a shade lighter than a plain button.
            ui.add_space(12.0);
            if save_btn(ui, "Save Mumble settings").clicked() {
                save = true;
            }
        });
    if save {
        match st.draft.to_patch() {
            Ok(patch) => {
                let typed = st.draft.typed_secret();
                out.push(Intent::Save(patch));
                if typed && !view.keychain_available {
                    out.push(Intent::Alert {
                        title: "Mumble".into(),
                        message: "Settings saved, but this system has no keychain, so the password could not be stored.".into(),
                    });
                }
                st.settings_open = false;
            }
            Err(e) => out.push(Intent::Alert {
                title: "Mumble".into(),
                message: e.message().into(),
            }),
        }
    }
}

/// `#pa-mb-settings .save`: `#292725` with the bevel `#4a4744` above and `#141210` below, 0.95 rem
/// type in `#ece9e4`, padding 0.5 rem, radius 0.3 rem, the width it is given: 43 px tall.
fn save_btn(ui: &mut Ui, label: &str) -> Response {
    const FILL: Color32 = Color32::from_rgb(0x29, 0x27, 0x25);
    const BOTTOM: Color32 = Color32::from_rgb(0x14, 0x12, 0x10);
    const TEXT_COLOR: Color32 = Color32::from_rgb(0xec, 0xe9, 0xe4);
    let font = 0.95 * REM;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 43.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        pa_kit::bevel_colored(ui.painter(), rect, 0.3 * REM, FILL, BEVEL_TOP, BOTTOM);
        let host = pa_kit::TextHost::of(ui.ctx());
        let layout = host.layout(
            ui.ctx(),
            &RichText::plain(label),
            font,
            font.round(),
            TEXT_COLOR,
            None,
            pa_text::Align::Start,
        );
        let (w, h) = layout.size();
        host.paint(
            ui.painter(),
            Pos2::new(rect.center().x - w / 2.0, rect.center().y - h / 2.0),
            &layout,
            None,
        );
    }
    resp
}

/// A panel button stretched to `width` (`.btns button{flex:1}`), its label centred.
fn wide_mini(ui: &mut Ui, label: &str, _width: f32) -> Response {
    pa_kit::stretch_btn(ui, label, 0.85 * REM, 33.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> VoiceState {
        VoiceState {
            enabled: false,
            suspended: false,
            connected: false,
            connecting: false,
            mic_on: false,
            deafened: false,
            mic_gain: 4.0,
            mic_threshold: 0.0,
            master: 1.0,
            channel: 0,
            channel_name: String::new(),
            registered: false,
            join_alerts: true,
            noise_filter: false,
            host: String::new(),
            error: None,
            notice: None,
            notice_hint: None,
            gave_up: false,
        }
    }

    #[test]
    fn mumble_45_status_priority() {
        let mut s = state();
        assert_eq!(status_line(&s), "Not configured — open ⚙");
        s.host = "m.example".into();
        assert_eq!(status_line(&s), "Off");
        s.connecting = true;
        assert_eq!(status_line(&s), "Connecting…");
        s.connected = true;
        assert_eq!(status_line(&s), "Connected — m.example");
        s.error = Some("boom".into());
        assert_eq!(
            status_line(&s),
            "Connected — m.example",
            "error wins only while not connected"
        );
        s.connected = false;
        assert_eq!(status_line(&s), "boom");
    }

    #[test]
    fn mumble_54_boost_readout() {
        assert_eq!(boost_readout(0.0).0, "off");
        assert_eq!(boost_readout(4.0), ("4.0x".into(), "+12.0 dB".into()));
        assert_eq!(boost_readout(0.5).1, "-6.0 dB");
        assert_eq!(boost_readout(12.0).0, "12x");
        assert_eq!(boost_readout(20.0), ("20x".into(), "+26.0 dB".into()));
        assert_eq!(boost_readout(1.0).1, "+0.0 dB");
    }

    #[test]
    fn mumble_51_dock_prefs_round_trip() {
        let store = pa_mumble::MemoryPrefs::new();
        assert_eq!(DockPrefs::load(&store), DockPrefs::default());
        assert_eq!(DockPrefs::default().right(), None);
        DockPrefs::new(true, Some(512.0)).save(&store);
        let p = DockPrefs::load(&store);
        assert_eq!(p.right(), Some(512.0));
        let p = DockPrefs::new(true, None);
        assert_eq!(p.right(), Some(MUMBLE_DOCK.default_rem * REM));
        store.set("pa-mb-win-w", "garbage");
        assert_eq!(DockPrefs::load(&store).width, None);
    }

    /// A drag of the grip: the width moves while the grip is held and stands still afterwards.
    /// The save is owed once, on the first frame the grip is free, with the last width.
    #[test]
    fn mumble_51_a_dragged_width_is_saved_when_the_grip_is_let_go() {
        let mut p = DockPrefs::new(true, Some(400.0));
        let mut dock = Dock {
            right: Some(400.0),
            ..Dock::default()
        };
        assert!(!p.update_from(&dock), "nothing changed");
        for w in [410.0, 430.0, 455.0] {
            dock.right = Some(w);
            dock.dragging = true;
            assert!(!p.update_from(&dock), "not while the grip is held");
        }
        dock.dragging = false;
        assert!(p.update_from(&dock), "the frame after the release");
        assert_eq!(p.width, Some(455.0));
        assert!(!p.update_from(&dock), "and once only");
        let store = pa_mumble::MemoryPrefs::new();
        p.save(&store);
        assert_eq!(DockPrefs::load(&store).right(), Some(455.0));
    }

    #[test]
    fn mumble_35_volume_options() {
        assert_eq!(volume_options(1.0).len(), 9);
        let v = volume_options(0.6);
        assert_eq!(v.len(), 10);
        assert!(v.windows(2).all(|w| w[0] <= w[1]));
    }
}
