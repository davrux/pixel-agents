//! The call UI: the meeting-area popup (`ui/meetingArea.ts`, CONFERENCE-106, 135), the full call
//! window (`ConferenceUI.ts`, CONFERENCE-100..109) and the monitor's join confirm
//! (CONFERENCE-01). Video tiles are egui textures, uploaded only when a tile's frame changed.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use pa_client_core::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Order, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, UiBuilder, vec2,
};
use pa_client_core::kit::{self, Tone, tok};

use super::machine::{self, CallKind};
use super::media::{CallState, Device, Participant, REACTIONS, TileInfo, initials};
use super::{ActiveCall, Conference, remember_volume};
use crate::audio_settings::SharedAudio;

/// The popup's stored position.
const POS_KEY: &str = "pa-meet-pos";
/// The popup's width (14 rem).
const POPUP_W: f32 = 14.0 * tok::REM;
/// The side panel's width (17 rem).
const SIDE_W: f32 = 17.0 * tok::REM;
/// Error text on a dark surface (`#f2a1a1`).
const ERR: Color32 = Color32::from_rgb(0xf2, 0xa1, 0xa1);
/// The stage's background (`#141312`).
const STAGE: Color32 = tok::DEEP_INSET;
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
}

/// What the windows remember between frames.
#[derive(Default)]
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
    focus_chat: bool,
    /// Devices picked in the pickers this frame (0 camera, 1 mic, 2 speaker), for
    /// `remember_devices` to store.
    pub picked: Vec<(u8, Device)>,
    /// Whether this call already moved to the remembered camera (done once per call, so a later
    /// pick in the picker is not undone).
    pub cam_restored: bool,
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
        self.cam_restored = false;
    }
}

/// The uploaded pictures, by tile key, with the frame sequence they show.
#[derive(Resource, Default)]
pub struct Textures {
    map: HashMap<String, (TextureHandle, u64, [u32; 2])>,
}

/// UI actions that change who is in which call; applied here, effects through the plugin.
enum Act {
    Leave,
    Expand,
    Minimize,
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
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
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
        full_window(&ctx, conf, &mut call, &tex, &audio, kind, now, &mut acts);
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

fn participant<'a>(conf: &'a Conference, t: &TileInfo) -> Option<&'a Participant> {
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
fn badge_for<'a>(conf: &'a Conference, t: &TileInfo, now: f64) -> Option<&'a str> {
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

fn bar_btn(ui: &mut Ui, icon: &str, label: &str, on: bool, off: bool, danger: bool) -> egui::Response {
    let fill = if danger {
        tok::DANGER
    } else if on {
        tok::PRIMARY
    } else {
        tok::RAISED
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(62.0, 52.0), Sense::click());
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(tok::BUTTON_RADIUS),
        if resp.hovered() && !on && !danger {
            tok::SEGMENT_ON
        } else {
            fill
        },
        Stroke::new(tok::BORDER_W, tok::BORDER),
        StrokeKind::Inside,
    );
    let (top, bottom) = if danger {
        (tok::DANGER_TOP, tok::DANGER_BOTTOM)
    } else if on {
        (tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM)
    } else {
        (tok::BEVEL_TOP, tok::BEVEL_BOTTOM)
    };
    kit::paint_bevel(ui, rect, top, bottom, tok::BUTTON_RADIUS);
    let c = if off { tok::DIM } else { tok::TEXT_BRIGHT };
    p.text(
        rect.center() - vec2(0.0, 8.0),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(18.0),
        c,
    );
    p.text(
        rect.center() + vec2(0.0, 13.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        c,
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn full_window(
    ctx: &egui::Context,
    conf: &mut Conference,
    call: &mut ActiveCall,
    tex: &Textures,
    audio: &SharedAudio,
    kind: CallKind,
    now: f64,
    acts: &mut Vec<Act>,
) {
    let screen = ctx.content_rect();
    // Esc pops exactly one level: a popover, then the focus (CONFERENCE-101).
    if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if conf.ui.popover.is_some() {
            conf.ui.popover = None;
        } else if conf.ui.focus.is_some() {
            conf.ui.focus = None;
        }
    }
    egui::Area::new(Id::new("pa-conf"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.painter().rect_filled(screen, CornerRadius::ZERO, tok::SURFACE);
            // Swallow clicks on the window's background so they never reach the world.
            ui.interact(screen, Id::new("pa-conf-bg"), Sense::click_and_drag());
            let head = Rect::from_min_size(screen.min, vec2(screen.width(), 44.0));
            let bar = Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - 68.0), screen.max);
            let side = conf.ui.side_open.then(|| {
                Rect::from_min_max(
                    Pos2::new(screen.right() - SIDE_W, head.bottom()),
                    Pos2::new(screen.right(), bar.top()),
                )
            });
            let stage = Rect::from_min_max(
                Pos2::new(screen.left(), head.bottom()),
                Pos2::new(side.map_or(screen.right(), |s| s.left()), bar.top()),
            );
            header(ui, head, conf, kind, acts);
            ui.painter().rect_filled(stage, CornerRadius::ZERO, STAGE);
            stage_view(ui, stage, conf, tex, now);
            if let Some(s) = side {
                side_panel(ui, s, conf, call, audio);
            }
            control_bar(ui, bar, conf, call, kind, acts);
            if let Some((t, _)) = &conf.toast {
                let r = Rect::from_center_size(
                    Pos2::new(stage.center().x, stage.top() + 28.0),
                    vec2(stage.width().min(520.0), 34.0),
                );
                let p = ui.painter();
                p.rect(
                    r,
                    CornerRadius::same(tok::BUTTON_RADIUS),
                    tok::RAISED,
                    Stroke::new(tok::BORDER_W, tok::BORDER),
                    StrokeKind::Inside,
                );
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    t,
                    FontId::proportional(13.0),
                    tok::TEXT,
                );
            }
            reactions_fx(ui, stage, conf, now);
        });
}

fn header(ui: &mut Ui, r: Rect, conf: &mut Conference, kind: CallKind, acts: &mut Vec<Act>) {
    let p = ui.painter();
    p.line_segment(
        [r.left_bottom(), r.right_bottom()],
        Stroke::new(tok::BORDER_W, tok::BORDER),
    );
    let title = if conf.title.is_empty() {
        match kind {
            CallKind::Monitor => "📹 Monitor".to_owned(),
            CallKind::Area => "📹 Meeting area".to_owned(),
        }
    } else {
        format!("📹 {}", conf.title)
    };
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(r.shrink2(vec2(14.0, 8.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.label(RichText::new(title).size(18.0).color(tok::TEXT_BRIGHT));
    let n = conf.people;
    child.label(
        RichText::new(format!("· {n} {}", if n == 1 { "person" } else { "people" }))
            .size(13.0)
            .color(tok::DIM),
    );
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if kind == CallKind::Area && kit::button(ui, "🗕", Tone::Plain).on_hover_text("Minimize").clicked() {
            acts.push(Act::Minimize);
        }
        let color = if conf.state.error.is_some() { ERR } else { tok::LIVE };
        ui.label(RichText::new(conf.state.status()).size(13.0).color(color));
    });
}

fn stage_view(ui: &mut Ui, stage: Rect, conf: &mut Conference, tex: &Textures, now: f64) {
    let tiles = conf.tiles.clone();
    if tiles.is_empty() {
        let msg = if conf.state.connected {
            "Nobody is here yet."
        } else {
            ""
        };
        ui.painter().text(
            stage.center(),
            Align2::CENTER_CENTER,
            msg,
            FontId::proportional(14.0),
            tok::DIM,
        );
        return;
    }
    let focused = conf
        .ui
        .focus
        .clone()
        .and_then(|f| tiles.iter().find(|t| t.key == f).cloned());
    let mut clicked: Option<String> = None;
    let mut double = false;
    if let Some(f) = focused {
        let others: Vec<&TileInfo> = tiles.iter().filter(|t| t.key != f.key).collect();
        let strip_h = if others.is_empty() || conf.ui.strip_hidden {
            0.0
        } else {
            112.0
        };
        let main = Rect::from_min_max(
            stage.min + vec2(8.0, 8.0),
            Pos2::new(stage.right() - 8.0, stage.bottom() - 8.0 - strip_h),
        );
        let r = draw_tile(ui, main, conf, tex, &f, badge_for(conf, &f, now));
        if r.double_clicked() {
            double = true;
        }
        // The focused tile's overlay buttons: ▦ back to the grid, 👥 the filmstrip.
        let mut c = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    main.right_top() + vec2(-90.0, 6.0),
                    vec2(84.0, 30.0),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        if small_btn(&mut c, "▦", "Back to the grid (Esc)", false, false).clicked() {
            conf.ui.focus = None;
        }
        if !others.is_empty() && small_btn(&mut c, "👥", "Show or hide the filmstrip", false, false).clicked() {
            conf.ui.strip_hidden = !conf.ui.strip_hidden;
        }
        if strip_h > 0.0 {
            let th = strip_h - 16.0;
            let tw = th * 16.0 / 9.0;
            let total = others.len() as f32 * (tw + 8.0) - 8.0;
            let mut x = stage.center().x - total / 2.0;
            for t in others {
                let rect = Rect::from_min_size(Pos2::new(x, stage.bottom() - strip_h), vec2(tw, th));
                if draw_tile(ui, rect, conf, tex, t, badge_for(conf, t, now)).clicked() {
                    clicked = Some(t.key.clone());
                }
                x += tw + 8.0;
            }
        }
    } else {
        let (cols, tw) = grid(tiles.len(), stage.width(), stage.height());
        let th = (tw * 9.0 / 16.0).floor();
        let rows = tiles.len().div_ceil(cols);
        let total_h = rows as f32 * (th + 8.0) - 8.0;
        let mut y = stage.center().y - total_h / 2.0;
        for row in tiles.chunks(cols) {
            let row_w = row.len() as f32 * (tw + 8.0) - 8.0;
            let mut x = stage.center().x - row_w / 2.0;
            for t in row {
                let rect = Rect::from_min_size(Pos2::new(x, y), vec2(tw, th));
                if draw_tile(ui, rect, conf, tex, t, badge_for(conf, t, now)).clicked() {
                    clicked = Some(t.key.clone());
                }
                x += tw + 8.0;
            }
            y += th + 8.0;
        }
    }
    if double {
        conf.ui.focus = None;
    } else if let Some(k) = clicked {
        conf.ui.focus = Some(k);
    }
}

fn side_panel(ui: &mut Ui, r: Rect, conf: &mut Conference, call: &mut ActiveCall, audio: &SharedAudio) {
    ui.painter().rect_filled(r, CornerRadius::ZERO, tok::SURFACE);
    ui.painter()
        .line_segment([r.left_top(), r.left_bottom()], Stroke::new(tok::BORDER_W, tok::BORDER));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(r.shrink(10.0))
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut child;
    let mut tab = conf.ui.side;
    if kit::segmented(ui, &mut tab, &[(Side::Chat, "Chat"), (Side::People, "People")]) {
        conf.ui.side = tab;
        if tab == Side::Chat {
            conf.ui.focus_chat = true;
        }
    }
    ui.add_space(6.0);
    match conf.ui.side {
        Side::Chat => chat_panel(ui, conf, call),
        Side::People => people_panel(ui, conf, call, audio),
    }
}

fn chat_panel(ui: &mut Ui, conf: &mut Conference, call: &mut ActiveCall) {
    conf.ui.chat_unread = false;
    let input_h = 40.0;
    let log_h = (ui.available_height() - input_h).max(60.0);
    let offset = chrono::Local::now().offset().local_minus_utc() as f64 * 1000.0;
    kit::inset_frame().show(ui, |ui| {
        ui.set_min_size(vec2(ui.available_width(), log_h - 16.0));
        egui::ScrollArea::vertical()
            .max_height(log_h - 16.0)
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if conf.chat.is_empty() {
                    ui.label(RichText::new("No messages yet.").size(12.0).color(tok::DIM));
                }
                for l in &conf.chat {
                    let mins = (((l.at + offset) / 60_000.0).floor() as i64).rem_euclid(24 * 60);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(
                            RichText::new(format!("{:02}:{:02}", mins / 60, mins % 60))
                                .size(11.0)
                                .color(tok::DIM),
                        );
                        ui.label(RichText::new(&l.from).strong().size(13.0).color(tok::TEXT_BRIGHT));
                        ui.label(RichText::new(&l.text).size(13.0));
                    });
                }
            });
    });
    ui.add_space(4.0);
    let r = ui.add(
        egui::TextEdit::singleline(&mut conf.ui.chat_input)
            .char_limit(500)
            .hint_text(RichText::new("Message everyone…").color(tok::DIM))
            .desired_width(ui.available_width())
            .background_color(tok::DEEP_INSET)
            .margin(Margin::symmetric(8, 6)),
    );
    if std::mem::take(&mut conf.ui.focus_chat) {
        r.request_focus();
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let text = conf.ui.chat_input.trim().to_owned();
        conf.ui.chat_input.clear();
        if !text.is_empty()
            && let Some(c) = call.0.as_mut()
        {
            c.send_chat(&text);
        }
        r.request_focus();
    }
}

fn people_panel(ui: &mut Ui, conf: &mut Conference, call: &mut ActiveCall, audio: &SharedAudio) {
    let list = conf.participants.clone();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for p in &list {
            kit::list_row(ui, false, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).color(tok::TEXT_BRIGHT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(format!(
                            "{} {}",
                            if p.mic_muted { "🔇" } else { "🎤" },
                            if p.camera { "📷" } else { "🚫" }
                        ));
                    });
                });
                if p.is_local {
                    return;
                }
                ui.horizontal(|ui| {
                    let r = ui.add_enabled(
                        !p.mic_muted,
                        egui::Button::new(RichText::new("Mute for all").size(12.0)),
                    );
                    if r.on_hover_text("Turn their microphone off for everyone (they can unmute themselves)")
                        .clicked()
                        && let Some(c) = call.0.as_mut()
                    {
                        c.request_mute(&p.identity);
                    }
                });
                ui.horizontal(|ui| {
                    let (g, tip) = if p.muted_locally {
                        ("🔇", "Unmute for me")
                    } else {
                        ("🔊", "Mute for me")
                    };
                    let fill = if p.muted_locally { tok::PRIMARY } else { tok::RAISED };
                    if ui.add(egui::Button::new(g).fill(fill)).on_hover_text(tip).clicked()
                        && let Some(c) = call.0.as_mut()
                    {
                        c.set_muted(&p.identity, !p.muted_locally);
                    }
                    let mut v = (p.volume * 100.0).round();
                    let r = ui.add(egui::Slider::new(&mut v, 0.0..=100.0).show_value(false));
                    ui.label(RichText::new(format!("{}%", v as i32)).size(12.0).color(tok::MUTED));
                    if r.changed()
                        && let Some(c) = call.0.as_mut()
                    {
                        c.set_volume(&p.identity, v / 100.0);
                        remember_volume(audio, &p.name, &p.identity, v / 100.0);
                        if let Some(q) = conf.participants.iter_mut().find(|q| q.identity == p.identity) {
                            q.volume = v / 100.0;
                        }
                    }
                });
            });
            ui.add_space(4.0);
        }
    });
}

fn control_bar(
    ui: &mut Ui,
    r: Rect,
    conf: &mut Conference,
    call: &mut ActiveCall,
    kind: CallKind,
    acts: &mut Vec<Act>,
) {
    ui.painter()
        .line_segment([r.left_top(), r.right_top()], Stroke::new(tok::BORDER_W, tok::BORDER));
    let n = 9 + usize::from(kind == CallKind::Area);
    let w = n as f32 * 68.0;
    let inner = Rect::from_center_size(r.center(), vec2(w, 56.0));
    let mut c = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let ui = &mut c;
    let s: CallState = conf.state.clone();
    if bar_btn(ui, if s.mic_on { "🎤" } else { "🔇" }, "Mic", false, !s.mic_on, false).clicked()
        && let Some(x) = call.0.as_mut()
    {
        x.set_mic(!s.mic_on);
    }
    if bar_btn(ui, if s.cam_on { "📷" } else { "🚫" }, "Cam", false, !s.cam_on, false).clicked()
        && let Some(x) = call.0.as_mut()
    {
        x.set_camera(!s.cam_on);
    }
    if bar_btn(
        ui,
        "🖥",
        if s.screen_on { "Stop" } else { "Share" },
        s.screen_on,
        false,
        false,
    )
    .clicked()
        && let Some(x) = call.0.as_mut()
    {
        x.set_screen(!s.screen_on);
    }
    let react = bar_btn(ui, "😀", "React", conf.ui.popover == Some(Popover::React), false, false);
    if react.clicked() {
        conf.ui.popover = if conf.ui.popover == Some(Popover::React) {
            None
        } else {
            Some(Popover::React)
        };
    }
    let unread = conf.ui.chat_unread && !(conf.ui.side_open && conf.ui.side == Side::Chat);
    if bar_btn(
        ui,
        "💬",
        if unread { "Chat •" } else { "Chat" },
        conf.ui.side_open && conf.ui.side == Side::Chat,
        false,
        false,
    )
    .clicked()
    {
        toggle_side(conf, Side::Chat);
    }
    if bar_btn(
        ui,
        "👥",
        "People",
        conf.ui.side_open && conf.ui.side == Side::People,
        false,
        false,
    )
    .clicked()
    {
        toggle_side(conf, Side::People);
    }
    let dev = bar_btn(
        ui,
        "⚙",
        "Devices",
        conf.ui.popover == Some(Popover::Devices),
        false,
        false,
    );
    if dev.clicked() {
        conf.ui.popover = if conf.ui.popover == Some(Popover::Devices) {
            None
        } else {
            Some(Popover::Devices)
        };
    }
    if kind == CallKind::Area && bar_btn(ui, "🗕", "Minimize", false, false, false).clicked() {
        acts.push(Act::Minimize);
    }
    if bar_btn(ui, "🚪", "Leave", false, false, true).clicked() {
        acts.push(Act::Leave);
    }
    let anchor = match conf.ui.popover {
        Some(Popover::React) => Some(react.rect),
        Some(Popover::Devices) => Some(dev.rect),
        None => None,
    };
    if let Some(a) = anchor {
        let which = conf.ui.popover;
        egui::Area::new(Id::new("pa-conf-pop"))
            .order(Order::Tooltip)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(a.center_top() - vec2(0.0, 8.0))
            .show(ui.ctx(), |ui| {
                kit::panel_frame()
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| match which {
                        Some(Popover::React) => {
                            ui.horizontal(|ui| {
                                for (id, emoji, label) in REACTIONS {
                                    if ui
                                        .add(egui::Button::new(RichText::new(emoji).size(24.0)).frame(false))
                                        .on_hover_text(label)
                                        .clicked()
                                    {
                                        if let Some(x) = call.0.as_mut() {
                                            x.send_reaction(id);
                                        }
                                        conf.ui.popover = None;
                                    }
                                }
                            });
                        }
                        _ => {
                            ui.set_width(280.0);
                            device_rows(ui, conf, call, false);
                        }
                    });
            });
    }
}

fn toggle_side(conf: &mut Conference, tab: Side) {
    if conf.ui.side_open && conf.ui.side == tab {
        conf.ui.side_open = false;
    } else {
        conf.ui.side_open = true;
        conf.ui.side = tab;
        if tab == Side::Chat {
            conf.ui.focus_chat = true;
        }
    }
}

/// The reaction effect over the stage (CONFERENCE-63): rising particles and one hero emoji with
/// the sender's name (the newest replaces the previous one).
fn reactions_fx(ui: &mut Ui, stage: Rect, conf: &Conference, now: f64) {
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
