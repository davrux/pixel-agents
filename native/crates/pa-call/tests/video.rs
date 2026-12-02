//! CONFERENCE-51 on screen: a published `VideoSlot` frame is uploaded the way pa-app does (a
//! managed texture re-uploaded when the slot's `seq` moved) and drawn by `CallWindow` and
//! `MiniPopup`. Two layers: the shapes egui is handed (UV rectangles: cover, mirror, contain) and
//! real pixels read back from a wgpu render.

use std::collections::HashMap;

use egui::{
    ColorImage, Context, Pos2, RawInput, Rect, TextureHandle, TextureOptions, Vec2, epaint::Shape,
    vec2,
};
use pa_call::{CallController, CallView, CallWindow, MiniPopup, MiniView, contain_rect, cover_uv};
use pa_conference::{CallEvent, Participant, Tile as CTile, VideoSlot};
use pa_kit::testing::context;
use pa_wire::{ServerMsg, Tile};
use serde_json::json;

fn part(id: &str, local: bool) -> Participant {
    Participant {
        identity: id.into(),
        name: if local {
            "You".into()
        } else {
            id.to_uppercase()
        },
        speaking: false,
        mic_muted: false,
        camera: true,
        screen: false,
        is_local: local,
        volume: 0.5,
        muted_locally: false,
    }
}

fn ctile(key: &str, id: &str, local: bool, screen: bool, slot: &VideoSlot) -> CTile {
    CTile {
        key: key.into(),
        identity: id.into(),
        screen,
        local,
        slot: slot.clone(),
    }
}

/// A call with the given tiles; `me` is local.
fn call(tiles: Vec<CTile>, parts: Vec<Participant>, area: bool) -> CallController {
    let mut c = CallController::new();
    if area {
        c.on_server_msg(
            &ServerMsg::MeetingRoomMembers(
                json!({"source":"tile","col":3,"row":4,"members":[{"id":1,"name":"a","col":3,"row":4}]}),
            ),
            1,
        );
        c.on_server_msg(
            &ServerMsg::MeetingRoomToken(
                json!({"source":"tile","col":3,"row":4,"url":"u","token":"t"}),
            ),
            1,
        );
    } else {
        c.confirm_join(Tile { col: 3, row: 4 }, "War room");
        c.on_server_msg(
            &ServerMsg::MeetingRoomMembers(
                json!({"source":"furniture","col":3,"row":4,"video":true,"members":[{"id":1,"name":"a"}]}),
            ),
            1,
        );
        c.on_server_msg(
            &ServerMsg::MeetingRoomToken(
                json!({"source":"furniture","col":3,"row":4,"url":"u","token":"t","video":true}),
            ),
            1,
        );
    }
    c.on_call_event(&CallEvent::State(pa_conference::decide::CallState {
        connected: true,
        mic_on: true,
        cam_on: true,
        ..Default::default()
    }));
    c.on_call_event(&CallEvent::Participants(parts));
    c.on_call_event(&CallEvent::Tiles(tiles));
    c
}

/// What pa-app's `VideoSlot` upload does: one texture per tile key, re-uploaded when `seq` moved.
#[derive(Default)]
struct Uploader {
    tex: HashMap<String, (TextureHandle, u64, Vec2)>,
}

impl Uploader {
    fn upload(&mut self, ctx: &Context, key: &str, slot: &VideoSlot) {
        let Some(f) = slot.latest_arc() else { return };
        if self.tex.get(key).is_some_and(|(_, seq, _)| *seq == f.seq) {
            return;
        }
        let img =
            ColorImage::from_rgba_unmultiplied([f.width as usize, f.height as usize], &f.pixels);
        let size = vec2(f.width as f32, f.height as f32);
        match self.tex.get_mut(key) {
            Some((h, seq, sz)) => {
                h.set(img, TextureOptions::NEAREST);
                *seq = f.seq;
                *sz = size;
            }
            None => {
                let h = ctx.load_texture(format!("video/{key}"), img, TextureOptions::NEAREST);
                self.tex.insert(key.into(), (h, f.seq, size));
            }
        }
    }

    fn lookup(&self, key: &str) -> Option<(egui::TextureId, Vec2)> {
        self.tex.get(key).map(|(h, _, s)| (h.id(), *s))
    }
}

fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    (0..w * h).flat_map(|_| rgba).collect()
}

/// Left half red, right half blue: a mirror flips which colour is where.
fn halves(w: u32, h: u32) -> Vec<u8> {
    (0..h)
        .flat_map(|_| {
            (0..w).flat_map(move |x| {
                if x < w / 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                }
            })
        })
        .collect()
}

/// One egui pass over `f`.
fn pass(ctx: &Context, input: RawInput, mut f: impl FnMut(&Context)) -> egui::FullOutput {
    ctx.begin_pass(input);
    f(ctx);
    ctx.end_pass()
}

/// Applies (drops) the texture deltas still pending, which egui insists on at drop.
fn drain(ctx: &Context) {
    pass(ctx, RawInput::default(), |_| {})
        .textures_delta
        .clear();
}

/// Every textured mesh of one frame: (texture, rect on screen, [(pos, uv)]).
type Mesh = (egui::TextureId, Rect, Vec<(Pos2, Pos2)>);

fn run_meshes(ctx: &Context, input: RawInput, f: impl FnMut(&Context)) -> Vec<Mesh> {
    fn walk(s: &Shape, v: &mut Vec<Mesh>) {
        match s {
            Shape::Vec(l) => l.iter().for_each(|s| walk(s, v)),
            Shape::Mesh(m) if !m.vertices.is_empty() => {
                let pts: Vec<(Pos2, Pos2)> = m.vertices.iter().map(|x| (x.pos, x.uv)).collect();
                let r = Rect::from_points(&pts.iter().map(|p| p.0).collect::<Vec<_>>());
                v.push((m.texture_id, r, pts));
            }
            _ => {}
        }
    }
    let mut out = pass(ctx, input, f);
    out.textures_delta.clear();
    let mut v = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut v);
    }
    v
}

/// The uv at the top-left and at the bottom-right corner of a mesh.
fn corners(m: &Mesh) -> (Pos2, Pos2) {
    let pts = &m.2;
    let min = pts
        .iter()
        .map(|p| p.0)
        .fold(Pos2::new(f32::MAX, f32::MAX), |a, b| a.min(b));
    let max = pts
        .iter()
        .map(|p| p.0)
        .fold(Pos2::new(f32::MIN, f32::MIN), |a, b| a.max(b));
    let lt = pts.iter().find(|p| (p.0 - min).length() < 0.01).unwrap().1;
    let rb = pts.iter().find(|p| (p.0 - max).length() < 0.01).unwrap().1;
    (lt, rb)
}

fn approx(a: Pos2, b: Pos2) {
    assert!((a - b).length() < 1e-4, "{a:?} != {b:?}");
}

fn screen_input(w: f32, h: f32) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
        ..Default::default()
    }
}

#[test]
fn window_tiles_use_cover_mirror_and_contain_uvs() {
    let ctx = context();
    let me = VideoSlot::default();
    let bob = VideoSlot::default();
    let share = VideoSlot::default();
    me.publish(64, 32, halves(64, 32));
    bob.publish(32, 64, halves(32, 64));
    share.publish(160, 90, solid(160, 90, [0, 255, 0, 255]));
    let mut up = Uploader::default();
    for (k, s) in [("p:me", &me), ("p:bob", &bob), ("s:x", &share)] {
        up.upload(&ctx, k, s);
    }
    let id = |k: &str| up.lookup(k).unwrap().0;
    let c = call(
        vec![
            ctile("p:me", "me", true, false, &me),
            ctile("p:bob", "bob", false, false, &bob),
            ctile("s:x", "bob", false, true, &share),
        ],
        vec![part("me", true), part("bob", false)],
        false,
    );
    let mut view = CallView::default();
    let lookup = |k: &str| up.lookup(k);
    let mut meshes = Vec::new();
    for _ in 0..2 {
        meshes = run_meshes(&ctx, screen_input(1280.0, 720.0), |ctx| {
            CallWindow::show(ctx, c.state(), &mut view, &lookup);
        });
    }
    let of = |k: &str| {
        meshes
            .iter()
            .find(|m| m.0 == id(k))
            .unwrap_or_else(|| panic!("no mesh for {k}"))
    };
    // The local camera: cover + mirrored (u runs right to left across the tile).
    let m = of("p:me");
    let (lt, rb) = corners(m);
    let want = cover_uv(vec2(64.0, 32.0), m.1.size(), true);
    approx(lt, want.min.max(Pos2::ZERO).min(want.min));
    assert!(lt.x > rb.x, "the local camera is mirrored: {lt:?} {rb:?}");
    approx(lt, Pos2::new(want.min.x, want.min.y));
    approx(rb, Pos2::new(want.max.x, want.max.y));
    // A remote camera: cover, not mirrored.
    let m = of("p:bob");
    let (lt, rb) = corners(m);
    assert!(lt.x < rb.x, "a remote camera is not mirrored");
    let want = cover_uv(vec2(32.0, 64.0), m.1.size(), false);
    approx(lt, want.min);
    approx(rb, want.max);
    // A screen share: contain (the picture's aspect, whole texture, never mirrored).
    let m = of("s:x");
    let (lt, rb) = corners(m);
    approx(lt, Pos2::ZERO);
    approx(rb, Pos2::new(1.0, 1.0));
    assert!(
        (m.1.width() / m.1.height() - 160.0 / 90.0).abs() < 1e-3,
        "{:?}",
        m.1
    );
    let _ = contain_rect(vec2(160.0, 90.0), m.1);
    drain(&ctx);
}

#[test]
fn a_muted_camera_draws_no_video_and_a_new_frame_is_a_new_upload() {
    let ctx = context();
    let me = VideoSlot::default();
    let bob = VideoSlot::default();
    me.publish(64, 32, halves(64, 32));
    bob.publish(64, 32, halves(64, 32));
    let mut up = Uploader::default();
    up.upload(&ctx, "p:me", &me);
    up.upload(&ctx, "p:bob", &bob);
    let mut bob_part = part("bob", false);
    bob_part.camera = false;
    let c = call(
        vec![
            ctile("p:me", "me", true, false, &me),
            ctile("p:bob", "bob", false, false, &bob),
        ],
        vec![part("me", true), bob_part],
        false,
    );
    let mut view = CallView::default();
    let lookup = |k: &str| up.lookup(k);
    let mut meshes = Vec::new();
    for _ in 0..2 {
        meshes = run_meshes(&ctx, screen_input(1280.0, 720.0), |ctx| {
            CallWindow::show(ctx, c.state(), &mut view, &lookup);
        });
    }
    let drawn = |k: &str| {
        let id = up.lookup(k).unwrap().0;
        meshes.iter().any(|m| m.0 == id)
    };
    assert!(drawn("p:me"));
    assert!(
        !drawn("p:bob"),
        "CONFERENCE-52: a muted camera is the placeholder, not the frame"
    );
    // A second frame of the slot is picked up once (seq moved) and not again.
    let seq0 = up.tex["p:me"].1;
    up.upload(&ctx, "p:me", &me);
    assert_eq!(up.tex["p:me"].1, seq0, "no new upload for an unchanged seq");
    me.publish(32, 32, solid(32, 32, [1, 2, 3, 255]));
    up.upload(&ctx, "p:me", &me);
    assert!(up.tex["p:me"].1 > seq0);
    assert_eq!(up.tex["p:me"].2, vec2(32.0, 32.0));
    drain(&ctx);
}

#[test]
fn mini_popup_draws_the_local_tile_mirrored_with_cover() {
    let ctx = context();
    let me = VideoSlot::default();
    me.publish(64, 32, halves(64, 32));
    let mut up = Uploader::default();
    up.upload(&ctx, "p:me", &me);
    let c = call(
        vec![ctile("p:me", "me", true, false, &me)],
        vec![part("me", true)],
        true,
    );
    let mut view = MiniView::default();
    let lookup = |k: &str| up.lookup(k);
    let mut meshes = Vec::new();
    for _ in 0..2 {
        meshes = run_meshes(&ctx, screen_input(1280.0, 720.0), |ctx| {
            MiniPopup::show(ctx, c.state(), &mut view, &lookup);
        });
    }
    let m = meshes
        .iter()
        .find(|m| m.0 == up.lookup("p:me").unwrap().0)
        .expect("tile drawn");
    let (lt, rb) = corners(m);
    assert!(lt.x > rb.x);
    let want = cover_uv(vec2(64.0, 32.0), m.1.size(), true);
    approx(lt, want.min);
    approx(rb, want.max);
    drain(&ctx);
}

/// Real pixels: the frame goes through egui-wgpu and the read-back shows the picture where the UVs
/// say. Needs a GPU adapter (offscreen); see the note in the test below.
#[test]
fn pixels_of_a_mirrored_local_tile_and_a_contained_screen() {
    let me = VideoSlot::default();
    let share = VideoSlot::default();
    me.publish(64, 32, halves(64, 32));
    share.publish(160, 90, solid(160, 90, [0, 255, 0, 255]));
    struct S {
        c: CallController,
        v: CallView,
        up: Uploader,
    }
    let c = call(
        vec![
            ctile("p:me", "me", true, false, &me),
            ctile("s:x", "bob", false, true, &share),
        ],
        vec![part("me", true), part("bob", false)],
        false,
    );
    let (me2, share2) = (me.clone(), share.clone());
    let mut h = pa_kit::testing::builder::<S>((1280.0, 720.0))
        .wgpu()
        .build_ui_state(
            move |ui, s| {
                s.up.upload(ui.ctx(), "p:me", &me2);
                s.up.upload(ui.ctx(), "s:x", &share2);
                let up = &s.up;
                CallWindow::show(ui.ctx(), s.c.state(), &mut s.v, &|k| up.lookup(k));
            },
            S {
                c,
                v: CallView::default(),
                up: Uploader::default(),
            },
        );
    h.run();
    h.run();
    let img = h.render().expect("wgpu render (needs a GPU adapter)");
    let (w, hh) = (img.width() as usize, img.height() as usize);
    assert_eq!((w, hh), (1280, 720));
    let px = |x: usize, y: usize| {
        let p = img.get_pixel(x as u32, y as u32);
        [p[0], p[1], p[2]]
    };
    // House tokens on screen (UI-69): the control bar and the head are SURFACE #1c1a19 (`#pa-conf` and its bar and head).
    assert_eq!(px(8, 712), [0x1c, 0x1a, 0x19], "bar fill");
    assert_eq!(px(1270, 40), [0x1c, 0x1a, 0x19], "head fill");
    // The share is the focus: a green rectangle somewhere in the stage.
    let green = (0..hh)
        .step_by(4)
        .flat_map(|y| (0..w).step_by(4).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = px(x, y);
            p[1] > 200 && p[0] < 40 && p[2] < 40
        })
        .count();
    assert!(
        green > 500,
        "the contained screen share is on screen as green pixels ({green})"
    );
    // The local tile shows red and blue; mirrored, blue is on the LEFT.
    let mut red_x = Vec::new();
    let mut blue_x = Vec::new();
    for y in (0..hh).step_by(2) {
        for x in (0..w).step_by(2) {
            let p = px(x, y);
            if p[0] > 200 && p[1] < 40 && p[2] < 40 {
                red_x.push(x)
            }
            if p[2] > 200 && p[0] < 40 && p[1] < 40 {
                blue_x.push(x)
            }
        }
    }
    assert!(
        !red_x.is_empty() && !blue_x.is_empty(),
        "both halves of the local frame are visible"
    );
    let mean = |v: &[usize]| v.iter().sum::<usize>() as f32 / v.len() as f32;
    assert!(
        mean(&blue_x) < mean(&red_x),
        "mirrored: blue (right half of the source) is drawn left of red"
    );
}
