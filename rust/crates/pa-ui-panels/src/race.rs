//! The race HUD (UI-72, UI-90; ui.md §3.17, scene.md §3.17-3.18): lights, banner, standings or
//! practice panel, item slot, result board and the setup panel — plus the timing board
//! (`raceRecords` then `raceSeason`, UI-70).
//!
//! It owns no truth: [`race_model::model`] is assembled every frame from the replicated
//! [`pa_proto::Race`] and karts, and every button sends a request (`raceSetup`, `raceStart`,
//! `raceStop`, `setKartSpec`); the speaker flips the account-wide sound setting
//! (`setSoundEnabled`), never a race message.
//!
//! Panel ids: `"race-setup"` — the setup panel; it opens itself whenever it becomes due
//! (`here && gridSlots > 0 && phase != done`) and its ✕ hides it until it is due again.
//! `"race-records"` — the timing board; opened by `raceSeason`.

use bevy::prelude::*;
use pa_client_core::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Shadow, Stroke, Vec2,
};
use pa_client_core::emoji;
use pa_client_core::kit::{self, tok};
use pa_client_core::net::{Outbox, ServerMsg, Viewer};
use pa_client_core::sound::{Engine, EngineNote, PlaySound, Sound};
use pa_client_core::{Panels, UiFocus};
use pa_proto::{CharacterInfo, Kart, Pawn, Race, ZoneEntity};
use serde_json::{Value, json};

use crate::race_model::{self as rm, Act, Cell, RaceModel};
use crate::state::ViewerSettings;

pub const PANEL_SETUP: &str = "race-setup";
pub const PANEL_RECORDS: &str = "race-records";

pub struct RacePlugin;

impl Plugin for RacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RaceHud>()
            .init_resource::<TimingBoard>()
            .add_systems(Update, (build_model, race_sound, timing_messages).chain())
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                (draw_hud, draw_timing).in_set(crate::PanelsDraw),
            );
    }
}

/// The model of this frame, and whether the setup panel was due last frame.
#[derive(Resource, Default)]
pub struct RaceHud {
    pub model: Option<RaceModel>,
    setup_was_due: bool,
}

fn build_model(
    races: Query<&Race, With<ZoneEntity>>,
    karts: Query<&Kart>,
    chars: Query<(&Pawn, &CharacterInfo)>,
    viewer: Res<Viewer>,
    settings: Res<ViewerSettings>,
    mut hud: ResMut<RaceHud>,
    mut panels: ResMut<Panels>,
) {
    let Some(race) = races.iter().next() else {
        hud.model = None;
        return;
    };
    let list: Vec<rm::KartIn> = karts
        .iter()
        .map(|k| rm::KartIn {
            kart: k.clone(),
            driver: (k.driver_id != 0)
                .then(|| chars.iter().find(|(p, _)| p.id == k.driver_id))
                .flatten()
                .map(|(p, i)| {
                    (
                        rm::character_label(p.controller, &i.folder_name, &i.agent_name),
                        p.controller,
                    )
                }),
        })
        .collect();
    hud.model = rm::model(race, &list, viewer.player_id, settings.sound_on, &settings.kart_spec);
    let due = hud.model.as_ref().is_some_and(rm::setup_due);
    if due && !hud.setup_was_due {
        panels.open(PANEL_SETUP);
    }
    hud.setup_was_due = due;
}

/// `updateRaceSound`: the engine while we drive, a beep per start lamp, the finish chime. The
/// engine stops on every path that ends driving (no model, not in a kart, sound off), because a
/// continuous sound has no natural end.
fn race_sound(
    hud: Res<RaceHud>,
    karts: Query<&Kart>,
    viewer: Res<Viewer>,
    settings: Res<ViewerSettings>,
    mut engine: ResMut<EngineNote>,
    mut play: MessageWriter<PlaySound>,
    mut last: Local<(i64, bool)>,
) {
    let mine = viewer
        .player_id
        .filter(|id| *id != 0)
        .and_then(|id| karts.iter().find(|k| k.driver_id == id));
    let (Some(m), Some(k)) = (hud.model.as_ref(), mine) else {
        engine.set_if_neq(EngineNote(None));
        *last = (-1, false);
        return;
    };
    if !settings.sound_on {
        engine.set_if_neq(EngineNote(None));
        return;
    }
    let speed = (k.vx as f64).hypot(k.vy as f64);
    let rev = (speed / pa_race::constants::KART_MAX_SPEED_PX_PER_SEC.max(1.0)).clamp(0.0, 1.0) as f32;
    engine.set_if_neq(EngineNote(Some(Engine {
        rev,
        sliding: k.sliding,
    })));
    if m.phase == pa_race::race_state::RacePhase::Countdown {
        if m.lit as i64 != last.0 {
            last.0 = m.lit as i64;
            if m.lit > 0 {
                play.write(PlaySound(Sound::Lights { go: m.go }));
            }
        }
    } else {
        last.0 = -1;
    }
    if k.finished && !last.1 {
        play.write(PlaySound(Sound::Finish { won: k.place == 1 }));
    }
    last.1 = k.finished;
}

const WARN: Color32 = tok::HIGHLIGHT;
const BAD: Color32 = tok::PRIMARY_TOP;

fn hud_frame(fill_bevel: bool) -> Frame {
    let f = Frame::new()
        .fill(tok::SURFACE)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::PANEL_RADIUS))
        .inner_margin(Margin::symmetric(10, 8));
    if fill_bevel {
        f.shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
    } else {
        f
    }
}

fn shadow_text(p: &egui::Painter, pos: egui::Pos2, text: &str, size: f32, color: Color32) {
    for d in [
        Vec2::new(-1.5, 0.0),
        Vec2::new(1.5, 0.0),
        Vec2::new(0.0, -1.5),
        Vec2::new(0.0, 1.5),
        Vec2::new(0.0, 2.5),
    ] {
        p.text(
            pos + d,
            Align2::CENTER_TOP,
            text,
            FontId::proportional(size),
            Color32::BLACK,
        );
    }
    p.text(pos, Align2::CENTER_TOP, text, FontId::proportional(size), color);
}

#[allow(clippy::too_many_arguments)]
fn draw_hud(
    mut contexts: bevy_egui::EguiContexts,
    hud: Res<RaceHud>,
    panels: Res<Panels>,
    mut outbox: ResMut<Outbox>,
    mut settings: ResMut<ViewerSettings>,
    mut keys_open: Local<bool>,
    _focus: Res<UiFocus>,
) -> Result {
    let Some(m) = hud.model.as_ref() else { return Ok(()) };
    let ctx = contexts.ctx_mut()?.clone();
    let screen = ctx.content_rect();
    let rem = tok::REM;
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("pa-race-overlay"),
    ));

    // Lights: three lamps, countdown only.
    let top = screen.top() + screen.height() * 0.13;
    if m.phase == pa_race::race_state::RacePhase::Countdown {
        let d = 2.2 * rem;
        let gap = 0.6 * rem;
        let x0 = screen.center().x - (3.0 * d + 2.0 * gap) / 2.0;
        for i in 0..3u32 {
            let c = egui::pos2(x0 + d / 2.0 + i as f32 * (d + gap), top + d / 2.0);
            let fill = if m.go {
                tok::LIVE_DARK
            } else if i < m.lit {
                tok::PRIMARY
            } else {
                tok::DEEP_INSET
            };
            if m.go || i < m.lit {
                painter.circle_filled(c, d / 2.0 + 5.0, fill.gamma_multiply(0.35));
            }
            painter.circle_filled(c, d / 2.0, fill);
            painter.circle_stroke(c, d / 2.0, Stroke::new(tok::BORDER_W, tok::BORDER));
        }
    }
    if let Some((text, tone)) = rm::banner(m) {
        let color = match tone {
            rm::Tone::Plain => tok::TEXT_BRIGHT,
            rm::Tone::Warn => WARN,
            rm::Tone::Bad => BAD,
        };
        shadow_text(
            &painter,
            egui::pos2(screen.center().x, top + 3.4 * rem),
            &text,
            1.5 * rem,
            color,
        );
    }

    // Item slot: left, low on attention.
    if let Some(item) = rm::item(m) {
        egui::Area::new(egui::Id::new("pa-race-item"))
            .order(egui::Order::Background)
            .interactable(false)
            .fixed_pos(screen.min + Vec2::new(0.8 * rem, 4.2 * rem))
            .show(&ctx, |ui| {
                hud_frame(false)
                    .stroke(Stroke::new(
                        tok::BORDER_W,
                        if item.shield { tok::LINK } else { tok::BORDER },
                    ))
                    .show(ui, |ui| {
                        ui.set_min_width(7.5 * rem);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&item.glyph).size(1.7 * rem));
                            ui.label(RichText::new(&item.name).color(if item.armed {
                                tok::TEXT_BRIGHT
                            } else {
                                tok::MUTED
                            }));
                            if item.armed {
                                ui.label(RichText::new("SPACE").size(0.8 * rem).color(tok::DIM));
                            }
                        });
                    });
            });
    }

    // Standings / practice: right.
    if let Some(h) = rm::hud(m) {
        egui::Area::new(egui::Id::new("pa-race-hud"))
            .order(egui::Order::Background)
            .interactable(false)
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(egui::pos2(screen.right() - 0.8 * rem, screen.top() + 4.2 * rem))
            .show(&ctx, |ui| {
                hud_frame(false).show(ui, |ui| {
                    ui.set_min_width(15.0 * rem);
                    match &h {
                        rm::Hud::Practice { lap, clock, times, rec } => {
                            top_line(ui, None, lap, clock);
                            ui.label(RichText::new(times).color(tok::MUTED));
                            ui.label(RichText::new(rec).color(tok::DIM));
                        }
                        rm::Hud::Race {
                            pos,
                            lap,
                            clock,
                            times,
                            rec,
                            rows,
                        } => {
                            top_line(ui, pos.as_ref(), lap, clock);
                            if let Some(t) = times {
                                ui.label(RichText::new(t).color(tok::MUTED));
                            }
                            if let Some(r) = rec {
                                ui.label(RichText::new(r).color(tok::DIM));
                            }
                            if !rows.is_empty() {
                                ui.separator();
                                egui::Grid::new("pa-race-standings")
                                    .num_columns(3)
                                    .spacing([12.0, 1.0])
                                    .show(ui, |ui| {
                                        for r in rows {
                                            let c = if r.me {
                                                WARN
                                            } else if r.out {
                                                tok::DIM
                                            } else {
                                                tok::TEXT
                                            };
                                            let side = if r.me {
                                                WARN
                                            } else if r.out {
                                                tok::DIM
                                            } else {
                                                tok::MUTED
                                            };
                                            ui.label(RichText::new(&r.place).color(side));
                                            ui.label(RichText::new(&r.name).color(c));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(&r.gap).color(side));
                                            });
                                            ui.end_row();
                                        }
                                    });
                            }
                        }
                    }
                });
            });
    }

    // Result board.
    if let Some(b) = rm::board(m) {
        egui::Area::new(egui::Id::new("pa-race-board"))
            .order(egui::Order::Background)
            .interactable(false)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(egui::pos2(screen.center().x, screen.top() + screen.height() * 0.18))
            .show(&ctx, |ui| {
                hud_frame(true).inner_margin(Margin::symmetric(18, 13)).show(ui, |ui| {
                    ui.set_min_width(22.0 * rem);
                    ui.label(RichText::new(&b.title).size(1.2 * rem).color(WARN));
                    egui::Grid::new("pa-race-result")
                        .num_columns(5)
                        .spacing([14.0, 2.0])
                        .show(ui, |ui| {
                            for h in ["", "Driver", "Time", "Best lap", "Pts"] {
                                ui.label(RichText::new(h).color(tok::DIM));
                            }
                            ui.end_row();
                            for r in &b.rows {
                                let c = if r.me { WARN } else { tok::TEXT };
                                ui.label(RichText::new(&r.place).color(c));
                                ui.label(RichText::new(&r.name).color(c));
                                ui.label(RichText::new(&r.time).color(c));
                                ui.label(RichText::new(&r.best).color(c));
                                ui.label(RichText::new(&r.points).color(WARN));
                                ui.end_row();
                            }
                        });
                    if let Some(f) = &b.foot {
                        ui.add_space(6.0);
                        ui.label(RichText::new(f).color(tok::DIM));
                    }
                });
            });
    }

    // Setup panel: bottom centre, the one interactive block. Laid out like the original's
    // `.pa-race-setup` (client/src/ui/raceHud.ts): a flex-wrap row of fields, centred, `gap 12px 20px`,
    // `align-items: flex-end`, with the keys summary as a row of its own. Every size below is read off
    // the original's boxes (`race-setup-raceway.boxes.txt`), the wrap included, and the panel is
    // painted in whole pixels at those sizes instead of being left to egui's own layout.
    let mut act: Option<Act> = None;
    if let Some(s) = rm::setup(m).filter(|_| panels.is_open(PANEL_SETUP)) {
        let fields = setup_fields(&painter, &s);
        let avail = (screen.width() * 0.5).min(screen.width() - 2.0 * rem);
        let pad_x = 0.8 * rem + tok::BORDER_W;
        let pad_y = 0.6 * rem + tok::BORDER_W;
        let gap_x = 1.0 * rem;
        let gap_y = 0.6 * rem;
        let keys_w = if s.running {
            0.0
        } else {
            kit_text_width(&painter, "keys", 0.8 * rem)
        };
        let max_content = fields.iter().map(|f| f.w).sum::<f32>()
            + gap_x * (fields.len().saturating_sub(1)) as f32
            + if s.running { 0.0 } else { gap_x + keys_w };
        let panel_w = (max_content + 2.0 * pad_x).min(avail).round();
        let content_w = panel_w - 2.0 * pad_x;
        // Greedy wrap.
        let mut lines: Vec<Vec<usize>> = Vec::new();
        let mut cur: Vec<usize> = Vec::new();
        let mut cur_w = 0.0;
        for (i, f) in fields.iter().enumerate() {
            let need = if cur.is_empty() { f.w } else { cur_w + gap_x + f.w };
            if !cur.is_empty() && need > content_w + 0.01 {
                lines.push(std::mem::take(&mut cur));
                cur_w = f.w;
            } else {
                cur_w = need;
            }
            cur.push(i);
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        let line_h: Vec<f32> = lines
            .iter()
            .map(|l| l.iter().map(|&i| fields[i].h).fold(0.0, f32::max))
            .collect();
        let keys_h = if s.running {
            0.0
        } else if *keys_open {
            0.8 * rem + 0.4 * rem + (rm::KEYS.len() as f32 * 0.8 * rem + (rm::KEYS.len() - 1) as f32 * 0.15 * rem)
        } else {
            0.8 * rem
        };
        let mut body_h = line_h.iter().sum::<f32>() + gap_y * (lines.len().saturating_sub(1)) as f32;
        if !s.running {
            body_h += gap_y + keys_h;
        }
        let panel_h = (body_h + 2.0 * pad_y).round();
        let origin = egui::pos2(
            (screen.center().x - panel_w / 2.0).round(),
            (screen.bottom() - 2.2 * rem - panel_h).round(),
        );
        let rect = egui::Rect::from_min_size(origin, Vec2::new(panel_w, panel_h));
        egui::Area::new(egui::Id::new("pa-race-setup"))
            .order(egui::Order::Middle)
            .fixed_pos(origin)
            .show(&ctx, |ui| {
                ui.allocate_exact_size(rect.size(), egui::Sense::hover());
                let p = ui.painter().clone();
                let radius = CornerRadius::same(tok::PANEL_RADIUS);
                p.add(
                    Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    }
                    .as_shape(rect, radius),
                );
                p.rect(
                    rect,
                    radius,
                    tok::SURFACE,
                    Stroke::new(tok::BORDER_W, tok::BORDER),
                    egui::StrokeKind::Inside,
                );
                kit::paint_bevel(
                    ui,
                    rect,
                    tok::PANEL_BEVEL_TOP,
                    tok::PANEL_BEVEL_BOTTOM,
                    tok::PANEL_RADIUS,
                );
                let mut y = rect.top() + pad_y;
                for (li, line) in lines.iter().enumerate() {
                    let total = line.iter().map(|&i| fields[i].w).sum::<f32>() + gap_x * (line.len() - 1) as f32;
                    let mut x = rect.left() + pad_x + ((content_w - total) / 2.0).max(0.0);
                    for &i in line {
                        let f = &fields[i];
                        let top = y + line_h[li] - f.h;
                        draw_field(ui, f, egui::pos2(x.round(), top.round()), &mut act);
                        x += f.w + gap_x;
                    }
                    y += line_h[li] + gap_y;
                }
                if !s.running {
                    let x0 = rect.left() + pad_x;
                    let sum_rect =
                        egui::Rect::from_min_size(egui::pos2(x0, y.round()), Vec2::new(content_w, 0.8 * rem));
                    let r = ui.interact(sum_rect, egui::Id::new("pa-race-keys-summary"), egui::Sense::click());
                    let col = if r.hovered() { tok::TEXT } else { tok::MUTED };
                    emoji::paint_text(
                        &p,
                        x0.round(),
                        y.round() + 0.4 * rem,
                        "keys",
                        &FontId::proportional(0.8 * rem),
                        col,
                    );
                    if r.clicked() {
                        *keys_open = !*keys_open;
                    }
                    if *keys_open {
                        let mut ky = y.round() + 0.8 * rem + 0.4 * rem;
                        let dt_w = rm::KEYS
                            .iter()
                            .map(|(k, _)| kit_text_width(&p, k, 0.75 * rem))
                            .fold(0.0, f32::max);
                        for (k, what) in rm::KEYS {
                            emoji::paint_text(
                                &p,
                                x0.round(),
                                ky + 0.4 * rem,
                                k,
                                &FontId::proportional(0.75 * rem),
                                WARN,
                            );
                            emoji::paint_text(
                                &p,
                                (x0 + dt_w + 0.6 * rem).round(),
                                ky + 0.4 * rem,
                                what,
                                &FontId::proportional(0.8 * rem),
                                tok::MUTED,
                            );
                            ky += 0.95 * rem;
                        }
                    }
                }
            });
    }
    if let Some(a) = act {
        match rm::message(m, &a) {
            Some((ty, payload)) => {
                // The kart is this viewer's own and comes back on no patch: mirror it locally.
                if let Act::Kart(id) = &a {
                    settings.kart_spec = id.clone();
                }
                outbox.send(ty, payload);
            }
            None => {
                settings.sound_on = !settings.sound_on;
                outbox.send("setSoundEnabled", json!({ "enabled": settings.sound_on }));
            }
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// The setup panel's boxes (see `draw_hud`).

fn kit_text_width(p: &egui::Painter, text: &str, size: f32) -> f32 {
    emoji::text_width(p, text, &FontId::proportional(size), tok::TEXT)
}

enum CellKind {
    Val(String),
    Btn(rm::Btn),
}

struct CellBox {
    w: f32,
    h: f32,
    kind: CellKind,
}

enum FieldKind {
    Cells(Vec<CellBox>),
    /// `on the grid n/slots`, Start and the hint.
    Grid {
        drivers: u32,
        slots: u32,
        ready: bool,
    },
    Sound(bool),
    /// `race under way` and `Call it off`.
    Running,
}

struct SField {
    label: String,
    w: f32,
    h: f32,
    kind: FieldKind,
}

const LABEL_H: f32 = 16.0;
const LABEL_GAP: f32 = 5.0;
const CELL_GAP: f32 = 6.0;

/// A `.pa-race-setup button` at 0.95 rem: `padding .15rem .5rem`, a 2 px border. A line with a glyph
/// the primary font lacks takes the taller line of the fallback font (measured in the original: the
/// minus sign 36, a text-style symbol 42, the fast-forward emoji 33; plain text 29).
fn setup_button_size(p: &egui::Painter, label: &str) -> Vec2 {
    let rem = tok::REM;
    let font = 0.95 * rem;
    let (tw, h) = if label == "\u{2212}" {
        (11.4, 36.0)
    } else {
        let h = if label.is_ascii() {
            29.0
        } else if label.contains('\u{23e9}') {
            33.0
        } else {
            42.0
        };
        (kit_text_width(p, label, font), h)
    };
    Vec2::new(tw + 2.0 * (0.5 * rem + tok::BORDER_W), h)
}

fn setup_fields(p: &egui::Painter, s: &rm::SetupPanel) -> Vec<SField> {
    let rem = tok::REM;
    let label_w = |t: &str| kit_text_width(p, t, 0.8 * rem);
    let go_w = |t: &str| kit_text_width(p, t, 1.1 * rem) + 2.0 * (1.1 * rem + tok::BORDER_W);
    let mut out = Vec::new();
    let sound = |out: &mut Vec<SField>| {
        let adv = emoji::advance_em('\u{1f50a}') * 1.1 * rem;
        out.push(SField {
            label: "sound".into(),
            w: label_w("sound").max(adv + 2.0 * (0.45 * rem + tok::BORDER_W)),
            h: LABEL_H + LABEL_GAP + 1.1 * rem + 2.0 * (0.25 * rem + tok::BORDER_W),
            kind: FieldKind::Sound(s.sound),
        });
    };
    if s.running {
        out.push(SField {
            label: "race under way".into(),
            w: label_w("race under way").max(go_w("Call it off")),
            h: LABEL_H + LABEL_GAP + 40.0,
            kind: FieldKind::Running,
        });
        sound(&mut out);
        return out;
    }
    for (label, cells) in &s.rows {
        let boxes: Vec<CellBox> = cells
            .iter()
            .map(|c| match c {
                Cell::Val(v) => CellBox {
                    w: kit_text_width(p, v, 1.1 * rem).max(2.2 * rem),
                    h: 1.1 * rem,
                    kind: CellKind::Val(v.clone()),
                },
                Cell::Btn(b) => {
                    let sz = setup_button_size(p, &b.label);
                    CellBox {
                        w: sz.x,
                        h: sz.y,
                        kind: CellKind::Btn(b.clone()),
                    }
                }
            })
            .collect();
        let row_w = boxes.iter().map(|b| b.w).sum::<f32>() + CELL_GAP * boxes.len().saturating_sub(1) as f32;
        let row_h = boxes.iter().map(|b| b.h).fold(0.0, f32::max);
        out.push(SField {
            label: label.clone(),
            w: label_w(label).max(row_w),
            h: LABEL_H + LABEL_GAP + row_h,
            kind: FieldKind::Cells(boxes),
        });
    }
    if let Some((drivers, slots, ready)) = s.grid {
        let total = label_w(&format!("on the grid {drivers}/{slots}"));
        let hint = if ready {
            0.0
        } else {
            kit_text_width(p, "get in a kart (E)", 0.8 * rem)
        };
        out.push(SField {
            label: String::new(),
            w: total.max(go_w("Start")).max(hint),
            h: LABEL_H + LABEL_GAP + 40.0 + if ready { 0.0 } else { LABEL_GAP + LABEL_H },
            kind: FieldKind::Grid { drivers, slots, ready },
        });
    }
    sound(&mut out);
    out
}

struct Look {
    fill: Color32,
    top: Color32,
    bottom: Color32,
    text: Color32,
}

/// One `.pa-race-setup button`, painted in `rect`: border, fill, bevel and centred text.
#[allow(clippy::too_many_arguments)]
fn css_button(
    ui: &mut egui::Ui,
    id: egui::Id,
    rect: egui::Rect,
    label: &str,
    size: f32,
    look: Look,
    enabled: bool,
) -> egui::Response {
    let r = ui.interact(
        rect,
        id,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let radius = tok::BUTTON_RADIUS;
    ui.painter().rect(
        rect,
        CornerRadius::same(radius),
        kit::fill_for(&r, look.fill),
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, look.top, look.bottom, radius);
    let font = FontId::proportional(size);
    let tw = if label == "\u{2212}" {
        11.4
    } else {
        emoji::text_width(ui.painter(), label, &font, look.text)
    };
    // Measured against the original: the text-style gadget symbols sit 2 px higher, the
    // fast-forward emoji 1 px lower, the minus sign 1 px higher.
    let dy = if label == "\u{2212}" {
        -1.0
    } else if label.contains('\u{23e9}') {
        1.0
    } else if !label.is_ascii() && size < 1.0 * tok::REM {
        -2.0
    } else {
        0.0
    };
    emoji::paint_text(
        ui.painter(),
        (rect.center().x - tw / 2.0).round(),
        rect.center().y + dy,
        label,
        &font,
        look.text,
    );
    r
}

const PLAIN: Look = Look {
    fill: tok::RAISED,
    top: tok::BEVEL_TOP,
    bottom: tok::BEVEL_BOTTOM,
    text: tok::TEXT,
};
const PRIMARY: Look = Look {
    fill: tok::PRIMARY,
    top: tok::PRIMARY_TOP,
    bottom: tok::PRIMARY_BOTTOM,
    text: tok::TEXT,
};

fn draw_field(ui: &mut egui::Ui, f: &SField, at: egui::Pos2, act: &mut Option<Act>) {
    let rem = tok::REM;
    let p = ui.painter().clone();
    let base = egui::Id::new("pa-race-field").with(&f.label);
    let label_font = FontId::proportional(0.8 * rem);
    let body_top = at.y + LABEL_H + LABEL_GAP;
    let body_h = f.h - LABEL_H - LABEL_GAP;
    match &f.kind {
        FieldKind::Cells(cells) => {
            emoji::paint_text(&p, at.x, at.y + LABEL_H / 2.0, &f.label, &label_font, tok::DIM);
            let mut x = at.x;
            for (i, c) in cells.iter().enumerate() {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(x, (body_top + (body_h - c.h) / 2.0).round()),
                    Vec2::new(c.w, c.h),
                );
                match &c.kind {
                    CellKind::Val(v) => {
                        let font = FontId::proportional(1.1 * rem);
                        let tw = emoji::text_width(&p, v, &font, tok::TEXT);
                        emoji::paint_text(
                            &p,
                            (rect.center().x - tw / 2.0).round(),
                            rect.center().y,
                            v,
                            &font,
                            tok::TEXT,
                        );
                    }
                    CellKind::Btn(b) => {
                        let id = base.with(i);
                        let hovered = ui.rect_contains_pointer(rect);
                        let look = if b.on {
                            PRIMARY
                        } else if !b.enabled {
                            Look {
                                fill: tok::SURFACE,
                                text: tok::DIM,
                                ..PLAIN
                            }
                        } else if hovered {
                            Look {
                                fill: tok::SEGMENT_ON,
                                ..PLAIN
                            }
                        } else {
                            PLAIN
                        };
                        let mut r = css_button(ui, id, rect, &b.label, 0.95 * rem, look, b.enabled);
                        if let Some(t) = &b.title {
                            r = r.on_hover_text(t);
                        }
                        if r.clicked() {
                            *act = Some(b.act.clone());
                        }
                    }
                }
                x += c.w + CELL_GAP;
            }
        }
        FieldKind::Grid { drivers, slots, ready } => {
            let cy = at.y + LABEL_H / 2.0;
            let mut cx = at.x;
            cx += emoji::paint_text(&p, cx, cy, "on the grid ", &label_font, tok::DIM);
            cx += emoji::paint_text(&p, cx, cy, &drivers.to_string(), &label_font, WARN);
            emoji::paint_text(&p, cx, cy, &format!("/{slots}"), &label_font, tok::DIM);
            let rect = egui::Rect::from_min_size(egui::pos2(at.x, body_top.round()), Vec2::new(f.w, 40.0));
            let look = Look {
                text: if *ready { tok::TEXT } else { tok::DIM },
                ..PRIMARY
            };
            if css_button(ui, base.with("start"), rect, "Start", 1.1 * rem, look, *ready).clicked() {
                *act = Some(Act::Start);
            }
            if !ready {
                let font = label_font.clone();
                let t = "get in a kart (E)";
                let tw = emoji::text_width(&p, t, &font, tok::DIM);
                emoji::paint_text(
                    &p,
                    (at.x + (f.w - tw) / 2.0).round(),
                    rect.bottom() + LABEL_GAP + LABEL_H / 2.0,
                    t,
                    &font,
                    tok::DIM,
                );
            }
        }
        FieldKind::Sound(on) => {
            emoji::paint_text(&p, at.x, at.y + LABEL_H / 2.0, &f.label, &label_font, tok::DIM);
            let rect = egui::Rect::from_min_size(egui::pos2(at.x, body_top.round()), Vec2::new(f.w, body_h));
            let (glyph, title) = if *on {
                ("\u{1f50a}", "Sound effects on")
            } else {
                ("\u{1f507}", "Sound effects off")
            };
            let hovered = ui.rect_contains_pointer(rect);
            let look = if *on {
                Look {
                    fill: tok::SEGMENT_ON,
                    ..PRIMARY
                }
            } else if hovered {
                Look {
                    fill: tok::SEGMENT_ON,
                    ..PLAIN
                }
            } else {
                PLAIN
            };
            if css_button(ui, base.with("sound"), rect, glyph, 1.1 * rem, look, true)
                .on_hover_text(title)
                .clicked()
            {
                *act = Some(Act::Sound);
            }
        }
        FieldKind::Running => {
            emoji::paint_text(&p, at.x, at.y + LABEL_H / 2.0, &f.label, &label_font, tok::DIM);
            let rect = egui::Rect::from_min_size(egui::pos2(at.x, body_top.round()), Vec2::new(f.w, 40.0));
            let look = Look {
                fill: tok::DANGER,
                top: tok::DANGER_TOP,
                bottom: tok::DANGER_BOTTOM,
                text: tok::TEXT,
            };
            if css_button(ui, base.with("stop"), rect, "Call it off", 1.1 * rem, look, true).clicked() {
                *act = Some(Act::Stop);
            }
        }
    }
}

fn top_line(ui: &mut egui::Ui, pos: Option<&(String, String)>, lap: &str, clock: &str) {
    ui.horizontal(|ui| {
        if let Some((p, of)) = pos {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(RichText::new(p).size(2.0 * tok::REM).color(WARN));
            ui.label(RichText::new(of).size(0.9 * tok::REM).color(tok::MUTED));
            ui.spacing_mut().item_spacing.x = 10.0;
        }
        ui.label(RichText::new(lap).size(1.1 * tok::REM));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(clock).size(1.1 * tok::REM));
        });
    });
}

// ----------------------------------------------------------------------------------------------
// The timing board.

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RecordRow {
    pub laps: i64,
    pub lap_ms: u32,
    pub lap_by: String,
    pub race_ms: u32,
    pub race_by: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SeasonRow {
    pub name: String,
    pub points: i64,
    pub starts: i64,
    pub wins: i64,
    pub tracks: i64,
}

impl SeasonRow {
    /// `<starts> start(s) · <wins> win(s)[ · <tracks> track(s)]`.
    pub fn detail(&self, show_tracks: bool) -> String {
        let pl = |n: i64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        let mut s = format!("{} \u{b7} {}", pl(self.starts, "start"), pl(self.wins, "win"));
        if show_tracks && self.tracks > 0 {
            s.push_str(&format!(" \u{b7} {}", pl(self.tracks, "track")));
        }
        s
    }
}

#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub struct TimingBoard {
    pending_records: Option<Vec<RecordRow>>,
    pub title: String,
    pub track_label: String,
    pub records: Vec<RecordRow>,
    pub season: Vec<SeasonRow>,
    pub championship: Vec<SeasonRow>,
    pub has_data: bool,
}

fn num(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_f64()).map_or(0, |f| f as i64)
}
fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .map(|x| {
            x.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| if x.is_null() { String::new() } else { x.to_string() })
        })
        .unwrap_or_default()
}

pub fn parse_records(b: &Value) -> Vec<RecordRow> {
    b.get("rows").and_then(Value::as_array).map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| RecordRow {
                laps: num(r, "laps"),
                lap_ms: num(r, "lapMs").max(0) as u32,
                lap_by: text(r, "lapBy"),
                race_ms: num(r, "raceMs").max(0) as u32,
                race_by: text(r, "raceBy"),
            })
            .collect()
    })
}

pub fn parse_season(rows: Option<&Value>) -> Vec<SeasonRow> {
    rows.and_then(Value::as_array).map_or_else(Vec::new, |rows| {
        rows.iter()
            .map(|r| SeasonRow {
                name: text(r, "name"),
                points: num(r, "points"),
                starts: num(r, "starts"),
                wins: num(r, "wins"),
                tracks: num(r, "tracks"),
            })
            .collect()
    })
}

fn timing_messages(mut rx: MessageReader<ServerMsg>, mut board: ResMut<TimingBoard>, mut panels: ResMut<Panels>) {
    for m in rx.read() {
        match m.ty.as_str() {
            // Held until the season arrives, which is what opens the board.
            "raceRecords" => board.pending_records = Some(parse_records(&m.body)),
            "raceSeason" => {
                let label = {
                    let l = text(&m.body, "label");
                    if l.is_empty() { text(&m.body, "zone") } else { l }
                };
                board.records = board.pending_records.take().unwrap_or_default();
                board.title = format!("Timing \u{2014} {label}");
                board.track_label = label;
                board.season = parse_season(m.body.get("rows"));
                board.championship = parse_season(m.body.get("championship"));
                board.has_data = true;
                panels.open(PANEL_RECORDS);
            }
            _ => {}
        }
    }
}

fn draw_timing(mut contexts: bevy_egui::EguiContexts, board: Res<TimingBoard>, mut panels: ResMut<Panels>) -> Result {
    let mut open = panels.is_open(PANEL_RECORDS);
    if !open {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?.clone();
    let title = if board.has_data { board.title.as_str() } else { "Timing" };
    let pos = ctx.content_rect().center() - Vec2::new(11.0 * tok::REM, 12.0 * tok::REM);
    kit::panel(&ctx, "pa-race-timing", title, &mut open, pos, 22.0 * tok::REM, |ui| {
        kit::pa_scroll(
            ui,
            "pa-race-timing-body",
            26.0 * tok::REM,
            [true, true],
            0.0,
            false,
            |ui| {
                if !board.has_data {
                    ui.label(
                        RichText::new("Walk up to the timing screen, or type /season in the chat.").color(tok::DIM),
                    );
                    return;
                }
                ui.label(RichText::new("Track records").color(WARN));
                if board.records.is_empty() {
                    ui.label(
                        RichText::new("Nobody has set a time here yet. Get in a car and run /race.").color(tok::DIM),
                    );
                }
                for r in &board.records {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("{} laps", r.laps)).color(WARN));
                    for (label, ms, by) in [("Best lap", r.lap_ms, &r.lap_by), ("Best race", r.race_ms, &r.race_by)] {
                        kit::list_row(ui, false, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(label).color(tok::DIM));
                                ui.label(rm::clock(ms));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(by.as_str())
                                });
                            });
                        });
                    }
                }
                season_block(
                    ui,
                    &board.season,
                    &format!("On this track \u{2014} {}", board.track_label),
                    "No points here yet. Finish a race to score.",
                    false,
                );
                season_block(
                    ui,
                    &board.championship,
                    "Championship \u{2014} every track",
                    "No points anywhere yet.",
                    true,
                );
            },
        );
    });
    panels.set(PANEL_RECORDS, open);
    Ok(())
}

fn season_block(ui: &mut egui::Ui, rows: &[SeasonRow], title: &str, empty: &str, tracks: bool) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).color(WARN));
    if rows.is_empty() {
        ui.label(RichText::new(empty).color(tok::DIM));
        return;
    }
    for (i, r) in rows.iter().enumerate() {
        kit::list_row(ui, false, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}.", i + 1)).color(tok::DIM));
                ui.label(&r.name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(r.points.to_string()).color(WARN));
                    ui.label(RichText::new(r.detail(tracks)).color(tok::DIM));
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn season_detail_plurals() {
        let r = SeasonRow {
            starts: 1,
            wins: 0,
            tracks: 2,
            ..Default::default()
        };
        assert_eq!(r.detail(false), "1 start \u{b7} 0 wins");
        assert_eq!(r.detail(true), "1 start \u{b7} 0 wins \u{b7} 2 tracks");
    }

    #[test]
    fn records_parse() {
        let r = parse_records(
            &json!({ "rows": [{ "laps": 3, "lapMs": 41000, "lapBy": "Ada", "raceMs": 130000, "raceBy": null }] }),
        );
        assert_eq!(
            r,
            vec![RecordRow {
                laps: 3,
                lap_ms: 41000,
                lap_by: "Ada".into(),
                race_ms: 130000,
                race_by: String::new()
            }]
        );
    }
}
