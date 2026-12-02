//! Drawing the race HUD blocks (`.pa-race-*` of `raceHud.ts`). Positions are the CSS's: lights and
//! banner at 13 % from the top, item slot left and standings right at 4.2 rem, results at 18 %,
//! the setup panel centred 2.2 rem above the bottom.

use egui::{
    Align, Align2, Area, Color32, Context, Frame, Id, Layout, Margin, Order, Pos2, Shape, Ui, vec2,
};
use pa_kit::tokens::*;

use super::content::*;
use crate::Intent;
use crate::look::{self, Tone, bevel_shapes, small_button};

const FONT: f32 = 19.0;

fn panel(
    ui: &mut Ui,
    margin: Margin,
    border_top: Color32,
    border_bottom: Color32,
    radius: f32,
    min_width: f32,
    body: impl FnOnce(&mut Ui),
) {
    let bg = ui.painter().add(Shape::Noop);
    let out = Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_min_width(min_width);
        body(ui);
    });
    ui.painter().set(
        bg,
        Shape::Vec(bevel_shapes(
            out.response.rect,
            radius,
            SURFACE,
            border_top,
            border_bottom,
        )),
    );
}

fn lamp(ui: &mut Ui, state: u8) {
    let (rect, _) = ui.allocate_exact_size(vec2(2.2 * REM, 2.2 * REM), egui::Sense::hover());
    let c = rect.center();
    let (fill, glow, hi) = match state {
        2 => (LIVE_DARK, Some(LIVE.gamma_multiply(0.45)), LIVE),
        1 => (PRIMARY, Some(PRIMARY.gamma_multiply(0.45)), PRIMARY_TOP),
        _ => (DEEP_INSET, None, SEGMENT_ON),
    };
    if let Some(g) = glow {
        ui.painter()
            .circle_filled(c, 1.1 * REM + 6.0, g.gamma_multiply(0.35));
    }
    ui.painter().circle_filled(c, 1.1 * REM, BORDER);
    ui.painter()
        .circle_filled(c, 1.1 * REM - BORDER_WIDTH, fill);
    ui.painter()
        .circle_filled(c + vec2(0.0, 2.0), 1.1 * REM - BORDER_WIDTH - 2.0, fill);
    ui.painter().hline(
        (c.x - 8.0)..=(c.x + 8.0),
        c.y - 1.1 * REM + BORDER_WIDTH + 1.0,
        egui::Stroke::new(2.0, hi),
    );
}

fn column_id() -> Id {
    Id::unique("pa-ui-hud/game-column")
}

/// Tells the race HUD where the game column is: the screen less the docked windows. The lights,
/// the banner, the item slot, the standings and the result board are `position:absolute` inside
/// `#game`, which the docked windows inset, so they belong to that column and not to the screen
/// (the standings would otherwise sit under the right window). The setup panel is
/// `position:fixed` and stays centred on the screen.
pub fn set_column(ctx: &Context, dock_l: f32, dock_r: f32) {
    let mut r = ctx.content_rect();
    r.min.x += dock_l;
    r.max.x = (r.max.x - dock_r).max(r.min.x);
    ctx.data_mut(|d| d.insert_temp(column_id(), r));
}

fn column(ctx: &Context) -> egui::Rect {
    ctx.data(|d| d.get_temp(column_id()))
        .unwrap_or_else(|| ctx.content_rect())
}

fn lights(ctx: &Context, l: Lights) {
    let h = ctx.content_rect().height();
    Area::new(Id::unique("pa-ui-hud/race-lights"))
        .order(Order::Middle)
        .interactable(false)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(Pos2::new(column(ctx).center().x, 0.13 * h))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.x = 0.6 * REM;
            ui.horizontal(|ui| {
                for i in 0..3 {
                    lamp(ui, if l.go { 2 } else { u8::from(i < l.lit) });
                }
            });
        });
}

fn banner(ctx: &Context, b: &Banner) {
    let h = ctx.content_rect().height();
    let color = match b.tone {
        BannerTone::Plain => TEXT_BRIGHT,
        BannerTone::Warn => HIGHLIGHT,
        BannerTone::Bad => PRIMARY_TOP,
    };
    Area::new(Id::unique("pa-ui-hud/race-banner"))
        .order(Order::Middle)
        .interactable(false)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(Pos2::new(column(ctx).center().x, 0.13 * h + 3.4 * REM))
        .show(ctx, |ui| {
            let w = look::width_of(ui, &b.text, 30.0);
            let (rect, _) = ui.allocate_exact_size(vec2(w + 4.0, 40.0), egui::Sense::hover());
            // `text-shadow: 0 0 4px #000, 0 0 4px #000, 0 0 8px #000`, as four dark copies.
            for (dx, dy) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)] {
                let mut c =
                    ui.new_child(egui::UiBuilder::new().max_rect(rect.translate(vec2(dx, dy))));
                look::text(&mut c, &b.text, 30.0, Color32::BLACK);
            }
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            look::text(&mut c, &b.text, 30.0, color);
        });
}

fn item(ctx: &Context, it: &ItemSlot) {
    Area::new(Id::unique("pa-ui-hud/race-item"))
        .order(Order::Middle)
        .interactable(false)
        .pivot(Align2::LEFT_TOP)
        .fixed_pos(column(ctx).left_top() + vec2(0.8 * REM, 4.2 * REM))
        .show(ctx, |ui| {
            let bg = ui.painter().add(Shape::Noop);
            let out = Frame::new()
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_min_width(7.5 * REM);
                    ui.spacing_mut().item_spacing.x = 0.5 * REM;
                    ui.horizontal(|ui| {
                        look::text(ui, &it.glyph, 34.0, TEXT);
                        look::text(
                            ui,
                            &it.name,
                            FONT,
                            if it.armed { TEXT_BRIGHT } else { MUTED },
                        );
                        if it.key {
                            look::text(ui, "SPACE", 16.0, DIM);
                        }
                    });
                });
            let mut shapes = bevel_shapes(
                out.response.rect,
                0.6 * REM,
                SURFACE,
                BEVEL_TOP,
                BEVEL_BOTTOM,
            );
            if it.shield
                && let Some(Shape::Rect(r)) = shapes.first_mut()
            {
                r.stroke.color = LINK;
            }
            ui.painter().set(bg, Shape::Vec(shapes));
        });
}

fn right_text(ui: &mut Ui, w: f32, s: &str, size: f32, color: Color32) {
    ui.allocate_ui_with_layout(
        vec2(w, size * 1.3),
        Layout::right_to_left(Align::Center),
        |ui| {
            look::text(ui, s, size, color);
        },
    );
}

fn hud(ctx: &Context, h: &HudBlock) {
    Area::new(Id::unique("pa-ui-hud/race-hud"))
        .order(Order::Middle)
        .interactable(false)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(column(ctx).right_top() + vec2(-0.8 * REM, 4.2 * REM))
        .show(ctx, |ui| {
            panel(
                ui,
                Margin::symmetric(12, 10),
                BEVEL_TOP,
                BEVEL_BOTTOM,
                0.6 * REM,
                15.0 * REM,
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.6 * REM, 0.15 * REM);
                    match h {
                        HudBlock::Practice {
                            lap,
                            clock,
                            times,
                            rec,
                        } => {
                            top_row(ui, None, lap, clock);
                            look::text(ui, times, FONT, MUTED);
                            look::text(ui, rec, FONT, DIM);
                        }
                        HudBlock::Race {
                            pos,
                            lap,
                            clock,
                            times,
                            rec,
                            rows,
                        } => {
                            top_row(ui, pos.as_ref(), lap, clock);
                            if let Some(t) = times {
                                look::text(ui, t, FONT, MUTED);
                            }
                            if let Some(r) = rec {
                                look::text(ui, r, FONT, DIM);
                            }
                            ui.add_space(0.4 * REM);
                            let y = ui.cursor().top();
                            let r = ui.max_rect();
                            ui.painter().hline(
                                (r.left() - 0.6 * REM)..=(r.right() + 0.6 * REM),
                                y,
                                egui::Stroke::new(2.0, BORDER),
                            );
                            ui.add_space(0.4 * REM);
                            let w = ui.available_width();
                            for row in rows {
                                standings_row(ui, w, row);
                            }
                        }
                    }
                },
            );
        });
}

fn top_row(ui: &mut Ui, pos: Option<&(String, String)>, lap: &str, clock: &str) {
    let w = ui.available_width();
    ui.horizontal(|ui| {
        if let Some((p, e)) = pos {
            look::text(ui, p, 40.0, HIGHLIGHT);
            look::text(ui, e, 18.0, MUTED);
        }
        look::text(ui, lap, 22.0, TEXT);
        let used = ui.min_rect().width();
        right_text(ui, (w - used).max(0.0), clock, 22.0, TEXT);
    });
}

fn standings_row(ui: &mut Ui, w: f32, r: &StandingsRow) {
    let c = |dim: Color32| {
        if r.me {
            HIGHLIGHT
        } else if r.out {
            DIM
        } else {
            dim
        }
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui(vec2(1.4 * REM, FONT * 1.3), |ui| {
            ui.set_min_width(1.4 * REM);
            look::text(ui, &r.place, FONT, c(MUTED));
        });
        look::text(ui, &r.name, FONT, c(TEXT));
        let used = ui.min_rect().width();
        right_text(ui, (w - used).max(0.0), &r.gap, FONT, c(MUTED));
    });
}

fn board(ctx: &Context, b: &ResultBoard) {
    let h = ctx.content_rect().height();
    Area::new(Id::unique("pa-ui-hud/race-board"))
        .order(Order::Middle)
        .interactable(false)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(Pos2::new(column(ctx).center().x, 0.18 * h))
        .show(ctx, |ui| {
            panel(
                ui,
                Margin::symmetric(22, 16),
                PANEL_BEVEL_TOP,
                PANEL_BEVEL_BOTTOM,
                0.6 * REM,
                22.0 * REM,
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.5 * REM, 0.12 * REM);
                    look::text(ui, &b.title, 24.0, HIGHLIGHT);
                    ui.add_space(0.5 * REM);
                    let w = ui.available_width();
                    let cols = [w - 3.0 * 5.0 * REM, 5.0 * REM, 5.0 * REM, 3.0 * REM];
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.allocate_space(vec2(1.8 * REM, 1.0));
                        ui.allocate_ui(vec2(cols[0] - 1.8 * REM, 20.0), |ui| {
                            look::text(ui, "Driver", 20.0, DIM);
                        });
                        for (i, t) in ["Time", "Best lap", "Pts"].iter().enumerate() {
                            right_text(ui, cols[i + 1], t, 20.0, DIM);
                        }
                    });
                    for r in &b.rows {
                        let c = if r.me { HIGHLIGHT } else { TEXT };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.allocate_ui(vec2(1.8 * REM, 24.0), |ui| {
                                ui.set_min_width(1.8 * REM);
                                look::text(ui, &r.place, 20.0, c);
                            });
                            ui.allocate_ui(vec2(cols[0] - 1.8 * REM, 24.0), |ui| {
                                ui.set_min_width(cols[0] - 1.8 * REM);
                                look::text(ui, &r.name, 20.0, c);
                            });
                            right_text(ui, cols[1], &r.time, 20.0, c);
                            right_text(ui, cols[2], &r.best, 20.0, c);
                            right_text(
                                ui,
                                cols[3],
                                r.points.as_deref().unwrap_or(""),
                                20.0,
                                HIGHLIGHT,
                            );
                        });
                    }
                    if let Some(f) = &b.foot {
                        ui.add_space(0.5 * REM);
                        look::text(ui, f, 20.0, DIM);
                    }
                },
            );
        });
}

fn tone(b: &Btn) -> Tone {
    match b.class {
        BtnClass::Go => Tone::On,
        BtnClass::Stop => Tone::Danger,
        BtnClass::Lid if b.on => Tone::Segment,
        BtnClass::Lid => Tone::Plain,
        BtnClass::Plain if b.on => Tone::On,
        BtnClass::Plain => Tone::Plain,
    }
}

fn setup_btn(ui: &mut Ui, b: &Btn, out: &mut Vec<Intent>) {
    let (size, pad) = match b.class {
        BtnClass::Go | BtnClass::Stop => (21.0, vec2(1.1 * REM, 0.35 * REM)),
        BtnClass::Lid => (21.0, vec2(0.45 * REM, 0.25 * REM)),
        BtnClass::Plain => (FONT, vec2(0.5 * REM, 0.15 * REM)),
    };
    let mut r = small_button(ui, &b.label, &b.name(), tone(b), b.enabled, size, pad);
    if let Some(t) = &b.title {
        r = r.on_hover_text(t);
    }
    if r.clicked() {
        out.push(Intent::Race(b.act.clone()));
    }
}

fn field_width(ui: &Ui, f: &Field) -> f32 {
    let btn_w =
        |b: &Btn| look::width_of(ui, &b.label, FONT) + 2.0 * (0.5 * REM + BORDER_WIDTH) + 0.3 * REM;
    match f {
        Field::Row { label, cells } => {
            let row: f32 = cells
                .iter()
                .map(|c| match c {
                    Cell::Btn(b) => btn_w(b) + 8.0,
                    Cell::Val(v) => look::width_of(ui, v, 22.0).max(2.2 * REM),
                })
                .sum();
            row.max(look::width_of(ui, label, 16.0))
        }
        Field::Go { start, .. } => btn_w(start) + 2.0 * REM + 6.0 * REM,
    }
}

fn setup_field(ui: &mut Ui, f: &Field, out: &mut Vec<Intent>) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.3 * REM, 0.25 * REM);
        match f {
            Field::Row { label, cells } => {
                look::text(ui, label, 16.0, DIM);
                ui.horizontal(|ui| {
                    for c in cells {
                        match c {
                            Cell::Btn(b) => setup_btn(ui, b, out),
                            Cell::Val(v) => {
                                ui.allocate_ui(vec2(2.2 * REM, 26.0), |ui| {
                                    ui.set_min_width(2.2 * REM);
                                    look::text(ui, v, 22.0, TEXT);
                                });
                            }
                        }
                    }
                });
            }
            Field::Go {
                drivers,
                slots,
                start,
                hint,
            } => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.3 * REM;
                    look::text(ui, "on the grid", FONT, MUTED);
                    look::text(ui, &drivers.to_string(), FONT, HIGHLIGHT);
                    look::text(ui, &format!("/{slots}"), FONT, MUTED);
                });
                setup_btn(ui, start, out);
                if *hint {
                    look::text(ui, "get in a kart (E)", 16.0, DIM);
                }
            }
        }
    });
}

fn setup(ctx: &Context, s: &SetupPanel, keys_open: &mut bool) -> Vec<Intent> {
    let mut out = Vec::new();
    Area::new(Id::unique("pa-ui-hud/race-setup"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -2.2 * REM))
        .show(ctx, |ui| {
            let max_w = ctx.content_rect().width() - 2.0 * REM;
            ui.set_max_width(max_w);
            panel(
                ui,
                Margin::symmetric(16, 12),
                PANEL_BEVEL_TOP,
                PANEL_BEVEL_BOTTOM,
                0.6 * REM,
                0.0,
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(1.0 * REM, 0.6 * REM);
                    // Greedy wrap: fields side by side until the line is full.
                    let mut cols: Vec<&Field> = s.fields.iter().collect();
                    let sound = Field::Row {
                        label: "sound".to_owned(),
                        cells: vec![Cell::Btn(s.sound.clone())],
                    };
                    cols.push(&sound);
                    let limit = max_w - 2.0 * 16.0;
                    let mut lines: Vec<Vec<&Field>> = vec![Vec::new()];
                    let mut used = 0.0;
                    for f in cols {
                        let w = field_width(ui, f);
                        if used > 0.0 && used + w + REM > limit {
                            lines.push(Vec::new());
                            used = 0.0;
                        }
                        used += w + REM;
                        lines.last_mut().expect("one line").push(f);
                    }
                    for line in lines {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = REM;
                            for f in line {
                                setup_field(ui, f, &mut out);
                            }
                        });
                    }
                    if s.keys {
                        let head = look::text(
                            ui,
                            if *keys_open {
                                "keys \u{25be}"
                            } else {
                                "keys \u{25b8}"
                            },
                            16.0,
                            MUTED,
                        );
                        if head.interact(egui::Sense::click()).clicked() {
                            *keys_open = !*keys_open;
                        }
                        if *keys_open {
                            for (k, what) in KEYS {
                                ui.horizontal(|ui| {
                                    ui.allocate_ui(vec2(6.0 * REM, 20.0), |ui| {
                                        ui.set_min_width(6.0 * REM);
                                        look::text(ui, k, 15.0, HIGHLIGHT);
                                    });
                                    look::text(ui, what, 16.0, MUTED);
                                });
                            }
                        }
                    }
                },
            );
        });
    out
}

/// Draws every block of `c`; returns the button presses as [`Intent::Race`].
pub fn show_race_hud(ctx: &Context, c: &RaceHudContent) -> Vec<Intent> {
    if let Some(l) = c.lights {
        lights(ctx, l);
    }
    if let Some(b) = &c.banner {
        banner(ctx, b);
    }
    if let Some(h) = &c.hud {
        hud(ctx, h);
    }
    if let Some(i) = &c.item {
        item(ctx, i);
    }
    if let Some(b) = &c.board {
        board(ctx, b);
    }
    let mut out = Vec::new();
    if let Some(s) = &c.setup {
        let id = Id::unique("pa-ui-hud/race-keys-open");
        let mut open: bool = ctx.data(|d| d.get_temp(id)).unwrap_or(false);
        out.extend(setup(ctx, s, &mut open));
        ctx.data_mut(|d| d.insert_temp(id, open));
    }
    out
}
