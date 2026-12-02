use super::*;
use pa_scene::{RaceModel, RaceOwn, RaceSetupModel};
use pa_shared::race::{HudDriver, RacePhase};

fn model() -> RaceModel {
    RaceModel {
        phase: RacePhase::Racing,
        timer_ms: 0,
        laps: 3,
        sprint: false,
        setup: RaceSetupModel {
            laps: 3,
            bots: 0,
            countdown_sec: 5,
            difficulty: "medium",
        },
        grid_slots: 6,
        humans_in_karts: 1,
        here: true,
        sound: false,
        kart_spec: "balanced".into(),
        gadgets: 0,
        entries: 1,
        lit: 0,
        go: false,
        final_lap: false,
        record_lap_ms: 0,
        record_lap_by: String::new(),
        record_race_ms: 0,
        record_race_by: String::new(),
        own: Some(RaceOwn {
            lap: 0,
            progress: 0.5,
            place: 1,
            last_lap_ms: 0,
            best_lap_ms: 0,
            wrong_way: false,
            item: 0,
            shield_sec: 0.0,
            rescued: false,
        }),
        drivers: Vec::new(),
    }
}

fn text(b: Option<Banner>) -> Option<(String, BannerTone)> {
    b.map(|b| (b.text, b.tone))
}

/// scene.md 3.18: the banner is one line and the first match wins.
#[test]
fn the_banner_priority_is_rescued_wrong_way_countdown_final_lap() {
    let mut m = model();
    m.final_lap = true;
    assert_eq!(
        text(banner(&m)),
        Some(("\u{1f3c1} FINAL LAP".into(), BannerTone::Warn))
    );
    m.sprint = true;
    assert_eq!(text(banner(&m)).unwrap().0, "\u{1f3c1} FINAL STRETCH");
    m.own.as_mut().unwrap().wrong_way = true;
    assert_eq!(
        text(banner(&m)),
        Some(("\u{27f2} WRONG WAY".into(), BannerTone::Bad))
    );
    m.own.as_mut().unwrap().rescued = true;
    assert_eq!(text(banner(&m)).unwrap().0, "\u{21bb} BACK ON TRACK");
    // Practice: only the wrong way earns a banner.
    let mut p = model();
    p.phase = RacePhase::Idle;
    p.final_lap = true;
    assert_eq!(banner(&p), None);
    p.own.as_mut().unwrap().wrong_way = true;
    assert_eq!(text(banner(&p)).unwrap().0, "\u{27f2} WRONG WAY");
    // The countdown says the laps, `Sprint`, or `GO!`.
    let mut c = model();
    c.phase = RacePhase::Countdown;
    assert_eq!(text(banner(&c)), Some(("3 laps".into(), BannerTone::Plain)));
    c.sprint = true;
    assert_eq!(text(banner(&c)).unwrap().0, "Sprint");
    c.go = true;
    assert_eq!(text(banner(&c)), Some(("GO!".into(), BannerTone::Warn)));
}

/// DEV-25: a car halfway round a one-stage sprint reads `Stage 50%`, not `Stage 1%`.
#[test]
fn a_sprint_counts_the_real_stage_percentage() {
    let mut m = model();
    m.sprint = true;
    m.own.as_mut().unwrap().progress = 0.5;
    let Some(HudBlock::Race { lap, .. }) = content(&m).hud else {
        panic!()
    };
    assert_eq!(lap, "Stage 50%");
    m.own.as_mut().unwrap().progress = 1.7;
    let Some(HudBlock::Race { lap, .. }) = content(&m).hud else {
        panic!()
    };
    assert_eq!(lap, "Stage 100%");
}

#[test]
fn the_shield_wins_the_item_slot_but_the_key_hint_stays_with_the_item() {
    let mut m = model();
    m.own.as_mut().unwrap().item = 1;
    m.own.as_mut().unwrap().shield_sec = 2.1;
    let it = content(&m).item.unwrap();
    assert_eq!((it.glyph.as_str(), it.name.as_str()), ("\u{1f6e1}", "3s"));
    assert!(it.shield && it.armed && it.key);
    m.own.as_mut().unwrap().shield_sec = 0.0;
    let it = content(&m).item.unwrap();
    assert_eq!((it.glyph.as_str(), it.name.as_str()), ("\u{23e9}", "Boost"));
    m.own.as_mut().unwrap().item = 0;
    assert!(content(&m).item.is_none());
}

#[test]
fn points_are_for_people_only_and_the_footer_needs_a_lap_record() {
    let mut m = model();
    m.phase = RacePhase::Done;
    m.laps = 2;
    let d = |name: &str, place: u32, bot: bool| HudDriver {
        name: name.into(),
        place,
        lap: 1,
        finished_ms: 90_000,
        best_lap_ms: 44_000,
        progress: 2.0,
        me: false,
        bot,
    };
    m.drivers = vec![d("Bot", 1, true), d("Ada", 2, false), d("Late", 0, false)];
    let b = content(&m).board.unwrap();
    assert_eq!(b.title, "Result \u{2014} 2 laps");
    assert_eq!(b.rows[0].points, None, "a computer driver scores nothing");
    assert_eq!(b.rows[1].points.as_deref(), Some("+18"));
    assert_eq!(b.rows[2].place, "\u{2014}");
    assert_eq!(b.foot, None);
    m.record_lap_ms = 61_234;
    m.record_lap_by = "Ada".into();
    m.record_race_ms = 190_000;
    assert_eq!(
        content(&m).board.unwrap().foot.as_deref(),
        Some("Track record 1:01.23 \u{2014} Ada \u{b7} race 3:10.00")
    );
}

#[test]
fn the_setup_panel_needs_a_viewer_on_the_track_and_hides_when_done() {
    let mut m = model();
    m.phase = RacePhase::Idle;
    assert!(content(&m).setup.is_some());
    m.here = false;
    assert!(content(&m).setup.is_none());
    m.here = true;
    m.grid_slots = 0;
    assert!(content(&m).setup.is_none());
    m.grid_slots = 4;
    m.phase = RacePhase::Done;
    assert!(content(&m).setup.is_none());
}
