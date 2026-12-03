//! The Mumble window (`voice/MumbleUI.ts`, `MumbleSettingsUI.ts`; MUMBLE-02, 17, 18, 20-24, 35,
//! 36, 41-45, 48, 49, 54, 57-59): the header card (live dot, `Mumble`, status line, ⚙, the enable
//! switch), `🎤 Mic` / `🔊 Sound` / `Register me`, device pickers, `Mic boost` / `Volume` /
//! `Threshold` and the level meter, `Noise filter`, the Channels / Activity tabs, `Join/leave
//! alerts`, the refusal note; the settings view; and the certificate prompt (MUMBLE-04).

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Align, Color32, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_mumble::model::locale_compare;
use pa_mumble::service::VoiceState;
use pa_mumble::settings::DEFAULT_PORT;
use pa_mumble::view::{ActivityKind, Intent};
use pa_mumble::{Roster, User};
use serde_json::{Value, json};

use super::hotkey::{Recorded, record};
use super::service::Mumble;
use crate::audio_panel::{DeviceEntry, device_picker, level_meter, row, slider};
use crate::audio_settings::SharedAudio;
use crate::ids;

/// The note's and the warning's amber (`#e0b062`).
const NOTE: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x62);
/// A struck-through icon (`#ff5b6b`).
const SLASH: Color32 = Color32::from_rgb(0xff, 0x5b, 0x6b);
/// Our own name in the tree (`#9fd2ff`).
const ME: Color32 = Color32::from_rgb(0x9f, 0xd2, 0xff);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Channels,
    Activity,
}

/// Which hotkey field records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyField {
    Mic,
    Deafen,
}

/// The settings form (secrets are write-only and start empty on every open).
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub host: String,
    pub port: String,
    pub username: String,
    pub channel: String,
    pub password: String,
    pub passphrase: String,
    pub cert_path: String,
    pub auto_connect: bool,
    pub hotkey_mic: String,
    pub hotkey_deafen: String,
}

impl Draft {
    pub fn from(s: &pa_mumble::Settings) -> Draft {
        Draft {
            host: s.host.clone(),
            port: s.port.to_string(),
            username: s.username.clone(),
            channel: s.channel.clone(),
            password: String::new(),
            passphrase: String::new(),
            cert_path: s.cert_path.clone().unwrap_or_default(),
            auto_connect: s.auto_connect,
            hotkey_mic: s.hotkey_mute_mic.clone(),
            hotkey_deafen: s.hotkey_deafen.clone(),
        }
    }

    /// `save()`'s checks and patch (MUMBLE-48, 57, 58): a blank port is 64738, otherwise an
    /// integer in 1..65535; equal hotkeys are refused; a blank secret leaves the stored one alone;
    /// clearing the identity drops its passphrase.
    pub fn to_patch(&self, had_passphrase: bool) -> Result<Value, &'static str> {
        let t = self.port.trim();
        let port = if t.is_empty() {
            DEFAULT_PORT
        } else {
            match t.parse::<u32>() {
                Ok(n @ 1..=65535) if t.bytes().all(|b| b.is_ascii_digit()) => n as u16,
                _ => return Err("Port must be a number between 1 and 65535."),
            }
        };
        if !self.hotkey_mic.is_empty() && self.hotkey_mic == self.hotkey_deafen {
            return Err("The two hotkeys must differ — one key cannot both mute the mic and silence everyone.");
        }
        let cert = self.cert_path.trim();
        let mut o = serde_json::Map::new();
        o.insert("host".into(), json!(self.host.trim()));
        o.insert("port".into(), json!(port));
        o.insert("username".into(), json!(self.username.trim()));
        o.insert("channel".into(), json!(self.channel.trim()));
        o.insert(
            "certPath".into(),
            if cert.is_empty() { Value::Null } else { json!(cert) },
        );
        o.insert("autoConnect".into(), json!(self.auto_connect));
        o.insert("hotkeyMuteMic".into(), json!(self.hotkey_mic));
        o.insert("hotkeyDeafen".into(), json!(self.hotkey_deafen));
        if !self.password.is_empty() {
            o.insert("password".into(), json!(self.password));
        }
        if !self.passphrase.is_empty() {
            o.insert("passphrase".into(), json!(self.passphrase));
        } else if cert.is_empty() && had_passphrase {
            o.insert("passphrase".into(), json!(""));
        }
        Ok(Value::Object(o))
    }
}

/// The server's suggestion (`GET /mumble/config`, MUMBLE-49).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub host: String,
    pub port: u16,
    pub channel: String,
}

/// The panel's own state.
#[derive(Resource, Default)]
pub struct PanelState {
    pub tab: Tab,
    pub settings_open: bool,
    pub draft: Draft,
    pub recording: Option<HotkeyField>,
    seen_seq: u64,
    watching: bool,
    pub alert_msg: Option<String>,
    suggestion: Option<Suggestion>,
    suggest_task: Option<bevy::tasks::Task<pa_client_core::http::Reply>>,
    suggest_asked: bool,
    /// The window's width (`pa-mb-win-w`), kept over sessions.
    pub width: WidthPref,
}

/// The prefs key of the Mumble window's width (`"512px"`, as the TypeScript's `localStorage`).
pub const WIDTH_KEY: &str = "pa-mb-win-w";
/// The window's default width.
pub const DEFAULT_W: f32 = 24.0 * tok::REM;
/// The narrowest it can be dragged.
pub const MIN_W: f32 = 18.0 * tok::REM;

/// A window width the reader drags and the next session keeps (native/ 8ec604a8). A drag changes
/// the width on every frame the pointer moves and on none after it, so "changed in this frame and
/// not dragging" is never true for one: the change is remembered until the pointer is let go, and
/// written then — not when the window is next closed, which a quit never does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WidthPref {
    /// As last dragged, or as stored.
    pub width: Option<f32>,
    loaded: bool,
    unsaved: bool,
}

impl WidthPref {
    /// Reads the stored width once.
    pub fn load(&mut self, prefs: &crate::store::Prefs) {
        if !std::mem::replace(&mut self.loaded, true) {
            self.width = stored_width(prefs.get(WIDTH_KEY).as_deref());
        }
    }

    /// Takes the window's width after a frame; true when it should be [`save`](Self::save)d now: a
    /// drag changed it and the pointer is up. A change while the pointer is up (the default
    /// learned on a first run, a clamp to a narrow window) is kept for the run and not written.
    pub fn update(&mut self, width: f32, pointer_down: bool) -> bool {
        if width <= 0.0 {
            return false;
        }
        let w = width.round();
        if self.width.map(f32::round) != Some(w) {
            if self.width.is_some() && pointer_down {
                self.unsaved = true;
            }
            self.width = Some(w);
        }
        self.unsaved && !pointer_down
    }

    /// Writes an unsaved width (whole pixels).
    pub fn save(&mut self, prefs: &crate::store::Prefs) {
        if std::mem::take(&mut self.unsaved)
            && let Some(w) = self.width
        {
            prefs.set(WIDTH_KEY, &format!("{}px", w.round()));
        }
    }
}

/// The window, `width` wide on its first frame in a run (egui keeps a dragged one after that).
fn window(screen: egui::Rect, width: f32, max_w: f32) -> egui::Window<'static> {
    egui::Window::new("Mumble")
        .id(egui::Id::new("pa-mumble"))
        .title_bar(false)
        // Wider by dragging its edge, and kept over sessions (`pa-mb-win-w`).
        .resizable([true, false])
        .collapsible(false)
        .default_pos(egui::pos2(screen.right() - width - 16.0, 56.0))
        .default_width(width)
        .min_width(MIN_W)
        .max_width(max_w)
        .frame(kit::panel_frame())
}

/// A stored width (`"512px"` or a bare number): positive and finite, or nothing.
pub fn stored_width(text: Option<&str>) -> Option<f32> {
    let t = text?.trim();
    t.strip_suffix("px")
        .unwrap_or(t)
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|w| w.is_finite() && *w > 0.0)
}

/// MUMBLE-45: the error while not connected, else `Connected — <host>`, `Connecting…`, `Off` (a
/// host is set), `Not configured — open ⚙`.
pub fn status_line(s: &VoiceState) -> String {
    match s.error.as_deref().filter(|e| !e.is_empty() && !s.connected) {
        Some(e) => e.to_owned(),
        None if s.connected => format!("Connected — {}", s.host),
        None if s.connecting => "Connecting…".to_owned(),
        None if !s.host.is_empty() => "Off".to_owned(),
        None => "Not configured — open ⚙".to_owned(),
    }
}

/// MUMBLE-54: `off` at 0, else `<g.toFixed(g<10 ? 1 : 0)>x`.
pub fn boost_readout(g: f32) -> String {
    if g <= 0.0 {
        "off".into()
    } else if g < 10.0 {
        format!("{g:.1}x")
    } else {
        format!("{g:.0}x")
    }
}

fn pct(v: f32) -> String {
    format!("{}%", (v * 100.0).round())
}

/// When a device list is empty the engine has not enumerated yet.
fn entries(v: &[pa_audio::DeviceInfo]) -> Vec<DeviceEntry> {
    v.iter()
        .map(|d| DeviceEntry {
            id: d.id.clone(),
            label: d.label.clone(),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut mumble: ResMut<Mumble>,
    mut st: ResMut<PanelState>,
    mut audio: ResMut<SharedAudio>,
    engine: Option<Res<pa_client_core::audio::AudioEngineRes>>,
    access: Option<Res<pa_client_core::server_io::ServerAccess>>,
) -> Result {
    let mut open = panels.is_open(ids::MUMBLE);
    let ctx = contexts.ctx_mut()?.clone();
    let connected = mumble.model.state.as_ref().is_some_and(|s| s.connected);
    let want = open && connected && !st.settings_open;
    if want != st.watching {
        st.watching = want;
        mumble.handle.watch_level(want);
        if let Some(e) = engine.as_deref() {
            e.handle.watch_devices(open);
        }
    }
    if !open {
        st.recording = None;
        return Ok(());
    }
    // MUMBLE-49: ask the server once for a suggestion, when the form shows an empty host.
    if st.settings_open && st.draft.host.trim().is_empty() && !st.suggest_asked {
        st.suggest_asked = true;
        if let Some(a) = access.as_deref() {
            st.suggest_task = Some(pa_client_core::http::spawn(
                a,
                pa_client_core::http::Request::new("GET", "/mumble/config"),
            ));
        }
    }
    if let Some(t) = st.suggest_task.as_mut()
        && let Some(r) = pa_client_core::http::poll(t)
    {
        st.suggest_task = None;
        let v = r.json();
        let host = v.get("host").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        if r.ok() && !host.is_empty() {
            st.suggestion = Some(Suggestion {
                host,
                port: v
                    .get("port")
                    .and_then(Value::as_u64)
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|p| *p > 0)
                    .unwrap_or(DEFAULT_PORT),
                channel: v.get("channel").and_then(Value::as_str).unwrap_or("").to_owned(),
            });
        }
    }
    let devices = engine.as_deref().map(|e| e.handle.devices()).unwrap_or_default();
    let state = mumble.model.state.clone().unwrap_or_else(|| VoiceState {
        enabled: false,
        suspended: false,
        connected: false,
        connecting: false,
        mic_on: false,
        deafened: false,
        mic_gain: 1.0,
        mic_threshold: 0.0,
        master: 1.0,
        channel: 0,
        channel_name: String::new(),
        registered: false,
        join_alerts: false,
        noise_filter: false,
        host: String::new(),
        error: None,
        notice: None,
        notice_hint: None,
        gave_up: false,
    });
    let mut intents: Vec<Intent> = Vec::new();
    let mut device_change = None;
    let screen = ctx.content_rect();
    st.width.load(&audio.prefs);
    let max_w = (screen.width() * 0.6).max(MIN_W);
    let width = st.width.width.unwrap_or(DEFAULT_W).clamp(MIN_W, max_w);
    let shown = window(screen, width, max_w).show(&ctx, |ui| {
        // The whole width the edge was dragged to, not just what the content needs.
        ui.set_min_width(ui.available_width());
        egui::Frame::new()
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🎧 Mumble").size(16.0).color(tok::TEXT_BRIGHT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if kit::close_button(ui).clicked() {
                            open = false;
                        }
                    });
                });
            });
        egui::Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
            header(ui, &mut mumble, &mut st, &state);
            if let Some(f) = &mumble.fatal {
                ui.label(RichText::new(f).size(12.5).color(NOTE));
            }
            if st.settings_open {
                settings_view(ui, &mut mumble, &mut st);
            } else {
                main_view(
                    ui,
                    &mumble,
                    &mut st,
                    &state,
                    &devices,
                    &audio,
                    &mut intents,
                    &mut device_change,
                );
            }
        });
    });
    // The window's own width: what `default_width` sizes on the next start.
    let shown_w = shown.map_or(0.0, |r| r.response.rect.width());
    if st.width.update(shown_w, ctx.input(|i| i.pointer.any_down())) {
        st.width.save(&audio.prefs);
    }
    // Execute what the panel asked for.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    for i in intents {
        mumble.model.on_intent(&i, now);
        match i {
            Intent::Mic(on) => mumble.handle.set_mic(on),
            Intent::Deaf(on) => mumble.handle.set_deaf(on),
            Intent::UserVolume(n, v) => mumble.handle.set_user_volume(&n, v),
            Intent::UserMute(n, m) => mumble.handle.set_user_muted(&n, m),
            Intent::ReportChannel(_) => {}
        }
    }
    // MUMBLE-59: picking a device switches the live capture or sink and stores `pa-zv-*`.
    if let Some((input, output)) = device_change {
        let before = audio.settings.clone();
        let mut next = before.clone();
        if let Some(i) = input {
            next.mic_id = i;
        }
        if let Some(o) = output {
            next.speaker_id = o;
        }
        if audio.set(next.clone())
            && let Some(e) = engine.as_deref()
        {
            crate::audio_panel::apply_devices(&e.handle, &before, &next);
        }
    }
    if let Some(msg) = st.alert_msg.clone()
        && kit::dialog(&ctx, "pa-mb-alert", "Mumble", &msg, &[("OK", Tone::Primary)]).is_some()
    {
        st.alert_msg = None;
    }
    panels.set(ids::MUMBLE, open);
    if want {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    Ok(())
}

fn header(ui: &mut Ui, mumble: &mut Mumble, st: &mut PanelState, s: &VoiceState) {
    kit::inset_frame()
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                if s.connected {
                    ui.painter()
                        .circle_filled(dot.center(), 7.0, tok::LIVE_DARK.gamma_multiply(0.3));
                    ui.painter().circle_filled(dot.center(), 5.0, tok::LIVE_DARK);
                } else {
                    ui.painter()
                        .circle_filled(dot.center(), 5.0, Color32::from_rgb(0x52, 0x55, 0x56));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new("Mumble").color(tok::TEXT));
                    let bad = s.error.as_deref().is_some_and(|e| !e.is_empty()) && !s.connected;
                    let line = status_line(s);
                    ui.add(
                        egui::Label::new(RichText::new(&line).size(12.0).color(if bad {
                            Color32::from_rgb(0xe0, 0x88, 0x94)
                        } else {
                            tok::DIM
                        }))
                        .truncate(),
                    )
                    .on_hover_text(line);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut on = s.enabled;
                    let label = if on { "On" } else { "Off" };
                    if kit::toggle(ui, &mut on, label).on_hover_text("Mumble voice").changed() {
                        mumble.handle.set_enabled(on);
                    }
                    let r = kit::button(ui, "⚙", if st.settings_open { Tone::Primary } else { Tone::Plain })
                        .on_hover_text("Server, identity and connection settings");
                    if r.clicked() {
                        st.settings_open = !st.settings_open;
                        st.recording = None;
                        if st.settings_open {
                            st.draft = Draft::from(&mumble.settings);
                            st.suggest_asked = false;
                            st.suggestion = None;
                        }
                    }
                });
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn main_view(
    ui: &mut Ui,
    mumble: &Mumble,
    st: &mut PanelState,
    s: &VoiceState,
    devices: &pa_audio::Devices,
    audio: &SharedAudio,
    out: &mut Vec<Intent>,
    device_change: &mut Option<(Option<String>, Option<String>)>,
) {
    let connected = s.connected;
    ui.add_space(8.0);
    // Everything that needs the connection is dimmed while there is none (`.off`).
    ui.add_enabled_ui(connected, |ui| {
        ui.horizontal_wrapped(|ui| {
            let tip = if s.mic_on {
                "Mute your microphone"
            } else if s.deafened {
                "Unmute — this also un-silences everyone"
            } else {
                "Your microphone is muted"
            };
            // Lit red = OFF (MUMBLE-54).
            if kit::button(ui, "🎤 Mic", if s.mic_on { Tone::Plain } else { Tone::Primary })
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
            if kit::button(ui, "🔊 Sound", if s.deafened { Tone::Primary } else { Tone::Plain })
                .on_hover_text(tip)
                .clicked()
            {
                out.push(Intent::Deaf(!s.deafened));
            }
            if !s.registered
                && kit::button(ui, "Register me", Tone::Plain)
                    .on_hover_text("Ask the server to register this identity")
                    .clicked()
            {
                mumble.handle.register_self();
            }
        });
        ui.add_space(4.0);
        let w = ui.available_width() - 4.5 * tok::REM - 8.0;
        let (mut input, mut output) = (None, None);
        if let Some(id) = row(ui, "Mic", |ui| {
            device_picker(ui, "pa-mb-mic", &entries(&devices.inputs), &audio.settings.mic_id, w)
        }) {
            input = Some(id);
        }
        if let Some(id) = row(ui, "Speaker", |ui| {
            device_picker(
                ui,
                "pa-mb-spk",
                &entries(&devices.outputs),
                &audio.settings.speaker_id,
                w,
            )
        }) {
            output = Some(id);
        }
        if input.is_some() || output.is_some() {
            *device_change = Some((input, output));
        }
        let mut g = (s.mic_gain * 100.0).round();
        let changed = row(ui, "Mic boost", |ui| {
            let readout = boost_readout(s.mic_gain);
            let w = ui.available_width() - 44.0;
            ui.spacing_mut().slider_width = w;
            let r = ui
                .add(egui::Slider::new(&mut g, 0.0..=2000.0).step_by(5.0).show_value(false))
                .changed();
            let tip = if s.mic_gain > 0.0 {
                let db = 20.0 * s.mic_gain.log10();
                format!("{}{:.1} dB", if db < 0.0 { '-' } else { '+' }, db.abs())
            } else {
                String::new()
            };
            let l = ui.label(RichText::new(readout).size(12.0).color(tok::MUTED));
            if !tip.is_empty() {
                l.on_hover_text(tip);
            }
            r
        });
        if changed {
            mumble.handle.set_mic_gain((g / 100.0).clamp(0.0, 20.0));
        }
        let mut m = (s.master * 100.0).round();
        if row(ui, "Volume", |ui| slider(ui, &mut m, 0.0..=200.0)) {
            mumble.handle.set_master((m / 100.0).clamp(0.0, 2.0));
        }
        let mut t = (s.mic_threshold * 100.0).round();
        if row(ui, "Threshold", |ui| slider(ui, &mut t, 0.0..=100.0)) {
            mumble.handle.set_mic_threshold((t / 100.0).clamp(0.0, 1.0));
        }
        row(ui, "Level", |ui| {
            level_meter(ui, ui.available_width(), mumble.level, s.mic_threshold)
        });
        let mut nf = s.noise_filter;
        if ui.checkbox(&mut nf, "Noise filter").changed() {
            mumble.handle.set_noise_filter(nf);
        }
    });
    // The tabs, with the unseen counter.
    let log = &mumble.model.log;
    let newest = log.newest_seq();
    if newest < st.seen_seq {
        st.seen_seq = 0;
    }
    if st.tab == Tab::Activity {
        st.seen_seq = newest;
    }
    let unseen = log.unseen(st.seen_seq);
    let act = if unseen > 0 {
        format!("Activity ({unseen})")
    } else {
        "Activity".to_owned()
    };
    ui.add_space(8.0);
    let mut tab = st.tab;
    if kit::segmented(
        ui,
        &mut tab,
        &[(Tab::Channels, "Channels"), (Tab::Activity, act.as_str())],
    ) {
        st.tab = tab;
    }
    ui.add_space(4.0);
    kit::inset_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical()
            .id_salt(("pa-mb-well", st.tab == Tab::Channels))
            .max_height(16.0 * tok::REM)
            .auto_shrink([false, false])
            .show(ui, |ui| match st.tab {
                Tab::Channels => ui.add_enabled_ui(connected, |ui| tree(ui, mumble, s, out)).inner,
                Tab::Activity => activity(ui, mumble, connected),
            });
    });
    ui.add_space(6.0);
    // A preference stays settable while the connection is off.
    let mut alerts = s.join_alerts;
    if ui
        .checkbox(&mut alerts, "Join/leave alerts")
        .on_hover_text("A notification when someone joins or leaves your channel")
        .changed()
    {
        mumble.handle.set_join_alerts(alerts);
    }
    if let Some((n, _)) = &mumble.alert {
        kit::inset_frame().show(ui, |ui| {
            ui.label(RichText::new(&n.title).strong().size(12.5));
            ui.label(RichText::new(&n.body).size(12.0).color(tok::MUTED));
        });
    }
    // MUMBLE-24: the refusal note.
    if let Some(n) = s.notice.as_deref() {
        let text = match s.notice_hint.as_deref() {
            Some(h) if !h.is_empty() => format!("{n} — {h}."),
            _ => n.to_owned(),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(text).size(12.5).color(NOTE));
            if ui.small_button("✕").on_hover_text("Dismiss").clicked() {
                mumble.handle.clear_notice();
            }
        });
    }
}

/// MUMBLE-41, 42: the tree. A channel row joins on click (not our own); `⋯` (or a right click)
/// opens `→ Join` and `👂 Listen` / `👂 Stop listening`; members sorted by name; ears dashed.
fn tree(ui: &mut Ui, mumble: &Mumble, s: &VoiceState, out: &mut Vec<Intent>) {
    let roster: &Roster = &mumble.model.roster;
    if roster.channels.is_empty() {
        ui.label(
            RichText::new(if s.connected { "No channels." } else { "Not connected." })
                .size(13.0)
                .color(tok::DIM),
        );
        return;
    }
    let my = s.channel;
    for (ch, depth) in roster.walk() {
        let indent = 8.0 + depth as f32 * 16.0;
        let mut members: Vec<&User> = roster.users.iter().filter(|u| u.channel == ch.id).collect();
        members.sort_by(|a, b| locale_compare(&a.name, &b.name));
        let is_mine = ch.id == my;
        let can_listen = roster.can_listen(ch.id, my);
        let listening = roster.is_listening(ch.id);
        let r = ui
            .horizontal(|ui| {
                ui.add_space(indent);
                let label = RichText::new(&ch.name).size(14.0).color(if is_mine {
                    tok::TEXT
                } else {
                    Color32::from_rgb(0xca, 0xc8, 0xc3)
                });
                let r = ui.add(egui::Label::new(label).sense(Sense::click()).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !is_mine || can_listen || listening {
                        ui.menu_button("…", |ui| {
                            if !is_mine && ui.button("→ Join").on_hover_text(format!("Join {}", ch.name)).clicked() {
                                mumble.handle.join(ch.id);
                                ui.close();
                            }
                            if listening {
                                if ui.button("👂 Stop listening").clicked() {
                                    mumble.handle.listen(ch.id, false);
                                    ui.close();
                                }
                            } else if can_listen
                                && ui
                                    .button("👂 Listen")
                                    .on_hover_text(format!(
                                        "Hear {} as well as your own channel, without leaving it",
                                        ch.name
                                    ))
                                    .clicked()
                            {
                                mumble.handle.listen(ch.id, true);
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text(format!("Options for {}", ch.name));
                    }
                    if !members.is_empty() {
                        ui.label(RichText::new(members.len().to_string()).size(12.0).color(tok::DIM));
                    }
                });
                r
            })
            .inner;
        if is_mine {
            ui.painter()
                .rect_filled(r.rect.expand(1.0), 4, Color32::from_white_alpha(6));
        }
        if r.clicked() && !is_mine {
            mumble.handle.join(ch.id);
        }
        for u in members {
            user_row(ui, mumble, u, indent + 16.0, out);
        }
        let mut ears: Vec<&User> = roster
            .users
            .iter()
            .filter(|u| u.listening.contains(&ch.id) && u.channel != ch.id)
            .collect();
        ears.sort_by(|a, b| locale_compare(&a.name, &b.name));
        for u in ears {
            let me = u.session == roster.me;
            let from = roster
                .channel(u.channel)
                .map(|c| format!(" from {}", c.name))
                .unwrap_or_default();
            let tip = if me {
                format!("You are listening in here{from} — click to stop")
            } else {
                format!("{} is listening in here{from}", u.name)
            };
            let r = ui
                .horizontal(|ui| {
                    ui.add_space(indent + 16.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("👂 {}", u.name))
                                .italics()
                                .size(13.0)
                                .color(if me { ME } else { tok::MUTED }),
                        )
                        .sense(if me { Sense::click() } else { Sense::hover() }),
                    )
                })
                .inner
                .on_hover_text(tip);
            if me && r.clicked() {
                mumble.handle.listen(ch.id, false);
            }
        }
    }
}

/// The two state icons (`applyStateIcon`): off, forced by an admin, tooltip.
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

fn slash(ui: &Ui, r: egui::Rect, color: Color32) {
    let c = r.center();
    let d = vec2(r.width() * 0.55, -r.height() * 0.3);
    ui.painter()
        .line_segment([c - d, c + d], Stroke::new(4.0, Color32::from_black_alpha(140)));
    ui.painter().line_segment([c - d, c + d], Stroke::new(2.0, color));
}

/// MUMBLE-35, 37: a user: the talking dot, the name (ours in blue), state icons, and for others a
/// local mute and a volume (0..200 % in quarters).
fn user_row(ui: &mut Ui, mumble: &Mumble, u: &User, indent: f32, out: &mut Vec<Intent>) {
    let roster = &mumble.model.roster;
    let me = u.session == roster.me;
    let talking = roster.talking.contains(&u.session);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
        if talking {
            ui.painter()
                .circle_filled(dot.center(), 7.0, tok::LIVE_DARK.gamma_multiply(0.3));
        }
        ui.painter().circle_filled(
            dot.center(),
            4.5,
            if talking {
                tok::LIVE_DARK
            } else {
                Color32::from_rgb(0x42, 0x3f, 0x3b)
            },
        );
        let tip = if u.registered() {
            format!("{} — registered on the server", u.name)
        } else {
            u.name.clone()
        };
        ui.add(
            egui::Label::new(RichText::new(&u.name).size(13.5).color(if me {
                ME
            } else {
                Color32::from_rgb(0xf0, 0xee, 0xea)
            }))
            .truncate(),
        )
        .on_hover_text(tip);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !me {
                let cur = mumble.model.user_volumes.get(&u.name).copied().unwrap_or(1.0);
                egui::ComboBox::from_id_salt(("pa-mb-vol", u.session))
                    .selected_text(pct(cur))
                    .width(64.0)
                    .show_ui(ui, |ui| {
                        let mut opts: Vec<f32> = (0..=8).map(|i| i as f32 * 0.25).collect();
                        if !opts.iter().any(|x| (x - cur).abs() < 0.005) {
                            opts.push(cur);
                            opts.sort_by(f32::total_cmp);
                        }
                        for v in opts {
                            if ui.selectable_label((v - cur).abs() < 0.005, pct(v)).clicked() {
                                out.push(Intent::UserVolume(u.name.clone(), v));
                            }
                        }
                    })
                    .response
                    .on_hover_text(format!("Volume for {}", u.name));
                let muted = mumble.model.muted.contains(&u.name);
                let r = ui
                    .add(egui::Button::new("🔊").fill(if muted { tok::PRIMARY } else { tok::RAISED }))
                    .on_hover_text(if muted {
                        "Unmute this user for you"
                    } else {
                        "Mute this user for you"
                    });
                if muted {
                    slash(ui, r.rect.shrink(4.0), SLASH);
                }
                if r.clicked() {
                    out.push(Intent::UserMute(u.name.clone(), !muted));
                }
            }
            for (glyph, off, forced, tip) in state_icons(u).into_iter().rev() {
                let r = ui
                    .label(
                        RichText::new(glyph)
                            .size(12.0)
                            .color(if off { tok::TEXT } else { tok::MUTED }),
                    )
                    .on_hover_text(tip);
                if off {
                    slash(ui, r.rect, if forced { tok::HIGHLIGHT } else { SLASH });
                }
            }
        });
    });
}

/// MUMBLE-43: newest first, `HH:MM` (full time on hover), the name, the verdict.
fn activity(ui: &mut Ui, mumble: &Mumble, connected: bool) {
    let entries = mumble.model.log.newest_first();
    if entries.is_empty() {
        ui.label(
            RichText::new(if connected {
                "Nothing has happened yet."
            } else {
                "Not connected."
            })
            .size(13.0)
            .color(tok::DIM),
        );
        return;
    }
    let offset = chrono::Local::now().offset().local_minus_utc() / 60;
    for e in entries {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(pa_mumble::view::format_hhmm(e.ts, offset))
                    .size(12.0)
                    .color(tok::DIM),
            )
            .on_hover_text(pa_mumble::view::format_full(e.ts, offset));
            ui.label(
                RichText::new(&e.name)
                    .size(13.0)
                    .color(Color32::from_rgb(0xca, 0xc8, 0xc3)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let color = match e.kind {
                    ActivityKind::Joined => tok::LIVE_DARK,
                    ActivityKind::Left => tok::DIM,
                    ActivityKind::Moved => Color32::from_rgb(0x7e, 0xa9, 0xc4),
                    ActivityKind::Muted | ActivityKind::Deafened => tok::WARN,
                    ActivityKind::Unmuted | ActivityKind::Undeafened => tok::MUTED,
                };
                ui.label(RichText::new(e.text()).size(12.5).color(color))
                    .on_hover_text(e.tooltip(offset));
            });
        });
    }
}

fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str, max: usize, password: bool) -> egui::Response {
    kit::caption(ui, label);
    ui.add(
        egui::TextEdit::singleline(text)
            .char_limit(max)
            .password(password)
            .hint_text(RichText::new(hint).color(tok::DIM))
            .desired_width(ui.available_width())
            .background_color(tok::DEEP_INSET)
            .margin(Margin::symmetric(8, 6)),
    )
}

/// The recording field (MUMBLE-58): click, press a combination; Backspace clears, Esc keeps.
fn hotkey_field(ui: &mut Ui, st: &mut PanelState, which: HotkeyField, label: &str) {
    kit::caption(ui, label);
    let recording = st.recording == Some(which);
    let value = match which {
        HotkeyField::Mic => st.draft.hotkey_mic.clone(),
        HotkeyField::Deafen => st.draft.hotkey_deafen.clone(),
    };
    let text = if recording {
        "Press keys…".to_owned()
    } else if value.is_empty() {
        "(none — click, then press keys)".to_owned()
    } else {
        value
    };
    let r = ui.add_sized(
        vec2(ui.available_width(), 30.0),
        egui::Button::new(RichText::new(text).color(if recording { tok::HIGHLIGHT } else { tok::TEXT }))
            .fill(tok::DEEP_INSET),
    );
    if r.clicked() {
        st.recording = if recording { None } else { Some(which) };
    }
    if recording {
        let keys: Vec<(egui::Key, egui::Modifiers)> = ui.input_mut(|i| {
            let mut got = Vec::new();
            i.events.retain(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    got.push((*key, *modifiers));
                    false
                }
                _ => true,
            });
            got
        });
        for (k, m) in keys {
            let slot = match which {
                HotkeyField::Mic => &mut st.draft.hotkey_mic,
                HotkeyField::Deafen => &mut st.draft.hotkey_deafen,
            };
            match record(k, m) {
                Recorded::Cancelled => st.recording = None,
                Recorded::Cleared => {
                    slot.clear();
                    st.recording = None;
                }
                Recorded::Set(a) => {
                    *slot = a;
                    st.recording = None;
                }
                Recorded::Ignored => {}
            }
        }
    }
}

fn settings_view(ui: &mut Ui, mumble: &mut Mumble, st: &mut PanelState) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if kit::button(ui, "◀", Tone::Plain)
            .on_hover_text("Back to the channel tree")
            .clicked()
        {
            st.settings_open = false;
            st.recording = None;
        }
        ui.label(RichText::new("Mumble settings").color(tok::TEXT));
    });
    ui.separator();
    let (had_pw, had_pp) = mumble.secrets_stored;
    ScrollArea::vertical().max_height(26.0 * tok::REM).show(ui, |ui| {
        let d = &mut st.draft;
        field(ui, "Server", &mut d.host, "mumble.example.com", 255, false);
        if d.host.trim().is_empty()
            && let Some(s) = st.suggestion.clone()
        {
            ui.horizontal(|ui| {
                kit::caption(ui, "Suggested:");
                if ui.link(format!("{}:{}", s.host, s.port)).clicked() {
                    d.host = s.host.clone();
                    d.port = s.port.to_string();
                    if !s.channel.is_empty() && d.channel.is_empty() {
                        d.channel = s.channel.clone();
                    }
                }
            });
        }
        field(ui, "Port", &mut d.port, "64738", 5, false);
        field(ui, "Your name", &mut d.username, "(your display name)", 64, false);
        field(ui, "Channel", &mut d.channel, "(stay where you land)", 128, false);
        field(ui, "Server password", &mut d.password, if had_pw { "••••••••" } else { "(none)" }, 128, true);
        field(ui, "Identity (path to a .p12 file)", &mut d.cert_path, "(none — connect as a guest)", 4096, false);
        if !d.cert_path.is_empty() && ui.button("Clear").clicked() {
            d.cert_path.clear();
            d.passphrase.clear();
        }
        field(ui, "Passphrase", &mut d.passphrase, if had_pp { "••••••••" } else { "(none)" }, 128, true);
        kit::caption(ui, "Use the certificate your Mumble client exports (Configure → Certificate Wizard → Export). Without one you connect as an unregistered guest.");
        hotkey_field(ui, st, HotkeyField::Mic, "Mute-mic hotkey");
        hotkey_field(ui, st, HotkeyField::Deafen, "Silence-everyone hotkey");
        kit::caption(ui, "Press a combination with Ctrl, Alt or Super (or an F-key alone); Backspace clears, Esc keeps the current one. Works while this window is focused.");
        ui.checkbox(&mut st.draft.auto_connect, "Connect on start");
        ui.add_space(6.0);
        if kit::button_wide(ui, "Save Mumble settings", Tone::Plain).clicked() {
            match st.draft.to_patch(had_pp) {
                // MUMBLE-57: Save always reconnects.
                Ok(patch) => {
                    mumble.handle.save_settings(patch);
                    st.draft.password.clear();
                    st.draft.passphrase.clear();
                    st.settings_open = false;
                }
                Err(msg) => st.alert_msg = Some(msg.to_owned()),
            }
        }
    });
}

/// MUMBLE-04: the certificate question (`Trust and Connect` / `Cancel`, default Cancel).
pub fn trust_dialog(mut contexts: EguiContexts, mumble: Res<Mumble>) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let Ok(mut q) = mumble.trust.lock() else { return Ok(()) };
    // A connection that gave up dropped its receiver: skip those questions.
    while q.front().is_some_and(|(_, tx)| tx.is_closed()) {
        q.pop_front();
    }
    let Some((prompt, _)) = q.front() else { return Ok(()) };
    let (title, message, detail) = prompt.dialog_texts("voice server");
    let text = format!("{message}\n\n{detail}");
    if let Some(i) = kit::dialog(
        &ctx,
        "pa-mb-trust",
        &title,
        &text,
        &[("Trust and Connect", Tone::Primary), ("Cancel", Tone::Plain)],
    ) && let Some((_, tx)) = q.pop_front()
    {
        let _ = tx.send(i == 0);
    }
    Ok(())
}

/// The window when there is no engine to run voice on.
pub fn unavailable(mut contexts: EguiContexts, mut panels: ResMut<Panels>) -> Result {
    let mut open = panels.is_open(ids::MUMBLE);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let screen = ctx.content_rect();
    kit::panel(
        &ctx,
        "pa-mumble",
        "🎧 Mumble",
        &mut open,
        egui::pos2(screen.right() - 380.0, 56.0),
        330.0,
        |ui| {
            ui.label("Voice is unavailable: the audio engine did not start on this machine.");
        },
    );
    panels.set(ids::MUMBLE, open);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drag of the window's edge: the width moves while the pointer is held and stands still
    /// afterwards. The save is owed once, on the first frame the pointer is up, with the last width;
    /// and the next session opens at it.
    #[test]
    fn a_dragged_width_is_saved_when_the_pointer_is_let_go() {
        let prefs = crate::store::Prefs::memory();
        let mut p = WidthPref::default();
        p.load(&prefs);
        assert_eq!(p.width, None);
        assert!(!p.update(DEFAULT_W, false), "the first frame learns the default");
        assert_eq!(p.width, Some(DEFAULT_W.round()));
        for w in [410.0, 430.0, 455.4] {
            assert!(!p.update(w, true), "not while the pointer is held");
        }
        assert!(p.update(455.4, false), "the frame after the release");
        p.save(&prefs);
        assert!(!p.update(455.4, false), "and once only");
        assert_eq!(prefs.get(WIDTH_KEY).as_deref(), Some("455px"));
        let mut next = WidthPref::default();
        next.load(&prefs);
        assert_eq!(next.width, Some(455.0));
        // A clamp to a narrow window with the pointer up is kept for the run, not written.
        assert!(!next.update(300.0, false));
        next.save(&prefs);
        assert_eq!(prefs.get(WIDTH_KEY).as_deref(), Some("455px"));
    }

    /// The width the window measures on its first frame is the width it was opened at, so a
    /// stored width comes back as it was and does not creep by a frame's margins every session.
    #[test]
    fn the_measured_width_is_the_width_it_opened_at() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 900.0));
        let mut measured = 0.0;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx();
                if let Some(r) = window(screen, 455.0, 1000.0).show(ctx, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label("x");
                }) {
                    measured = r.response.rect.width();
                }
            });
            // Nothing renders here: the textures are not uploaded anywhere.
            out.textures_delta.clear();
        }
        assert_eq!(measured.round(), 455.0);
    }

    #[test]
    fn stored_widths() {
        assert_eq!(stored_width(Some("512px")), Some(512.0));
        assert_eq!(stored_width(Some(" 400 ")), Some(400.0));
        assert_eq!(stored_width(Some("garbage")), None);
        assert_eq!(stored_width(Some("-3px")), None);
        assert_eq!(stored_width(Some("NaN")), None);
        assert_eq!(stored_width(None), None);
    }

    #[test]
    fn mumble_45_status_line() {
        let mut s = VoiceState {
            enabled: true,
            suspended: false,
            connected: false,
            connecting: false,
            mic_on: true,
            deafened: false,
            mic_gain: 4.0,
            mic_threshold: 0.0,
            master: 1.0,
            channel: 0,
            channel_name: String::new(),
            registered: false,
            join_alerts: false,
            noise_filter: false,
            host: String::new(),
            error: None,
            notice: None,
            notice_hint: None,
            gave_up: false,
        };
        assert_eq!(status_line(&s), "Not configured — open ⚙");
        s.host = "m.example".into();
        assert_eq!(status_line(&s), "Off");
        s.connecting = true;
        assert_eq!(status_line(&s), "Connecting…");
        s.error = Some("rejected: wrong password".into());
        assert_eq!(status_line(&s), "rejected: wrong password");
        s.connected = true;
        assert_eq!(status_line(&s), "Connected — m.example");
    }

    #[test]
    fn mumble_54_boost_readout() {
        assert_eq!(boost_readout(0.0), "off");
        assert_eq!(boost_readout(4.0), "4.0x");
        assert_eq!(boost_readout(12.0), "12x");
    }

    #[test]
    fn mumble_48_57_58_save_rules() {
        let mut d = Draft {
            port: String::new(),
            ..Default::default()
        };
        assert_eq!(d.to_patch(false).unwrap()["port"], 64738);
        for bad in ["0", "65536", "12x", "-1", "1.5"] {
            d.port = bad.into();
            assert!(d.to_patch(false).is_err(), "{bad}");
        }
        d.port = " 443 ".into();
        assert_eq!(d.to_patch(false).unwrap()["port"], 443);
        d.hotkey_mic = "Ctrl+M".into();
        d.hotkey_deafen = "Ctrl+M".into();
        assert!(d.to_patch(false).is_err());
        d.hotkey_deafen.clear();
        let p = d.to_patch(true).unwrap();
        assert!(p.get("password").is_none());
        assert_eq!(p["passphrase"], "", "no identity: a stored passphrase is dropped");
        assert_eq!(p["certPath"], Value::Null);
        d.cert_path = "/a.p12".into();
        assert!(
            d.to_patch(true).unwrap().get("passphrase").is_none(),
            "blank keeps what is stored"
        );
    }
}
