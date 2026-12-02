//! The avatar generator overlay (EDITORS-48, EDITORS-75): `✨ Create Character`.
//!
//! A non-modal, centred overlay with no backdrop and no Esc handling; it is built once and its
//! selection, facing and track persist between opens; only `✕`, `Cancel`, `Save` and `Edit pixels`
//! close it. The preview animates at about 6.7 Hz.

use std::time::Duration;

use egui::{
    Align, Align2, Area, Color32, Context, Frame as EFrame, Id, Layout, Margin, Order, Sense,
    Stroke, StrokeKind, Ui, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, btn, chip_on, close_chip, house_label};

use crate::Intent;
use crate::generator::{
    FRAME, FacingOrLeft, Generator, HAIR_COUNT, OUTFIT_COUNT, PartSelection, PartSheets,
    SKIN_COUNT, TRACKS,
};
use crate::gfx::{Textures, checker, paint_frame};
use crate::sprite::Frame;

/// `VIEW_SCALE`.
const VIEW_SCALE: f32 = 7.0;
/// `SWATCH_SCALE`.
const SWATCH_SCALE: f32 = 2.0;
/// The preview ticks when more than this has passed since the last tick.
const TICK: f64 = 0.15;
const WIDTH: f32 = 36.0 * REM;

/// The generator.
#[derive(Debug, Clone, Default)]
pub struct GeneratorUi {
    /// The persistent state (selection, facing, track).
    pub state: Generator,
    anim_t0: f64,
}

impl GeneratorUi {
    /// A generator in its initial state (skin 0, hair 0, outfit 0, facing down, walk).
    pub fn new() -> GeneratorUi {
        GeneratorUi::default()
    }

    /// Opens the overlay; the state is kept.
    pub fn open(&mut self) {
        self.state.open();
    }

    /// Whether it is showing.
    pub fn is_open(&self) -> bool {
        self.state.open
    }

    /// Closes it.
    pub fn close(&mut self) {
        self.state.open = false;
    }

    /// Draws the overlay. Returns what it asked for.
    pub fn show(&mut self, ctx: &Context) -> Vec<Intent> {
        let mut out = Vec::new();
        if !self.state.open {
            return out;
        }
        let now = ctx.input(|i| i.time);
        let tex = Textures::of(ctx);
        let sheets = PartSheets::bundled();
        let mut acts: Vec<Act> = Vec::new();
        Area::new(Id::unique("pa-editor/generator"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                EFrame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(PANEL_RADIUS)
                    .inner_margin(Margin::ZERO)
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    })
                    .show(ui, |ui| {
                        ui.set_width(WIDTH);
                        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                        EFrame::new()
                            .inner_margin(Margin::symmetric(17, 12))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    house_label(ui, "✨ Create Character", 25.0, TEXT_BRIGHT);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if close_chip(ui).clicked() {
                                            acts.push(Act::Close);
                                        }
                                    });
                                });
                            });
                        match sheets {
                            None => {
                                ui.add_space(8.0);
                                house_label(ui, "Could not load character parts.", 18.0, MUTED);
                                ui.add_space(24.0);
                            }
                            Some(sheets) => self.body(ui, &tex, sheets, now, &mut acts),
                        }
                    });
            });
        let composed = |s: &Self| s.state.compose(PartSheets::bundled().expect("parts"));
        for a in acts {
            match a {
                Act::Close => self.close(),
                Act::Facing(f) => {
                    self.state.set_facing(f);
                    self.anim_t0 = now;
                }
                Act::Track(t) => {
                    self.state.set_track(t);
                    self.anim_t0 = now;
                }
                Act::Skin(i) => self.state.sel.skin = i,
                Act::Hair(i) => self.state.sel.hair = i,
                Act::Outfit(i) => self.state.sel.outfit = i,
                Act::Save => {
                    let c = composed(self);
                    push_quiet_save(&c, &mut out);
                    self.close();
                }
                Act::EditPixels => {
                    let c = composed(self);
                    push_quiet_save(&c, &mut out);
                    out.push(Intent::EditPixels { composed: c });
                    self.close();
                }
            }
            ctx.request_repaint();
        }
        if self.state.open {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        out
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        tex: &Textures,
        sheets: &PartSheets,
        now: f64,
        acts: &mut Vec<Act>,
    ) {
        EFrame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    // the stage
                    let side = FRAME as f32 * VIEW_SCALE;
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(side + 12.0, side + 12.0), Sense::hover());
                    ui.painter().rect_filled(rect, 0.45 * REM, DEEP_INSET);
                    ui.painter().rect_stroke(
                        rect,
                        0.45 * REM,
                        Stroke::new(BORDER_WIDTH, BORDER),
                        StrokeKind::Inside,
                    );
                    let frames = self.state.current_frames(sheets);
                    if !frames.is_empty() {
                        let anim = ((now - self.anim_t0) / TICK).floor().max(0.0) as usize;
                        let f = &frames[anim % frames.len()];
                        let inner = rect.shrink(6.0);
                        checker(ui.painter(), inner, inner.min, 10.0);
                        paint_frame(ui, tex, f, inner, Color32::WHITE);
                    }
                    ui.horizontal(|ui| {
                        for d in [
                            FacingOrLeft::Down,
                            FacingOrLeft::Right,
                            FacingOrLeft::Up,
                            FacingOrLeft::Left,
                        ] {
                            if chip_on(ui, d.arrow(), self.state.facing == d).clicked() {
                                acts.push(Act::Facing(d));
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.set_max_width(side + 12.0);
                        for (key, label, _, _) in TRACKS {
                            if chip_on(ui, label, self.state.track == key).clicked() {
                                acts.push(Act::Track(key));
                            }
                        }
                    });
                });
                ui.vertical(|ui| {
                    ui.set_min_width(15.0 * REM);
                    let sel = self.state.sel;
                    group(ui, "SKIN");
                    swatch_row(
                        ui,
                        tex,
                        sheets,
                        SKIN_COUNT,
                        false,
                        sel.skin,
                        |i| PartSelection {
                            skin: i,
                            hair: -1,
                            outfit: -1,
                        },
                        |i| acts.push(Act::Skin(i)),
                    );
                    group(ui, "HAIR");
                    swatch_row(
                        ui,
                        tex,
                        sheets,
                        HAIR_COUNT,
                        true,
                        sel.hair,
                        |i| PartSelection {
                            skin: sel.skin,
                            hair: i,
                            outfit: -1,
                        },
                        |i| acts.push(Act::Hair(i)),
                    );
                    group(ui, "OUTFIT");
                    swatch_row(
                        ui,
                        tex,
                        sheets,
                        OUTFIT_COUNT,
                        true,
                        sel.outfit,
                        |i| PartSelection {
                            skin: sel.skin,
                            hair: -1,
                            outfit: i,
                        },
                        |i| acts.push(Act::Outfit(i)),
                    );
                });
            });
        });
        // the footer
        EFrame::new()
            .fill(SURFACE)
            .stroke(Stroke::NONE)
            .inner_margin(Margin::symmetric(14, 11))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    house_label(ui, "Saves as your avatar. Your display name is set in Settings.", 15.0, DIM);
                });
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::right_to_left(Align::Center), |ui| {
                    if btn(ui, "✔ Save as my avatar", ButtonKind::Primary, false).clicked() {
                        acts.push(Act::Save);
                    }
                    if btn(ui, "✎ Edit pixels", ButtonKind::Normal, false)
                        .on_hover_text("Save, then fine-tune the frames (paint + copy/paste) in the editor")
                        .clicked()
                    {
                        acts.push(Act::EditPixels);
                    }
                    if btn(ui, "Cancel", ButtonKind::Normal, false).clicked() {
                        acts.push(Act::Close);
                    }
                });
            });
    }
}

fn group(ui: &mut Ui, label: &str) {
    ui.add_space(4.0);
    house_label(ui, label, 14.0, DIM);
}

/// One swatch row: an optional leading `∅` (selects -1) and one thumbnail per part, the standing
/// frame at scale 2.
fn swatch_row(
    ui: &mut Ui,
    tex: &Textures,
    sheets: &PartSheets,
    count: usize,
    has_none: bool,
    selected: i32,
    preview: impl Fn(i32) -> PartSelection,
    mut pick: impl FnMut(i32),
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.4 * REM, 0.4 * REM);
        if has_none {
            let (rect, resp) = ui.allocate_exact_size(vec2(2.6 * REM, 3.4 * REM), Sense::click());
            ui.painter().rect_filled(rect, 0.35 * REM, DEEP_INSET);
            ui.painter().rect_stroke(
                rect,
                0.35 * REM,
                Stroke::new(
                    BORDER_WIDTH,
                    if selected == -1 { PRIMARY_TOP } else { BORDER },
                ),
                StrokeKind::Inside,
            );
            house_label_at(ui, rect, "∅");
            if resp.on_hover_text("None").clicked() {
                pick(-1);
            }
        }
        for i in 0..count as i32 {
            let f: Frame = Generator::thumbnail(sheets, preview(i));
            let side = FRAME as f32 * SWATCH_SCALE;
            let (rect, resp) =
                ui.allocate_exact_size(vec2(side + 12.0, side + 12.0), Sense::click());
            ui.painter().rect_filled(rect, 0.35 * REM, DEEP_INSET);
            ui.painter().rect_stroke(
                rect,
                0.35 * REM,
                Stroke::new(
                    BORDER_WIDTH,
                    if selected == i { PRIMARY_TOP } else { BORDER },
                ),
                StrokeKind::Inside,
            );
            paint_frame(ui, tex, &f, rect.shrink(6.0), Color32::WHITE);
            if resp.clicked() {
                pick(i);
            }
        }
    });
}

fn house_label_at(ui: &mut Ui, rect: egui::Rect, text: &str) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::centered_and_justified(egui::Direction::TopDown)),
    );
    house_label(&mut child, text, 16.0, DIM);
}

fn push_quiet_save(c: &crate::generator::Composed, out: &mut Vec<Intent>) {
    // an encode failure is only logged in the TS; there is nothing to show
    if let Ok(png) = c.sheet_png() {
        out.push(Intent::SaveAvatar {
            png,
            header: c.sheet_header(),
            quiet: true,
        });
    }
}

enum Act {
    Close,
    Facing(FacingOrLeft),
    Track(&'static str),
    Skin(i32),
    Hair(i32),
    Outfit(i32),
    Save,
    EditPixels,
}
