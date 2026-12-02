//! The boot screens as pure functions of a [`BootController`]: they draw, edit the controller's
//! [`Drafts`], and return [`Action`]s. Nothing here talks to the network (ui.md 3.1, 3.18, 3.19).

use egui::{
    Align, Area, Color32, Context, Frame, Id, Layout, Margin, Order, Pos2, Rect, Role, Sense,
    Shadow, Stroke, Ui, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, RichText, TextHost, UserTextOpts, btn, house_paragraph, user_text_ext};
use pa_shared::consts::Standing;
use pa_text::Align as TAlign;

use crate::controller::{Action, BootController, Screen};
use crate::gate::VersionChip;
use crate::loading::LoadingProgress;
use crate::screen::Spaced;
use crate::strings;

pub use crate::controller::Drafts;

/// The dispatch pa-app calls every frame: the screen the controller is on. `column` is the game
/// column (the curtains and the loading overlay cover it and not the docked windows).
pub fn show(ctx: &Context, c: &mut BootController, column: Rect) -> Vec<Action> {
    match c.screen {
        Screen::Connection => connection(ctx, c),
        Screen::SignIn => sign_in(ctx, c),
        Screen::Loading => {
            loading_overlay(ctx, &c.loading, column);
            Vec::new()
        }
        Screen::Lost | Screen::Kicked => curtains(ctx, c, column),
        Screen::Starting | Screen::World => Vec::new(),
    }
}

pub use crate::screen::{connection, sign_in};

/// UI-18, UI-19: the reconnect and Kicked curtains over the game column.
pub fn curtains(ctx: &Context, c: &mut BootController, column: Rect) -> Vec<Action> {
    let mut out = Vec::new();
    match c.screen {
        Screen::Lost => {
            Area::new(Id::unique("pa-ui-boot/curtain-lost"))
                .order(Order::Foreground)
                .fixed_pos(column.min)
                .show(ctx, |ui| {
                    let (rect, resp) =
                        ui.allocate_exact_size(column.size(), Sense::click_and_drag());
                    resp.widget_info(|| {
                        WidgetInfo::labeled(Role::Alert, true, strings::CURTAIN_LOST)
                    });
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        Color32::from_rgba_unmultiplied(10, 12, 18, 209),
                    );
                    let host = TextHost::of(ui.ctx());
                    let layout = host.layout(
                        ui.ctx(),
                        &RichText::plain(strings::CURTAIN_LOST),
                        22.0,
                        0.0,
                        Color32::from_rgb(0xf4, 0xf2, 0xee),
                        None,
                        TAlign::Start,
                    );
                    let (w, h) = layout.size();
                    host.paint(
                        ui.painter(),
                        Pos2::new(rect.center().x - w / 2.0, rect.center().y - h / 2.0),
                        &layout,
                        None,
                    );
                });
        }
        Screen::Kicked => {
            let pressed = c.kicked_reload_pressed;
            Area::new(Id::unique("pa-ui-boot/curtain-kicked"))
                .order(Order::Foreground)
                .fixed_pos(column.min)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(column.size(), Sense::click_and_drag());
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        Color32::from_rgba_unmultiplied(10, 12, 18, 230),
                    );
                });
            // `.pa-panel` as a centred card: `width: min(24rem, 94vw)`, 2 px border outside it.
            let w = (24.0 * REM).min(column.width() * 0.94);
            let key = Id::unique("pa-ui-boot/curtain-kicked-card");
            let (pos, frac) = crate::screen::centred_in(ctx, key, column, w + 2.0 * BORDER_WIDTH);
            Area::new(key)
                .order(Order::Foreground)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    ui.add_space(frac);
                    ui.set_width(w);
                    let height = card(ui, strings::KICKED_TITLE, |ui| {
                        // 0.95 rem at line height 1.45, then 0.85 rem above the button.
                        crate::screen::paragraph(
                            ui,
                            strings::KICKED_BODY,
                            19.0,
                            19.0 * 1.45,
                            MUTED,
                        );
                        ui.add_space(0.85 * REM);
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            let r = ui
                                .add_enabled_ui(!pressed, |ui| {
                                    btn(ui, strings::KICKED_BUTTON, ButtonKind::Primary, false)
                                })
                                .inner;
                            let seen = Id::unique("pa-ui-boot/kicked-focus");
                            if !ui.data(|d| d.get_temp::<bool>(seen)).unwrap_or(false) {
                                ui.data_mut(|d| d.insert_temp(seen, true));
                                r.request_focus();
                            }
                            if r.clicked() {
                                out.push(Action::Reload);
                            }
                        });
                    });
                    crate::screen::remember_height(ctx, key, height);
                });
        }
        _ => {}
    }
    out
}

/// `.pa-panel` used as a centred card with a head that has no close chip: the head is its 15 / 13
/// px padding around the 1.3 rem title (54 px, then the 2 px border), the body 17 / 18 / 20 px.
/// The kit's panel keeps the 38 px a close chip needs even where there is none.
fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) -> f32 {
    let frame = Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(PANEL_RADIUS)
        .shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        });
    let width = ui.available_width();
    let resp = frame.show(ui, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let head = Frame::new()
            .inner_margin(Margin {
                left: 17,
                right: 17,
                top: 15,
                bottom: 13,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                crate::screen::tracked(
                    ui,
                    title,
                    Spaced {
                        embolden: true,
                        ..Spaced::new(26.0, TEXT_BRIGHT, 0.3)
                    },
                );
            });
        // `border-bottom: 2px solid #0a0908; box-shadow: inset 0 -1px 0 #2c2a28`.
        let r = head.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom() - 1.0),
                Pos2::new(r.right(), r.bottom()),
            ),
            0.0,
            pa_kit::SEPARATOR,
        );
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom()),
                Pos2::new(r.right(), r.bottom() + BORDER_WIDTH),
            ),
            0.0,
            BORDER,
        );
        ui.add_space(BORDER_WIDTH);
        Frame::new()
            .inner_margin(Margin {
                left: 18,
                right: 18,
                top: 17,
                bottom: 20,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
    });
    // `inset 0 -3px 0 #030303`: the sticky head covers the top strip.
    let inner = resp.response.rect.shrink(BORDER_WIDTH);
    let inset = PANEL_RADIUS * 0.55;
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
            Pos2::new(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        PANEL_BEVEL_BOTTOM,
    );
    resp.response.rect.height()
}

/// UI-20: the version chip. Hidden until raised; disabled while an update run is in flight.
pub fn version_chip(ui: &mut Ui, chip: &VersionChip) -> Vec<Action> {
    let mut out = Vec::new();
    if !chip.visible() {
        return out;
    }
    let label = format!("⬆ {}", chip.label());
    let resp = ui
        .add_enabled_ui(chip.enabled(), |ui| {
            btn(ui, &label, ButtonKind::Primary, false)
        })
        .inner;
    let resp = resp.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        house_paragraph(ui, &chip.tooltip(), 17.0, TEXT);
    });
    // `ahead`: nothing to install, so a click does nothing; the controller ignores it too.
    if resp.clicked() && chip.standing() != Some(Standing::Ahead) {
        out.push(Action::ChipClick);
    }
    out
}

/// UI-22: the loading overlay over the game column (`ui/loadingOverlay.ts`): the box is as wide as
/// its title and note ask for, between 18 rem and 28 rem of content, centred in the column.
pub fn loading_overlay(ctx: &Context, p: &LoadingProgress, column: Rect) {
    /// `#171514`, the panel behind the box.
    const BACKDROP: Color32 = Color32::from_rgb(0x17, 0x15, 0x14);
    Area::new(Id::unique("pa-ui-boot/loading"))
        .order(Order::Foreground)
        .fixed_pos(column.min)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(column.size(), Sense::click_and_drag());
            ui.painter().rect_filled(rect, 0.0, BACKDROP);
        });
    const PAD_X: f32 = 1.25 * REM;
    let (title_w, note_w) = {
        let host = TextHost::of(ctx);
        let width = |t: &str, size: f32, tracking: f32| {
            let n = t.chars().count() as f32;
            host.layout(
                ctx,
                &RichText::plain(t),
                size,
                size,
                MUTED,
                None,
                TAlign::Start,
            )
            .size()
            .0 + n * tracking
        };
        (
            width(strings::LOADING_TITLE, 19.0, 0.04 * 19.0),
            width(p.note(), 16.0, 0.0),
        )
    };
    // `min-width: 18rem; max-width: min(28rem, 80vw)`, both on the content box.
    let content_w = title_w
        .max(note_w)
        .max(18.0 * REM)
        .min((28.0 * REM).min(column.width() * 0.8));
    let outer = content_w + 2.0 * PAD_X + 2.0 * BORDER_WIDTH;
    let key = Id::unique("pa-ui-boot/loading-box");
    let (pos, frac) = crate::screen::centred_in(ctx, key, column, outer);
    Area::new(key)
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.add_space(frac);
            let frame = Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                .corner_radius(PANEL_RADIUS)
                .inner_margin(Margin {
                    left: PAD_X as i8,
                    right: PAD_X as i8,
                    top: (1.1 * REM) as i8,
                    bottom: PAD_X as i8,
                })
                .shadow(Shadow {
                    offset: [0, 12],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                });
            let r = frame.show(ui, |ui| {
                ui.set_width(content_w);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                crate::screen::tracked(
                    ui,
                    strings::LOADING_TITLE,
                    Spaced::new(19.0, TEXT, 0.04 * 19.0),
                );
                ui.add_space(0.8 * REM);
                // `.pa-loading-track`: 0.7 rem inside a 2 px border, radius 0.3 rem, clipping the fill.
                let (rect, resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), 0.7 * REM + 2.0 * BORDER_WIDTH),
                    Sense::hover(),
                );
                resp.widget_info(|| {
                    WidgetInfo::labeled(Role::ProgressIndicator, true, format!("{} %", p.percent()))
                });
                let radius = 0.3 * REM;
                ui.painter().rect(
                    rect,
                    radius,
                    DEEP_INSET,
                    Stroke::new(BORDER_WIDTH, BORDER),
                    egui::StrokeKind::Inside,
                );
                let inner = rect.shrink(BORDER_WIDTH);
                let fill_w = inner.width() * p.percent() as f32 / 100.0;
                if fill_w > 0.0 {
                    let fill = Rect::from_min_size(inner.min, vec2(fill_w, inner.height()));
                    // The track's `overflow: hidden` rounds the fill's left end (and its right end
                    // when it is full) with the inner radius.
                    let inner_r = (radius - BORDER_WIDTH).round() as u8;
                    let right_r = if p.percent() >= 100 { inner_r } else { 0 };
                    let corners = egui::CornerRadius {
                        nw: inner_r,
                        sw: inner_r,
                        ne: right_r,
                        se: right_r,
                    };
                    ui.painter().rect_filled(fill, corners, PRIMARY);
                    // `inset 0 2px 0 #e2585a, inset 0 -2px 0 #5c0f10`.
                    let strip = |y0: f32, y1: f32, color: Color32| {
                        let x0 = fill.left() + f32::from(inner_r) * 0.55;
                        let x1 = if right_r > 0 {
                            fill.right() - f32::from(inner_r) * 0.55
                        } else {
                            fill.right()
                        };
                        ui.painter().rect_filled(
                            Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
                            0.0,
                            color,
                        );
                    };
                    strip(fill.top(), fill.top() + 2.0, PRIMARY_TOP);
                    strip(fill.bottom() - 2.0, fill.bottom(), PRIMARY_BOTTOM);
                }
                ui.add_space(0.6 * REM);
                // `.pa-loading-note`: 0.8 rem, at least 1.1 em tall.
                let note_h = 1.1 * 16.0;
                if p.note().is_empty() {
                    ui.add_space(note_h);
                } else {
                    crate::screen::paragraph(ui, p.note(), 16.0, note_h, MUTED);
                }
            });
            crate::screen::remember_height(ctx, key, r.response.rect.height());
        });
}

/// SCENE-66: the status line, a single line ellipsised at 16 rem.
pub fn status_line(ui: &mut Ui, text: &str) {
    const MAX_W: f32 = 16.0 * REM;
    let host = TextHost::of(ui.ctx());
    let measure = |s: &str| {
        host.layout(
            ui.ctx(),
            &RichText::plain(s),
            17.0,
            0.0,
            MUTED,
            None,
            TAlign::Start,
        )
        .size()
        .0
    };
    let shown = if measure(text) <= MAX_W {
        text.to_owned()
    } else {
        // Longest prefix (on a char boundary) that fits with the ellipsis.
        let chars: Vec<char> = text.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let cand: String = chars[..mid].iter().collect::<String>() + "…";
            if measure(&cand) <= MAX_W {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        chars[..lo].iter().collect::<String>() + "…"
    };
    let mut sink = Vec::new();
    let r = user_text_ext(
        ui,
        &RichText::plain(shown),
        &UserTextOpts {
            size: 17.0,
            color: MUTED,
            wrap: false,
            selectable: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    );
    // The full text is what a screen reader and a tooltip get.
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let _ = r.on_hover_text(text);
}
