//! The Mumble window, drawn into rectangles the way `MumbleUI.ts` / `MumbleSettingsUI.ts` lay it
//! out (their stylesheets are the measurements): a docked column on the right edge of the window,
//! the head, the header strip with its switch, the three buttons, the device and level rows, the
//! tabs over a well holding the tree or the log, the alerts checkbox and the refusal note — or,
//! behind the cog, the settings form. The data side (what a row says, what a click does) is
//! `panel.rs` and `service.rs`; this file only draws and senses.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Color32, CornerRadius, Id, Order, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use pa_client_core::kit::{self, tok};
use pa_mumble::model::locale_compare;
use pa_mumble::service::VoiceState;
use pa_mumble::view::{ActivityKind, Intent};
use pa_mumble::{Roster, User};

use super::panel::{
    DEFAULT_W, HotkeyField, MIN_W, NOTE, PanelState, ME, Tab, boost_readout, status_line,
};
use super::service::Mumble;
use crate::audio_panel::{DeviceEntry, device_options, device_shown, level_meter};
use crate::audio_settings::SharedAudio;
use crate::ids;
use crate::look::{self, Pen};

/// The compact column (`ui/dockWindow.ts` marks a window narrower than 21 rem).
pub const COMPACT_BELOW: f32 = 21.0 * tok::REM;

/// Every measurement that differs between the full window and the compact column.
#[derive(Clone, Copy)]
struct M {
    compact: bool,
    head_h: f32,
    head_top: f32,
    head_side: f32,
    pad_x: f32,
    pad_top: f32,
    pad_bottom: f32,
    master_pad_y: f32,
    master_pad_x: f32,
    master_gap: f32,
    sub_top: f32,
    /// Where the settings form's sub head sits under the strip (the compact column measures 3 px more).
    set_top: f32,
    row_gap: f32,
    label_w: f32,
    ctl_gap: f32,
    val_w: f32,
    tabs_top: f32,
    tabs_bottom: f32,
    tab_font: f32,
    tab_h: f32,
    well_pad: f32,
    ch_pad_y: f32,
    ch_pad_x: f32,
    step: f32,
    us_pad_y: f32,
    us_pad_x: f32,
    us_gap: f32,
    vol_w: f32,
    mu_pad: f32,
    ev_pad_y: f32,
    ev_pad_x: f32,
    ev_gap: f32,
}

impl M {
    fn new(width: f32) -> M {
        if width < COMPACT_BELOW {
            M {
                compact: true,
                head_h: 56.0,
                head_top: 8.0,
                head_side: 10.0,
                pad_x: 10.0,
                pad_top: 10.0,
                pad_bottom: 12.0,
                master_pad_y: 10.0,
                master_pad_x: 11.0,
                master_gap: 10.0,
                sub_top: 10.0,
                set_top: 13.0,
                row_gap: 7.0,
                label_w: 62.0,
                ctl_gap: 8.0,
                val_w: 52.0,
                tabs_top: 10.0,
                tabs_bottom: 6.0,
                tab_font: 16.4,
                tab_h: 28.0,
                well_pad: 5.0,
                ch_pad_y: 5.0,
                ch_pad_x: 6.0,
                step: 10.0,
                us_pad_y: 4.0,
                us_pad_x: 6.0,
                us_gap: 6.0,
                vol_w: 70.0,
                mu_pad: 4.0,
                ev_pad_y: 4.0,
                ev_pad_x: 6.0,
                ev_gap: 7.0,
            }
        } else {
            M {
                compact: false,
                head_h: 68.0,
                head_top: 15.0,
                head_side: 17.0,
                pad_x: 18.0,
                pad_top: 17.0,
                pad_bottom: 20.0,
                master_pad_y: 14.0,
                master_pad_x: 16.0,
                master_gap: 15.0,
                sub_top: 13.0,
                set_top: 13.0,
                row_gap: 9.0,
                label_w: 80.0,
                ctl_gap: 11.0,
                val_w: 68.0,
                tabs_top: 14.0,
                tabs_bottom: 8.0,
                tab_font: 17.6,
                tab_h: 31.0,
                well_pad: 6.0,
                ch_pad_y: 5.6,
                ch_pad_x: 8.0,
                step: 16.0,
                us_pad_y: 4.4,
                us_pad_x: 8.0,
                us_gap: 8.0,
                vol_w: 88.0,
                mu_pad: 6.0,
                ev_pad_y: 4.4,
                ev_pad_x: 8.0,
                ev_gap: 9.0,
            }
        }
    }
}

/// What a frame of the window asks for, applied after it is drawn.
#[derive(Default)]
struct Asks {
    intents: Vec<Intent>,
    device_change: Option<(Option<String>, Option<String>)>,
    close: bool,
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
    mut docks: ResMut<pa_client_core::Docks>,
    _time: Res<Time<Real>>,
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
        st.menu = None;
        if docks.right != 0.0 {
            docks.right = 0.0;
        }
        return Ok(());
    }
    st.poll_suggestion(access.as_deref());
    let devices = match (&st.probe_devices, engine.as_deref()) {
        (Some(d), _) => d.clone(),
        (None, Some(e)) => {
            let d = e.handle.devices();
            let conv = |v: &[pa_audio::DeviceInfo]| -> Vec<DeviceEntry> {
                v.iter().map(|d| DeviceEntry { id: d.id.clone(), label: d.label.clone() }).collect()
            };
            (conv(&d.inputs), conv(&d.outputs))
        }
        (None, None) => (Vec::new(), Vec::new()),
    };
    let state = mumble.model.state.clone().unwrap_or_else(blank_state);
    let screen = ctx.content_rect();
    st.width.load(&audio.prefs);
    let max_w = (screen.width() * 0.6).max(MIN_W);
    let width = st.width.width.unwrap_or(DEFAULT_W).clamp(MIN_W, max_w);
    // The stored width is the content box (`pa-mb-win-w`); the window is that plus its 2 px left border.
    let total = width + tok::BORDER_W;
    let win = Rect::from_min_size(pos2(screen.right() - total, screen.top()), vec2(total, screen.height()));
    let m = M::new(width);
    if docks.right != total {
        docks.right = total;
    }
    let mut asks = Asks::default();
    let mut new_width = None;
    egui::Area::new(Id::new("pa-mumble"))
        .order(Order::Middle)
        .fixed_pos(win.min)
        // Not kept on screen by egui: it does that with LAST frame's size, so a window that was
        // just made narrower got pushed left by the difference and then stayed that wide for good
        // (it starts there and still reaches the right edge), swallowing every click in a strip
        // of the world beside it.
        .constrain(false)
        .show(&ctx, |ui| {
            ui.set_clip_rect(win);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // The window swallows what is pressed on it.
            ui.interact(win, Id::new("pa-mumble-body"), Sense::click_and_drag());
            let p = ui.painter();
            p.rect_filled(win, 0, tok::SURFACE);
            p.rect_filled(Rect::from_min_size(win.min, vec2(tok::BORDER_W, win.height())), 0, tok::BORDER);
            let mut cx = Cx {
                m,
                win,
                mumble: &mut mumble,
                st: &mut st,
                audio: &audio,
                devices: &devices,
                state: &state,
                asks: &mut asks,
            };
            cx.head(ui);
            cx.body(ui);
            // The area is as big as the window (everything above was painted, not allocated), or
            // the wheel would pass through it to the world.
            ui.allocate_rect(win, Sense::hover());
            // `.pa-win-grip`: a 9 px strip on the left edge that drags the width.
            let grip = Rect::from_min_size(pos2(win.left(), win.top()), vec2(9.0, win.height()));
            let r = ui.interact(grip, Id::new("pa-mumble-grip"), Sense::drag());
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if r.dragged()
                && let Some(pos) = r.interact_pointer_pos()
            {
                new_width = Some((screen.right() - pos.x - tok::BORDER_W).clamp(MIN_W, max_w));
            }
        });
    if let Some(w) = new_width {
        st.width.width = Some(w);
    }
    let shown_w = new_width.unwrap_or(width);
    if st.width.update(shown_w, ctx.input(|i| i.pointer.any_down())) {
        st.width.save(&audio.prefs);
    }
    // Execute what the panel asked for.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    for i in asks.intents {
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
    if let Some((input, output)) = asks.device_change {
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
        && kit::dialog(&ctx, "pa-mb-alert", "Mumble", &msg, &[("OK", kit::Tone::Primary)]).is_some()
    {
        st.alert_msg = None;
    }
    if asks.close {
        open = false;
    }
    panels.set(ids::MUMBLE, open);
    if !open {
        docks.right = 0.0;
    }
    if want {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    Ok(())
}

fn blank_state() -> VoiceState {
    VoiceState {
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
    }
}

/// The frame's working set.
struct Cx<'a> {
    m: M,
    win: Rect,
    mumble: &'a mut Mumble,
    st: &'a mut PanelState,
    audio: &'a SharedAudio,
    devices: &'a (Vec<DeviceEntry>, Vec<DeviceEntry>),
    state: &'a VoiceState,
    asks: &'a mut Asks,
}

/// Where the head's rule sits: a 1 px lighter line over a 2 px border, as the popovers' head.
const HEAD_LINE: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);

impl Cx<'_> {
    /// The window's content box: between the paddings, inside the 2 px left border.
    fn left(&self) -> f32 {
        self.win.left() + tok::BORDER_W + self.m.pad_x
    }
    fn right(&self) -> f32 {
        self.win.right() - self.m.pad_x
    }

    fn head(&mut self, ui: &mut Ui) {
        let m = self.m;
        let top = self.win.top();
        let inner_l = self.win.left() + tok::BORDER_W;
        let p = ui.painter();
        p.hline(inner_l..=self.win.right(), top + m.head_h - 2.5, Stroke::new(1.0, HEAD_LINE));
        p.rect_filled(
            Rect::from_min_max(pos2(inner_l, top + m.head_h - 2.0), pos2(self.win.right(), top + m.head_h)),
            0,
            tok::BORDER,
        );
        let row_cy = top + m.head_top + kit::PANEL_X / 2.0;
        kit::paint_bold(p, inner_l + m.head_side, row_cy, "Mumble", &egui::FontId::proportional(1.3 * tok::REM), tok::TEXT_BRIGHT);
        let x_rect = Rect::from_min_size(
            pos2(self.win.right() - m.head_side - kit::PANEL_X, top + m.head_top),
            Vec2::splat(kit::PANEL_X),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(x_rect));
        if kit::panel_close_button(&mut child).clicked() {
            self.asks.close = true;
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        let m = self.m;
        let l = self.left();
        let r = self.right();
        let w = r - l;
        let top = self.win.top() + m.head_h + m.pad_top;
        let bottom = self.win.bottom() - m.pad_bottom;
        let s = self.state.clone();
        let y = self.master(ui, l, r, top, &s);
        if let Some(f) = self.mumble.fatal.clone() {
            // A refused certificate or another fatal error, under the strip.
            let font = egui::FontId::proportional(15.6);
            let lines = kit::wrap_words(ui.painter(), &f, &font, w);
            for (i, line) in lines.iter().enumerate() {
                look::text(ui, l, y + 8.0 + 22.6 * i as f32 + 11.3, line, 15.6, NOTE);
            }
        }
        if self.st.settings_open {
            self.settings(ui, l, r, y + m.set_top, bottom, &s);
        } else {
            self.main(ui, l, r, y + m.sub_top, bottom, &s);
        }
    }

    /// `#pa-mb-master`: the strip with the dot, the title, the status line, ⚙ and the switch.
    /// Returns where it ends.
    fn master(&mut self, ui: &mut Ui, l: f32, r: f32, top: f32, s: &VoiceState) -> f32 {
        let m = self.m;
        let bad = s.error.as_deref().is_some_and(|e| !e.is_empty()) && !s.connected;
        let line = status_line(s);
        let hint_h = if line.contains('\u{2699}') { 18.0 } else { 16.0 };
        let ti_h = 20.0 + 4.0 + hint_h;
        let h = 2.0 * (tok::BORDER_W + m.master_pad_y) + ti_h;
        let rect = Rect::from_min_max(pos2(l, top), pos2(r, top + h));
        ui.painter().rect(rect, CornerRadius::same(10), tok::DEEP_INSET, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
        let x0 = l + tok::BORDER_W + m.master_pad_x;
        let y0 = top + tok::BORDER_W + m.master_pad_y;
        // The dot (.5 rem) and the title.
        let dot = pos2(x0 + 5.0, y0 + 10.0 + 0.0);
        if s.connected {
            for (grow, a) in [(5.0, 14u8), (3.5, 26), (2.0, 40), (1.0, 60)] {
                ui.painter().circle_filled(dot, 5.0 + grow, Color32::from_rgba_unmultiplied(0x5a, 0xa3, 0x48, a));
            }
            ui.painter().circle_filled(dot, 5.0, Color32::from_rgb(0x5a, 0xa3, 0x48));
        } else {
            ui.painter().circle_filled(dot, 5.0, Color32::from_rgb(0x52, 0x55, 0x56));
        }
        look::text(ui, x0 + 10.0 + 0.45 * tok::REM, y0 + 10.0, "Mumble", 20.0, tok::TEXT);
        // The right-hand controls: the switch, then ⚙ before it.
        let track = Rect::from_min_size(pos2(r - tok::BORDER_W - m.master_pad_x - 72.0, y0 + (ti_h - 39.0) / 2.0), vec2(72.0, 39.0));
        let cfg_w = look::button_width(ui, "\u{2699}", 17.0, 11.0);
        let cfg = Rect::from_min_size(pos2(track.left() - m.master_gap - cfg_w, y0 + (ti_h - 36.0) / 2.0), vec2(cfg_w, 36.0));
        // The status line takes what the two leave, and elides.
        let avail = cfg.left() - m.master_gap - x0;
        let hint_color = if bad { Color32::from_rgb(0xe0, 0x88, 0x94) } else { tok::DIM };
        let shown = elide(ui, &line, 15.6, avail);
        look::text(ui, x0, y0 + 24.0 + hint_h / 2.0, &shown, 15.6, hint_color);
        let resp = look::button(ui, Pen::default(), cfg, "\u{2699}", 17.0, self.st.settings_open, 6, "cfg")
            .on_hover_text("Server, identity and connection settings");
        if resp.clicked() {
            self.st.settings_open = !self.st.settings_open;
            self.st.recording = None;
            if self.st.settings_open {
                self.st.open_settings(&self.mumble.settings);
            }
        }
        if look::switch(ui, track, s.enabled).on_hover_text("Mumble voice").clicked() {
            self.mumble.handle.set_enabled(!s.enabled);
        }
        top + h
    }

    /// `#pa-mb-main`: buttons, devices, levels, noise filter, tabs, the well, alerts, the note.
    fn main(&mut self, ui: &mut Ui, l: f32, r: f32, sub_top: f32, bottom: f32, s: &VoiceState) {
        let m = self.m;
        let w = r - l;
        let pen = Pen { off: !s.connected };
        let mut y = sub_top;
        // The three buttons: .5 rem above and below, .4 rem apart, wrapping in a narrow column.
        y += 10.0;
        let mut x = l;
        let names: Vec<(&str, String, bool)> = {
            let mut v = vec![
                ("mic", "\u{1F3A4} Mic".to_owned(), !s.mic_on),
                ("deaf", "\u{1F50A} Sound".to_owned(), s.deafened),
            ];
            if !s.registered {
                v.push(("reg", "Register me".to_owned(), false));
            }
            v
        };
        let mut line_y = y;
        for (id, label, lit) in &names {
            let bw = look::button_width(ui, label, 17.0, 0.55 * tok::REM);
            if x > l && x + bw > r {
                x = l;
                line_y += 36.0 + 8.0;
            }
            let rect = Rect::from_min_size(pos2(x, line_y), vec2(bw, 36.0));
            let tip = match *id {
                "mic" => {
                    if s.mic_on {
                        "Mute your microphone"
                    } else if s.deafened {
                        "Unmute — this also un-silences everyone"
                    } else {
                        "Your microphone is muted"
                    }
                }
                "deaf" => {
                    if s.deafened {
                        "Everyone is silenced, and your mic with them"
                    } else {
                        "Silence everyone — this also mutes your mic"
                    }
                }
                _ => "Ask the server to register this identity",
            };
            let resp = look::button(ui, pen, rect, label, 17.0, *lit, 6, id).on_hover_text(tip);
            if resp.clicked() {
                match *id {
                    "mic" => self.asks.intents.push(Intent::Mic(!s.mic_on)),
                    "deaf" => self.asks.intents.push(Intent::Deaf(!s.deafened)),
                    _ => self.mumble.handle.register_self(),
                }
            }
            x = rect.right() + 8.0;
        }
        y = line_y + 36.0 + 10.0;
        let label_color = tok::MUTED;
        let ctl_x = l + m.label_w + m.ctl_gap;
        // Mic and Speaker.
        let mut change = (None, None);
        for (which, name) in [(0usize, "Mic"), (1, "Speaker")] {
            look::text(ui, l, y + 19.5, name, 18.0, pen.c(label_color));
            let rect = Rect::from_min_max(pos2(ctl_x, y), pos2(r, y + 39.0));
            let (list, cur) = if which == 0 {
                (&self.devices.0, &self.audio.settings.mic_id)
            } else {
                (&self.devices.1, &self.audio.settings.speaker_id)
            };
            let shown = device_shown(list, cur, false);
            let opts = device_options(list, false);
            if let Some(id) = look::select(ui, pen, rect, ("mb-dev", which), &shown, 17.0, 13.0, &opts, !list.is_empty()) {
                if which == 0 {
                    change.0 = Some(id);
                } else {
                    change.1 = Some(id);
                }
            }
            y += 39.0 + m.row_gap;
        }
        if change.0.is_some() || change.1.is_some() {
            self.asks.device_change = Some(change);
        }
        // Mic boost, Volume, Threshold: 20 px rows.
        let range_x = ctl_x + 2.0;
        let mut g = (s.mic_gain * 100.0).round();
        {
            look::text(ui, l, y + 10.0, "Mic boost", 18.0, pen.c(label_color));
            let rng = Rect::from_min_max(pos2(range_x, y + 2.0), pos2(r - m.val_w - m.ctl_gap - 2.0 + 2.0 - 0.0, y + 18.0));
            let rng = Rect::from_min_max(rng.min, pos2(r - m.val_w - m.ctl_gap, rng.max.y));
            let mut f = g / 2000.0;
            if look::range(ui, pen, rng, "boost", &mut f).changed() {
                g = ((f * 2000.0) / 5.0).round() * 5.0;
                self.mumble.handle.set_mic_gain((g / 100.0).clamp(0.0, 20.0));
            }
            let readout = boost_readout(s.mic_gain);
            look::text_right(ui, r, y + 10.0, &readout, 15.6, pen.c(tok::MUTED));
            y += 20.0 + m.row_gap;
        }
        let mut mv = (s.master * 100.0).round();
        {
            look::text(ui, l, y + 10.0, "Volume", 18.0, pen.c(label_color));
            let rng = Rect::from_min_max(pos2(range_x, y + 2.0), pos2(r - 2.0, y + 18.0));
            let mut f = mv / 200.0;
            if look::range(ui, pen, rng, "vol", &mut f).changed() {
                mv = (f * 200.0).round();
                self.mumble.handle.set_master((mv / 100.0).clamp(0.0, 2.0));
            }
            y += 20.0 + m.row_gap;
        }
        {
            look::text(ui, l, y + 10.0, "Threshold", 18.0, pen.c(label_color));
            let rng = Rect::from_min_max(pos2(range_x, y + 2.0), pos2(r - 2.0, y + 18.0));
            let mut f = s.mic_threshold;
            if look::range(ui, pen, rng, "thresh", &mut f).changed() {
                self.mumble.handle.set_mic_threshold(((f * 100.0).round() / 100.0).clamp(0.0, 1.0));
            }
            y += 20.0 + m.row_gap;
        }
        {
            look::text(ui, l, y + 9.0, "Level", 18.0, pen.c(label_color));
            let meter = Rect::from_min_max(pos2(ctl_x, y + 1.0), pos2(r, y + 17.0));
            level_meter(ui, pen, meter, self.mumble.level, s.mic_threshold);
            y += 18.0;
        }
        // Noise filter (a `.chk`: .6 rem above, 25 px high).
        y += 12.0;
        {
            let mut nf = s.noise_filter;
            let boxr = Rect::from_min_size(pos2(l + 4.0, y + 3.0), Vec2::splat(19.0));
            if look::checkbox(ui, pen, boxr, &mut nf).changed() {
                self.mumble.handle.set_noise_filter(nf);
            }
            look::text(ui, l + 36.0, y + 11.5, "Noise filter", 17.6, pen.c(tok::MUTED));
            y += 25.0;
        }
        // The tabs.
        y += m.tabs_top;
        let log = &self.mumble.model.log;
        let newest = log.newest_seq();
        if newest < self.st.seen_seq {
            self.st.seen_seq = 0;
        }
        if self.st.tab == Tab::Activity {
            self.st.seen_seq = newest;
        }
        let unseen = log.unseen(self.st.seen_seq);
        let act = if unseen > 0 { format!("Activity ({unseen})") } else { "Activity".to_owned() };
        let tabs_h = 2.0 * (tok::BORDER_W + 0.25 * tok::REM) + m.tab_h;
        let tabs = Rect::from_min_size(pos2(l, y), vec2(w, tabs_h));
        if let Some(i) = self.tabs(ui, tabs, &["Channels", &act], if self.st.tab == Tab::Channels { 0 } else { 1 }, unseen > 0) {
            self.st.tab = if i == 0 { Tab::Channels } else { Tab::Activity };
        }
        y += tabs_h + m.tabs_bottom;
        // What sits under the well: the alerts checkbox, and the note.
        let note = s.notice.as_deref().map(|n| match s.notice_hint.as_deref() {
            Some(h) if !h.is_empty() => format!("{n} — {h}."),
            _ => n.to_owned(),
        });
        let note_font = egui::FontId::proportional(15.6);
        let note_lines = note.as_deref().map(|t| kit::wrap_words(ui.painter(), t, &note_font, w));
        let note_h = note_lines.as_ref().map_or(0.0, |ls| 8.0 + 22.62 * ls.len() as f32);
        let foot_h = 12.0 + 25.0 + note_h;
        let well_h = (bottom - foot_h - y).max(7.0 * tok::REM);
        let well = Rect::from_min_size(pos2(l, y), vec2(w, well_h));
        self.well(ui, well, s);
        let mut fy = well.bottom() + 12.0;
        {
            let mut alerts = s.join_alerts;
            let boxr = Rect::from_min_size(pos2(l + 4.0, fy + 3.0), Vec2::splat(19.0));
            let resp = look::checkbox(ui, Pen::default(), boxr, &mut alerts);
            look::text(ui, l + 36.0, fy + 11.5, "Join/leave alerts", 17.6, tok::MUTED);
            let lab = ui.interact(
                Rect::from_min_size(pos2(l + 36.0, fy), vec2(w - 36.0, 25.0)),
                Id::new("pa-mb-alerts-label"),
                Sense::click(),
            );
            if lab.clicked() {
                alerts = !alerts;
            }
            let _ = resp.on_hover_text("A notification when someone joins or leaves your channel");
            if alerts != s.join_alerts {
                self.mumble.handle.set_join_alerts(alerts);
            }
            fy += 25.0;
        }
        if let Some(lines) = note_lines {
            fy += 8.0;
            for (i, line) in lines.iter().enumerate() {
                look::text(ui, l, fy + 22.62 * i as f32 + 11.3, line, 15.6, NOTE);
            }
            let nr = Rect::from_min_size(pos2(l, fy), vec2(w, 22.62 * lines.len() as f32));
            if ui.interact(nr, Id::new("pa-mb-note"), Sense::click()).on_hover_text("Dismiss").clicked() {
                self.mumble.handle.clear_notice();
            }
        }
        // A join/leave alert, in place of the OS notification of the desktop shell.
        if let Some((n, _)) = &self.mumble.alert {
            let a = Rect::from_min_size(pos2(l, bottom - 50.0), vec2(w, 50.0));
            ui.painter().rect(a, CornerRadius::same(7), tok::DEEP_INSET, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
            look::text(ui, a.left() + 10.0, a.top() + 16.0, &n.title, 15.6, tok::TEXT);
            look::text(ui, a.left() + 10.0, a.top() + 36.0, &n.body, 15.6, tok::MUTED);
        }
    }

    /// `#pa-mb-tabs`: the segmented strip, 17.6 px (16.4 compact) labels.
    fn tabs(&self, ui: &mut Ui, rect: Rect, labels: &[&str], on: usize, new: bool) -> Option<usize> {
        let m = self.m;
        ui.painter().rect(rect, CornerRadius::same(10), tok::DEEP_INSET, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
        let inner = rect.shrink(tok::BORDER_W + 0.25 * tok::REM);
        let gap = 0.35 * tok::REM;
        let bw = (inner.width() - gap) / 2.0;
        let mut clicked = None;
        for (i, label) in labels.iter().enumerate() {
            let r = Rect::from_min_size(pos2(inner.left() + i as f32 * (bw + gap), inner.top()), vec2(bw, inner.height()));
            let resp = ui.interact(r, Id::new(("pa-mb-tab", i)), Sense::click());
            if i == on {
                ui.painter().rect_filled(r, CornerRadius::same(7), tok::SEGMENT_ON);
                ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(3.0, 0.0), vec2(r.width() - 6.0, 2.0)), 0, Color32::from_rgb(0x53, 0x50, 0x4c));
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(r.left() + 3.0, r.bottom() - 2.0), vec2(r.width() - 6.0, 2.0)),
                    0,
                    Color32::from_rgb(0x24, 0x22, 0x1f),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(7), tok::HOVER);
            }
            let col = if i == on {
                Color32::WHITE
            } else if i == 1 && new {
                tok::HIGHLIGHT
            } else {
                tok::MUTED
            };
            let tw = look::width(ui, label, m.tab_font);
            look::text(ui, (r.center().x - tw / 2.0).round(), r.center().y - 0.5, label, m.tab_font, col);
            if resp.clicked() {
                clicked = Some(i);
            }
        }
        clicked
    }

    /// The well (`#pa-mb-tree` / `#pa-mb-log`): a bevelled box holding one scroller.
    fn well(&mut self, ui: &mut Ui, rect: Rect, s: &VoiceState) {
        let m = self.m;
        let pen = Pen { off: self.st.tab == Tab::Channels && !s.connected };
        ui.painter().rect(rect, CornerRadius::same(8), pen.c(tok::SURFACE), Stroke::new(tok::BORDER_W, pen.c(tok::BORDER)), StrokeKind::Inside);
        kit::paint_bevel(ui, rect, pen.c(Color32::from_rgb(0x2c, 0x2a, 0x28)), pen.c(Color32::from_rgb(0x05, 0x05, 0x05)), 8);
        let inner = rect.shrink(tok::BORDER_W);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        child.spacing_mut().item_spacing = Vec2::ZERO;
        child.set_clip_rect(inner);
        let tab = self.st.tab;
        let salt = ("pa-mb-well", tab == Tab::Channels);
        let pad = m.well_pad;
        let this: &mut Self = self;
        kit::pa_scroll_k(&mut child, salt, inner.height(), [false, false], 0.0, false, 1.5, |ui| {
            ui.add_space(pad);
            let w = ui.available_width() - 2.0 * pad;
            let left = ui.cursor().left() + pad;
            match tab {
                Tab::Channels => this.tree(ui, left, w, pen, s),
                Tab::Activity => this.activity(ui, left, w, s.connected),
            }
            ui.add_space(pad);
        });
    }

    /// MUMBLE-41, 42: the channels with their members and ears.
    fn tree(&mut self, ui: &mut Ui, left: f32, w: f32, pen: Pen, s: &VoiceState) {
        let m = self.m;
        let roster: Roster = self.mumble.model.roster.clone();
        if roster.channels.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(w + 2.0 * m.well_pad, 17.0), Sense::hover());
            look::text(ui, left, r.center().y, if s.connected { "No channels." } else { "Not connected." }, 17.0, pen.c(tok::DIM));
            return;
        }
        let my = s.channel;
        for (ch, depth) in roster.walk() {
            let mut members: Vec<&User> = roster.users.iter().filter(|u| u.channel == ch.id).collect();
            members.sort_by(|a, b| locale_compare(&a.name, &b.name));
            let is_mine = ch.id == my;
            let can_listen = roster.can_listen(ch.id, my);
            let listening = roster.is_listening(ch.id);
            let has_menu = !is_mine || can_listen || listening;
            let ind = if m.compact { 6.0 + depth as f32 * m.step } else { m.ch_pad_x + depth as f32 * m.step };
            let h = if has_menu { 25.0 } else { 17.0 } + 2.0 * m.ch_pad_y;
            let (row, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            let row = Rect::from_min_size(pos2(left, row.top()), row.size());
            let hovered = ui.rect_contains_pointer(row) || self.st.menu == Some(ch.id);
            let resp = ui.interact(row, Id::new(("pa-mb-ch", ch.id)), Sense::click());
            if is_mine {
                ui.painter().rect_filled(row, CornerRadius::same(6), pen.c(tok::INSET));
            } else if hovered {
                ui.painter().rect_filled(row, CornerRadius::same(6), pen.c(Color32::from_rgb(0x1c, 0x1a, 0x18)));
            }
            let ink = if is_mine { tok::TEXT } else { Color32::from_rgb(0xca, 0xc8, 0xc3) };
            let mn_w = 31.6;
            let right_edge = row.right() - m.ch_pad_x;
            let mut text_right = right_edge;
            if has_menu {
                text_right -= mn_w + 8.0;
            }
            let count = members.len();
            if count > 0 {
                let cw = look::text_right(ui, text_right, row.center().y + 0.5, &count.to_string(), 15.0, pen.c(tok::DIM));
                text_right -= cw + 8.0;
            }
            let shown = elide(ui, &ch.name, 17.6, text_right - (row.left() + ind));
            look::text(ui, row.left() + ind, row.center().y - if has_menu { 0.5 } else { 0.0 }, &shown, 17.6, pen.c(ink));
            let mut menu_btn = None;
            if has_menu {
                let br = Rect::from_min_size(pos2(right_edge - mn_w, row.center().y - 12.5), vec2(mn_w, 25.0));
                let b = ui.interact(br, Id::new(("pa-mb-mn", ch.id)), if hovered && !pen.off { Sense::click() } else { Sense::hover() });
                if hovered {
                    look::button_paint(ui, pen, br, "", 15.6, 6);
                    // The ellipsis, drawn: the pixel font has no U+22EF. Three 2 px dots 5 px apart.
                    for dx in [-5.0, 0.0, 5.0] {
                        let at = pos2((br.center().x + dx - 1.0).round(), (br.center().y - 0.5).round());
                        ui.painter().rect_filled(Rect::from_min_size(at, Vec2::splat(2.0)), 0, pen.c(Color32::from_rgb(0xa6, 0xa4, 0xa1)));
                    }
                }
                menu_btn = Some((br, b));
            }
            if !pen.off {
                let ctx_menu = resp.secondary_clicked();
                let on_btn = menu_btn.as_ref().is_some_and(|(_, b)| b.clicked());
                if on_btn || (ctx_menu && has_menu) {
                    let anchor = menu_btn.as_ref().map(|(r, _)| *r).unwrap_or(row);
                    self.st.menu = if self.st.menu == Some(ch.id) && on_btn { None } else { Some(ch.id) };
                    self.st.menu_anchor = anchor;
                } else if resp.clicked() && !is_mine && !menu_btn.as_ref().is_some_and(|(r, _)| ui.rect_contains_pointer(*r)) {
                    self.mumble.handle.join(ch.id);
                }
            }
            // The rows carry a .15 rem margin that collapses between neighbours: 3 above the first,
            // and each row's own 3 below.
            ui.add_space(if members.is_empty() { 0.0 } else { 3.0 });
            for u in &members {
                self.user_row(ui, left, w, u, depth + 1, pen);
            }
            let mut ears: Vec<&User> = roster
                .users
                .iter()
                .filter(|u| u.listening.contains(&ch.id) && u.channel != ch.id)
                .collect();
            ears.sort_by(|a, b| locale_compare(&a.name, &b.name));
            if members.is_empty() && !ears.is_empty() {
                ui.add_space(3.0);
            }
            for u in ears {
                self.ear_row(ui, left, w, u, ch.id, depth + 1, &roster, pen);
            }
        }
        if let Some(id) = self.st.menu {
            self.channel_menu(ui, id, &roster, s);
        }
    }

    fn us_margin(&self, depth: usize) -> f32 {
        let m = self.m;
        if m.compact { 6.0 + depth as f32 * m.step } else { 8.0 + depth as f32 * m.step }
    }

    /// A member: the talk dot, the name, the two state icons and, for others, a local mute and a
    /// volume.
    fn user_row(&mut self, ui: &mut Ui, left: f32, w: f32, u: &User, depth: usize, pen: Pen) {
        let m = self.m;
        let roster = &self.mumble.model.roster;
        let me = u.session == roster.me;
        let talking = roster.talking.contains(&u.session);
        let inner_h = if me { 17.0 } else { 26.0 };
        let h = 2.0 * (tok::BORDER_W + m.us_pad_y) + inner_h;
        let (slot, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let margin = self.us_margin(depth);
        let row = Rect::from_min_max(pos2(left + margin, slot.top()), pos2(left + w, slot.bottom()));
        ui.painter().rect(row, CornerRadius::same(8), pen.c(tok::DEEP_INSET), Stroke::new(tok::BORDER_W, pen.c(tok::BORDER)), StrokeKind::Inside);
        let cy = row.center().y;
        let x0 = row.left() + tok::BORDER_W + m.us_pad_x;
        let right = row.right() - tok::BORDER_W - m.us_pad_x;
        // The talk dot: .45 rem, green with a glow while talking.
        let dot = pos2(x0 + 4.5, cy);
        if talking {
            for (grow, a) in [(4.0, 14u8), (2.5, 28), (1.5, 48)] {
                ui.painter().circle_filled(dot, 4.5 + grow, Color32::from_rgba_unmultiplied(0x5a, 0xa3, 0x48, a));
            }
        }
        ui.painter().circle_filled(
            dot,
            4.5,
            pen.c(if talking { Color32::from_rgb(0x5a, 0xa3, 0x48) } else { Color32::from_rgb(0x42, 0x3f, 0x3b) }),
        );
        let name_x = x0 + 9.0 + m.us_gap;
        // From the right: the volume, the mute, the two icons.
        let mut edge = right;
        let mut controls = Vec::new();
        if !me {
            let vol = Rect::from_min_size(pos2(edge - m.vol_w, cy - 13.0), vec2(m.vol_w, 26.0));
            edge = vol.left() - m.us_gap;
            let mu_w = 2.0 * (tok::BORDER_W + m.mu_pad) + 20.0;
            let mu = Rect::from_min_size(pos2(edge - mu_w, cy - 12.0), vec2(mu_w, 24.0));
            edge = mu.left() - m.us_gap;
            controls.push((vol, mu));
        }
        let icons = state_icons(u);
        let icon_w = 20.0;
        let mut icon_rects = [Rect::NOTHING; 2];
        for i in (0..2).rev() {
            icon_rects[i] = Rect::from_min_size(pos2(edge - icon_w, cy - 8.0), vec2(icon_w, 16.0));
            edge = icon_rects[i].left() - m.us_gap;
        }
        // The name takes the rest, with .4 rem more before the icons (the original's `.nm + .st`).
        let name_right = edge - if m.compact { 0.25 * tok::REM } else { 0.4 * tok::REM } + m.us_gap;
        let shown = elide(ui, &u.name, 17.2, name_right - name_x - m.us_gap);
        look::text(ui, name_x, cy, &shown, 17.2, pen.c(if me { ME } else { Color32::from_rgb(0xf0, 0xee, 0xea) }));
        for (i, (glyph, off, forced, tip)) in icons.iter().enumerate() {
            let r = icon_rects[i];
            // `.st` is `opacity: .75`, and 1 once it is `.off`.
            let alpha = if *off { 1.0 } else { 0.75 } * if pen.off { 0.4 } else { 1.0 };
            look::text_dim(ui, r.left(), r.center().y, glyph, 16.0, pen.c(tok::TEXT), alpha);
            if *off {
                look::slash(ui, r, 16.0, pen.c(if *forced { tok::HIGHLIGHT } else { Color32::from_rgb(0xff, 0x5b, 0x6b) }));
            }
            ui.interact(r, Id::new(("pa-mb-st", u.session, i)), Sense::hover()).on_hover_text(*tip);
        }
        if let Some((vol, mu)) = controls.pop() {
            let muted = self.mumble.model.muted.contains(&u.name);
            let resp = look::button(ui, pen, mu, "", 16.0, muted, 6, &format!("mu{}", u.session));
            let ico = Rect::from_min_size(pos2(mu.left() + tok::BORDER_W + m.mu_pad, mu.center().y - 8.0), vec2(20.0, 16.0));
            look::text(ui, ico.left(), ico.center().y, "\u{1F50A}", 16.0, pen.tint(if muted { look::BTN_ON_TEXT } else { look::BTN_TEXT }));
            if muted {
                look::slash(ui, ico, 16.0, pen.c(Color32::from_rgb(0xff, 0x5b, 0x6b)));
            }
            let resp = resp.on_hover_text(if muted { "Unmute this user for you" } else { "Mute this user for you" });
            if resp.clicked() {
                self.asks.intents.push(Intent::UserMute(u.name.clone(), !muted));
            }
            let cur = self.mumble.model.user_volumes.get(&u.name).copied().unwrap_or(1.0);
            let mut vals: Vec<f32> = (0..=8).map(|i| i as f32 * 0.25).collect();
            if !vals.iter().any(|x| (x - cur).abs() < 0.005) {
                vals.push(cur);
                vals.sort_by(f32::total_cmp);
            }
            let opts: Vec<(String, String)> = vals.iter().map(|v| (v.to_string(), pct(*v))).collect();
            if let Some(v) = vol_select(ui, pen, vol, ("mb-vol", u.session), &pct(cur), &opts)
                && let Ok(v) = v.parse::<f32>()
            {
                self.asks.intents.push(Intent::UserVolume(u.name.clone(), v));
            }
        }
        ui.add_space(3.0);
    }

    /// An ear: somebody hearing this channel from another one.
    #[allow(clippy::too_many_arguments)]
    fn ear_row(&mut self, ui: &mut Ui, left: f32, w: f32, u: &User, channel: u32, depth: usize, roster: &Roster, pen: Pen) {
        let m = self.m;
        let me = u.session == roster.me;
        let h = 2.0 * (tok::BORDER_W + m.us_pad_y) + 17.0;
        let (slot, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let margin = self.us_margin(depth);
        let row = Rect::from_min_max(pos2(left + margin, slot.top()), pos2(left + w, slot.bottom()));
        let resp = ui.interact(row, Id::new(("pa-mb-ear", u.session, channel)), if me && !pen.off { Sense::click() } else { Sense::hover() });
        let hot = me && resp.hovered();
        let (fill, edge) = if hot {
            (Color32::from_rgb(0x22, 0x1f, 0x1d), tok::BEVEL_TOP)
        } else {
            (Color32::from_rgb(0x18, 0x17, 0x16), Color32::from_rgb(0x2c, 0x2a, 0x26))
        };
        ui.painter().rect_filled(row, CornerRadius::same(8), pen.c(fill));
        dashed_rect(ui, row, 8.0, Stroke::new(tok::BORDER_W, pen.c(edge)));
        let x0 = row.left() + tok::BORDER_W + m.us_pad_x;
        look::text(ui, x0, row.center().y + 0.2, "\u{1F442}", 15.6, pen.tint(tok::TEXT.gamma_multiply(0.85)));
        let from = roster.channel(u.channel).map(|c| format!(" from {}", c.name)).unwrap_or_default();
        let tip = if me {
            format!("You are listening in here{from} — click to stop")
        } else {
            format!("{} is listening in here{from}", u.name)
        };
        pa_client_core::emoji::paint_text_italic(ui.painter(), x0 + 19.5 + m.us_gap, row.center().y, &u.name, &egui::FontId::proportional(17.2), pen.c(if me { ME } else { tok::MUTED }));
        let resp = resp.on_hover_text(tip);
        if me && resp.clicked() {
            self.mumble.handle.listen(channel, false);
        }
        ui.add_space(3.0);
    }

    /// The menu a channel row opens: `Join`, `Listen` / `Stop listening`, placed under its ⋯ or
    /// above it when there is no room (`panelMenu.ts`).
    fn channel_menu(&mut self, ui: &mut Ui, id: u32, roster: &Roster, s: &VoiceState) {
        let Some(ch) = roster.channel(id) else {
            self.st.menu = None;
            return;
        };
        let my = s.channel;
        let mut items: Vec<(&str, String, u8)> = Vec::new();
        if id != my {
            items.push(("\u{2192} Join", format!("Join {}", ch.name), 0));
        }
        if roster.is_listening(id) {
            items.push(("\u{1F442} Stop listening", format!("Stop listening to {}", ch.name), 1));
        } else if roster.can_listen(id, my) {
            items.push((
                "\u{1F442} Listen",
                format!("Hear {} as well as your own channel, without leaving it", ch.name),
                2,
            ));
        }
        if items.is_empty() {
            self.st.menu = None;
            return;
        }
        let hd_font = 15.2;
        let widest = items
            .iter()
            .map(|(l, _, _)| look::width(ui, l, 17.6) + 20.0 + 2.0 * tok::BORDER_W)
            .fold(look::width(ui, &ch.name, hd_font) + 10.0, f32::max)
            .max(10.0 * tok::REM);
        let content_w = widest;
        let menu_w = content_w + 2.0 * (7.0 + tok::BORDER_W);
        let list_h = items.len() as f32 * 39.6 + (items.len() as f32 - 1.0) * 5.0;
        let menu_h = 2.0 * tok::BORDER_W + 14.0 + 19.0 + 5.0 + list_h;
        // Placement against #pa-mb: below the anchor, above it when it does not fit.
        let a = self.st.menu_anchor;
        let box_top = self.win.top() + self.m.head_h + self.m.pad_top;
        let box_bottom = self.win.bottom() - self.m.pad_bottom;
        let box_left = self.left();
        let box_w = self.right() - box_left;
        let below = a.bottom() - box_top + 4.0;
        let above = a.top() - box_top - menu_h - 4.0;
        let box_h = box_bottom - box_top;
        let top = if below + menu_h + 6.0 <= box_h || above < 6.0 { below } else { above };
        let top = top.min(box_h - menu_h - 6.0).max(6.0);
        let lft = (a.right() - box_left - menu_w).max(6.0).min((box_w - menu_w - 6.0).max(6.0));
        let rect = Rect::from_min_size(pos2(box_left + lft, box_top + top), vec2(menu_w, menu_h));
        let mut picked: Option<u8> = None;
        let mut over_menu = false;
        egui::Area::new(Id::new("pa-mb-menu"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (r, ground) = ui.allocate_exact_size(rect.size(), Sense::click());
                kit::no_hand(&ground);
                over_menu = ui.rect_contains_pointer(r);
                // `box-shadow: 0 12px 28px rgba(0,0,0,.55)`: it falls on the row's own button too.
                ui.painter().add(
                    egui::Shadow { offset: [0, 12], blur: 28, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(r, CornerRadius::same(12)),
                );
                ui.painter().rect(r, CornerRadius::same(12), tok::SURFACE, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
                kit::paint_bevel(ui, r, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, 12);
                let x = r.left() + tok::BORDER_W + 7.0;
                let mut y = r.top() + tok::BORDER_W + 7.0;
                look::text(ui, x + 5.0, y + 9.5, &ch.name, hd_font, tok::DIM);
                y += 19.0 + 5.0;
                for (label, tip, k) in &items {
                    let br = Rect::from_min_size(pos2(x, y), vec2(content_w, 39.6));
                    let resp = ui.interact(br, Id::new(("pa-mb-menu-row", *k)), Sense::click());
                    let fill = if resp.hovered() { tok::SEGMENT_ON } else { tok::RAISED };
                    ui.painter().rect(br, CornerRadius::same(9), fill, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
                    kit::paint_bevel(ui, br, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 9);
                    look::text(ui, br.left() + tok::BORDER_W + 8.0, br.center().y, label, 17.6, tok::TEXT);
                    if resp.on_hover_text(tip.as_str()).clicked() {
                        picked = Some(*k);
                    }
                    y += 39.6 + 5.0;
                }
            });
        let pressed_outside = ui.ctx().input(|i| i.pointer.any_pressed())
            && !over_menu
            && !ui.rect_contains_pointer(self.st.menu_anchor);
        let escape = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
        match picked {
            Some(0) => self.mumble.handle.join(id),
            Some(1) => self.mumble.handle.listen(id, false),
            Some(2) => self.mumble.handle.listen(id, true),
            _ => {}
        }
        if picked.is_some() || pressed_outside || escape {
            self.st.menu = None;
        }
    }

    /// MUMBLE-43: newest first — the time, the name, the verdict.
    fn activity(&mut self, ui: &mut Ui, left: f32, w: f32, connected: bool) {
        let m = self.m;
        let entries = self.mumble.model.log.newest_first();
        if entries.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(w, 17.0), Sense::hover());
            look::text(ui, left, r.center().y, if connected { "Nothing has happened yet." } else { "Not connected." }, 17.0, tok::DIM);
            return;
        }
        let offset = chrono::Local::now().offset().local_minus_utc() / 60;
        for e in entries {
            let text = e.text();
            // An emoji (🎤 🎧) makes the line one pixel taller; the arrow of a move does not.
            let h = 2.0 * m.ev_pad_y + if text.chars().any(|c| c as u32 >= 0x1F000) { 18.0 } else { 17.0 };
            let (slot, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            let row = Rect::from_min_size(pos2(left, slot.top()), slot.size());
            let cy = row.center().y;
            let x0 = row.left() + m.ev_pad_x;
            let right = row.right() - m.ev_pad_x;
            let hhmm = pa_mumble::view::format_hhmm(e.ts, offset);
            let tw = look::text(ui, x0, cy, &hhmm, 15.6, tok::DIM);
            let color = match e.kind {
                ActivityKind::Joined => Color32::from_rgb(0x5a, 0xa3, 0x48),
                ActivityKind::Left => tok::DIM,
                ActivityKind::Moved => Color32::from_rgb(0x7e, 0xa9, 0xc4),
                ActivityKind::Muted | ActivityKind::Deafened => tok::WARN,
                ActivityKind::Unmuted | ActivityKind::Undeafened => tok::MUTED,
            };
            let aw = (look::width(ui, &text, 15.6)).min(0.55 * w);
            let a_text = elide(ui, &text, 15.6, aw);
            look::text_right(ui, right, cy, &a_text, 15.6, color);
            let name_x = x0 + tw.max(25.3) + m.ev_gap;
            let name = elide(ui, &e.name, 17.0, right - aw - m.ev_gap - name_x);
            look::text(ui, name_x, cy, &name, 17.0, Color32::from_rgb(0xca, 0xc8, 0xc3));
            ui.interact(row, Id::new(("pa-mb-ev", e.seq)), Sense::hover()).on_hover_text(e.tooltip(offset));
        }
    }

    /// `#pa-mb-settings`: the back button and title, then the form in a scroller.
    fn settings(&mut self, ui: &mut Ui, l: f32, r: f32, top: f32, bottom: f32, _s: &VoiceState) {
        let m = self.m;
        let w = r - l;
        // The sub head: ◀ and the title, a rule under it.
        let back = Rect::from_min_size(pos2(l, top), vec2(46.4, 39.0));
        if look::button(ui, Pen::default(), back, "\u{25C0}", 17.0, false, 6, "back")
            .on_hover_text("Back to the channel tree")
            .clicked()
        {
            self.st.settings_open = false;
            self.st.recording = None;
        }
        look::text(ui, back.right() + 10.0, top + 19.5 + 0.0, "Mumble settings", 20.0, tok::TEXT);
        let rule = top + 51.0;
        ui.painter().hline(l..=r, rule - 2.5, Stroke::new(1.0, HEAD_LINE));
        ui.painter().rect_filled(Rect::from_min_max(pos2(l, rule - 2.0), pos2(r, rule)), 0, tok::BORDER);
        let fields = Rect::from_min_max(pos2(l, rule), pos2(r, bottom));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(fields).layout(egui::Layout::top_down(egui::Align::Min)));
        child.spacing_mut().item_spacing = Vec2::ZERO;
        child.set_clip_rect(fields);
        let this: &mut Self = self;
        let _ = (m, w);
        let reset = std::mem::take(&mut this.st.scroll_reset);
        kit::pa_scroll_k(&mut child, "pa-mb-fields", fields.height(), [false, false], 0.0, reset, 1.5, |ui| {
            this.form(ui);
        });
    }

    fn form(&mut self, ui: &mut Ui) {
        let w = ui.available_width();
        let left = ui.cursor().left();
        ui.add_space(6.0);
        let (had_pw, had_pp) = self.mumble.secrets_stored;
        let label = |ui: &mut Ui, text: &str| {
            ui.add_space(11.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 17.0), Sense::hover());
            look::text(ui, left, r.center().y, text, 17.0, tok::DIM);
            ui.add_space(3.0);
        };
        let field = |ui: &mut Ui, id: &str, text: &mut String, hint: &str, max: usize, password: bool| {
            let (r, _) = ui.allocate_exact_size(vec2(w, 39.0), Sense::hover());
            let rect = Rect::from_min_size(pos2(left, r.top()), r.size());
            kit::pa_input_id(ui, rect, Some(Id::new(("pa-mb-field", id))), text, hint, password, true, max)
        };
        label(ui, "Server");
        {
            let d = &mut self.st.draft;
            field(ui, "host", &mut d.host, "mumble.example.com", 255, false);
        }
        if self.st.draft.host.trim().is_empty()
            && let Some(sg) = self.st.suggestion.clone()
        {
            ui.add_space(4.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 17.0), Sense::hover());
            let r = Rect::from_min_size(r.min + vec2(0.0, 1.0), vec2(w, 16.0));
            let tw = look::text(ui, left, r.center().y, "Suggested: ", 16.0, tok::DIM);
            let link = format!("{}:{}", sg.host, sg.port);
            let lw = look::width(ui, &link, 16.0);
            look::text(ui, left + tw, r.center().y, &link, 16.0, tok::LINK);
            ui.painter().hline(left + tw..=left + tw + lw, r.center().y + 7.0, Stroke::new(1.0, tok::LINK));
            let hit = ui.interact(Rect::from_min_size(pos2(left + tw, r.top()), vec2(lw, 16.0)), Id::new("pa-mb-suggest"), Sense::click());
            if hit.clicked() {
                let d = &mut self.st.draft;
                d.host = sg.host.clone();
                d.port = sg.port.to_string();
                if !sg.channel.is_empty() && d.channel.is_empty() {
                    d.channel = sg.channel.clone();
                }
            }
        }
        label(ui, "Port");
        field(ui, "port", &mut self.st.draft.port, "64738", 5, false);
        label(ui, "Your name");
        field(ui, "name", &mut self.st.draft.username, "(your display name)", 64, false);
        label(ui, "Channel");
        field(ui, "chan", &mut self.st.draft.channel, "(stay where you land)", 128, false);
        label(ui, "Server password");
        field(ui, "pw", &mut self.st.draft.password, if had_pw { "••••••••" } else { "(none)" }, 128, true);
        label(ui, "Identity");
        field(ui, "cert", &mut self.st.draft.cert_path, "(none — connect as a guest)", 4096, false);
        ui.add_space(10.0);
        {
            let (r, _) = ui.allocate_exact_size(vec2(w, 33.0), Sense::hover());
            let bw = (w - 8.0) / 2.0;
            let pick = Rect::from_min_size(pos2(left, r.top()), vec2(bw, 33.0));
            let clear = Rect::from_min_size(pos2(left + bw + 8.0, r.top()), vec2(bw, 33.0));
            if look::button(ui, Pen::default(), pick, "Choose .p12\u{2026}", 17.0, false, 6, "pick")
                .on_hover_text("Choose the certificate file your Mumble client exported")
                .clicked()
            {
                self.st.pick_cert();
            }
            if look::button(ui, Pen::default(), clear, "Clear", 17.0, false, 6, "clear").clicked() {
                self.st.draft.cert_path.clear();
                self.st.draft.passphrase.clear();
            }
            ui.add_space(0.0);
        }
        label(ui, "Passphrase");
        field(ui, "pass", &mut self.st.draft.passphrase, if had_pp { "••••••••" } else { "(none)" }, 128, true);
        ui.add_space(7.0);
        hint(
            ui,
            left,
            w,
            "Use the certificate your Mumble client exports (Configure \u{2192} Certificate Wizard \u{2192} Export). Without one you connect as an unregistered guest.",
        );
        ui.add_space(0.0);
        label(ui, "Mute-mic hotkey");
        self.hotkey(ui, left, w, HotkeyField::Mic);
        label(ui, "Silence-everyone hotkey");
        self.hotkey(ui, left, w, HotkeyField::Deafen);
        ui.add_space(7.0);
        hint(
            ui,
            left,
            w,
            "Press a combination with Ctrl, Alt or Super (or an F-key alone); Backspace clears, Esc keeps the current one. Works system-wide where the OS allows global shortcuts; elsewhere (e.g. Wayland) only while this window is focused.",
        );
        ui.add_space(11.9);
        {
            let (r, _) = ui.allocate_exact_size(vec2(w, 25.0), Sense::hover());
            let boxr = Rect::from_min_size(pos2(left + 4.0, r.top() + 3.0), Vec2::splat(19.0));
            look::checkbox(ui, Pen::default(), boxr, &mut self.st.draft.auto_connect);
            look::text(ui, left + 36.0, r.center().y + 0.5, "Connect on start", 17.6, tok::MUTED);
            let lab = ui.interact(
                Rect::from_min_size(pos2(left + 36.0, r.top()), vec2(w - 36.0, 25.0)),
                Id::new("pa-mb-auto-label"),
                Sense::click(),
            );
            if lab.clicked() {
                self.st.draft.auto_connect = !self.st.draft.auto_connect;
            }
        }
        if !self.st.keychain_available {
            ui.add_space(10.0);
            let t = "No system keychain \u{2014} the password and passphrase can't be saved and will be asked for each time.";
            let font = egui::FontId::proportional(16.0);
            let lines = kit::wrap_words(ui.painter(), t, &font, w);
            let (r, _) = ui.allocate_exact_size(vec2(w, 23.2 * lines.len() as f32), Sense::hover());
            for (i, line) in lines.iter().enumerate() {
                look::text(ui, left, r.top() + 23.2 * i as f32 + 11.6, line, 16.0, NOTE);
            }
        }
        ui.add_space(12.0);
        let (r, _) = ui.allocate_exact_size(vec2(w, 43.0), Sense::hover());
        let save = Rect::from_min_size(pos2(left, r.top()), r.size());
        if kit::button_at_look(ui, save, "Save Mumble settings", kit::Look::WIDE, kit::Tone::Plain).clicked() {
            match self.st.draft.to_patch(had_pp) {
                // MUMBLE-57: Save always reconnects.
                Ok(patch) => {
                    self.mumble.handle.save_settings(patch);
                    self.st.draft.password.clear();
                    self.st.draft.passphrase.clear();
                    self.st.settings_open = false;
                }
                Err(msg) => self.st.alert_msg = Some(msg.to_owned()),
            }
        }
        ui.add_space(0.0);
    }

    /// The recording field (MUMBLE-58): click, press a combination; Backspace clears, Esc keeps.
    fn hotkey(&mut self, ui: &mut Ui, left: f32, w: f32, which: HotkeyField) {
        let (slot, _) = ui.allocate_exact_size(vec2(w, 39.0), Sense::hover());
        let rect = Rect::from_min_size(pos2(left, slot.top()), slot.size());
        let recording = self.st.recording == Some(which);
        let value = match which {
            HotkeyField::Mic => self.st.draft.hotkey_mic.clone(),
            HotkeyField::Deafen => self.st.draft.hotkey_deafen.clone(),
        };
        let resp = ui.interact(rect, Id::new(("pa-mb-hk", which as u8)), Sense::click());
        ui.painter().rect(rect, CornerRadius::same(7), tok::INSET, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
        kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
        // Recording changes only the focus outline: the field keeps showing its value, or the
        // placeholder, as the original's readonly input does.
        let (text, color) = if value.is_empty() {
            ("(none \u{2014} click, then press keys)".to_owned(), Color32::from_rgb(0x75, 0x75, 0x75))
        } else {
            (value, tok::TEXT)
        };
        look::text(ui, rect.left() + tok::BORDER_W + 0.55 * tok::REM, rect.center().y, &text, 0.95 * tok::REM, color);
        if recording {
            // `:focus`: the field's outline.
            ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::same(8), Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
        }
        if resp.clicked() {
            self.st.recording = if recording { None } else { Some(which) };
        }
        if recording {
            let keys: Vec<(egui::Key, egui::Modifiers)> = ui.input_mut(|i| {
                let mut got = Vec::new();
                i.events.retain(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        got.push((*key, *modifiers));
                        false
                    }
                    _ => true,
                });
                got
            });
            for (k, md) in keys {
                let slot = match which {
                    HotkeyField::Mic => &mut self.st.draft.hotkey_mic,
                    HotkeyField::Deafen => &mut self.st.draft.hotkey_deafen,
                };
                match super::hotkey::record(k, md) {
                    super::hotkey::Recorded::Cancelled => self.st.recording = None,
                    super::hotkey::Recorded::Cleared => {
                        slot.clear();
                        self.st.recording = None;
                    }
                    super::hotkey::Recorded::Set(a) => {
                        *slot = a;
                        self.st.recording = None;
                    }
                    super::hotkey::Recorded::Ignored => {}
                }
            }
        }
    }
}

/// `.hint` of the settings form: .8 rem, 1.45 line height. Its .35 rem above is the caller's, and
/// the .2 rem below collapses into the next block's own margin.
fn hint(ui: &mut Ui, left: f32, w: f32, text: &str) {
    let font = egui::FontId::proportional(16.0);
    let lines = kit::wrap_words(ui.painter(), text, &font, w);
    let (r, _) = ui.allocate_exact_size(vec2(w, 23.2 * lines.len() as f32), Sense::hover());
    for (i, line) in lines.iter().enumerate() {
        look::text(ui, left, r.top() + 23.2 * i as f32 + 11.6, line, 16.0, tok::DIM);
    }
}

/// The per-user volume `<select>` (`.vol`: .78 rem, a 26 px box).
fn vol_select(ui: &mut Ui, pen: Pen, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, shown: &str, options: &[(String, String)]) -> Option<String> {
    look::select_ex(ui, pen, rect, id, shown, 15.6, 7.0, options, true, false)
}

fn pct(v: f32) -> String {
    format!("{}%", (v * 100.0).round())
}

/// `text-overflow: ellipsis` at `size`.
fn elide(ui: &Ui, text: &str, size: f32, max: f32) -> String {
    if look::width(ui, text, size) <= max {
        return text.to_owned();
    }
    let mut s: String = text.to_owned();
    while !s.is_empty() && look::width(ui, &format!("{s}\u{2026}"), size) > max {
        s.pop();
    }
    format!("{s}\u{2026}")
}

/// A 2 px dashed border, following the corner curve.
fn dashed_rect(ui: &Ui, rect: Rect, radius: f32, stroke: Stroke) {
    let r = rect.shrink(stroke.width / 2.0);
    let rad = radius - stroke.width / 2.0;
    let mut pts: Vec<egui::Pos2> = Vec::new();
    let arc = |pts: &mut Vec<egui::Pos2>, c: egui::Pos2, from: f32| {
        for i in 0..=6 {
            let a = (from + 90.0 * i as f32 / 6.0).to_radians();
            pts.push(c + vec2(a.cos(), a.sin()) * rad);
        }
    };
    arc(&mut pts, pos2(r.right() - rad, r.top() + rad), -90.0);
    arc(&mut pts, pos2(r.right() - rad, r.bottom() - rad), 0.0);
    arc(&mut pts, pos2(r.left() + rad, r.bottom() - rad), 90.0);
    arc(&mut pts, pos2(r.left() + rad, r.top() + rad), 180.0);
    pts.push(pts[0]);
    ui.painter().extend(egui::Shape::dashed_line(&pts, stroke, 5.0, 5.0));
}

/// The two state icons (`applyStateIcon`): glyph, off, forced by an admin, tooltip.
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
    [("\u{1F3A4}", mic.0, mic.1, mic.2), ("\u{1F3A7}", spk.0, spk.1, spk.2)]
}

