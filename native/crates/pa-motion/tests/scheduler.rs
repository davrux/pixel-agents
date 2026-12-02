//! Scheduler properties (PLAN acceptance 3): a still world returns `None`; one typing agent yields
//! deadlines exactly at its 300 ms frame boundaries; a walker yields display-rate deadlines only
//! while its quantised screen position changes; a hidden window returns `None`.
//! Features: RENDER-46, SHAREDLOGIC-37, UI-74, SCENE-62.
#![allow(missing_docs)]

use std::time::{Duration, Instant};

use pa_motion::anim::{CharClock, frame_ms};
use pa_motion::clock::{STEP_MS, VirtualStep};
use pa_motion::frame::{Hooks, Loop};
use pa_motion::interp::{Pawn, ease_k, visibly_converging};
use pa_motion::sched::{FrameScheduler, Inputs, instant_at};
use pa_shared::cadence::Animated;
use pa_shared::enums::CharacterPose;
use pa_shared::pose::pose_playback_length;

/// One seated typing agent and one optional walker, the way a scene would drive them.
struct World {
    clock: CharClock,
    pose: CharacterPose,
    walker: Option<Pawn>,
    syncs: u32,
}

impl World {
    fn typing() -> Self {
        let mut w = Self {
            clock: CharClock::default(),
            pose: CharacterPose::Typing,
            walker: None,
            syncs: 0,
        };
        // the first frame after a pose appears only resets the clock
        w.clock.tick(w.pose, STEP_MS, || 2);
        w
    }
    fn len(&self) -> u32 {
        pose_playback_length(None, self.pose.as_str(), 7)
    }
}

impl Hooks for World {
    fn pre(&mut self, _: &VirtualStep) -> bool {
        frame_ms(Animated::Character(self.pose)) > 0
            || self.walker.as_ref().is_some_and(Pawn::moving)
    }
    fn sync(&mut self, step: &VirtualStep, _: bool) {
        let len = self.len();
        let pose = self.pose;
        self.clock.tick(pose, step.delta_ms, || len);
        if let Some(w) = self.walker.as_mut() {
            w.step(ease_k(step.delta_ms));
        }
        self.syncs += 1;
    }
}

fn typing_boundary(lp: &Loop, w: &World, origin: Instant) -> Option<Instant> {
    let dur = frame_ms(Animated::Character(w.pose));
    let k = w
        .clock
        .next_boundary_steps(dur, lp.clock.delta_ms, w.len())?;
    lp.clock.due_wall_ms(k).map(|ms| instant_at(origin, ms))
}

#[test]
fn render_46_one_typing_agent_wakes_exactly_at_its_300ms_boundaries() {
    let origin = Instant::now();
    let mut world = World::typing();
    let mut lp = Loop::default();
    // a reference world drawn on EVERY 60 Hz frame, to prove no boundary is early, late or missed
    let mut reference = World::typing();
    let mut ref_lp = Loop::default();
    let mut sched = FrameScheduler::default();

    let t0 = 1_000.0;
    lp.run(t0, &mut world);
    ref_lp.run(t0, &mut reference);
    let mut now_ms = t0;
    let mut wakes = Vec::new();
    for _ in 0..40 {
        let now = instant_at(origin, now_ms);
        let inputs = Inputs {
            next_boundary: typing_boundary(&lp, &world, origin),
            frame_interval: Duration::from_micros(16_667),
            ..Default::default()
        };
        let deadline = sched
            .next_deadline(now, &inputs)
            .expect("a typing agent always has a next frame");
        let at_ms = deadline.duration_since(origin).as_secs_f64() * 1000.0;
        // run the reference through every 60 Hz frame up to just BEFORE the deadline: the picture must not have changed
        let before = reference.clock.frame;
        let mut t = now_ms;
        while t + STEP_MS < at_ms - 1e-6 {
            t += STEP_MS;
            ref_lp.run(t, &mut reference);
            assert_eq!(
                reference.clock.frame, before,
                "the frame changed before the deadline at {t} (deadline {at_ms})"
            );
        }
        // wake exactly at the deadline
        now_ms = at_ms;
        lp.run(now_ms, &mut world);
        ref_lp.run(now_ms, &mut reference);
        assert_ne!(
            world.clock.frame, before,
            "no frame change at the deadline {at_ms}"
        );
        assert_eq!(
            world.clock.frame, reference.clock.frame,
            "the sparse world and the 60 Hz world agree"
        );
        wakes.push(at_ms);
    }
    // spacing: the frame cadence is 300 ms = 18 virtual steps; the 18th step may land a float ulp short,
    // so a boundary is 18 or 19 steps apart, and never anything else
    for pair in wakes.windows(2) {
        let steps = ((pair[1] - pair[0]) / STEP_MS).round();
        assert!(
            steps == 18.0 || steps == 19.0,
            "{} steps between wakes",
            steps
        );
    }
    let span = wakes.last().unwrap() - t0;
    let rate = wakes.len() as f64 / (span / 1000.0);
    assert!(
        (3.0..3.6).contains(&rate),
        "{rate} draws/s per typing agent (design: 3.3)"
    );
    assert_eq!(
        world.syncs as usize,
        wakes.len() * 18 + 1 + world_extra(&wakes),
        "every virtual frame still ran, only the draws were skipped"
    );
}

/// Steps beyond 18 per wake (a boundary that needed a 19th step).
fn world_extra(wakes: &[f64]) -> usize {
    wakes
        .windows(2)
        .filter(|p| ((p[1] - p[0]) / STEP_MS).round() == 19.0)
        .count()
}

#[test]
fn render_46_a_still_world_has_no_deadline() {
    let mut sched = FrameScheduler::default();
    let now = Instant::now();
    assert_eq!(
        sched.next_deadline(
            now,
            &Inputs {
                frame_interval: Duration::from_millis(16),
                ..Default::default()
            }
        ),
        None
    );
    // an idle agent holds no pose cadence: nothing to wake for
    assert_eq!(frame_ms(Animated::Character(CharacterPose::Idle)), 0);
    let w = World {
        clock: CharClock::default(),
        pose: CharacterPose::Idle,
        walker: None,
        syncs: 0,
    };
    let lp = Loop::default();
    assert_eq!(w.clock.next_boundary_steps(0, lp.clock.delta_ms, 1), None);
}

#[test]
fn render_46_a_walker_gets_display_rate_deadlines_only_while_its_picture_changes() {
    for zoom in [1.0, 1.5, 2.0] {
        let origin = Instant::now();
        let mut world = World {
            clock: CharClock::default(),
            pose: CharacterPose::Idle,
            walker: Some(Pawn::at(100.0, 100.0)),
            syncs: 0,
        };
        let mut lp = Loop::default();
        let mut sched = FrameScheduler::default();
        let mut now_ms = 500.0;
        lp.run(now_ms, &mut world);
        world.walker.as_mut().unwrap().step(0.0); // placed
        world.walker.as_mut().unwrap().retarget(220.0, 140.0);
        let scroll = (0.0, 0.0);
        let mut frames = 0;
        loop {
            let w = world.walker.unwrap();
            let interpolating = visibly_converging(&w, scroll, zoom) && lp.idle.syncing();
            let inputs = Inputs {
                interpolating,
                frame_interval: Duration::from_micros(16_667),
                // this test walks the quantised-convergence rule frame by frame at display rate
                interp_interval: Duration::from_micros(16_667),
                ..Default::default()
            };
            let now = instant_at(origin, now_ms);
            match sched.next_deadline(now, &inputs) {
                Some(d) => {
                    assert!(
                        interpolating,
                        "a deadline without a visible change (zoom {zoom})"
                    );
                    let gap = d.duration_since(now);
                    assert_eq!(gap, Duration::from_micros(16_667), "display rate");
                    now_ms += STEP_MS;
                    lp.run(now_ms, &mut world);
                    frames += 1;
                    assert!(frames < 400, "never settles at zoom {zoom}");
                }
                None => {
                    assert!(!interpolating);
                    break;
                }
            }
        }
        let w = world.walker.unwrap();
        // the last drawn picture is the target's picture
        if zoom == 1.0 {
            assert_eq!((w.x.round(), w.y.round()), (220.0, 140.0));
        } else {
            // frozen by the idle gate at most 0.4 px short of the target, like the TypeScript
            assert!((w.x - 220.0).abs() <= 0.4 && (w.y - 140.0).abs() <= 0.4);
        }
        assert!(
            frames > 8,
            "a 120 px walk takes more than a few frames ({frames} at zoom {zoom})"
        );
        lp.settle();
        assert!(!lp.awake());
        assert_eq!(
            sched.next_deadline(instant_at(origin, now_ms), &Inputs::default()),
            None
        );
    }
}

#[test]
fn render_46_a_hidden_window_blocks_whatever_else_is_pending() {
    let origin = Instant::now();
    let mut world = World::typing();
    let mut lp = Loop::default();
    lp.run(0.0, &mut world);
    let mut sched = FrameScheduler::default();
    let inputs = Inputs {
        next_boundary: typing_boundary(&lp, &world, origin),
        interpolating: true,
        egui_repaint: Some(Duration::ZERO),
        hidden: true,
        frame_interval: Duration::from_millis(16),
        ..Default::default()
    };
    assert_eq!(sched.next_deadline(origin, &inputs), None);
    lp.hide();
    assert_eq!(
        lp.run(100.0, &mut world).steps,
        0,
        "the game clock is frozen while hidden"
    );
    let not_hidden = Inputs {
        hidden: false,
        ..inputs
    };
    assert!(sched.next_deadline(origin, &not_hidden).is_some());
}

// ---- render.md 8.2 traces 3 and 4: frames of unequal length ----------------------------------

use pa_motion::sched::{sequence_boundary_ms, sequence_next_change_ms};

/// `tvFrameAt` (pa-media `tv_frame_at`, SHAREDLOGIC-23), restated: frame `f` is shown for
/// `elapsed % total` in `[start_f, end_f)`.
fn tv_frame_at(delays: &[f64], elapsed_ms: f64) -> usize {
    let total: f64 = delays.iter().sum();
    let mut t = elapsed_ms % total;
    let mut f = 0;
    while f < delays.len() - 1 && t >= delays[f] {
        t -= delays[f];
        f += 1;
    }
    f
}

/// Walks the scheduler's own boundaries across `loops` repeats of a sequence and proves, against a
/// sweep at `step` ms, that the picture changes exactly at each boundary and never between.
fn walk_boundaries(durations: &[f64], loops: u32, frame_at: impl Fn(f64) -> usize) -> u32 {
    let total: f64 = durations.iter().sum();
    let end = total * f64::from(loops);
    let step = 0.5;
    let mut now = 0.0;
    let mut changes = 0;
    while now < end {
        let at = sequence_boundary_ms(now, 0.0, durations)
            .expect("an animated sequence has a next change");
        assert!(
            at > now,
            "a boundary is strictly in the future ({now} -> {at})"
        );
        let shown = frame_at(now);
        let mut t = now;
        while t + step < at - 1e-9 {
            t += step;
            assert_eq!(frame_at(t), shown, "changed early at {t}, boundary {at}");
        }
        assert_ne!(frame_at(at), shown, "no change at the boundary {at}");
        now = at;
        changes += 1;
    }
    changes
}

#[test]
fn render_46_trace_4_a_tv_with_unequal_delays_wakes_only_at_its_frame_ends() {
    let delays = [100.0, 50.0, 2000.0];
    let changes = walk_boundaries(&delays, 5, |t| tv_frame_at(&delays, t));
    assert_eq!(changes, 15, "three frames, five loops");
    // the long frame is ONE deadline 2 s away, not a stream of display-rate frames
    assert_eq!(sequence_boundary_ms(150.0, 0.0, &delays), Some(2150.0));
    // a television that first showed its picture at 7000 ms keeps its own phase
    assert_eq!(
        sequence_boundary_ms(7_120.0, 7_000.0, &delays),
        Some(7_150.0)
    );
    // and one delay (a still picture or a one-frame GIF) never wakes anyone
    assert_eq!(sequence_boundary_ms(10.0, 0.0, &[100.0]), None);
}

#[test]
fn render_46_trace_3_furniture_groups_with_mixed_durations_agree_with_animation_frame_at() {
    use pa_shared::layout::{Catalog, animation_frame_at, animation_next_change_ms};
    use serde_json::json;
    let groups: [(&str, &[f64]); 3] = [
        ("FOUNTAIN", &[120.0, 80.0, 200.0, 80.0]),
        ("GOLDFISH", &[100.0, 50.0, 50.0]),
        ("FLAG", &[250.0, 250.0]),
    ];
    let mut rows = Vec::new();
    for (g, durs) in groups {
        for (i, d) in durs.iter().enumerate() {
            rows.push(
                json!({"id": format!("{g}_{i}"), "label": g, "width": 16, "height": 16,
                "footprintW": 1, "footprintH": 1,
                "animationGroup": format!("{g}__anim"), "frame": i, "durationMs": d}),
            );
        }
    }
    let catalog = Catalog::from_message(&json!({ "catalog": rows })).unwrap();
    for (g, durs) in groups {
        let id = format!("{g}_0");
        let frame_index = |t: f64| {
            let shown = animation_frame_at(&catalog, &id, t).unwrap();
            shown.rsplit('_').next().unwrap().parse::<usize>().unwrap()
        };
        let changes = walk_boundaries(durs, 5, frame_index);
        assert_eq!(changes, durs.len() as u32 * 5, "{g}");
        // the primitive here and pa-shared's catalog-based one are the same answer
        for k in 0..2000 {
            let t = f64::from(k) * 1.37;
            assert_eq!(
                sequence_next_change_ms(durs, t),
                animation_next_change_ms(&catalog, &id, t),
                "{g} at {t}"
            );
        }
    }
}

#[test]
fn render_46_a_follow_camera_asks_for_frames_only_while_the_scene_visibly_shifts() {
    use pa_motion::Camera;
    let mut cam = Camera::new(800.0, 600.0);
    cam.office_w = 2000.0;
    cam.office_h = 2000.0;
    cam.zoom = 1.5;
    cam.apply_bounds(false);
    // not following: nothing shifts however far the pawn is from its target
    assert!(!cam.follow_converging((500.0, 500.0), (600.0, 500.0)));
    cam.follow = Some(pa_motion::camera::Follow {
        target: 1,
        driving: false,
    });
    assert!(cam.follow_converging((500.0, 500.0), (600.0, 500.0)));
    assert!(!cam.follow_converging((500.0, 500.0), (500.0, 500.0)));
    assert!(!cam.follow_converging((500.0, 500.0), (500.0 + 0.01, 500.0)));
    // a map smaller than the view cannot scroll at all: a pawn easing across it shifts nothing
    cam.office_w = 400.0;
    cam.office_h = 300.0;
    cam.apply_bounds(false);
    assert!(!cam.follow_converging((100.0, 100.0), (300.0, 200.0)));
}
