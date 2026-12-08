//! The helmet picker (UI-50, `ui/helmetPicker.ts`): "your own colours" plus the 60 helmets of
//! `race/helmets.ts`, each a 1.5 rem circle painted with its pattern — the CSS gradients of the
//! TypeScript, as polygons clipped to the circle.

use pa_client_core::egui::{self, Color32, CornerRadius, Pos2, Sense, Stroke, Vec2};
use pa_client_core::kit::tok;
use pa_race::helmets::{HelmetPattern, helmets};

/// `#rrggbb` → colour (anything else is magenta, which no table entry is).
pub fn hex(s: &str) -> Color32 {
    let h = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(0xff);
    if h.len() == 6 {
        Color32::from_rgb(p(0), p(2), p(4))
    } else {
        Color32::from_rgb(0xff, 0, 0xff)
    }
}

/// A circle as a polygon (the test of `clip` only).
#[cfg(test)]
fn circle_poly(c: Pos2, r: f32) -> Vec<Pos2> {
    (0..48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            c + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect()
}

/// Sutherland–Hodgman against `lo <= coord <= hi` on one axis (0 = x, 1 = y).
pub fn clip(poly: &[Pos2], axis: usize, lo: f32, hi: f32) -> Vec<Pos2> {
    let get = |p: &Pos2| if axis == 0 { p.x } else { p.y };
    let mut out = poly.to_vec();
    for (bound, keep_above) in [(lo, true), (hi, false)] {
        let inside = |p: &Pos2| if keep_above { get(p) >= bound } else { get(p) <= bound };
        let input = std::mem::take(&mut out);
        for i in 0..input.len() {
            let (a, b) = (input[i], input[(i + 1) % input.len()]);
            let (ia, ib) = (inside(&a), inside(&b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                let t = (bound - get(&a)) / (get(&b) - get(&a));
                out.push(a + (b - a) * t);
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// Paint one helmet in `rect` (a square).
pub fn paint(p: &egui::Painter, rect: egui::Rect, shell: Color32, trim: Color32, pattern: HelmetPattern) {
    let c = rect.center();
    let r = rect.width() / 2.0;
    let (r, rect) = (r - 2.0, rect.shrink(2.0));
    p.circle_filled(c, r, shell);
    let x = |f: f32| rect.left() + rect.width() * f;
    let y = |f: f32| rect.top() + rect.height() * f;
    // A hard-stop gradient is not anti-aliased: a pixel is the trim when its CENTRE lies in the band
    // (measured: a 3.12 px twin stripe is exactly three pixels, 239 beside 26, with no blended
    // pixel). So a band is painted row by row as whole-pixel rectangles.
    let snap = |v: f32| (v - 0.5).ceil();
    let band = |axis: usize, lo: f32, hi: f32| {
        let rows = rect.height().ceil() as i32 + 2;
        for k in 0..rows {
            let top = (c.y - r).floor() + k as f32;
            let dy = top + 0.5 - c.y;
            if dy.abs() >= r {
                continue;
            }
            let h = (r * r - dy * dy).sqrt();
            let (x0, x1, y0, y1) = if axis == 0 {
                ((c.x - h).max(lo), (c.x + h).min(hi), top, top + 1.0)
            } else {
                (c.x - h, c.x + h, top.max(lo), (top + 1.0).min(hi))
            };
            let (x0, x1, y0, y1) = (snap(x0), snap(x1), snap(y0), snap(y1));
            if x1 > x0 && y1 > y0 {
                p.rect_filled(egui::Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)), 0, trim);
            }
        }
    };
    match pattern {
        HelmetPattern::Plain => {}
        HelmetPattern::Stripe => band(0, x(0.38), x(0.62)),
        HelmetPattern::Twin => {
            band(0, x(0.22), x(0.34));
            band(0, x(0.66), x(0.78));
        }
        // Bottom half shell, top half trim.
        HelmetPattern::Halves => band(1, y(0.0), y(0.5)),
        HelmetPattern::Spots => {
            let d = rect.width();
            p.circle_filled(Pos2::new(x(0.32), y(0.32)), 0.22 * d, trim);
            p.circle_filled(Pos2::new(x(0.70), y(0.66)), 0.22 * d, trim);
        }
    }
}

/// `inset 0 2px 0 rgba(255,255,255,.22)`: the crescent a circle of radius `r` leaves when the same
/// circle shifted down by 2 px is taken away, a row at a time.
fn top_highlight(p: &egui::Painter, c: Pos2, r: f32) {
    let half = |y: f32| -> Option<f32> {
        let d = y - c.y;
        (d.abs() <= r).then(|| (r * r - d * d).sqrt())
    };
    let color = Color32::from_white_alpha(56);
    let rows = (r * 2.0) as i32;
    for k in 0..rows {
        let y = c.y - r + k as f32 + 0.5;
        let Some(h) = half(y) else { continue };
        let seg = |x0: f32, x1: f32| {
            if x1 - x0 > 0.01 {
                p.rect_filled(
                    egui::Rect::from_min_max(Pos2::new(x0, y - 0.5), Pos2::new(x1, y + 0.5)),
                    0,
                    color,
                );
            }
        };
        match half(y - 2.0) {
            None => seg(c.x - h, c.x + h),
            Some(sh) => {
                seg(c.x - h, c.x - sh);
                seg(c.x + sh, c.x + h);
            }
        }
    }
}

/// The picker (`.pa-helmets`): an inset well 9 rem high that scrolls, 1.5 rem discs 0.3 rem apart.
/// Returns the id clicked (`""` for "your own colours").
pub fn picker(ui: &mut egui::Ui, selected: &str) -> Option<String> {
    let mut picked = None;
    let width = ui.available_width();
    let max_content = 9.0 * tok::REM;
    let (outer, _) = ui.allocate_exact_size(
        Vec2::new(width, max_content + 2.0 * 0.35 * tok::REM + 2.0 * tok::BORDER_W),
        Sense::hover(),
    );
    let pad = 0.35 * tok::REM;
    ui.painter().rect(
        outer,
        CornerRadius::same((0.5 * tok::REM) as u8),
        tok::DEEP_INSET,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    let inner = outer.shrink(tok::BORDER_W);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.spacing_mut().item_spacing = Vec2::ZERO;
    pa_client_core::kit::pa_scroll_k(
        &mut child,
        "pa-helmets",
        inner.height(),
        [false, false],
        0.0,
        false,
        1.5,
        |ui| {
            let size = 1.5 * tok::REM;
            let gap = 0.3 * tok::REM;
            let cols = (((ui.available_width() - 2.0 * pad + gap) / (size + gap)).floor() as usize).max(1);
            let mut idx = 0usize;
            let origin = ui.cursor().min + Vec2::splat(pad);
            let mut swatch = |ui: &mut egui::Ui, id: &str, label: &str, draw: &dyn Fn(&egui::Painter, egui::Rect)| {
                let (col, row) = (idx % cols, idx / cols);
                idx += 1;
                let rect = egui::Rect::from_min_size(
                    origin + Vec2::new(col as f32 * (size + gap), row as f32 * (size + gap)),
                    Vec2::splat(size),
                );
                let resp = ui.interact(rect, ui.id().with(("lid", idx)), Sense::click());
                let p = ui.painter();
                draw(p, rect);
                let c = rect.center();
                let r = size / 2.0;
                if id.is_empty() {
                    top_highlight(p, c, r - 2.0);
                } else {
                    // `border: 2px solid #0a0908`: the picture is the 26 px padding box, the border
                    // a 2 px ring round it.
                    p.circle_stroke(c, r - 1.0, Stroke::new(2.0, tok::BORDER));
                    top_highlight(p, c, r - 2.0);
                }
                if id == selected {
                    p.circle_stroke(c, r + 1.0, Stroke::new(3.0, tok::PRIMARY));
                } else if resp.hovered() {
                    p.circle_stroke(c, r + 2.0, Stroke::new(2.0, tok::LINK));
                }
                if resp.on_hover_text(label).clicked() {
                    picked = Some(id.to_owned());
                }
            };
            swatch(ui, "", "Your own colours", &|p, rect| {
                p.circle_filled(rect.center(), rect.width() / 2.0, tok::RAISED);
                // `border: 2px dashed #818586`: about twelve dashes on a 28 px ring.
                let r = rect.width() / 2.0 - 1.0;
                let n = 10;
                for i in 0..n {
                    let a0 = i as f32 / n as f32 * std::f32::consts::TAU;
                    let a1 = a0 + std::f32::consts::TAU / n as f32 * 0.62;
                    let pts: Vec<Pos2> = (0..=4)
                        .map(|k| {
                            let a = a0 + (a1 - a0) * k as f32 / 4.0;
                            rect.center() + Vec2::new(a.cos(), a.sin()) * r
                        })
                        .collect();
                    p.add(egui::Shape::line(
                        pts,
                        Stroke::new(2.0, Color32::from_rgb(0x81, 0x85, 0x86)),
                    ));
                }
            });
            for h in helmets() {
                let (shell, trim, pat) = (hex(h.shell), hex(h.trim), h.pattern);
                swatch(ui, &h.id, &h.label, &|p, rect| paint(p, rect, shell, trim, pat));
            }
            let rows = idx.div_ceil(cols);
            ui.allocate_exact_size(
                Vec2::new(ui.available_width(), rows as f32 * (size + gap) - gap + 2.0 * pad),
                Sense::hover(),
            );
        },
    );
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses_table_colours() {
        assert_eq!(hex("#c51a1b"), Color32::from_rgb(0xc5, 0x1a, 0x1b));
        assert_eq!(hex("bad"), Color32::from_rgb(0xff, 0, 0xff));
    }

    #[test]
    fn clip_keeps_a_band_inside_the_circle() {
        let poly = circle_poly(Pos2::new(10.0, 10.0), 10.0);
        let band = clip(&poly, 0, 8.0, 12.0);
        assert!(band.len() >= 4);
        assert!(band.iter().all(|p| p.x >= 7.999 && p.x <= 12.001));
        assert!(clip(&poly, 0, 30.0, 40.0).is_empty());
    }
}
