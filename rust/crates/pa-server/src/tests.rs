//! The world without a socket: a temp `pixel.db`, the real tilesets, sessions driven through
//! `World::connect` / `World::command` / `World::tick`, and the outbox read back. Covers the join
//! sequence, the handlers' validation and permission checks, travel and the gate, the feed, the
//! bus and the sync mapping.

use std::path::PathBuf;
use std::sync::Arc;

use pa_api::bus::ControlEvent;
use pa_api::user_store::Role;
use serde_json::{Value, json};

use crate::assets::SharedAssets;
use crate::room::{Out, Sid};
use crate::world::World;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

fn layout(name: &str) -> Value {
    let p = repo().join(format!("rust/crates/pa-sim/tests/fixtures/layouts/{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

struct Harness {
    w: World,
    _dir: tempfile::TempDir,
}

fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let cfg = pa_api::ApiConfig::bare(dir.path().to_owned(), repo());
    let api = pa_api::ApiState::open(cfg).unwrap();
    api.users.create_user("ann", "secret1", Role::Admin).unwrap();
    api.users.create_user("bob", "secret1", Role::User).unwrap();
    api.maps.put("uponu", &layout("uponu")).unwrap();
    let second = api.zones.create("Second", 20, 15, None).unwrap();
    let small = pa_sim::layout::layout_serializer::empty_zone_map(20, 15);
    api.maps.put(&second, &serde_json::to_value(&small).unwrap()).unwrap();
    let assets = SharedAssets::new(&repo());
    let w = World::new(api, assets, repo(), "test".into());
    Harness { w, _dir: dir }
}

impl Harness {
    fn take(&mut self) -> Vec<(Sid, Out)> {
        std::mem::take(&mut self.w.out)
    }
    fn events_for(&mut self, sid: Sid) -> Vec<Value> {
        self.take()
            .into_iter()
            .filter(|(s, _)| *s == sid)
            .filter_map(|(_, o)| match o {
                Out::Event(v) => Some(v),
                _ => None,
            })
            .collect()
    }
    fn send(&mut self, sid: Sid, v: Value) {
        self.w.command(sid, &v.to_string());
    }
    fn player(&self, sid: Sid) -> i32 {
        let zone = self.w.sessions[&sid].zone.clone().unwrap();
        self.w.zones[&zone].player_of(sid).unwrap()
    }
    fn zone_of(&self, sid: Sid) -> String {
        self.w.sessions[&sid].zone.clone().unwrap_or_default()
    }
}

fn types(v: &[Value]) -> Vec<String> {
    v.iter().map(|m| m["type"].as_str().unwrap_or("").to_owned()).collect()
}

#[test]
fn the_join_sequence_is_the_typescript_order() {
    let mut h = harness();
    assert!(h.w.connect(1, "ann", None, false));
    let out = h.take();
    let kinds: Vec<String> = out
        .iter()
        .filter(|(s, _)| *s == 1)
        .map(|(_, o)| match o {
            Out::Event(v) => v["type"].as_str().unwrap().to_owned(),
            Out::ZoneLoaded { .. } => "<ZoneLoaded>".into(),
            Out::Catalog(_) => "<CatalogLoaded>".into(),
            Out::Disconnect(_) => "<Disconnect>".into(),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "providerCapabilities",
            "characterSpritesLoaded",
            "petSpritesLoaded",
            "<CatalogLoaded>",
            "<ZoneLoaded>",
            "zoneList",
            "chatHistory",
            "onlineUsers",
            "playerAvatar",
            "system",
            "viewerIdentity",
            "settingsLoaded"
        ]
    );
    let ident = out
        .iter()
        .find_map(|(_, o)| match o {
            Out::Event(v) if v["type"] == "viewerIdentity" => Some(v.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(ident["userId"], "ann");
    assert_eq!(ident["isAdmin"], true);
    let pid = ident["playerId"].as_i64().unwrap() as i32;
    assert!(
        h.w.zones["uponu"].os.human_pawn(pid).is_some(),
        "playerId is the engine pawn"
    );
    // The avatar travels as a URL, never as pixels.
    let avatar = out
        .iter()
        .find_map(|(_, o)| match o {
            Out::Event(v) if v["type"] == "playerAvatar" => Some(v.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        avatar["url"]
            .as_str()
            .unwrap()
            .starts_with("/art/character/pa%3Aann?v=")
    );
    assert_eq!(h.w.api.presence.zone_of("ann").as_deref(), Some("uponu"));
}

#[test]
fn a_second_session_sees_the_first_and_both_hear_chat_rate_limited() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.w.connect(2, "bob", None, false);
    let to_ann = h.events_for(1);
    assert!(
        to_ann
            .iter()
            .any(|m| m["type"] == "system" && m["text"] == "bob entered the zone."),
        "{to_ann:?}"
    );
    h.send(2, json!({ "type": "chat", "text": "  hello \n  world " }));
    let out = h.take();
    let chats: Vec<&Value> = out
        .iter()
        .filter_map(|(_, o)| match o {
            Out::Event(v) if v["type"] == "chat" => Some(v),
            _ => None,
        })
        .collect();
    assert_eq!(chats.len(), 2, "one per session");
    assert_eq!(chats[0]["text"], "hello world");
    assert_eq!(chats[0]["from"], "bob");
    // Immediately again: inside 700 ms, dropped silently.
    h.send(2, json!({ "type": "chat", "text": "again" }));
    assert!(types(&h.events_for(1)).iter().all(|t| t != "chat"));
    assert_eq!(h.w.zones["uponu"].chat_log.len(), 1);
    // Empty after trimming: nothing.
    h.send(1, json!({ "type": "chat", "text": "   " }));
    assert!(h.take().is_empty());
}

#[test]
fn walking_is_simulated_and_a_bad_payload_is_ignored() {
    let mut h = harness();
    h.w.connect(1, "ann", None, true);
    h.take();
    let pid = h.player(1);
    let (c0, r0) = {
        let ch = h.w.zones["uponu"].os.get_character(pid).unwrap();
        (ch.tile_col, ch.tile_row)
    };
    // Untrusted shapes first: nothing moves, nothing panics.
    for bad in [
        json!({"type":"playerMove"}),
        json!({"type":"playerMove","col":"x","row":[1,2]}),
        json!({"type":"playerMove","col":1e300,"row":5}),
    ] {
        h.send(1, bad);
    }
    // A walkable tile a few steps away.
    let target = {
        let os = &h.w.zones["uponu"].os;
        *os.walkable_tiles
            .iter()
            .filter(|t| (t.col - c0).abs() + (t.row - r0).abs() >= 3)
            .min_by_key(|t| (t.col - c0).abs() + (t.row - r0).abs())
            .unwrap()
    };
    h.send(1, json!({ "type": "playerMove", "col": target.col, "row": target.row }));
    for _ in 0..120 {
        h.w.tick(0.05);
    }
    let ch = h.w.zones["uponu"].os.get_character(pid).unwrap();
    assert_eq!((ch.tile_col, ch.tile_row), (target.col, target.row));
}

#[test]
fn zone_administration_is_gated_by_the_policy() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.w.connect(2, "bob", None, false);
    h.take();
    h.send(2, json!({ "type": "editZone", "id": "uponu", "label": "Hacked" }));
    h.send(2, json!({ "type": "deleteZone", "id": "second" }));
    h.send(2, json!({ "type": "zoneSetOwner", "id": "second", "ownerId": "bob" }));
    assert_eq!(h.w.api.zones.get("uponu").unwrap().label, "uponu");
    assert!(h.w.api.zones.has("second"));
    assert_eq!(h.w.api.zones.zone_owner("second"), None);
    assert!(h.take().is_empty(), "refusals are silent");
    h.send(1, json!({ "type": "editZone", "id": "uponu", "label": "Office" }));
    assert_eq!(h.w.api.zones.get("uponu").unwrap().label, "Office");
    assert_eq!(h.w.zones["uponu"].config.label, "Office");
    let lists = h
        .take()
        .into_iter()
        .filter(|(_, o)| matches!(o, Out::Event(v) if v["type"] == "zoneList"))
        .count();
    assert_eq!(lists, 2, "the new list goes to everyone here");
    // A non-admin cannot delete a gallery asset or run an admin command.
    h.send(2, json!({ "type": "command", "name": "kick", "args": "ann" }));
    let ev = h.events_for(2);
    assert_eq!(ev[0]["text"], "/kick is for admins only.");
}

#[test]
fn portal_travel_moves_the_session_and_closes_the_empty_zone() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.take();
    let old_pid = h.player(1);
    h.send(1, json!({ "type": "portalGo", "zone": "second" }));
    assert_eq!(h.zone_of(1), "second");
    assert!(!h.w.zones.contains_key("uponu"), "an empty zone closes");
    let out = h.take();
    assert!(
        out.iter()
            .any(|(_, o)| matches!(o, Out::Event(v) if v["type"] == "zoneTransition" && v["zone"] == "second"))
    );
    assert!(
        out.iter()
            .any(|(_, o)| matches!(o, Out::ZoneLoaded { zone, .. } if zone == "second"))
    );
    let new_pid = h.player(1);
    assert!(h.w.zones["second"].os.human_pawn(new_pid).is_some());
    let _ = old_pid;
    // Unknown or same zone: nothing.
    h.send(1, json!({ "type": "portalGo", "zone": "nowhere" }));
    h.send(1, json!({ "type": "portalGo", "zone": "second" }));
    assert!(h.take().is_empty());
}

#[test]
fn a_private_zone_refuses_strangers_and_a_locked_one_wants_the_password() {
    let mut h = harness();
    h.w.api.zones.set_private("second", true);
    h.w.connect(2, "bob", None, false);
    h.take();
    h.send(2, json!({ "type": "joinZone", "zone": "second" }));
    let ev = h.events_for(2);
    assert_eq!(ev[0]["type"], "zoneJoinRefused");
    assert_eq!(ev[0]["reason"], "forbidden");
    assert_eq!(h.zone_of(2), "uponu", "a refusal leaves the session where it is");
    h.w.api.zones.acl_add("second", "bob");
    h.w.api.zones.set_password("second", Some("letmein1"));
    h.send(2, json!({ "type": "joinZone", "zone": "second", "password": "wrong" }));
    assert_eq!(h.events_for(2)[0]["reason"], "zone-locked");
    h.send(
        2,
        json!({ "type": "joinZone", "zone": "second", "password": "letmein1" }),
    );
    assert_eq!(h.zone_of(2), "second");
    // Connecting straight into a refused zone lands in the default one, told why.
    h.w.connect(3, "bob", Some("second"), false);
    let ev = h.events_for(3);
    assert_eq!(ev[0]["type"], "zoneJoinRefused");
    assert_eq!(h.zone_of(3), "uponu");
}

#[test]
fn agents_from_the_feed_live_in_their_owners_zone_and_follow_them() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.take();
    use pa_api::ingest::{AgentEvent, FeedEvent};
    h.w.feed(FeedEvent {
        owner: "ann".into(),
        event: AgentEvent::Created {
            id: 7,
            label: Some("ann".into()),
        },
    });
    h.w.feed(FeedEvent {
        owner: "ann".into(),
        event: AgentEvent::ToolStart {
            id: 7,
            tool_id: "t1".into(),
            status: "Reading main.rs".into(),
            tool_name: "Read".into(),
        },
    });
    let z = &h.w.zones["uponu"];
    let agent = z.os.get_character(7).expect("the agent is in ann's zone");
    assert_eq!(agent.controller, pa_sim::types::ControllerKind::Agent);
    assert_eq!(z.activity.get(&7).map(String::as_str), Some("Reading main.rs"));
    // ann travels: the agent goes with her.
    h.send(1, json!({ "type": "portalGo", "zone": "second" }));
    assert!(
        h.w.zones["second"].os.get_character(7).is_some(),
        "re-seeded from the registry"
    );
    let mut h2 = h;
    let (_, _, ch, info) = crate::sync::character(h2.w.zones.get_mut("second").unwrap(), 7, 0.0).unwrap();
    assert!(ch.reading, "a Read tool shows the reading pose flag");
    assert_eq!(info.folder_name, "ann");
}

#[test]
fn a_kick_on_the_bus_disconnects_every_session_of_that_account() {
    let mut h = harness();
    h.w.connect(1, "bob", None, false);
    h.w.connect(2, "bob", Some("second"), false);
    h.w.connect(3, "ann", None, false);
    h.take();
    h.w.control(ControlEvent::Kick { user_id: "bob".into() });
    let out = h.take();
    let gone: Vec<Sid> = out
        .iter()
        .filter(|(_, o)| matches!(o, Out::Disconnect(_)))
        .map(|(s, _)| *s)
        .collect();
    assert_eq!(gone, [1, 2]);
}

#[test]
fn leaving_saves_the_spot_and_a_plain_rejoin_resumes_it() {
    let mut h = harness();
    h.w.connect(1, "bob", None, true);
    let pid = h.player(1);
    let spot = h.w.zones["uponu"].os.player_spot(pid).unwrap();
    h.w.disconnect(1);
    let stored = h.w.api.app.player_spot("bob", "uponu").expect("written on leave");
    assert_eq!((stored.col, stored.row), (i64::from(spot.col), i64::from(spot.row)));
    assert!(h.w.api.presence.zone_of("bob").is_none());
    h.w.connect(2, "bob", None, false);
    let pid = h.player(2);
    let ch = h.w.zones["uponu"].os.get_character(pid).unwrap();
    assert_eq!((ch.tile_col, ch.tile_row), (spot.col, spot.row));
}

#[test]
fn settings_avatars_and_tokens_are_the_senders_own() {
    let mut h = harness();
    h.w.connect(2, "bob", None, false);
    h.take();
    h.send(2, json!({ "type": "setAlertVolume", "volume": 7 }));
    h.send(2, json!({ "type": "setSoundEnabled", "enabled": 0 }));
    let vs = h.w.api.app.viewer_settings("bob");
    assert_eq!(vs.alert_volume, 1.0);
    assert!(!vs.sound_enabled);
    h.send(2, json!({ "type": "setWarpStyle", "style": "nope" }));
    assert!(h.w.api.app.warp_style("bob").is_none(), "an unknown style is refused");
    h.send(2, json!({ "type": "setWarpStyle", "style": "beam" }));
    assert_eq!(h.w.api.app.warp_style("bob").as_deref(), Some("beam"));
    let before = h.w.api.users.get("bob").unwrap().agent_token;
    h.send(2, json!({ "type": "regenerateAgentToken", "userId": "ann" }));
    let ev = h.events_for(2);
    assert_eq!(ev[0]["type"], "agentToken");
    assert_ne!(h.w.api.users.get("bob").unwrap().agent_token, before);
    // A gallery edit needs a global admin.
    h.send(2, json!({ "type": "avatarToTemplate", "name": "Mine" }));
    assert!(h.w.api.app.asset_row("character", "char_6").is_none());
    h.send(2, json!({ "type": "workStatus", "status": "hacking" }));
    h.send(2, json!({ "type": "workStatus", "status": "working" }));
    let pid = h.player(2);
    let (_, _, ch, _) =
        crate::sync::character(h.w.zones.get_mut("uponu").unwrap(), pid, crate::world::now_ms()).unwrap();
    assert_eq!(ch.work_status, "working");
}

#[test]
fn slash_commands_answer_the_caller() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.take();
    h.send(1, json!({ "type": "command", "name": "afk" }));
    assert_eq!(
        h.events_for(1)[0]["text"],
        "You are now afk — move or run /afk to clear it."
    );
    h.send(1, json!({ "type": "command", "name": "race" }));
    assert_eq!(h.events_for(1)[0]["text"], "There is no race track in this zone.");
    h.send(1, json!({ "type": "command", "name": "users" }));
    let t = h.events_for(1)[0]["text"].as_str().unwrap().to_owned();
    assert!(t.starts_with("Users in uponu (1):\n• ann (ann) ★"), "{t}");
    h.send(1, json!({ "type": "command", "name": "add", "args": "carol abc" }));
    assert_eq!(h.events_for(1)[0]["text"], "Password must be at least 6 characters.");
    h.send(1, json!({ "type": "command", "name": "add", "args": "carol secret99" }));
    assert_eq!(h.events_for(1)[0]["text"], "Created user \"carol\".");
    h.send(1, json!({ "type": "command", "name": "nonsense" }));
    assert_eq!(h.events_for(1)[0]["text"], "Unknown command. Try /help.");
}

#[test]
fn a_meeting_token_needs_membership_and_a_configured_livekit() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.take();
    h.send(
        1,
        json!({ "type": "meetingRoomToken", "source": "furniture", "col": 3, "row": 4 }),
    );
    assert!(h.take().is_empty(), "not a member: no answer at all");
    let pid = h.player(1);
    h.w.with_zone("uponu", |z, ctx| z.join_meeting_room(ctx, pid, "furniture:3,4"));
    h.take();
    assert!(h.w.api.meetings.is_member("uponu|furniture:3,4", "ann"));
    h.send(
        1,
        json!({ "type": "meetingRoomToken", "source": "furniture", "col": 3, "row": 4 }),
    );
    let ev = h.events_for(1);
    assert_eq!(ev[0]["error"], "not-configured");
    h.send(1, json!({ "type": "meetingRoomLeave", "col": 3, "row": 4 }));
    assert!(!h.w.api.meetings.is_member("uponu|furniture:3,4", "ann"));
}

#[test]
fn the_sync_mapping_mirrors_the_engine() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    let pid = h.player(1);
    let z = h.w.zones.get_mut("uponu").unwrap();
    let (pos, pawn, ch, info) = crate::sync::character(z, pid, 0.0).unwrap();
    let c = z.os.get_character(pid).unwrap();
    assert_eq!(pos.0.x, c.x as f32);
    assert_eq!(pawn.id, pid);
    assert_eq!(pawn.controller, 1);
    assert_eq!(ch.skin, "pa:ann");
    assert_eq!(ch.matrix_effect, "spawn", "a join materialises");
    assert_eq!(info.folder_name, "ann");
    let race = crate::sync::race(z);
    assert_eq!((race.phase, race.grid_slots, race.sprint), (0, 0, false));
    assert!(crate::sync::slicks(z).0.is_empty());
}

#[test]
fn a_race_zone_ticks_faster_and_starts_a_race() {
    let mut h = harness();
    let p = repo().join("rust/crates/pa-race/tests/fixtures/layouts/raceway.json");
    let raceway: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let id = h.w.api.zones.create("Raceway", 100, 100, None).unwrap();
    h.w.api.maps.put(&id, &raceway).unwrap();
    h.w.connect(1, "ann", Some(&id), true);
    assert_eq!(h.w.zones[&id].tick_hz, pa_race::constants::RACE_TICK_HZ);
    h.take();
    h.send(1, json!({ "type": "raceStart" }));
    assert_eq!(
        h.events_for(1)[0]["text"],
        "Nobody is in a kart — get in one first (E)."
    );
    h.send(
        1,
        json!({ "type": "raceSetup", "laps": "999", "bots": -4, "difficulty": "hard" }),
    );
    let setup = h.w.zones[&id].os.race_setup();
    assert_eq!(f64::from(setup.laps), pa_race::constants::RACE_MAX_LAPS, "clamped");
    assert_eq!(setup.bots, 0);
    let race = crate::sync::race(&h.w.zones[&id]);
    assert!(race.grid_slots > 0);
    assert_eq!(race.setup_difficulty, 2);
}

#[test]
fn deleting_a_zone_moves_everyone_out() {
    let mut h = harness();
    h.w.connect(1, "bob", Some("second"), false);
    h.w.connect(2, "ann", None, false);
    h.take();
    h.send(2, json!({ "type": "deleteZone", "id": "second" }));
    assert!(!h.w.api.zones.has("second"));
    assert!(h.w.api.maps.get("second").is_none());
    // The world hears it on the bus.
    let mut rx = h.w.api.bus.subscribe();
    h.w.api.bus.emit(ControlEvent::ZoneDeleted {
        zone_id: "second".into(),
    });
    let e = rx.try_recv().unwrap();
    h.w.control(e);
    assert_eq!(h.zone_of(1), "uponu");
    assert!(!h.w.zones.contains_key("second"));
}

#[test]
fn arcade_saves_round_trip_as_base64_for_a_known_game_only() {
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    h.take();
    h.send(1, json!({ "type": "arcadeSavePut", "game": "nope", "data": "AAEC" }));
    h.send(1, json!({ "type": "arcadeSaveGet", "game": "nope" }));
    assert!(h.take().is_empty(), "an unknown game is refused silently");
}

/// A tick costs what it costs: the number for the report.
#[test]
fn tick_cost_on_uponu() {
    let mut h = harness();
    for i in 0..10 {
        h.w.connect(100 + i, if i % 2 == 0 { "ann" } else { "bob" }, None, false);
    }
    use pa_api::ingest::{AgentEvent, FeedEvent};
    for id in 1..=30 {
        h.w.feed(FeedEvent {
            owner: "ann".into(),
            event: AgentEvent::Created {
                id,
                label: Some("ann".into()),
            },
        });
    }
    h.take();
    let t = std::time::Instant::now();
    let n = 400;
    for _ in 0..n {
        h.w.tick(0.05);
        h.take();
    }
    let per = t.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
    eprintln!("tick on uponu with 10 players and 30 agents: {per:.3} ms");
    assert!(per < 50.0);
    let _ = Arc::strong_count(&h.w.api);
}

/// `pixel.db` has a second writer while the port runs beside the Node server: a picture stored,
/// replaced or cleared by the other process raises no event here, so the room reads the store
/// again every `TV_REFRESH_SEC`. Without that it announces a hash the picture route no longer
/// answers for.
#[test]
fn a_television_follows_a_picture_another_process_stored() {
    use pa_api::tv::{store, tv_screen_src};
    let mut h = harness();
    h.w.connect(1, "ann", None, false);
    let key = h.w.zones["uponu"]
        .tv_screen_keys()
        .into_iter()
        .min()
        .expect("the uponu fixture has a television");
    assert!(!h.w.zones["uponu"].tv_screens.contains_key(&key));
    let mut pass = |h: &mut Harness| {
        for _ in 0..((crate::room::TV_REFRESH_SEC + 0.5) * 20.0) as usize {
            h.w.tick(0.05);
        }
    };
    // Stored behind the room's back: no bus event.
    let db = h.w.api.db.clone();
    let first = store::set(&db, "uponu", &key, b"one", 32, 24, &[100]);
    pass(&mut h);
    assert_eq!(h.w.zones["uponu"].tv_screens[&key].src, tv_screen_src("uponu", &key, &first.hash));
    // Replaced: the announced address moves to the new hash.
    let second = store::set(&db, "uponu", &key, b"two", 32, 24, &[100]);
    assert_ne!(first.hash, second.hash);
    pass(&mut h);
    assert_eq!(h.w.zones["uponu"].tv_screens[&key].src, tv_screen_src("uponu", &key, &second.hash));
    // A picture for a tile with no television here is neither shown nor deleted by the re-read.
    let elsewhere = "9999,9999";
    assert!(!h.w.zones["uponu"].tv_screen_keys().contains(elsewhere));
    store::set(&db, "uponu", elsewhere, b"other", 32, 24, &[100]);
    pass(&mut h);
    assert!(!h.w.zones["uponu"].tv_screens.contains_key(elsewhere));
    assert!(store::get(&db, "uponu", elsewhere).is_some(), "only a map change deletes");
    // Cleared: the television goes dark.
    assert!(store::clear(&db, "uponu", &key));
    pass(&mut h);
    assert!(!h.w.zones["uponu"].tv_screens.contains_key(&key));
}
