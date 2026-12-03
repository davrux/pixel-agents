//! A race on raceway through the ENGINE — boarding, the setup panel, computer drivers, items,
//! the lights, laps, the flag, the results board and the cars coming back — replayed against the
//! TypeScript's recording with the same seeded `Math.random`.

mod common;

use common::{catalog, fixture, layout, lcg};
use pa_race::race_state::RaceRecords;
use pa_sim::OfficeState;
use pa_sim::engine::office_state::RaceSetupPatch;
use pa_sim::rng::Rng;
use pa_sim::sprites::registry::SkinTemplate;
use serde_json::{Value, json};

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()))
}

#[test]
fn race_through_the_engine_matches_typescript() {
    let rec = fixture("race-trace.json");
    let mut os = OfficeState::new(Some(layout("raceway")), catalog(), 0);
    os.rng = Rng::from_fn(lcg(777));
    os.sprites.set_character_templates(
        (0..7)
            .map(|i| SkinTemplate {
                id: format!("char_{i}"),
                spec: None,
            })
            .collect(),
    );
    let dt = rec["dt"].as_f64().unwrap();
    let ticks = rec["ticks"].as_u64().unwrap() as usize;
    let now = 1_796_234_400_000.0; // Date.UTC(2026, 11, 2, 18, 0)
    let mut events: Vec<Value> = Vec::new();
    let p1 = os.add_player(None, Some("ann"), None, Some("ann"));
    let p2 = os.add_player(Some("char_4"), Some("bo"), None, Some("bo"));
    os.set_kart_pref("bo", "sprinter");
    os.set_helmet_pref("ann", "red-stripe");
    events.push(json!([
        "board",
        os.board_kart(p1, None, None),
        os.board_kart(p2, None, None)
    ]));
    let setup = os.set_race_setup(&RaceSetupPatch {
        laps: Some(1.0),
        bots: Some(4.0),
        countdown_sec: Some(3.0),
        difficulty: Some("hard".into()),
        gadgets: None,
    });
    events.push(json!(["setup", {
        "laps": setup.laps, "bots": setup.bots, "countdownSec": setup.countdown_sec as i64,
        "difficulty": setup.difficulty.as_str(), "gadgets": setup.gadgets.iter().map(|g| *g as u8).collect::<Vec<_>>()
    }]));
    events.push(json!([
        "start",
        os.start_race(
            None,
            RaceRecords {
                lap_ms: 0.0,
                race_ms: 0.0
            }
        )
    ]));
    let mut snaps = rec["snaps"].as_array().unwrap().iter();
    for t in 0..ticks {
        let phase = (t / 90) % 4;
        let s1 = if phase == 1 {
            1
        } else if phase == 3 {
            -1
        } else {
            0
        };
        os.set_kart_input(p1, &json!(1), &json!(s1));
        let s2 = if phase == 2 { -1 } else { 0 };
        os.set_kart_input(p2, &json!(if t % 200 < 150 { 1 } else { -1 }), &json!(s2));
        if t % 300 == 299 {
            events.push(json!(["item", t, os.use_kart_item(p1), os.use_kart_item(p2)]));
        }
        os.update(dt, now + t as f64 * 16.0);
        for n in os.take_race_notices() {
            events.push(json!(["notice", t, n.kind.as_str(), n.kart_id, n.place]));
        }
        if t % 10 == 0 {
            let want = snaps.next().expect("snapshot");
            compare(&os, t, want);
            reseat(&mut os, want);
        }
    }
    assert_eq!(Value::Array(events), rec["events"]);
}

/// Put every kart on the recorded continuous state — the ulp drift of `sin`/`cos` resets here, and
/// what is compared is the engine's decisions between two snapshots.
fn reseat(os: &mut OfficeState, w: &Value) {
    for (k, wk) in os.karts.values_mut().zip(w[6].as_array().unwrap()) {
        let c: Vec<f64> = wk[15].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        (k.x, k.y, k.heading, k.vx, k.vy) = (c[0], c[1], c[2], c[3], c[4]);
        (k.fall_timer, k.boost_ms, k.lap_ms, k.last_lap_ms, k.best_lap_ms) = (c[5], c[6], c[7], c[8], c[9]);
        (k.wrong_ms, k.lost_ms, k.anchor_x, k.anchor_y, k.stuck_ms, k.recover_ms) =
            (c[10], c[11], c[12], c[13], c[14], c[15]);
        (k.shield_ms, k.spin_ms, k.rescue_ms) = (c[16], c[17], c[18]);
    }
}

fn compare(os: &OfficeState, t: usize, w: &Value) {
    let r = os.race_info();
    assert_eq!(r.phase.as_str(), w[1].as_str().unwrap(), "tick {t}: phase");
    assert!(
        near(r.timer_ms, w[2].as_f64().unwrap()),
        "tick {t}: timer {} vs {}",
        r.timer_ms,
        w[2]
    );
    assert_eq!(r.finished as i64, w[3].as_i64().unwrap(), "tick {t}: finished");
    assert_eq!(r.final_lap, w[4].as_bool().unwrap(), "tick {t}: final lap");
    let karts = w[6].as_array().unwrap();
    assert_eq!(os.karts.len(), karts.len(), "tick {t}: kart count");
    for (k, wk) in os.karts.values().zip(karts) {
        let ctx = format!("tick {t} kart {}", k.id);
        assert_eq!(k.id as i64, wk[0].as_i64().unwrap(), "{ctx}");
        assert!(
            near(k.x, wk[1].as_f64().unwrap()) && near(k.y, wk[2].as_f64().unwrap()),
            "{ctx}: {} {} vs {wk}\nrust: {k:?}",
            k.x,
            k.y
        );
        assert!(near(k.heading, wk[3].as_f64().unwrap()), "{ctx}: heading");
        assert_eq!(k.state.as_str(), wk[4].as_str().unwrap(), "{ctx}: state");
        assert_eq!(
            (k.lap as i64, k.gate as i64),
            (wk[5].as_i64().unwrap(), wk[6].as_i64().unwrap()),
            "{ctx}: lap/gate"
        );
        assert_eq!(k.finished, wk[7].as_bool().unwrap(), "{ctx}: finished");
        assert_eq!(k.item as u8 as i64, wk[8].as_i64().unwrap(), "{ctx}: item");
        assert_eq!(k.driver_id.map(i64::from), wk[9].as_i64(), "{ctx}: driver");
        assert_eq!(k.owner_id.map(i64::from), wk[10].as_i64(), "{ctx}: owner");
        assert_eq!(k.spec, wk[11].as_str().unwrap(), "{ctx}: spec");
        assert_eq!(k.art as i64, wk[12].as_i64().unwrap(), "{ctx}: art");
        assert_eq!(
            (k.wrong_way, k.sliding),
            (wk[13].as_bool().unwrap(), wk[14].as_bool().unwrap()),
            "{ctx}: flags"
        );
    }
    let entries = w[5].as_array().unwrap();
    assert_eq!(r.entries.len(), entries.len(), "tick {t}: entries");
    for (e, we) in r.entries.iter().zip(entries) {
        assert_eq!(e.kart_id as i64, we[0].as_i64().unwrap());
        assert_eq!(
            e.place as i64,
            we[1].as_i64().unwrap(),
            "tick {t}: place of {}",
            e.kart_id
        );
        assert_eq!(
            e.finished_ms.is_some(),
            !we[2].is_null(),
            "tick {t}: finished of {}",
            e.kart_id
        );
    }
    let chars = w[7].as_array().unwrap();
    assert_eq!(os.characters.len(), chars.len(), "tick {t}: characters");
    for (c, wc) in os.characters.values().zip(chars) {
        let ctx = format!("tick {t} character {}", c.id);
        assert_eq!(c.id as i64, wc[0].as_i64().unwrap(), "{ctx}");
        assert!(
            near(c.x, wc[1].as_f64().unwrap()) && near(c.y, wc[2].as_f64().unwrap()),
            "{ctx}: pos"
        );
        assert_eq!(c.dir as u8 as i64, wc[3].as_i64().unwrap(), "{ctx}: dir");
        assert_eq!(c.controller as u8 as i64, wc[4].as_i64().unwrap(), "{ctx}: controller");
        assert_eq!(c.helmet, wc[5].as_str().unwrap(), "{ctx}: helmet");
        assert_eq!(c.folder_name.as_deref(), wc[6].as_str(), "{ctx}: name");
    }
    let slicks: Vec<String> = os.oil_slicks().iter().map(|(c, r)| format!("{c},{r}")).collect();
    assert_eq!(slicks.join("|"), w[8].as_str().unwrap(), "tick {t}: slicks");
}
