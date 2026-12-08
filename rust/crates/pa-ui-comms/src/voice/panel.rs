//! The Mumble window (`voice/MumbleUI.ts`, `MumbleSettingsUI.ts`; MUMBLE-02, 17, 18, 20-24, 35,
//! 36, 41-45, 48, 49, 54, 57-59): the header card (live dot, `Mumble`, status line, ⚙, the enable
//! switch), `🎤 Mic` / `🔊 Sound` / `Register me`, device pickers, `Mic boost` / `Volume` /
//! `Threshold` and the level meter, `Noise filter`, the Channels / Activity tabs, `Join/leave
//! alerts`, the refusal note; the settings view; and the certificate prompt (MUMBLE-04).

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Color32};
use pa_client_core::kit::{self, Tone, tok};
use pa_mumble::service::VoiceState;
use pa_mumble::settings::DEFAULT_PORT;
use serde_json::{Value, json};

use super::service::Mumble;
use crate::audio_panel::DeviceEntry;
use crate::ids;

/// The note's and the warning's amber (`#e0b062`).
pub(super) const NOTE: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x62);
/// A struck-through icon (`#ff5b6b`).
#[allow(dead_code)]
const SLASH: Color32 = Color32::from_rgb(0xff, 0x5b, 0x6b);
/// Our own name in the tree (`#9fd2ff`).
pub(super) const ME: Color32 = Color32::from_rgb(0x9f, 0xd2, 0xff);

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
#[derive(Resource)]
pub struct PanelState {
    pub tab: Tab,
    pub settings_open: bool,
    pub draft: Draft,
    pub recording: Option<HotkeyField>,
    pub(super) seen_seq: u64,
    pub(super) watching: bool,
    pub alert_msg: Option<String>,
    pub(super) suggestion: Option<Suggestion>,
    suggest_task: Option<bevy::tasks::Task<pa_client_core::http::Reply>>,
    suggest_asked: bool,
    /// The window's width (`pa-mb-win-w`), kept over sessions.
    pub width: WidthPref,
    /// The channel whose row menu is open, and the button it hangs from.
    pub(super) menu: Option<u32>,
    pub(super) menu_anchor: egui::Rect,
    /// Whether the platform has a keychain for the two secrets (the form warns when it has not).
    pub keychain_available: bool,
    /// Probe only: the device lists the comparison tool names, in place of an engine's.
    pub probe_devices: Option<(Vec<DeviceEntry>, Vec<DeviceEntry>)>,
    /// The certificate file a chooser is being asked for, while it is open.
    cert_task: Option<bevy::tasks::Task<Option<String>>>,
    /// Probe only: the suggestion the form shows in place of the server's answer.
    pub probe_suggestion: Option<Suggestion>,
    /// The form opens at its top: the next frame that draws it forgets its scroll position.
    pub(super) scroll_reset: bool,
}

impl Default for PanelState {
    fn default() -> Self {
        PanelState {
            tab: Tab::default(),
            settings_open: false,
            draft: Draft::default(),
            recording: None,
            seen_seq: 0,
            watching: false,
            alert_msg: None,
            suggestion: None,
            suggest_task: None,
            suggest_asked: false,
            width: WidthPref::default(),
            menu: None,
            menu_anchor: egui::Rect::NOTHING,
            keychain_available: true,
            probe_devices: None,
            cert_task: None,
            probe_suggestion: None,
            scroll_reset: false,
        }
    }
}

impl PanelState {
    /// The settings form opens: the draft from what is stored, the suggestion asked for afresh.
    pub fn open_settings(&mut self, stored: &pa_mumble::Settings) {
        self.draft = Draft::from(stored);
        self.scroll_reset = true;
        self.suggest_asked = self.probe_suggestion.is_some();
        self.suggestion = self.probe_suggestion.clone();
    }

    /// MUMBLE-49: ask the server once for a suggestion while the form shows an empty host, and
    /// take its answer.
    pub fn poll_suggestion(&mut self, access: Option<&pa_client_core::server_io::ServerAccess>) {
        if self.settings_open && self.draft.host.trim().is_empty() && !self.suggest_asked {
            self.suggest_asked = true;
            if let Some(a) = access {
                self.suggest_task = Some(pa_client_core::http::spawn(
                    a,
                    pa_client_core::http::Request::new("GET", "/mumble/config"),
                ));
            }
        }
        if let Some(t) = self.suggest_task.as_mut()
            && let Some(r) = pa_client_core::http::poll(t)
        {
            self.suggest_task = None;
            let v = r.json();
            let host = v.get("host").and_then(Value::as_str).unwrap_or("").trim().to_owned();
            if r.ok() && !host.is_empty() {
                self.suggestion = Some(Suggestion {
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
        if let Some(t) = self.cert_task.as_mut()
            && let Some(picked) = pa_client_core::http::poll(t)
        {
            self.cert_task = None;
            if let Some(path) = picked {
                self.draft.cert_path = path;
            }
        }
    }

    /// `Choose .p12…`: a system file dialog over the window; its answer lands in the draft.
    pub fn pick_cert(&mut self) {
        if self.cert_task.is_some() {
            return;
        }
        self.cert_task = Some(pa_client_core::http::spawn_future(async move {
            let dialog = rfd::AsyncFileDialog::new().add_filter("Certificate", &["p12", "pfx"]);
            let dialog = match pa_client_core::dialog_parent::parent() {
                Some(p) => dialog.set_parent(&p),
                None => dialog,
            };
            dialog.pick_file().await.map(|h| h.path().to_string_lossy().into_owned())
        }));
    }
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
    /// Probe only: the width the comparison tool wants, as if it were stored.
    pub fn probe_set(&mut self, width: Option<f32>) {
        self.width = width;
        self.loaded = true;
        self.unsaved = false;
    }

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

#[allow(dead_code)]
fn pct(v: f32) -> String {
    format!("{}%", (v * 100.0).round())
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
