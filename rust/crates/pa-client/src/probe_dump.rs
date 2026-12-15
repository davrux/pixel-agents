//! The probe steps that need to see what egui drew, or to drive it like a pointer would
//! (`scripts/rust-ui-compare.sh` is their user; native only, and only while `PIXEL_RS_PROBE` is set).
//!
//! The script (`probe.rs`) turns each of these steps into a [`Request`] on one queue, and the system
//! here works the queue in `PostUpdate` between egui's `EndPass` and `ProcessOutput`: that is the one
//! place where the frame's shapes exist as shapes (afterwards they are tessellated triangles) and
//! where the frame the screenshot will show is the frame that was read. Rules of the queue:
//!
//! - an INPUT request (move, press, release, key, wheel, text) takes one frame, so a click is three
//!   frames (move, press, release) and egui sees hover before the press, as it does from a mouse;
//! - a READ request (`dump`, `shot`) takes no frame of its own: consecutive reads run in the same
//!   frame, which is what makes a dump and a screenshot of one step describe the same picture;
//! - `click <text>` and `hoverui <text>` look the label up in the shapes of THIS frame (text shapes
//!   that are not clipped away, topmost first) and wait up to [`FIND_SECS`] for it to appear, then
//!   print `PROBE_FAIL` and move on.
//!
//! Nothing runs, and nothing allocates, unless the queue holds a request.

use std::path::PathBuf;

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy_egui::egui::{self, Shape};
use bevy_egui::input::EguiInputEvent;
use bevy_egui::{EguiContext, EguiFullOutput, EguiPostUpdateSet, PrimaryEguiContext};

/// How long `click <text>` waits for its label to be on screen.
const FIND_SECS: f32 = 3.0;

pub struct ProbeDumpPlugin;

impl Plugin for ProbeDumpPlugin {
    fn build(&self, app: &mut App) {
        pa_client_core::emoji::ALT_TEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        app.init_resource::<Requests>().add_systems(
            PostUpdate,
            work
                .after(EguiPostUpdateSet::EndPass)
                .before(EguiPostUpdateSet::ProcessOutput),
        );
    }
}

#[derive(Debug, Clone)]
pub enum Request {
    /// Write what egui drew this frame (texts, rects, images, areas) as JSON.
    Dump(PathBuf),
    /// Save the window as a PNG.
    Shot(PathBuf),
    /// Move the egui pointer to a label (`text` or `text#N`, N-th from the top, 1-based) or a point.
    HoverText(String),
    /// Move, press and release on a label or a point (three frames).
    Click(String),
    Key(String),
    /// Wheel at the current pointer position, in points (positive = content moves up).
    Wheel(f32),
    Text(String),
    /// Prints a marker line, so the log says which shot a failure belongs to.
    Mark(String),
    // Internal follow-ups of a click.
    Press(egui::Pos2),
    Release(egui::Pos2),
}

#[derive(Resource, Default)]
pub struct Requests {
    queue: std::collections::VecDeque<Request>,
    /// When the front request started waiting for its label.
    waiting_since: Option<f32>,
    /// The pointer, where the last request left it.
    pointer: egui::Pos2,
}

impl Requests {
    pub fn push(&mut self, r: Request) {
        self.queue.push_back(r);
    }
}

/// "x,y" in points, or None for a label.
fn point(arg: &str) -> Option<egui::Pos2> {
    let a = arg.strip_prefix('@')?;
    let (x, y) = a.split_once(',')?;
    Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
}

struct Text {
    text: String,
    rect: egui::Rect,
    size: f32,
    color: egui::Color32,
    clip: egui::Rect,
}

#[derive(Default)]
struct Seen {
    texts: Vec<Text>,
    rects: Vec<serde_json::Value>,
    images: Vec<serde_json::Value>,
}

fn walk(shape: &Shape, clip: egui::Rect, seen: &mut Seen) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, seen)),
        Shape::Text(t) => {
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            let sec = t.galley.job.sections.first();
            let size = sec.map(|s| s.format.font_id.size).unwrap_or(0.0);
            let color = t
                .override_text_color
                .or_else(|| sec.map(|s| s.format.color))
                .unwrap_or(t.fallback_color);
            let text = t.galley.job.text.clone();
            if !text.trim().is_empty() {
                seen.texts.push(Text { text, rect, size, color, clip });
            }
        }
        Shape::Rect(r) => {
            if r.fill.a() > 0 || r.stroke.width > 0.0 {
                seen.rects.push(serde_json::json!({
                    "rect": rect_json(r.rect),
                    "clip": rect_json(clip),
                    "fill": hex(r.fill),
                    "stroke": r.stroke.width,
                    "stroke_color": hex(r.stroke.color),
                    "radius": format!("{:?}", r.corner_radius),
                }));
            }
        }
        Shape::Mesh(m) => {
            let b = m.calc_bounds();
            if b.is_positive() {
                seen.images.push(serde_json::json!({
                    "rect": rect_json(b),
                    "clip": rect_json(clip),
                    "texture": format!("{:?}", m.texture_id),
                    "vertices": m.vertices.len(),
                }));
            }
        }
        Shape::Circle(c) => {
            seen.rects.push(serde_json::json!({
                "circle": [c.center.x, c.center.y, c.radius],
                "clip": rect_json(clip),
                "fill": hex(c.fill),
                "stroke": c.stroke.width,
            }));
        }
        _ => {}
    }
}

fn rect_json(r: egui::Rect) -> [f32; 4] {
    [r.min.x, r.min.y, r.width(), r.height()]
}

fn hex(c: egui::Color32) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.r(), c.g(), c.b(), c.a())
}

/// The nth (1-based, from the top) visible text equal to `label`.
fn find(seen: &Seen, label: &str) -> Option<egui::Pos2> {
    let (text, nth) = match label.rsplit_once('#') {
        Some((t, n)) if n.parse::<usize>().is_ok() => (t, n.parse::<usize>().unwrap_or(1)),
        _ => (label, 1),
    };
    // The label as written, else as the last word(s) of a text ("⚙ Settings": the Rust client puts
    // the icon glyph in front of the words the original shows beside a picture).
    let visible = |t: &&Text| t.rect.intersects(t.clip) && t.clip.is_positive();
    let pick = |matches: &dyn Fn(&str) -> bool| {
        seen.texts
            .iter()
            .rev()
            .filter(visible)
            .filter(|t| matches(t.text.trim()))
            .nth(nth.saturating_sub(1))
            .map(|t| t.rect.intersect(t.clip).center())
    };
    pick(&|s| s == text)
        .or_else(|| pick(&|s| s.ends_with(text) && s.len() > text.len()))
        // Last, anywhere in the text ("Transfer owner" finds "🔁 Transfer owner…").
        .or_else(|| pick(&|s| s.contains(text)))
}

#[allow(clippy::too_many_arguments)]
fn work(
    mut req: ResMut<Requests>,
    time: Res<Time<Real>>,
    mut ctxs: Query<(Entity, &mut EguiContext, &EguiFullOutput), With<PrimaryEguiContext>>,
    mut out: MessageWriter<EguiInputEvent>,
    mut commands: Commands,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    egui_out: Query<&bevy_egui::EguiOutput>,
    camera: Option<Res<pa_world_render::camera::WorldCamera>>,
    panels: Res<pa_client_core::Panels>,
) {
    if req.queue.is_empty() {
        return;
    }
    let Ok((entity, mut ctx, full)) = ctxs.single_mut() else { return };
    let ctx = ctx.get_mut();
    let Some(full) = full.0.as_ref() else { return };
    let mut seen = Seen::default();
    for cs in &full.shapes {
        walk(&cs.shape, cs.clip_rect, &mut seen);
    }
    let now = time.elapsed_secs();
    let mut emit = |event: egui::Event| {
        out.write(EguiInputEvent { context: entity, event });
    };
    // Reads run in one go; the first input request ends this frame's work.
    while let Some(front) = req.queue.front().cloned() {
        match &front {
            Request::Mark(name) => println!("PROBE_MARK {name}"),
            Request::Shot(path) => {
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
            }
            Request::Dump(path) => {
                let areas: Vec<serde_json::Value> = ctx.memory(|m| {
                    m.areas()
                        .visible_layer_ids()
                        .into_iter()
                        .filter_map(|l| {
                            m.area_rect(l.id).map(|r| {
                                serde_json::json!({
                                    "id": format!("{:?}", l.id),
                                    "order": format!("{:?}", l.order),
                                    "rect": rect_json(r),
                                })
                            })
                        })
                        .collect()
                });
                let texts: Vec<serde_json::Value> = seen
                    .texts
                    .iter()
                    .map(|t| {
                        serde_json::json!({
                            "text": t.text,
                            "rect": rect_json(t.rect),
                            "clip": rect_json(t.clip),
                            "size": t.size,
                            "color": hex(t.color),
                        })
                    })
                    .collect();
                let win = windows.single().ok();
                let doc = serde_json::json!({
                    "ppp": ctx.pixels_per_point(),
                    "window": win.map(|w| [w.width(), w.height()]),
                    "scale_factor": win.map(|w| w.scale_factor()),
                    "screen": rect_json(ctx.content_rect()),
                    "areas": areas,
                    "texts": texts,
                    "rects": seen.rects,
                    "images": seen.images,
                    "panels": panels.open_ids(),
                    // The cursor the pass before asked the window for: a screenshot does not show
                    // one, and "is the hand on this button" is a question of its own.
                    "cursor": egui_out.iter().next().map(|o| format!("{:?}", o.platform_output.cursor_icon)),
                    "camera": camera.as_ref().map(|c| format!("{:?}", **c)),
                });
                if let Err(e) = std::fs::write(path, serde_json::to_vec(&doc).unwrap_or_default()) {
                    println!("PROBE_FAIL dump {}: {e}", path.display());
                }
            }
            Request::HoverText(label) | Request::Click(label) => {
                let hover_only = matches!(front, Request::HoverText(_));
                let at = point(label).or_else(|| find(&seen, label));
                let Some(at) = at else {
                    let since = *req.waiting_since.get_or_insert(now);
                    if now - since > FIND_SECS {
                        println!("PROBE_FAIL click {label}: no such text on screen");
                        req.waiting_since = None;
                        req.queue.pop_front();
                        continue;
                    }
                    // The label may need a frame or two to appear: keep it at the front.
                    ctx.request_repaint();
                    return;
                };
                req.waiting_since = None;
                req.pointer = at;
                emit(egui::Event::PointerMoved(at));
                req.queue.pop_front();
                if !hover_only {
                    req.queue.push_front(Request::Release(at));
                    req.queue.push_front(Request::Press(at));
                }
                ctx.request_repaint();
                return;
            }
            Request::Press(at) | Request::Release(at) => {
                emit(egui::Event::PointerButton {
                    pos: *at,
                    button: egui::PointerButton::Primary,
                    pressed: matches!(front, Request::Press(_)),
                    modifiers: egui::Modifiers::NONE,
                });
                req.queue.pop_front();
                ctx.request_repaint();
                return;
            }
            Request::Key(name) => {
                // `ctrl+End`, `shift+Home`: modifier prefixes (`command` is ctrl on Linux).
                let (mods, base) = {
                    let mut m = egui::Modifiers::NONE;
                    let mut rest = name.as_str();
                    while let Some((head, tail)) = rest.split_once('+') {
                        match head.to_ascii_lowercase().as_str() {
                            "ctrl" => {
                                m.ctrl = true;
                                m.command = true;
                            }
                            "shift" => m.shift = true,
                            "alt" => m.alt = true,
                            _ => break,
                        }
                        rest = tail;
                    }
                    (m, rest)
                };
                if let Some(key) = egui::Key::from_name(base) {
                    for pressed in [true, false] {
                        emit(egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: false,
                            modifiers: mods,
                        });
                    }
                } else {
                    println!("PROBE_FAIL key {name}: unknown key");
                }
                req.queue.pop_front();
                ctx.request_repaint();
                return;
            }
            Request::Wheel(dy) => {
                let dy = *dy;
                emit(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -dy),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                });
                req.queue.pop_front();
                ctx.request_repaint();
                return;
            }
            Request::Text(s) => {
                // A literal `\n` in the step is the Enter key (a multi-line field wants the key,
                // not a text event holding a line break).
                for (i, part) in s.split("\\n").enumerate() {
                    if i > 0 {
                        for pressed in [true, false] {
                            emit(egui::Event::Key {
                                key: egui::Key::Enter,
                                physical_key: Some(egui::Key::Enter),
                                pressed,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            });
                        }
                    }
                    if !part.is_empty() {
                        emit(egui::Event::Text(part.to_owned()));
                    }
                }
                req.queue.pop_front();
                ctx.request_repaint();
                return;
            }
        }
        req.queue.pop_front();
    }
}
