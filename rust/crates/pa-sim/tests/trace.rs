//! A whole engine run on uponu, replayed against the TypeScript's recording: six agents, two
//! players with a script of walks, sits, warps and an appliance, sub-agents, and twelve pets
//! driven by the brain — 6000 ticks (five simulated minutes) with `Math.random` replaced by the
//! same seeded LCG on both sides. Every decision has to come out the same for the snapshots to
//! match, so this is the strongest single check that the port makes the original's choices.

mod common;

use common::{catalog, close, fixture, layout, lcg};
use pa_sim::OfficeState;
use pa_sim::layout::furniture_catalog::{effective_action, entry_for};
use pa_sim::rng::Rng;
use pa_sim::sprites::registry::{PetTemplate, SkinTemplate};
use pa_sim::tool_utils::ProviderCapabilities;
use pa_sim::types::*;
use pa_world::layout::Action;
use serde_json::{Value, json};

#[test]
fn engine_trace_matches_typescript() {
    let rec = fixture("trace.json");
    let uponu = layout("uponu");
    let mut os = OfficeState::new(Some(uponu.clone()), catalog(), 0);
    os.rng = Rng::from_fn(lcg(20261202));
    os.sprites.set_character_templates(
        (0..7)
            .map(|i| SkinTemplate {
                id: format!("char_{i}"),
                spec: None,
            })
            .collect(),
    );
    let pet = || PetTemplate {
        columns: Some(6),
        pet_config: Some(rec["petCfg"].clone()),
        ..PetTemplate::default()
    };
    os.sprites
        .set_pet_templates(vec![pet(), pet()], vec![pet(), pet()], vec![pet(), pet()]);
    os.provider_caps = ProviderCapabilities::new(&["Read", "Grep"], &["Task"]);
    os.use_pet_brain();

    let now = rec["now"].as_f64().unwrap();
    let dt = rec["dt"].as_f64().unwrap();
    let ticks = rec["ticks"].as_u64().unwrap() as usize;
    let mut players: Vec<i32> = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    let mut snaps = rec["snaps"].as_array().unwrap().iter();
    for t in 0..ticks {
        if t == 0 {
            for a in 1..=6 {
                os.add_agent(a, None, None, a % 2 == 0, Some(&format!("owner{}", a % 3)));
            }
        }
        if t == 1 {
            players.push(os.add_player(None, Some("ann"), None, Some("ann")));
            players.push(os.add_player(Some("char_2"), Some("bo"), Some(Tile::new(10, 10)), Some("bo")));
        }
        if t == 20 {
            for a in 1..=3 {
                os.set_agent_active(a, false);
            }
        }
        if t % 400 == 50 {
            let w = os.walkable_tiles[os.rng.index(os.walkable_tiles.len())];
            events.push(json!(["walk", t, os.walk_player(players[0], w.col, w.row)]));
        }
        if t % 500 == 120 {
            let seats: Vec<(i32, i32)> = os
                .points
                .values()
                .filter(|p| p.posture == Posture::Sit)
                .map(|p| (p.col, p.row))
                .collect();
            let s = seats[os.rng.index(seats.len())];
            events.push(json!(["sit", t, os.sit_player_at(players[1], s.0, s.1)]));
        }
        if t % 900 == 300 {
            let w = os.walkable_tiles[os.rng.index(os.walkable_tiles.len())];
            events.push(json!(["warp", t, os.warp_player(players[0], w.col, w.row)]));
        }
        if t == 700 {
            os.set_agent_active(1, true);
        }
        if t == 1500 {
            os.remove_agent(4);
        }
        if t == 1600 {
            os.add_subagent(5, "tool-1");
        }
        if t == 2600 {
            os.remove_all_subagents(5);
        }
        if t == 3000 {
            let cat = catalog();
            let app = uponu.furniture.iter().find(|f| {
                matches!(
                    effective_action(f, entry_for(&cat, f).as_ref()),
                    Some(Action::Appliance { .. })
                )
            });
            if let Some(app) = app {
                events.push(json!(["appliance", t, os.use_appliance(players[1], app.col, app.row)]));
            }
        }
        os.update(dt, now + t as f64 * 50.0);
        for a in os.take_pending_action_arrivals() {
            events.push(json!(["arrival", t, a.id, action_kind(&a.action), a.col, a.row]));
        }
        for r in os.take_scuffle_results() {
            events.push(json!(["scuffle", t, r.winner, r.loser]));
        }
        if t % 10 == 0 {
            let want = snaps.next().expect("a snapshot per 10 ticks");
            compare_snapshot(&os, t, want);
        }
    }
    assert_eq!(Value::Array(events), rec["events"]);
}

fn action_kind(a: &Action) -> &'static str {
    match a {
        Action::Portal => "portal",
        Action::MeetingRoom { .. } => "meetingRoom",
        Action::Arcade => "arcade",
        Action::TimeClock => "timeClock",
        _ => "other",
    }
}

fn compare_snapshot(os: &OfficeState, t: usize, want: &Value) {
    assert_eq!(want[0].as_u64().unwrap() as usize, t);
    let chars = want[1].as_array().unwrap();
    assert_eq!(os.characters.len(), chars.len(), "tick {t}: character count");
    for (ch, w) in os.characters.values().zip(chars) {
        let ctx = format!("tick {t} character {}", ch.id);
        assert_eq!(ch.id as i64, w[0].as_i64().unwrap(), "{ctx}");
        assert!(
            close(ch.x, w[1].as_f64().unwrap()) && close(ch.y, w[2].as_f64().unwrap()),
            "{ctx}: pos {} {} vs {w} — {ch:?}",
            ch.x,
            ch.y
        );
        assert_eq!(ch.dir as u8 as u64, w[3].as_u64().unwrap(), "{ctx}: dir");
        assert_eq!(ch.state.as_str(), w[4].as_str().unwrap(), "{ctx}: state");
        assert_eq!(ch.at_point_id.as_deref(), w[5].as_str(), "{ctx}: at point");
        assert_eq!(ch.home_point_id.as_deref(), w[6].as_str(), "{ctx}: home");
        assert_eq!(ch.matrix_effect.map(WarpPhase::as_str), w[7].as_str(), "{ctx}: warp");
        assert_eq!(ch.skin, w[8].as_str().unwrap(), "{ctx}: skin");
        assert_eq!(ch.path.len() as u64, w[9].as_u64().unwrap(), "{ctx}: path");
    }
    let pets = want[2].as_array().unwrap();
    assert_eq!(os.pets.len(), pets.len(), "tick {t}: pet count");
    for (p, w) in os.pets.values().zip(pets) {
        let ctx = format!("tick {t} pet {}", p.id);
        assert_eq!(p.id as i64, w[0].as_i64().unwrap(), "{ctx}");
        assert_eq!(p.kind.as_str(), w[1].as_str().unwrap(), "{ctx}");
        assert_eq!(p.variant as u64, w[2].as_u64().unwrap(), "{ctx}");
        assert_eq!(p.state.as_str(), w[3].as_str().unwrap(), "{ctx}: state");
        assert!(
            close(p.x, w[4].as_f64().unwrap()) && close(p.y, w[5].as_f64().unwrap()),
            "{ctx}: pos {} {} vs {w}",
            p.x,
            p.y
        );
        assert_eq!(p.dir as u8 as u64, w[6].as_u64().unwrap(), "{ctx}: dir");
        assert_eq!(p.frame as u64, w[7].as_u64().unwrap(), "{ctx}: frame");
        assert_eq!(p.scuffle_partner_id.map(i64::from), w[8].as_i64(), "{ctx}: partner");
        let reaction = p.reaction.map(|r| if r == Reaction::Chase { "chase" } else { "flee" });
        assert_eq!(reaction, w[9].as_str(), "{ctx}: reaction");
    }
    assert_eq!(
        os.furniture_on_uids.join("|"),
        want[3].as_str().unwrap(),
        "tick {t}: furniture on"
    );
}
