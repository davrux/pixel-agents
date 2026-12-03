//! The helmet picker (UI-50, `ui/helmetPicker.ts`): "your own colours" plus the 60 helmets of
//! `race/helmets.ts`, each a 1.5 rem circle painted with its pattern — the CSS gradients of the
//! TypeScript, as polygons clipped to the circle.

use pa_client_core::egui::{self, Color32, CornerRadius, Frame, Margin, Pos2, Sense, Shape, Stroke, Vec2};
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

/// A circle as a polygon.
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
    let circle = circle_poly(c, r);
    p.circle_filled(c, r, shell);
    let x = |f: f32| rect.left() + rect.width() * f;
    let y = |f: f32| rect.top() + rect.height() * f;
    let band = |axis: usize, lo: f32, hi: f32| {
        let poly = clip(&circle, axis, lo, hi);
        if poly.len() >= 3 {
            p.add(Shape::convex_polygon(poly, trim, Stroke::NONE));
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

/// The picker: returns the id clicked (`""` for "your own colours").
pub fn picker(ui: &mut egui::Ui, selected: &str) -> Option<String> {
    let mut picked = None;
    Frame::new()
        .fill(tok::DEEP_INSET)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(5.0);
                let size = 1.5 * tok::REM;
                let mut swatch =
                    |ui: &mut egui::Ui, id: &str, label: &str, draw: &dyn Fn(&egui::Painter, egui::Rect)| {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
                        let p = ui.painter();
                        draw(p, rect);
                        p.circle_stroke(rect.center(), size / 2.0, Stroke::new(tok::BORDER_W, tok::BORDER));
                        if id == selected {
                            p.circle_stroke(rect.center(), size / 2.0 + 2.5, Stroke::new(3.0, tok::PRIMARY));
                        } else if resp.hovered() {
                            p.circle_stroke(rect.center(), size / 2.0 + 2.0, Stroke::new(2.0, tok::LINK));
                        }
                        if resp.on_hover_text(label).clicked() {
                            picked = Some(id.to_owned());
                        }
                    };
                swatch(ui, "", "Your own colours", &|p, rect| {
                    p.circle_filled(rect.center(), rect.width() / 2.0, tok::RAISED);
                    // A dashed ring: the "derive it" swatch.
                    let r = rect.width() / 2.0 - 3.0;
                    for i in 0..12 {
                        let a0 = i as f32 / 12.0 * std::f32::consts::TAU;
                        let a1 = a0 + std::f32::consts::TAU / 24.0;
                        let pt = |a: f32| rect.center() + Vec2::new(a.cos(), a.sin()) * r;
                        p.line_segment([pt(a0), pt(a1)], Stroke::new(1.5, tok::DIM));
                    }
                });
                for h in helmets() {
                    let (shell, trim, pat) = (hex(h.shell), hex(h.trim), h.pattern);
                    swatch(ui, &h.id, &h.label, &|p, rect| paint(p, rect, shell, trim, pat));
                }
            });
        });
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
