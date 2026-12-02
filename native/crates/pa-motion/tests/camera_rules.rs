//! scene.md 3.10 and render.md 3.2 as table tests: the wheel, the follow camera, the drag detach and
//! its re-attach rule, the driving camera, first-layout framing. The recorded TypeScript traces in
//! `loop_traces.rs` cover the same rules against the original; these are the readable statement.
//! Features: RENDER-02..06, RENDER-50, SCENE-18, 26, 41, 42, 43.
#![allow(missing_docs)]

use pa_motion::Camera;
use pa_motion::camera::{CLEAR_COLOR, DEFAULT_ZOOM, DriveInput, FrameInput, MAX_ZOOM, min_zoom};

const W: f64 = 1400.0;
const H: f64 = 813.0;

fn big_map() -> Camera {
    let mut c = Camera::new(W, H);
    c.on_layout(100.0 * 16.0, 100.0 * 16.0, false);
    c
}

fn walk(player: (f64, f64)) -> FrameInput {
    FrameInput {
        dt_s: 1.0 / 60.0,
        kart: None,
        player: Some(player),
        player_id: Some(1),
        follow_enabled: true,
    }
}

#[test]
fn scene_18_first_layout_frames_the_map_and_the_clear_colour_is_171514() {
    let c = big_map();
    assert_eq!((c.base_zoom, c.zoom), (DEFAULT_ZOOM, 1.5));
    let (mx, my) = c.mid_point();
    assert!((mx - 800.0).abs() < 1e-9 && (my - 800.0).abs() < 1e-9);
    assert_eq!(CLEAR_COLOR, [0x17, 0x15, 0x14]);
    // before any layout: Phaser's default camera, no bounds, minZoom 1
    let d = Camera::new(W, H);
    assert_eq!(
        (d.zoom, d.scroll_x, d.scroll_y, d.bounds, d.min_zoom()),
        (1.0, 0.0, 0.0, None, 1.0)
    );
}

#[test]
fn render_03_zoom_floor_ceiling_and_nothing_happens_at_the_limits() {
    let mut c = big_map();
    let floor = min_zoom(1600.0, 1600.0, W, H);
    assert!((floor - H / 1600.0).abs() < 1e-12);
    for _ in 0..80 {
        c.wheel((300.0, 300.0), 0.0, 1.0, false);
    }
    assert_eq!(c.zoom, floor, "the floor is minZoom()");
    let at_floor = c;
    assert!(
        !c.wheel((900.0, 100.0), 0.0, 1.0, false),
        "no change at the floor"
    );
    assert_eq!(c, at_floor, "and no scroll shift either");
    for _ in 0..120 {
        c.wheel((300.0, 300.0), 0.0, -1.0, false);
    }
    assert_eq!(c.zoom, MAX_ZOOM);
    let at_ceiling = c;
    assert!(!c.wheel((900.0, 100.0), 0.0, -1.0, false));
    assert_eq!(c, at_ceiling);
}

#[test]
fn render_03_one_step_per_event_whatever_its_magnitude() {
    let mut a = big_map();
    let mut b = big_map();
    a.wheel((10.0, 10.0), 0.0, -1.0, false);
    b.wheel((10.0, 10.0), 0.0, -480.0, false);
    assert_eq!(a, b);
    assert!((a.base_zoom - 1.5 * 1.1).abs() < 1e-12);
}

#[test]
fn render_03_the_wheel_keeps_the_world_point_under_the_pointer() {
    let mut c = big_map();
    c.center_on(800.0, 800.0);
    let p = (1100.0, 250.0);
    let before = c.screen_to_world(p.0, p.1);
    assert!(c.wheel(p, 0.0, -1.0, false));
    c.pre_render();
    let after = c.screen_to_world(p.0, p.1);
    assert!(
        (before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6,
        "{before:?} {after:?}"
    );
}

#[test]
fn render_05_follow_undoes_the_pointer_anchored_zoom() {
    let mut c = big_map();
    c.update(&walk((800.0, 800.0)));
    c.wheel((100.0, 100.0), 0.0, -1.0, false);
    // the wheel moved the scroll towards the pointer ...
    let anchored = c.scroll_x;
    c.update(&walk((800.0, 800.0)));
    // ... and the next frame's re-centre put it back on the player: a zoom about the player
    let (mx, my) = c.mid_point();
    assert!(
        (mx - 800.0).abs() < 1e-9 && (my - 800.0).abs() < 1e-9,
        "{mx} {my}"
    );
    assert_ne!(anchored, c.scroll_x);
    assert!(c.follow.is_some());
}

#[test]
fn scene_42_drag_detaches_and_the_players_own_movement_reattaches() {
    let mut c = big_map();
    c.update(&walk((800.0, 800.0)));
    c.drag_by(-150.0, -90.0);
    c.detach(Some((800.0, 800.0)));
    let panned = c.scroll_x;
    // an unmoved player, or one that moved exactly 0.5 px, does not re-attach
    c.update(&walk((800.0, 800.0)));
    c.update(&walk((800.5, 800.0)));
    assert!(c.detached && c.follow.is_none());
    assert_eq!(c.scroll_x, panned, "the pan stays");
    // more than 0.5 px on either axis does
    c.update(&walk((800.0, 800.51)));
    assert!(!c.detached && c.follow.is_some() && c.detach_at.is_none());
    assert_ne!(c.scroll_x, panned);
    // a second detach call while detached keeps the first position
    c.detach(Some((1.0, 1.0)));
    c.detach(Some((2.0, 2.0)));
    assert_eq!(c.detach_at, Some((1.0, 1.0)));
}

#[test]
fn scene_42_a_detach_with_no_known_position_reattaches_at_once() {
    let mut c = big_map();
    c.detach(None);
    c.update(&walk((800.0, 800.0)));
    assert!(!c.detached);
}

#[test]
fn scene_42_a_driver_cannot_pan_away() {
    let mut c = big_map();
    let kart = DriveInput {
        x: 900.0,
        y: 900.0,
        draw_heading: 0.0,
        vx: 320.0,
        vy: 0.0,
    };
    let drive = |c: &mut Camera| {
        c.update(&FrameInput {
            dt_s: 1.0 / 60.0,
            kart: Some(kart),
            player: Some((896.0, 900.0)),
            player_id: Some(1),
            follow_enabled: true,
        })
    };
    drive(&mut c);
    // the drag records the CHARACTER's position; the re-attach test compares against the look-ahead point
    c.drag_by(300.0, 300.0);
    c.detach(Some((896.0, 900.0)));
    drive(&mut c);
    assert!(
        !c.detached,
        "the look-ahead point is 56 px ahead of the character: re-attached on the next frame"
    );
    let (mx, _) = c.mid_point();
    assert!(
        (mx - (900.0 + 3.5 * 16.0)).abs() < 1e-6,
        "centred on the look-ahead point, got {mx}"
    );
}

#[test]
fn render_50_follow_switch_and_missing_target() {
    let mut c = big_map();
    c.update(&walk((800.0, 800.0)));
    let kept = c.scroll_x;
    // switched off: nothing re-centres
    let mut off = walk((1000.0, 1000.0));
    off.follow_enabled = false;
    c.update(&off);
    assert_eq!(c.scroll_x, kept);
    assert!(c.follow.is_none());
    // no known player: the camera stays where it is
    let mut none = walk((1000.0, 1000.0));
    none.player = None;
    c.update(&none);
    assert_eq!(c.scroll_x, kept);
    // turning the setting on clears the detach so the camera re-centres immediately
    c.detach(Some((800.0, 800.0)));
    c.reattach();
    c.update(&walk((1000.0, 1000.0)));
    let (mx, _) = c.mid_point();
    assert!((mx - 1000.0).abs() < 1e-9);
}

#[test]
fn render_06_drive_camera_widens_with_speed_and_eases_back_on_foot() {
    let mut c = big_map();
    let mut kart = DriveInput {
        x: 800.0,
        y: 800.0,
        draw_heading: 0.0,
        vx: 320.0,
        vy: 0.0,
    };
    for _ in 0..600 {
        c.update(&FrameInput {
            dt_s: 1.0 / 60.0,
            kart: Some(kart),
            player: None,
            player_id: Some(1),
            follow_enabled: true,
        });
    }
    assert_eq!(
        c.drive_zoom, 0.75,
        "flat out: the ease snaps to the target within 0.002"
    );
    assert!((c.zoom - 1.5 * 0.75).abs() < 1e-4);
    assert!(c.was_driving);
    kart.vx = 0.0;
    c.update(&FrameInput {
        dt_s: 1.0 / 60.0,
        kart: Some(kart),
        player: None,
        player_id: Some(1),
        follow_enabled: true,
    });
    assert!(
        c.drive_zoom > 0.75 && c.drive_zoom < 1.0,
        "eases, does not jump"
    );
    for _ in 0..600 {
        c.update(&walk((800.0, 800.0)));
    }
    assert_eq!(c.drive_zoom, 1.0);
    assert!((c.zoom - 1.5).abs() < 1e-4);
    assert!(!c.was_driving);
}

#[test]
fn render_04_bounds_pin_a_map_smaller_than_the_view_and_free_a_driver() {
    let mut c = Camera::new(W, H);
    c.on_layout(20.0 * 16.0, 11.0 * 16.0, false);
    c.pre_render();
    // the view is wider than the map: the bounds are view-sized and centred, so the map is centred
    let (mx, my) = c.mid_point();
    assert!(
        (mx - 160.0).abs() < 1e-9 && (my - 88.0).abs() < 1e-9,
        "{mx} {my}"
    );
    c.drag_by(500.0, 500.0);
    c.pre_render();
    let (mx2, my2) = c.mid_point();
    assert!(
        (mx2 - 160.0).abs() < 1e-9 && (my2 - 88.0).abs() < 1e-9,
        "pinned"
    );
    // driving keeps the half-screen margin so the camera can lead the car past the edge
    c.apply_bounds(true);
    c.drag_by(-200.0, 0.0);
    c.pre_render();
    assert_ne!(c.mid_point().0, 160.0);
}
