//! The call UI: the meeting-area popup (`ui/meetingArea.ts`, CONFERENCE-106, 135), the full call
//! window (`ConferenceUI.ts`, CONFERENCE-100..109) and the monitor's join confirm
//! (CONFERENCE-01). Video tiles are egui textures, uploaded only when a tile's frame changed.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use pa_client_core::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, vec2,
};
use pa_client_core::kit::{self, Tone, tok};

use super::machine::{self, CallKind};
use super::media::{Device, Participant, TileInfo, initials};
use super::{ActiveCall, Conference};
use crate::audio_settings::SharedAudio;

/// The popup's stored position.
const POS_KEY: &str = "pa-meet-pos";
/// The popup's width (14 rem).
const POPUP_W: f32 = 14.0 * tok::REM;
/// Error text on a dark surface (`#f2a1a1`).
const ERR: Color32 = Color32::from_rgb(0xf2, 0xa1, 0xa1);
/// Off-state of a popup control (`#3a1f22`).
const OFF_BG: Color32 = Color32::from_rgb(0x3a, 0x1f, 0x22);

/// The side panel's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Chat,
    People,
}

/// The bar's popovers (only one open).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popover {
    Devices,
    React,
    Filter,
}

/// What the windows remember between frames.
pub struct UiState {
    pub popup_min: bool,
    pub popup_devices: bool,
    pub popup_pos: Option<Pos2>,
    pos_loaded: bool,
    /// What `pa-meet-pos` holds, so the store is written only when the popup moved.
    pos_stored: Option<String>,
    /// The side panel: closed at first, Chat selected (CONFERENCE-109).
    pub side_open: bool,
    pub side: Side,
    pub popover: Option<Popover>,
    /// The focused tile (focus layout, CONFERENCE-101).
    pub focus: Option<String>,
    pub strip_hidden: bool,
    pub seen_shares: HashSet<String>,
    pub chat_input: String,
    pub chat_unread: bool,
    pub(super) focus_chat: bool,
    /// Theatre: the focused picture alone (`#pa-conf.theater`).
    pub theater: bool,
    /// The window is fullscreen (read from the OS window each frame; the bar's Full is lit by it).
    pub fullscreen: bool,
    /// The camera filter in force (`VIDEO_FILTERS` id), as the media layer reports it.
    pub filter: &'static str,
    /// Probe only: draw the chat input's focus ring without real focus.
    pub chat_ring: bool,
    /// The pictures of the filter cards (built when the picker is first opened; bounded by `FILTERS`).
    pub previews: HashMap<&'static str, (TextureHandle, Rect)>,
    /// Devices picked in the pickers this frame (0 camera, 1 mic, 2 speaker), for
    /// `remember_devices` to store.
    pub picked: Vec<(u8, Device)>,
    /// Whether this call already moved to the remembered camera (done once per call, so a later
    /// pick in the picker is not undone).
    pub cam_restored: bool,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            popup_min: false,
            popup_devices: false,
            popup_pos: None,
            pos_loaded: false,
            pos_stored: None,
            side_open: false,
            side: Side::Chat,
            popover: None,
            focus: None,
            strip_hidden: false,
            seen_shares: HashSet::new(),
            chat_input: String::new(),
            chat_unread: false,
            focus_chat: false,
            theater: false,
            fullscreen: false,
            filter: "none",
            chat_ring: false,
            previews: HashMap::new(),
            picked: Vec::new(),
            cam_restored: false,
        }
    }
}

impl UiState {
    /// `open()` / `close()` of the window empty the chat and the People rows (CONFERENCE-108); a
    /// new call starts on the grid.
    pub fn reset_for_call(&mut self) {
        self.popover = None;
        self.focus = None;
        self.seen_shares.clear();
        self.popup_devices = false;
        self.chat_unread = false;
        self.theater = false;
        self.previews.clear();
        self.cam_restored = false;
    }
}

/// The uploaded pictures, by tile key, with the frame sequence they show.
#[derive(Resource, Default)]
pub struct Textures {
    map: HashMap<String, (TextureHandle, u64, [u32; 2])>,
}

impl Textures {
    /// The picture of a tile and its size.
    pub fn get(&self, key: &str) -> Option<(egui::TextureId, [u32; 2])> {
        self.map.get(key).map(|(h, _, s)| (h.id(), *s))
    }
}

/// The camera filter cards (`VIDEO_FILTERS`): id, label, icon.
pub const FILTERS: [(&str, &str, &str); 7] = [
    ("none", "No filter", "\u{1F6AB}"),
    ("blur", "Blur", "\u{ff32b}"),
    ("blur-strong", "Strong blur", "\u{1F4A8}"),
    ("bg-blue", "Blue", "\u{1F7E6}"),
    ("bg-office", "Office", "\u{1F3E2}"),
    ("bg-space", "Space", "\u{1F30C}"),
    ("bg-custom", "Your image", "\u{ff5bc}"),
];

/// UI actions that change who is in which call; applied here, effects through the plugin.
pub(super) enum Act {
    Leave,
    Expand,
    Minimize,
    Fullscreen,
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    mut contexts: EguiContexts,
    mut conf: ResMut<Conference>,
    mut call: NonSendMut<ActiveCall>,
    mut tex: ResMut<Textures>,
    mut out: ResMut<pa_client_core::net::Outbox>,
    mut suspend: MessageWriter<crate::VoiceSuspend>,
    audio: Res<SharedAudio>,
    time: Res<Time<Real>>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    conf.ui.fullscreen = windows.single().is_ok_and(|w| !matches!(w.mode, bevy::window::WindowMode::Windowed));
    let now = time.elapsed_secs_f64();
    let conf = &mut *conf;

    // CONFERENCE-01: the confirm before a monitor join.
    if let Some(a) = conf.confirm.clone() {
        let label = machine::conference_label(a.name.as_deref(), a.col, a.row);
        match kit::dialog(
            &ctx,
            "pa-conf-confirm",
            "Join the conference?",
            &format!("Join the conference “{label}”?"),
            &[("Join", Tone::Primary), ("Cancel", Tone::Plain)],
        ) {
            Some(0) => {
                conf.confirm = None;
                for e in conf.calls.confirm_join(a) {
                    apply(e, conf, &mut call, &mut out, &mut suspend);
                }
            }
            Some(_) => conf.confirm = None,
            None => {}
        }
    }

    let Some(kind) = conf.calls.active() else {
        tex.map.clear();
        return Ok(());
    };
    if !conf.ui.pos_loaded {
        conf.ui.pos_loaded = true;
        conf.ui.pos_stored = audio.prefs.get(POS_KEY);
        conf.ui.popup_pos = conf.ui.pos_stored.clone().and_then(|j| {
            let v: serde_json::Value = serde_json::from_str(&j).ok()?;
            Some(Pos2::new(
                v.get("left")?.as_f64()? as f32,
                v.get("top")?.as_f64()? as f32,
            ))
        });
    }

    // CONFERENCE-74: `M` toggles the active call's mic (not while typing, no modifier).
    if !ctx.egui_wants_keyboard_input()
        && ctx.input(|i| i.key_pressed(egui::Key::M) && !i.modifiers.any())
        && let Some(c) = call.0.as_mut()
    {
        c.set_mic(!conf.state.mic_on);
    }

    let mut acts = Vec::new();
    let full = kind == CallKind::Monitor || conf.calls.expanded;
    // Hidden tiles pause their video (adaptive stream); the popup minimised shows none.
    let showing: HashSet<String> = if full || !conf.ui.popup_min {
        conf.tiles
            .iter()
            .filter(|t| full || !t.screen)
            .map(|t| t.key.clone())
            .collect()
    } else {
        HashSet::new()
    };
    if let Some(c) = call.0.as_mut() {
        upload(&ctx, c.as_mut(), &conf.tiles, &showing, &mut tex);
    }
    if full {
        super::view::full_window(&ctx, conf, &mut call, &tex, &audio, kind, now, &mut acts);
    } else {
        popup(&ctx, conf, &mut call, &tex, &audio, &mut acts);
    }
    for a in acts {
        let effects = match a {
            Act::Leave => match kind {
                CallKind::Monitor => conf.calls.leave_monitor(),
                CallKind::Area => conf.calls.leave_area(),
            },
            Act::Expand => {
                conf.calls.expand();
                Vec::new()
            }
            Act::Minimize => {
                conf.calls.minimize();
                Vec::new()
            }
            Act::Fullscreen => {
                // The bar's ⛶ Full: the window itself goes fullscreen and comes back.
                if let Ok(mut w) = windows.single_mut() {
                    w.mode = if matches!(w.mode, bevy::window::WindowMode::Windowed) {
                        bevy::window::WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current)
                    } else {
                        bevy::window::WindowMode::Windowed
                    };
                }
                Vec::new()
            }
        };
        for e in effects {
            apply(e, conf, &mut call, &mut out, &mut suspend);
        }
    }
    Ok(())
}

/// The effects a UI action can cause (a leave): the message and the teardown.
fn apply(
    e: machine::Effect,
    conf: &mut Conference,
    call: &mut ActiveCall,
    out: &mut pa_client_core::net::Outbox,
    suspend: &mut MessageWriter<crate::VoiceSuspend>,
) {
    match e {
        machine::Effect::Send(ty, body) => out.send(ty, body),
        machine::Effect::TearDown(kind) => {
            if let Some(mut c) = call.0.take() {
                c.leave();
            }
            conf.clear_call();
            suspend.write(crate::VoiceSuspend {
                reason: kind.suspend_reason(),
                on: false,
            });
        }
        machine::Effect::Confirm(a) => conf.confirm = Some(a),
        // A join never connects from the UI: the token arrives as a message.
        machine::Effect::Connect { .. } | machine::Effect::NotConfigured(_) => {}
    }
}

/// Upload the frames of the tiles that are shown and tell the engine which are not.
fn upload(
    ctx: &egui::Context,
    call: &mut dyn super::media::CallBackend,
    tiles: &[TileInfo],
    showing: &HashSet<String>,
    tex: &mut Textures,
) {
    tex.map.retain(|k, _| tiles.iter().any(|t| &t.key == k));
    for t in tiles {
        let visible = showing.contains(&t.key);
        call.show_tile(&t.key, visible, (640, 360));
        if !visible {
            continue;
        }
        let known = tex.map.get(&t.key).map_or(0, |e| e.1);
        let mut got = None;
        call.with_frame(&t.key, known, &mut |f| {
            if f.width == 0 || f.height == 0 || f.rgba.len() < (f.width * f.height * 4) as usize {
                return;
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([f.width as usize, f.height as usize], f.rgba);
            got = Some((img, f.seq, [f.width, f.height]));
        });
        if let Some((img, seq, size)) = got {
            match tex.map.get_mut(&t.key) {
                Some(e) => {
                    e.0.set(img, TextureOptions::LINEAR);
                    e.1 = seq;
                    e.2 = size;
                }
                None => {
                    let h = ctx.load_texture(format!("pa-conf/{}", t.key), img, TextureOptions::LINEAR);
                    tex.map.insert(t.key.clone(), (h, seq, size));
                }
            }
        }
    }
}

pub(super) fn participant<'a>(conf: &'a Conference, t: &TileInfo) -> Option<&'a Participant> {
    conf.participants
        .iter()
        .find(|p| p.identity == t.identity || (t.local && p.is_local))
}

/// One tile: the picture (cover for a camera, contain for a screen, a mirrored local camera), or a
/// black "camera off" screen with the initials; the name, the mic-off badge and the speaking glow
/// (participant tiles only, CONFERENCE-59) and a reaction badge.
fn draw_tile(
    ui: &mut Ui,
    rect: Rect,
    conf: &Conference,
    tex: &Textures,
    t: &TileInfo,
    now_badge: Option<&str>,
) -> egui::Response {
    let resp = ui.allocate_rect(rect, Sense::click());
    let p = ui.painter_at(rect);
    let part = participant(conf, t);
    let name = part.map_or_else(|| t.identity.clone(), |p| p.name.clone());
    let cam_on = t.screen || part.is_some_and(|p| p.camera);
    let picture = tex.map.get(&t.key).filter(|_| cam_on);
    let speaking = !t.screen && part.is_some_and(|p| p.speaking);
    p.rect_filled(
        rect,
        CornerRadius::same(6),
        if picture.is_some() || !cam_on {
            Color32::BLACK
        } else {
            tok::INSET
        },
    );
    if let Some((h, _, [w, hh])) = picture {
        let (iw, ih) = (*w as f32, *hh as f32);
        let mut uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut dst = rect;
        let (ra, ia) = (rect.width() / rect.height(), iw / ih);
        if t.screen {
            // contain: never cropped
            if ia > ra {
                let hgt = rect.width() / ia;
                dst = Rect::from_center_size(rect.center(), vec2(rect.width(), hgt));
            } else {
                let wid = rect.height() * ia;
                dst = Rect::from_center_size(rect.center(), vec2(wid, rect.height()));
            }
        } else if ia > ra {
            let f = ra / ia;
            uv = Rect::from_min_max(Pos2::new((1.0 - f) / 2.0, 0.0), Pos2::new((1.0 + f) / 2.0, 1.0));
        } else {
            let f = ia / ra;
            uv = Rect::from_min_max(Pos2::new(0.0, (1.0 - f) / 2.0), Pos2::new(1.0, (1.0 + f) / 2.0));
        }
        if t.local && !t.screen {
            uv = Rect::from_min_max(Pos2::new(uv.max.x, uv.min.y), Pos2::new(uv.min.x, uv.max.y));
        }
        p.image(h.id(), dst, uv, Color32::WHITE);
    } else {
        let r = (rect.height() * 0.18).clamp(12.0, 40.0);
        p.circle(rect.center(), r, tok::DEEP_INSET, Stroke::new(1.0, tok::BORDER));
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            initials(&name),
            FontId::proportional(r * 0.7),
            Color32::from_rgb(0xd7, 0xd9, 0xda),
        );
    }
    let label = if t.screen { format!("🖥 {name}") } else { name };
    let at = rect.left_bottom() + vec2(5.0, -4.0);
    p.text(
        at + vec2(1.0, 1.0),
        Align2::LEFT_BOTTOM,
        &label,
        FontId::proportional(12.0),
        Color32::BLACK,
    );
    p.text(
        at,
        Align2::LEFT_BOTTOM,
        &label,
        FontId::proportional(12.0),
        Color32::WHITE,
    );
    if !t.screen && part.is_some_and(|p| p.mic_muted) {
        p.text(
            rect.right_top() + vec2(-5.0, 4.0),
            Align2::RIGHT_TOP,
            "🚫",
            FontId::proportional(13.0),
            Color32::WHITE,
        );
    }
    if let Some(e) = now_badge {
        p.text(
            rect.left_top() + vec2(6.0, 4.0),
            Align2::LEFT_TOP,
            e,
            FontId::proportional(24.0),
            Color32::WHITE,
        );
    }
    let stroke = if speaking {
        Stroke::new(3.0, tok::PRIMARY_TOP)
    } else {
        Stroke::new(tok::BORDER_W, tok::BORDER)
    };
    p.rect_stroke(rect, CornerRadius::same(6), stroke, StrokeKind::Inside);
    resp
}

/// The reaction badge on a sender's tile (2.6 s).
pub(super) fn badge_for<'a>(conf: &'a Conference, t: &TileInfo, now: f64) -> Option<&'a str> {
    if t.screen {
        return None;
    }
    conf.reactions
        .iter()
        .rev()
        .find(|r| now - r.started < 2.6 && (r.identity == t.identity || (t.local && r.from == "You")))
        .map(|r| r.emoji)
}

// ---- the popup ------------------------------------------------------------------------------

fn small_btn(ui: &mut Ui, text: &str, tip: &str, off: bool, danger: bool) -> egui::Response {
    let fill = if danger {
        tok::DANGER
    } else if off {
        OFF_BG
    } else {
        tok::INSET
    };
    let r = ui
        .add(
            egui::Button::new(RichText::new(text).size(14.0).color(tok::TEXT))
                .fill(fill)
                .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
                .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
                .min_size(vec2(36.0, 28.0)),
        )
        .on_hover_text(tip);
    let (top, bottom) = if danger {
        (tok::DANGER_TOP, tok::DANGER_BOTTOM)
    } else {
        (tok::BEVEL_TOP, tok::BEVEL_BOTTOM)
    };
    kit::paint_bevel(ui, r.rect, top, bottom, tok::BUTTON_RADIUS);
    r
}

fn popup(
    ctx: &egui::Context,
    conf: &mut Conference,
    call: &mut ActiveCall,
    tex: &Textures,
    audio: &SharedAudio,
    acts: &mut Vec<Act>,
) {
    let screen = ctx.content_rect();
    let title = if conf.title.is_empty() {
        "👥 Meeting area".to_owned()
    } else {
        format!("👥 {}", conf.title)
    };
    let default = Pos2::new(screen.right() - POPUP_W - 12.0 - 24.0, screen.bottom() - 260.0);
    let mut win = egui::Window::new("meeting-area")
        .id(Id::new("pa-meeting"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .frame(kit::panel_frame().inner_margin(Margin::same(10)))
        .default_pos(default)
        .constrain(true);
    if let Some(p) = conf.ui.popup_pos.take() {
        win = win.current_pos(p);
    }
    let shown = win.show(ctx, |ui| {
        ui.set_width(POPUP_W - 20.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&title).strong().color(tok::TEXT_BRIGHT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (g, tip) = if conf.ui.popup_min {
                    ("🗖", "Restore")
                } else {
                    ("🗕", "Minimise (the call keeps running)")
                };
                if small_btn(ui, g, tip, false, false).clicked() {
                    conf.ui.popup_min = !conf.ui.popup_min;
                    conf.ui.popup_devices = false;
                }
                if conf.state.error.is_none() {
                    ui.label(RichText::new(conf.state.status()).size(12.0).color(tok::LIVE));
                }
            });
        });
        // An error is a sentence, not a status word: it gets its own wrapped line under the
        // title instead of being squeezed in beside it (the browser's flex row wraps it too).
        if let Some(e) = &conf.state.error {
            ui.add(egui::Label::new(RichText::new(e).size(12.0).color(ERR)).wrap());
        }
        if let Some(line) = machine::elsewhere_line(&conf.calls.elsewhere) {
            let tip = format!(
                "Same room name, different area — you cannot see them from here:\n{}",
                conf.calls.elsewhere.join("\n")
            );
            kit::inset_frame().inner_margin(Margin::symmetric(6, 3)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(line).size(11.5).color(tok::MUTED)).truncate())
                    .on_hover_text(tip);
            });
        }
        if conf.ui.popup_min {
            return;
        }
        // The stage: a 2-column grid of 4:3 tiles, at most 14 rem tall, scrolling.
        let tiles: Vec<TileInfo> = conf.tiles.iter().filter(|t| !t.screen).cloned().collect();
        egui::ScrollArea::vertical().max_height(14.0 * tok::REM).show(ui, |ui| {
            let w = ((ui.available_width() - 6.0) / 2.0).floor();
            let h = (w * 3.0 / 4.0).floor();
            for pair in tiles.chunks(2) {
                ui.horizontal(|ui| {
                    for t in pair {
                        let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                        draw_tile(ui, rect, conf, tex, t, None);
                    }
                });
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let s = conf.state.clone();
            if small_btn(
                ui,
                if s.mic_on { "🎤" } else { "🔇" },
                "Toggle microphone",
                !s.mic_on,
                false,
            )
            .clicked()
                && let Some(c) = call.0.as_mut()
            {
                c.set_mic(!s.mic_on);
            }
            if small_btn(
                ui,
                if s.cam_on { "📷" } else { "🚫" },
                "Toggle camera",
                !s.cam_on,
                false,
            )
            .clicked()
                && let Some(c) = call.0.as_mut()
            {
                c.set_camera(!s.cam_on);
            }
            if small_btn(ui, "⚙", "Choose camera / mic / speaker", false, false).clicked() {
                conf.ui.popup_devices = !conf.ui.popup_devices;
            }
            if small_btn(ui, "⛶", "Switch to full meeting view", false, false).clicked() {
                acts.push(Act::Expand);
            }
            if small_btn(ui, "📵", "Leave the call", false, true).clicked() {
                acts.push(Act::Leave);
            }
        });
        if conf.ui.popup_devices {
            kit::inset_frame().show(ui, |ui| {
                device_rows(ui, conf, call, true);
            });
        }
    });
    // Remember where it was left (`pa-meet-pos`), once the drag is over.
    if let Some(r) = shown
        && !ctx.input(|i| i.pointer.any_down())
    {
        let pos = r.response.rect.min;
        let now = serde_json::json!({ "left": pos.x.round(), "top": pos.y.round() }).to_string();
        let moved = (pos - default).length() > 1.0 || conf.ui.pos_stored.is_some();
        if moved && conf.ui.pos_stored.as_deref() != Some(now.as_str()) {
            audio.prefs.set(POS_KEY, &now);
            conf.ui.pos_stored = Some(now);
        }
    }
}

/// The device pickers: only kinds with two or more devices (CONFERENCE-81, 85). `bare` is the
/// popup's look (icons only).
fn device_rows(ui: &mut Ui, conf: &mut Conference, call: &mut ActiveCall, bare: bool) {
    let mut picked = Vec::new();
    let d = &conf.devices;
    type Row<'a> = (&'a str, &'a str, &'a Vec<Device>, &'a Option<String>, u8);
    let rows: [Row; 3] = [
        ("📷", "📷 Camera", &d.cameras, &d.cam_id, 0),
        ("🎤", "🎤 Microphone", &d.mics, &d.mic_id, 1),
        ("🔊", "🔊 Speaker", &d.speakers, &d.speaker_id, 2),
    ];
    let mut any = false;
    for (icon, label, list, active, which) in rows {
        if list.len() < 2 {
            continue;
        }
        any = true;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if bare { icon } else { label })
                    .size(12.0)
                    .color(tok::DIM),
            );
            let name = |i: usize, dev: &Device| {
                if !dev.label.is_empty() {
                    dev.label.clone()
                } else if bare {
                    icon.to_owned()
                } else {
                    format!("{icon} {}", i + 1)
                }
            };
            let current = list
                .iter()
                .enumerate()
                .find(|(_, x)| Some(&x.id) == active.as_ref())
                .map_or_else(String::new, |(i, x)| name(i, x));
            egui::ComboBox::from_id_salt(("pa-conf-dev", which, bare))
                .selected_text(current)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (i, dev) in list.iter().enumerate() {
                        if ui
                            .selectable_label(Some(&dev.id) == active.as_ref(), name(i, dev))
                            .clicked()
                            && let Some(c) = call.0.as_mut()
                        {
                            picked.push((which, dev.clone()));
                            match which {
                                0 => c.switch_camera(&dev.id),
                                1 => c.switch_mic(&dev.id),
                                _ => c.switch_speaker(&dev.id),
                            }
                        }
                    }
                });
        });
    }
    if !any {
        ui.label(RichText::new("No selectable devices.").size(12.0).color(tok::MUTED));
    }
    conf.ui.picked.extend(picked);
}

// ---- the full window ----------------------------------------------------------------------------

/// CONFERENCE-102: the column count that maximises a 16:9 tile's width (gap 8, pad 8, at least 120).
pub fn grid(n: usize, w: f32, h: f32) -> (usize, f32) {
    const GAP: f32 = 8.0;
    const PAD: f32 = 8.0;
    if n == 0 {
        return (1, 0.0);
    }
    let mut best = (1, 0.0f32);
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let by_w = (w - 2.0 * PAD - (cols as f32 - 1.0) * GAP) / cols as f32;
        let by_h = (h - 2.0 * PAD - (rows as f32 - 1.0) * GAP) / rows as f32 * 16.0 / 9.0;
        let tw = by_w.min(by_h).floor();
        if tw > best.1 {
            best = (cols, tw);
        }
    }
    (best.0, best.1.max(120.0))
}

/// The reaction effect over the stage (CONFERENCE-63): rising particles and one hero emoji with
/// the sender's name (the newest replaces the previous one).
pub(super) fn reactions_fx(ui: &mut Ui, stage: Rect, conf: &Conference, now: f64) {
    let p = ui.painter_at(stage);
    for r in &conf.reactions {
        let t = (now - r.started) as f32;
        for [x, size, dx, dur, delay] in &r.particles {
            let k = ((t - delay) / dur).clamp(0.0, 1.0);
            if t < *delay || k >= 1.0 {
                continue;
            }
            let alpha = if k < 0.12 {
                k / 0.12
            } else if k > 0.75 {
                (1.0 - k) / 0.25
            } else {
                1.0
            };
            let pos = Pos2::new(
                stage.left() + stage.width() * x / 100.0 + dx * k,
                stage.bottom() + 32.0 - (stage.height() + 64.0) * k,
            );
            p.text(
                pos,
                Align2::CENTER_CENTER,
                r.emoji,
                FontId::proportional(size * tok::REM),
                Color32::WHITE.gamma_multiply(alpha),
            );
        }
    }
    if let Some(r) = conf.reactions.last() {
        let t = (now - r.started) as f32 / 1.7;
        if t < 1.0 {
            let scale = if t < 0.18 {
                0.3 + (1.15 - 0.3) * t / 0.18
            } else if t < 0.34 {
                1.15 - 0.15 * (t - 0.18) / 0.16
            } else {
                1.0 - 0.1 * (t - 0.34) / 0.66
            };
            let alpha = if t < 0.18 {
                t / 0.18
            } else if t > 0.34 {
                1.0 - (t - 0.34) / 0.66
            } else {
                1.0
            };
            let lift = if t > 0.34 {
                (t - 0.34) / 0.66 * stage.height() * 0.2
            } else {
                0.0
            };
            let c = Pos2::new(stage.center().x, stage.top() + stage.height() * 0.44 - lift);
            p.text(
                c,
                Align2::CENTER_CENTER,
                r.emoji,
                FontId::proportional(88.0 * scale),
                Color32::WHITE.gamma_multiply(alpha),
            );
            let who = p.layout_no_wrap(
                r.from.clone(),
                FontId::proportional(15.0),
                Color32::WHITE.gamma_multiply(alpha),
            );
            let box_ = Rect::from_center_size(c + vec2(0.0, 62.0 * scale), who.size() + vec2(18.0, 8.0));
            p.rect(
                box_,
                CornerRadius::same(8),
                tok::SURFACE.gamma_multiply(alpha),
                Stroke::new(tok::BORDER_W, tok::BORDER.gamma_multiply(alpha)),
                StrokeKind::Inside,
            );
            p.galley(box_.center() - who.size() / 2.0, who, Color32::WHITE);
        }
    }
    if !conf.reactions.is_empty() {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_102_grid_maximises_the_tile_width() {
        // one tile fills the width of a wide stage
        let (c, w) = grid(1, 1000.0, 600.0);
        assert_eq!(c, 1);
        assert!(w > 900.0 && w <= 984.0);
        // four tiles on a wide stage: 2x2 beats 4x1 when height is the limit
        assert_eq!(grid(4, 1200.0, 700.0).0, 2);
        // a very wide, low stage puts them in one row
        assert_eq!(grid(4, 3000.0, 300.0).0, 4);
        // the minimum width
        assert_eq!(grid(30, 300.0, 200.0).1, 120.0);
    }
}
