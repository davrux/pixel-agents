//! Small widgets shared by the two panels: the toggle switch, the level meter, a slider row and a
//! device picker. Their geometry is the original's form row (`#pa-mb-sub .row`): a label column,
//! 0.55 rem of gap, the control taking the rest.

use egui::{
    Align, Color32, CornerRadius, Layout, Pos2, Rect, Response, Role, Sense, Ui, UiBuilder,
    WidgetInfo, vec2,
};
use pa_audio::DeviceInfo;
use pa_kit::{SelectLook, house_label, tokens::*};

/// The connection toggle: on is the primary red, as every "on" toggle.
pub fn switch(ui: &mut Ui, on: bool, label: &str) -> Response {
    pa_kit::switch(ui, on, label)
}

/// The columns of a form row: the label's `min-width`, the gap, and the readout's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMetrics {
    /// The label column, px.
    pub label_w: f32,
    /// The gap between the columns, px.
    pub gap: f32,
    /// The readout column of a slider row, px.
    pub val_w: f32,
}

impl RowMetrics {
    /// The Mumble panel: 4 rem, 0.55 rem, 3.4 rem.
    pub const MUMBLE: RowMetrics = RowMetrics {
        label_w: 4.0 * REM,
        gap: 0.55 * REM,
        val_w: 3.4 * REM,
    };
    /// The Mumble panel in a compact column: 3.1 rem, 0.4 rem, 2.6 rem.
    pub const MUMBLE_COMPACT: RowMetrics = RowMetrics {
        label_w: 3.1 * REM,
        gap: 0.4 * REM,
        val_w: 2.6 * REM,
    };
    /// The Audio popover (`#pa-as`): 4.5 rem and 0.55 rem; its sliders show no number.
    pub const AUDIO: RowMetrics = RowMetrics {
        label_w: 4.5 * REM,
        gap: 0.55 * REM,
        val_w: 3.4 * REM,
    };

    /// The Mumble panel's, by its window's state.
    pub fn mumble(compact: bool) -> RowMetrics {
        if compact {
            Self::MUMBLE_COMPACT
        } else {
            Self::MUMBLE
        }
    }
}

/// One form row `height` px tall: the label at 0.9 rem in the muted colour, then `control` in the
/// rectangle that is left (a child laid out left to right, centred). Returns what `control` does
/// and the label's response (for `labelled_by`).
pub fn form_row<R>(
    ui: &mut Ui,
    label: &str,
    height: f32,
    m: RowMetrics,
    control: impl FnOnce(&mut Ui, Rect) -> R,
) -> (R, Response) {
    let (label_w, gap) = (m.label_w, m.gap);
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let mut l = ui.new_child(
        UiBuilder::new()
            .id_salt(("pa-voice-ui/row-label", label))
            .max_rect(Rect::from_min_size(rect.min, vec2(label_w, height)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let lr = house_label(&mut l, label, 0.9 * REM, MUTED);
    let at = Rect::from_min_max(Pos2::new(rect.left() + label_w + gap, rect.top()), rect.max);
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt(("pa-voice-ui/row-control", label))
            .max_rect(at)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.spacing_mut().item_spacing = vec2(0.0, 0.0);
    (control(&mut c, at), lr)
}

/// `Level` meter: width = round(level*100) %, a marker at the threshold, green when
/// `level >= threshold && level > 0.001` (MUMBLE-54, CONFERENCE-76).
pub fn level_meter(ui: &mut Ui, level: f32, threshold: f32) -> Response {
    let w = ui.available_width().max(40.0);
    let pct = (level.clamp(0.0, 1.0) * 100.0).round();
    let lit = level >= threshold && level > 0.001;
    let resp = pa_kit::meter(ui, w, level, threshold, lit);
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::ProgressIndicator, true, "Level");
        i.value = Some(f64::from(pct));
        i
    });
    resp
}

/// A labelled slider row: `label`, the slider over `range` in `step`s, and the readout where the
/// row has one (0.78 rem, right-aligned in a 3.4 rem column; only the boost shows a number in the
/// original). Returns the new value if it changed this frame. The slider's accessible name is
/// `label`.
#[allow(clippy::too_many_arguments)]
pub fn slider_row(
    ui: &mut Ui,
    label: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    readout: Option<&str>,
    tooltip: Option<&str>,
    m: RowMetrics,
) -> Option<f32> {
    let mut v = value;
    let (gap, val_w) = (m.gap, m.val_w);
    let (changed, _) = form_row(ui, label, 20.0, m, |ui, at| {
        // Chromium gives a range input 2 px of margin on each side.
        let slider_w = at.width() - 4.0 - if readout.is_some() { gap + val_w } else { 0.0 };
        ui.add_space(2.0);
        let resp = if ui.is_enabled() {
            pa_kit::slider(ui, label, &mut v, range, step as f32, slider_w.max(40.0))
        } else {
            dead_slider(ui, label, v, range, slider_w.max(40.0))
        };
        if let Some(text) = readout {
            let r = Rect::from_min_max(Pos2::new(at.right() - val_w, at.top()), at.max);
            let mut c = ui.new_child(
                UiBuilder::new()
                    .id_salt(("pa-voice-ui/row-val", label))
                    .max_rect(r)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            let rr = house_label(&mut c, text, 0.78 * REM, MUTED);
            if let Some(t) = tooltip {
                rr.on_hover_text(t);
            }
        }
        resp.changed()
    });
    changed.then_some(v)
}

/// `filter:grayscale(.4)` on the primary red (`#c51a1b`): the colour of a dead slider's fill and
/// thumb before the 0.4 opacity of `.off` is applied.
const DEAD_RED: Color32 = Color32::from_rgb(143, 40, 41);
/// The light track (`#efefef`) after the same filter: it is grey already.
const DEAD_TRACK: Color32 = Color32::from_rgb(239, 239, 239);

/// A slider in a dimmed block (`.off{opacity:.4}` over `filter:grayscale(.4)`). The original fades
/// the finished slider as one picture, so the fill, the track and the thumb never show through one
/// another; here each is drawn at the block's opacity, so no piece may be drawn over another: the
/// fill stops where the thumb's disc starts and the track starts where it ends. Same geometry as
/// the live one (8 px track, 16 px thumb, 8 px of travel margin).
fn dead_slider(
    ui: &mut Ui,
    label: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
) -> Response {
    const THUMB: f32 = 8.0;
    // Half the width of the disc across the track's 8 px: the disc is round, so a rectangle
    // ending at its centre would show through it.
    const CLEAR: f32 = 6.5;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::slider(false, f64::from(value), label));
    if ui.is_rect_visible(rect) {
        let (lo, hi) = (*range.start(), *range.end());
        let t = if hi > lo {
            ((value - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = rect.left() + THUMB + t * (rect.width() - 2.0 * THUMB);
        let (top, bottom) = (rect.center().y - 4.0, rect.center().y + 4.0);
        let p = ui.painter();
        p.rect_filled(
            Rect::from_min_max(Pos2::new(rect.left(), top), Pos2::new(cx - CLEAR, bottom)),
            CornerRadius {
                nw: 4,
                sw: 4,
                ne: 0,
                se: 0,
            },
            DEAD_RED,
        );
        p.rect_filled(
            Rect::from_min_max(Pos2::new(cx + CLEAR, top), Pos2::new(rect.right(), bottom)),
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: 4,
                se: 4,
            },
            DEAD_TRACK,
        );
        p.circle_filled(Pos2::new(cx, rect.center().y), THUMB, DEAD_RED);
    }
    resp
}

/// What a picker entry shows: the label, else `Device <n>` (1-based among the devices).
pub fn device_label(d: &DeviceInfo, n: usize) -> String {
    if d.label.is_empty() {
        format!("Device {}", n + 1)
    } else {
        d.label.clone()
    }
}

/// A device select. `with_default` adds `System default` (`""`) first (the audio panel); the
/// Mumble panel has none and an empty `chosen` selects the system's default device. An empty list
/// is one disabled `—`. Returns the newly chosen id.
pub fn device_picker(
    ui: &mut Ui,
    name: &str,
    devices: &[DeviceInfo],
    chosen: &str,
    with_default: bool,
    m: RowMetrics,
) -> Option<String> {
    let mut picked = None;
    let look = SelectLook::FORM;
    let ((), _) = form_row(ui, name, look.height, m, |ui, at| {
        let id = ("pa-voice-ui/pick", name.to_owned());
        if devices.is_empty() {
            ui.add_enabled_ui(false, |ui| {
                let r = pa_kit::select(ui, id, "—", at.width(), look, |_| {});
                ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
            });
            return;
        }
        let selected_text = selected_label(devices, chosen, with_default);
        let r = pa_kit::select(ui, id, &selected_text, at.width(), look, |ui| {
            if with_default
                && pa_kit::select_item(
                    ui,
                    selected_index(devices, chosen, true).is_none(),
                    "System default",
                )
            {
                picked = Some(String::new());
            }
            let sel = selected_index(devices, chosen, with_default);
            for (i, d) in devices.iter().enumerate() {
                if pa_kit::select_item(ui, sel == Some(i), &device_label(d, i)) {
                    picked = Some(d.id.clone());
                }
            }
        });
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
    });
    picked.filter(|p| p != chosen)
}

/// Which device the chosen id selects. With a default entry a missing id selects `System default`
/// (`None`); without one, `""` or a missing id selects the system default device, else the first.
fn selected_index(devices: &[DeviceInfo], chosen: &str, with_default: bool) -> Option<usize> {
    if let Some(i) = devices
        .iter()
        .position(|d| !chosen.is_empty() && d.id == chosen)
    {
        return Some(i);
    }
    if with_default {
        return None;
    }
    Some(devices.iter().position(|d| d.is_default).unwrap_or(0))
}

fn selected_label(devices: &[DeviceInfo], chosen: &str, with_default: bool) -> String {
    match selected_index(devices, chosen, with_default) {
        Some(i) => device_label(&devices[i], i),
        None => "System default".to_owned(),
    }
}

/// JavaScript's `Number.prototype.toFixed` (exact decimal expansion, ties go up).
pub fn to_fixed(x: f64, digits: usize) -> String {
    let neg = x < 0.0;
    let exact = format!("{:.60}", x.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut digs: Vec<u8> = int
        .bytes()
        .chain(frac.bytes().take(digits))
        .map(|b| b - b'0')
        .collect();
    let next = frac.as_bytes().get(digits).map_or(0, |b| b - b'0');
    if next >= 5 {
        let mut i = digs.len();
        loop {
            if i == 0 {
                digs.insert(0, 1);
                break;
            }
            i -= 1;
            if digs[i] == 9 {
                digs[i] = 0;
            } else {
                digs[i] += 1;
                break;
            }
        }
    }
    let split = digs.len() - digits;
    let mut s: String = digs[..split].iter().map(|d| (d + b'0') as char).collect();
    if digits > 0 {
        s.push('.');
        s.extend(digs[split..].iter().map(|d| (d + b'0') as char));
    }
    if neg && s.bytes().any(|b| b != b'0' && b != b'.') {
        s.insert(0, '-');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_is_javascripts() {
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(1.15, 1), "1.1", "1.15 is 1.149999...");
        assert_eq!(to_fixed(10.5, 0), "11");
        assert_eq!(to_fixed(4.0, 1), "4.0");
        assert_eq!(to_fixed(0.05, 1), "0.1");
        assert_eq!(to_fixed(20.0, 0), "20");
        assert_eq!(to_fixed(9.95, 1), "9.9", "9.95 is 9.949999...");
        assert_eq!(to_fixed(99.5, 0), "100");
    }

    fn dev(id: &str, label: &str, default: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            label: label.into(),
            is_default: default,
        }
    }

    #[test]
    fn mumble_59_chosen_id_selects_even_when_unplugged() {
        let d = vec![dev("a", "Alpha", false), dev("b", "", true)];
        assert_eq!(selected_label(&d, "a", false), "Alpha");
        assert_eq!(
            selected_label(&d, "", false),
            "Device 2",
            "system default device, numbered"
        );
        assert_eq!(selected_label(&d, "gone", false), "Device 2");
        assert_eq!(selected_label(&d, "gone", true), "System default");
        assert_eq!(selected_label(&d, "b", true), "Device 2");
    }
}
