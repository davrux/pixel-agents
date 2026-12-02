//! The race HUD's buttons and messages, the television dialog and the boards, driven through
//! AccessKit with a real `pa_scene::Scene` answering the intents (scene.md 3.19, ui.md 3.15,
//! WIRE-44, EDITORS-60, EDITORS-61).

use base64::Engine;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_kit::testing::harness_state;
use pa_kit::{KitIntent, ModalStack, close_pa_dialog};
use pa_media::MediaError;
use pa_media::tv::pack_picture;
use pa_scene::{ChatEvent, RaceAction, RaceModel, RaceOwn, RaceSetupModel, Scene, SceneIntent};
use pa_shared::race::{HudDriver, RacePhase};
use pa_ui_hud::boards;
use pa_ui_hud::race_hud::{RaceHudState, show_race_hud};
use pa_ui_hud::tv_dialog::{self, Outcome, TvDialog};
use pa_ui_hud::{HudState, Intent};
use pa_wire::ClientMsg;
use serde_json::{Value, json};

/// Whether a node with this label exists (a dialog's title is both a label and the dialog's name).
fn has<S>(h: &Harness<'_, S>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

// ------------------------------------------------------------------------------------ race HUD

fn base() -> RaceModel {
    RaceModel {
        phase: RacePhase::Idle,
        timer_ms: 0,
        laps: 3,
        sprint: false,
        setup: RaceSetupModel {
            laps: 3,
            bots: 2,
            countdown_sec: 5,
            difficulty: "medium",
        },
        grid_slots: 6,
        humans_in_karts: 1,
        here: true,
        sound: true,
        kart_spec: "balanced".into(),
        gadgets: 7,
        entries: 3,
        lit: 0,
        go: false,
        final_lap: false,
        record_lap_ms: 0,
        record_lap_by: String::new(),
        record_race_ms: 0,
        record_race_by: String::new(),
        own: None,
        drivers: Vec::new(),
    }
}

struct RaceApp {
    model: RaceModel,
    hud: RaceHudState,
    out: Vec<Intent>,
}

fn race<'a>(model: RaceModel) -> Harness<'a, RaceApp> {
    let mut h = harness_state(
        (1400.0, 813.0),
        RaceApp {
            model,
            hud: RaceHudState::default(),
            out: Vec::new(),
        },
        |ui, a| {
            a.hud.update(Some(&a.model));
            if let Some(c) = &a.hud.content {
                a.out.extend(show_race_hud(ui.ctx(), c));
            }
        },
    );
    h.run();
    h
}

/// Applies the app's half of a HUD intent: the scene mirrors what is local and says what to send.
fn through_scene(scene: &mut Scene, i: &Intent) -> Vec<SceneIntent> {
    match i {
        Intent::Race(a) => scene.race_action(a.clone()),
        other => panic!("not a race intent: {other:?}"),
    }
}

fn sends(v: Vec<SceneIntent>) -> Vec<ClientMsg> {
    v.into_iter()
        .filter_map(|i| match i {
            SceneIntent::Send(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn click(h: &mut Harness<'_, RaceApp>, label: &str) -> Vec<Intent> {
    h.state_mut().out.clear();
    h.get_by_label(label).click();
    h.run();
    std::mem::take(&mut h.state_mut().out)
}

#[test]
fn ui_72_setup_panel_buttons_send_what_the_typescript_sends() {
    let mut h = race(base());
    let mut scene = Scene::new("raceway");
    let laps = i32::from(scene.view().race.setup_laps);
    let bots = i32::from(scene.view().race.setup_bots);

    let i = click(&mut h, "More laps");
    assert_eq!(i, vec![Intent::Race(RaceAction::Laps(1))]);
    let m = sends(through_scene(&mut scene, &i[0]));
    assert_eq!(m.len(), 1);
    let ClientMsg::RaceSetup(s) = &m[0] else {
        panic!("{m:?}")
    };
    assert_eq!((s.laps, s.bots), (Some(laps + 1), None));

    let i = click(&mut h, "Fewer computer drivers");
    let ClientMsg::RaceSetup(s) = &sends(through_scene(&mut scene, &i[0]))[0] else {
        panic!()
    };
    assert_eq!((s.laps, s.bots), (None, Some(bots - 1)));

    let i = click(&mut h, "hard");
    let ClientMsg::RaceSetup(s) = &sends(through_scene(&mut scene, &i[0]))[0] else {
        panic!()
    };
    assert_eq!(s.difficulty.as_deref(), Some("hard"));

    let i = click(&mut h, "10s");
    let ClientMsg::RaceSetup(s) = &sends(through_scene(&mut scene, &i[0]))[0] else {
        panic!()
    };
    assert_eq!(s.countdown_sec, Some(10));

    // A gadget toggle sends the whole new list (all three were on).
    let i = click(&mut h, "Shield");
    assert_eq!(i, vec![Intent::Race(RaceAction::Gadget(2))]);
    let m = sends(through_scene(&mut scene, &i[0]));
    let ClientMsg::RaceSetup(s) = &m[0] else {
        panic!()
    };
    assert!(
        s.gadgets
            .as_ref()
            .is_some_and(|g| g.iter().all(|k| (1..=3).contains(k)))
    );

    // The kart choice is the viewer's own: `setKartSpec`, mirrored locally.
    let i = click(&mut h, "Sprinter");
    assert_eq!(
        sends(through_scene(&mut scene, &i[0])),
        vec![ClientMsg::SetKartSpec("sprinter".into())]
    );
    assert_eq!(scene.view().my_kart_spec, "sprinter");

    // Start has no payload.
    let i = click(&mut h, "Start");
    assert_eq!(
        sends(through_scene(&mut scene, &i[0])),
        vec![ClientMsg::RaceStart]
    );
}

/// WIRE-44, UI-90: the speaker is the account's sound setting and never a race message.
#[test]
fn wire_44_the_speaker_flips_the_sound_setting_and_sends_set_sound_enabled() {
    let mut h = race(base());
    let mut scene = Scene::new("raceway");
    let was = scene.view().sound_on;
    let i = click(
        &mut h,
        if was {
            "Sound effects on"
        } else {
            "Sound effects off"
        },
    );
    // The HUD labels it from the model, which says `sound: true`.
    let i = if i.is_empty() {
        click(&mut h, "Sound effects on")
    } else {
        i
    };
    assert_eq!(i, vec![Intent::Race(RaceAction::Sound)]);
    let out = through_scene(&mut scene, &i[0]);
    let msgs = sends(out);
    assert_eq!(msgs.len(), 1);
    assert!(matches!(msgs[0], ClientMsg::SetSoundEnabled(_)), "{msgs:?}");
    assert_eq!(scene.view().sound_on, !was);
}

#[test]
fn ui_72_start_is_disabled_until_a_human_is_in_a_kart_and_steppers_stop_at_their_bounds() {
    let mut m = base();
    m.humans_in_karts = 0;
    m.setup.laps = 1;
    m.setup.bots = 0;
    let mut h = race(m);
    h.get_by_label("get in a kart (E)");
    assert!(h.get_by_label("Start").accesskit_node().is_disabled());
    assert!(
        h.get_by_label("Fewer laps").accesskit_node().is_disabled(),
        "laps stop at 1"
    );
    assert!(
        h.get_by_label("Fewer computer drivers")
            .accesskit_node()
            .is_disabled(),
        "bots stop at 0"
    );
    assert!(!h.get_by_label("More laps").accesskit_node().is_disabled());
    assert!(click(&mut h, "Start").is_empty());

    let mut m = base();
    m.setup.laps = 30;
    m.setup.bots = 5; // 1 human + 5 bots fill the 6 slots
    let h = race(m);
    assert!(
        h.get_by_label("More laps").accesskit_node().is_disabled(),
        "laps stop at 30"
    );
    assert!(
        h.get_by_label("More computer drivers")
            .accesskit_node()
            .is_disabled(),
        "bots stop at the grid"
    );
}

#[test]
fn ui_72_a_running_race_offers_only_call_it_off_and_the_sound() {
    let mut m = base();
    m.phase = RacePhase::Racing;
    let mut h = race(m);
    h.get_by_label("race under way");
    assert!(h.query_by_label("Start").is_none());
    let i = click(&mut h, "Call it off");
    assert_eq!(i, vec![Intent::Race(RaceAction::Stop)]);
    let mut scene = Scene::new("raceway");
    assert_eq!(
        sends(through_scene(&mut scene, &i[0])),
        vec![ClientMsg::RaceStop]
    );
}

#[test]
fn ui_72_blocks_show_their_text_and_the_change_guard_sees_only_what_changed() {
    let mut own = RaceOwn {
        lap: 1,
        progress: 1.5,
        place: 2,
        last_lap_ms: 61_234,
        best_lap_ms: 59_999,
        wrong_way: false,
        item: 0,
        shield_sec: 0.0,
        rescued: false,
    };
    let mut m = base();
    m.phase = RacePhase::Racing;
    m.timer_ms = 100_000;
    m.laps = 3;
    m.entries = 2;
    m.own = Some(own.clone());
    m.drivers = vec![
        HudDriver {
            name: "Ada".into(),
            place: 1,
            lap: 1,
            finished_ms: 0,
            best_lap_ms: 59_000,
            progress: 1.8,
            me: false,
            bot: false,
        },
        HudDriver {
            name: "Bob".into(),
            place: 2,
            lap: 1,
            finished_ms: 0,
            best_lap_ms: 60_000,
            progress: 1.5,
            me: true,
            bot: false,
        },
    ];
    let h = race(m.clone());
    h.get_by_label("P2");
    h.get_by_label("/2");
    h.get_by_label("Lap 2/3");
    h.get_by_label("1:40.00");
    h.get_by_label("last 1:01.23 \u{b7} best 0:59.99");
    let (ada, bob) = (
        h.get_by_label("Ada").rect().top(),
        h.get_by_label("Bob").rect().top(),
    );
    assert!(ada < bob, "the field is ordered by place");
    h.get_by_label("+18.0s");

    // Only the clock moved: the HUD block changed, the lights, banner, item and setup did not.
    let mut st = RaceHudState::default();
    st.update(Some(&m));
    m.timer_ms = 100_040;
    let c = st.update(Some(&m));
    assert!(c.hud && !c.lights && !c.banner && !c.item && !c.board);
    // An identical model changes nothing at all.
    assert!(!st.update(Some(&m)).any());
    // Picking something up is the item block alone.
    own.item = 1;
    m.own = Some(own);
    let c = st.update(Some(&m));
    assert!(c.item && !c.hud && !c.setup);
    // No model hides everything.
    assert!(st.update(None).any());
    assert!(st.content.is_none());
}

// ----------------------------------------------------------------------------- television dialog

struct TvApp {
    stack: ModalStack,
    tv: Option<TvDialog>,
    out: Vec<Intent>,
    kit: Vec<KitIntent>,
}

fn tv_app<'a>(showing: bool) -> Harness<'a, TvApp> {
    let mut stack = ModalStack::default();
    let tv = TvDialog::open(&mut stack, "T", showing);
    let mut h = harness_state(
        (900.0, 600.0),
        TvApp {
            stack,
            tv: Some(tv),
            out: Vec::new(),
            kit: Vec::new(),
        },
        |ui, a| {
            a.stack.show(ui.ctx(), &mut a.kit);
            if let Some(tv) = &a.tv {
                a.out.extend(tv.drain());
                if a.out.contains(&Intent::ClosePaDialog) {
                    close_pa_dialog(&mut a.stack);
                    a.out.retain(|i| *i != Intent::ClosePaDialog);
                    a.out.push(Intent::Reload); // a marker that the app closed it
                }
            }
        },
    );
    h.run();
    h
}

#[test]
fn editors_61_the_dialog_has_the_hint_and_the_buttons_in_order() {
    let h = tv_app(false);
    assert!(has(&h, "Television"));
    h.get_by_label(tv_dialog::HINT);
    assert!(
        h.query_by_label("Switch off").is_none(),
        "only while a picture shows"
    );
    let (cancel, choose) = (
        h.get_by_label("Cancel").rect().center().x,
        h.get_by_label("Choose picture\u{2026}").rect().center().x,
    );
    assert!(cancel < choose);

    let h = tv_app(true);
    let (off, choose) = (
        h.get_by_label("Switch off").rect().center().x,
        h.get_by_label("Choose picture\u{2026}").rect().center().x,
    );
    assert!(off < choose, "Switch off is first, the primary button last");
}

#[test]
fn editors_61_choosing_asks_for_a_file_and_one_operation_runs_at_a_time() {
    let mut h = tv_app(true);
    h.get_by_label("Choose picture\u{2026}").click();
    h.run();
    assert_eq!(h.state().out, vec![Intent::PickTvFile]);
    h.state_mut().out.clear();

    let tv = h.state().tv.clone().unwrap();
    assert!(tv.begin_pack());
    assert_eq!(tv.status(), ("Preparing\u{2026}".to_owned(), false));
    assert!(!tv.begin_pack(), "ignored while busy");
    h.run();
    h.get_by_label("Preparing\u{2026}");
    // Busy: the chooser is not offered again and Switch off does nothing.
    h.get_by_label("Choose picture\u{2026}").click();
    h.get_by_label("Switch off").click();
    h.run();
    assert!(h.state().out.is_empty());

    // The packer refuses: its own message, in the error colour, and the dialog is usable again.
    assert!(tv.packed(Err(MediaError::Unsupported)).is_empty());
    h.run();
    h.get_by_label("That file is not a picture this browser can open.");
    assert!(tv.status().1 && !tv.is_busy());
    h.get_by_label("Choose picture\u{2026}").click();
    h.run();
    assert_eq!(h.state().out, vec![Intent::PickTvFile]);
}

fn gif_bytes(name: &str, gifs: &Value) -> Vec<u8> {
    let g = gifs["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap();
    base64::engine::general_purpose::STANDARD
        .decode(g["b64"].as_str().unwrap())
        .unwrap()
}

/// Acceptance 4: the dialog packs the fixture pictures through pa-media and emits an upload with
/// the exact `x-pixel-tv` header the TypeScript's `packTvPicture` + dialog produce (recorded in
/// pa-media's fixtures from the real packer in headless Chromium).
#[test]
fn ui_71_the_packed_pictures_upload_with_the_exact_header() {
    let dir = format!("{}/../pa-media/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let read = |n: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{n}")).unwrap()).unwrap()
    };
    let (oracle, gifs) = (read("tv_pack.json"), read("gif.json"));
    let (mut ok, mut refused) = (0, 0);
    for case in oracle["cases"].as_array().unwrap() {
        let input = &case["input"];
        let bytes = if let Some(n) = input.get("gif") {
            gif_bytes(n.as_str().unwrap(), &gifs)
        } else if let Some(z) = input.get("zeros") {
            vec![0u8; z.as_u64().unwrap() as usize]
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(input["b64"].as_str().unwrap())
                .unwrap()
        };
        let mut stack = ModalStack::default();
        let tv = TvDialog::open(&mut stack, "T", false);
        assert!(tv.begin_pack());
        let got = tv.packed(pack_picture(&bytes, case["mime"].as_str().unwrap()));
        let name = case["name"].as_str().unwrap();
        if let Some(e) = case.get("error") {
            refused += 1;
            assert!(got.is_empty(), "{name}");
            assert_eq!(
                tv.status(),
                (e.as_str().unwrap().to_owned(), true),
                "{name}"
            );
            assert!(!tv.is_busy());
            continue;
        }
        ok += 1;
        let [
            Intent::TvUpload {
                ticket,
                header,
                packed,
            },
        ] = &got[..]
        else {
            panic!("{name}: {got:?}")
        };
        assert_eq!(ticket, "T");
        assert_eq!(header, case["header"].as_str().unwrap(), "{name}");
        assert_eq!(packed.upload_header("T"), *header);
        assert!(packed.png.starts_with(b"\x89PNG"));
        let n = packed.delays.len();
        let want = if n > 1 {
            format!("Uploading {n} frames\u{2026}")
        } else {
            "Uploading\u{2026}".to_owned()
        };
        assert_eq!(tv.status(), (want, false), "{name}");
        assert!(tv.is_busy(), "busy until the upload ends");
    }
    assert!(ok >= 10 && refused >= 3, "{ok} packed, {refused} refused");
}

#[test]
fn ui_71_outcomes_of_the_upload_and_of_switching_off() {
    // A refused upload: the server's error, in the error colour; the dialog stays.
    let mut stack = ModalStack::default();
    let tv = TvDialog::open(&mut stack, "T", true);
    tv.begin_pack();
    tv.upload_done(Outcome::Refused {
        error: Some("ticket expired".into()),
        status: 403,
    });
    assert_eq!(tv.status(), ("Refused: ticket expired".to_owned(), true));
    assert!(!tv.is_busy() && tv.drain().is_empty());
    tv.begin_pack();
    tv.upload_done(Outcome::Refused {
        error: None,
        status: 500,
    });
    assert_eq!(tv.status().0, "Refused: HTTP 500");
    assert_eq!(
        tv_dialog::refusal_reason(br#"{"error":"nope"}"#, 400),
        "nope"
    );
    assert_eq!(
        tv_dialog::refusal_reason(br#"{"error":5}"#, 400),
        "HTTP 400"
    );
    assert_eq!(tv_dialog::refusal_reason(b"<html>", 502), "HTTP 502");
    // A thrown error shows its message, or the generic one.
    tv.begin_pack();
    tv.upload_done(Outcome::Failed(Some("socket closed".into())));
    assert_eq!(tv.status().0, "socket closed");
    tv.begin_pack();
    tv.upload_done(Outcome::Failed(None));
    assert_eq!(tv.status().0, "That did not work.");
    // Success closes.
    tv.begin_pack();
    tv.upload_done(Outcome::Ok);
    assert_eq!(tv.drain(), vec![Intent::ClosePaDialog]);
    assert!(tv.drain().is_empty(), "once");
}

#[test]
fn ui_71_switch_off_sends_the_ticket_header_and_any_failure_says_the_server_did_not_answer() {
    let mut h = tv_app(true);
    h.get_by_label("Switch off").click();
    h.run();
    assert_eq!(
        h.state().out,
        vec![Intent::TvClear {
            ticket: "T".into(),
            header: "{\"ticket\":\"T\"}".into()
        }]
    );
    h.state_mut().out.clear();
    let tv = h.state().tv.clone().unwrap();
    assert!(tv.is_busy());
    h.get_by_label("Switch off").click();
    h.run();
    assert!(h.state().out.is_empty(), "busy: ignored");
    tv.clear_done(Outcome::Failed(Some("ECONNRESET".into())));
    assert_eq!(tv.status(), ("The server did not answer.".to_owned(), true));
    h.run();
    h.get_by_label("The server did not answer.");
    h.get_by_label("Switch off").click();
    h.run();
    assert_eq!(h.state().out.len(), 1);
    h.state_mut().out.clear();
    tv.clear_done(Outcome::Ok);
    h.run();
    assert!(
        h.state().out.contains(&Intent::Reload),
        "the app closed the dialog"
    );
    h.run();
    assert!(!has(&h, "Television"));
    assert!(tv.is_gone());
}

#[test]
fn the_hud_state_opens_the_television_from_the_scene_and_forgets_it_when_it_closes() {
    let mut st = HudState::default();
    let mut stack = ModalStack::default();
    assert!(st.on_scene_intent(
        &SceneIntent::Open(pa_scene::DialogRequest::Tv {
            ticket: "X".into(),
            showing: false
        }),
        &mut stack
    ));
    assert!(st.tv.is_some() && stack.is_open());
    assert!(
        !st.on_scene_intent(&SceneIntent::Reload, &mut stack),
        "not the chrome's"
    );
    assert!(st.on_scene_intent(
        &SceneIntent::Chat(ChatEvent::System("x".into())),
        &mut stack
    ));
    assert_eq!(st.chat.lines.len(), 1);
}

// ----------------------------------------------------------------------------------------- boards

#[test]
fn ui_70_scene_73_timing_board_text_and_order() {
    let records = json!({"rows": [
        {"laps": 3, "lapMs": 61_234, "lapBy": "Ada", "raceMs": 190_000, "raceBy": "Bob"},
        {"laps": 5, "lapMs": 0, "lapBy": "", "raceMs": 0, "raceBy": ""},
    ]});
    let season = json!({"label": "Raceway", "zone": "raceway",
        "rows": [{"name": "Ada", "points": 43, "starts": 2, "wins": 1}, {"name": "Bob", "points": 18, "starts": 1, "wins": 0}],
        "championship": [{"name": "Ada", "points": 70, "starts": 4, "wins": 2, "tracks": 2}, {"name": "Cy", "points": 1, "starts": 1, "wins": 0, "tracks": 1}]});
    let b = boards::timing_board(&season, Some(&records));
    assert_eq!(b.title, "Timing \u{2014} Raceway");
    assert_eq!(
        b.tokens(),
        [
            "Track records",
            "3 laps",
            "Best lap",
            "1:01.23",
            "Ada",
            "Best race",
            "3:10.00",
            "Bob",
            "5 laps",
            "Best lap",
            "\u{2014}",
            "Best race",
            "\u{2014}",
            "On this track \u{2014} Raceway",
            "1.",
            "Ada",
            "2 starts \u{b7} 1 win",
            "43",
            "2.",
            "Bob",
            "1 start \u{b7} 0 wins",
            "18",
            "Championship \u{2014} every track",
            "1.",
            "Ada",
            "4 starts \u{b7} 2 wins \u{b7} 2 tracks",
            "70",
            "2.",
            "Cy",
            "1 start \u{b7} 0 wins \u{b7} 1 track",
            "1",
        ]
    );
    // Without the records that preceded it, and with nothing scored: the empty texts.
    let e = boards::timing_board(&json!({"zone": "monza"}), None);
    assert_eq!(
        e.title, "Timing \u{2014} monza",
        "the zone stands in for a missing label"
    );
    assert_eq!(
        e.tokens(),
        [
            "Track records",
            boards::NO_RECORDS,
            "On this track \u{2014} monza",
            "No points here yet. Finish a race to score.",
            "Championship \u{2014} every track",
            "No points anywhere yet.",
        ]
    );
    // DEV-HUD-4: what is not a number reads as 0 instead of printing NaN.
    let w =
        boards::scuffle_board(&json!({"rows": [{"name": "Emma", "wins": "x", "losses": null}]}));
    assert_eq!(w.rows[0].2, "0 : 0");
}

struct Stack {
    stack: ModalStack,
    kit: Vec<KitIntent>,
}

#[test]
fn ui_70_boards_open_as_panel_dialogs_and_replace_each_other() {
    let mut h = harness_state(
        (900.0, 700.0),
        Stack {
            stack: ModalStack::default(),
            kit: Vec::new(),
        },
        |ui, s| {
            s.stack.show(ui.ctx(), &mut s.kit);
        },
    );
    boards::open_scuffle(
        &mut h.state_mut().stack,
        &json!({"rows": [{"name": "Emma", "wins": 12, "losses": 3}, {"name": "Rex", "wins": 2, "losses": 9}]}),
    );
    h.run();
    assert!(has(&h, "Scuffle board"));
    h.get_by_label("1.");
    h.get_by_label("Emma");
    h.get_by_label("12 : 3");
    let (a, b) = (
        h.get_by_label("Emma").rect().top(),
        h.get_by_label("Rex").rect().top(),
    );
    assert!(a < b);
    // The automatic Cancel closes it.
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!has(&h, "Scuffle board"));

    // Nothing scuffled yet.
    boards::open_scuffle(&mut h.state_mut().stack, &json!({"rows": []}));
    h.run();
    h.get_by_label("No scuffles here yet.");

    // One panel dialog at a time: the timing board replaces the scuffle board.
    boards::open_timing(
        &mut h.state_mut().stack,
        &json!({"label": "Raceway", "rows": [], "championship": []}),
        None,
    );
    h.run();
    assert!(has(&h, "Timing \u{2014} Raceway"));
    h.get_by_label(boards::NO_RECORDS);
    assert!(!has(&h, "Scuffle board"));
    assert_eq!(h.state().stack.len(), 1);
}

/// UI-58 / SCENE-36: the 120 UTF-16 unit bubble cap, with a pair at the cut.
#[test]
fn scene_36_the_bubble_cap_counts_utf16_units_with_surrogate_pairs() {
    let mut scene = Scene::new("uponu");
    let text = |scene: &mut Scene, t: &str| {
        scene.show_chat_bubble(1, t);
        scene
            .view()
            .bubbles
            .iter()
            .find(|b| b.key == "c:1")
            .unwrap()
            .text
            .clone()
    };
    let units = |s: &str| s.encode_utf16().count();
    let exact = "a".repeat(120);
    assert_eq!(text(&mut scene, &exact), exact);
    let long = "a".repeat(121);
    let cut = text(&mut scene, &long);
    assert_eq!(cut, format!("{}\u{2026}", "a".repeat(119)));
    assert_eq!(units(&cut), 120);
    // 118 units then a pair: the pair would end at unit 120, over the 119 kept, so it goes whole
    // (the TS keeps half of it as a lone surrogate, which no Rust string can hold).
    let s = format!("{}\u{1F600}{}", "a".repeat(118), "b".repeat(10));
    assert_eq!(text(&mut scene, &s), format!("{}\u{2026}", "a".repeat(118)));
    // A pair that fits entirely stays.
    let s = format!("{}\u{1F600}{}", "a".repeat(117), "b".repeat(10));
    let t = text(&mut scene, &s);
    assert_eq!(t, format!("{}\u{1F600}\u{2026}", "a".repeat(117)));
    assert_eq!(units(&t), 120);
    // Exactly 120 units made of pairs is not cut.
    let pairs = "\u{1F600}".repeat(60);
    assert_eq!(text(&mut scene, &pairs), pairs);
    let pairs = "\u{1F600}".repeat(61);
    assert_eq!(units(&text(&mut scene, &pairs)), 119 + 1 - 1);
}
