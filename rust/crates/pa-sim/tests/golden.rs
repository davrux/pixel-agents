//! Golden tables recorded from the TypeScript original (tools/gen-sim-fixtures.mts).

mod common;

use common::{catalog, close, fixture, layout, lcg};
use pa_sim::OfficeState;
use pa_sim::engine::pets::create_pet;
use pa_sim::layout::furniture_catalog::{
    effective_action, entry_for, is_click_action, resolve_on_state, resolve_sit_facing,
};
use pa_sim::layout::tile_map::{find_path, nearest_walkable_tile};
use pa_sim::rng::Rng;
use pa_sim::types::*;
use serde_json::Value;

fn i(v: &Value) -> i32 {
    v.as_i64().expect("int") as i32
}

fn tiles(v: &Value) -> Vec<(i32, i32)> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|p| (i(&p[0]), i(&p[1])))
        .collect()
}

#[test]
fn derived_tables_match() {
    let d = fixture("derived.json");
    for zone in ["uponu", "raceway", "monza"] {
        let l = layout(zone);
        let cols = l.cols;
        let os = OfficeState::new(Some(l), catalog(), 1);
        let want = &d[zone];
        let points: Vec<Value> = os
            .points
            .values()
            .map(|p| {
                serde_json::json!([
                    p.uid,
                    p.col,
                    p.row,
                    p.facing_dir as u8,
                    if p.posture == Posture::Sit { "sit" } else { "stand" },
                    p.appliance.map(appliance_str)
                ])
            })
            .collect();
        assert_eq!(Value::Array(points), want["points"], "{zone}: points");
        let blocked: Vec<i64> = os.blocked_tiles.iter().map(|(c, r)| (r * cols + c) as i64).collect();
        let want_blocked: Vec<i64> = want["blocked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        assert_eq!(blocked, want_blocked, "{zone}: blocked");
        assert_eq!(
            os.walkable_tiles.len() as i64,
            want["walkable"].as_i64().unwrap(),
            "{zone}: walkable"
        );
        let spawn: Vec<(i32, i32)> = os.spawnable_pool().iter().map(|t| (t.col, t.row)).collect();
        assert_eq!(spawn, tiles(&want["spawnable"]), "{zone}: spawn pool");
        let portal: Vec<i64> = os.portal_tiles().iter().map(|(c, r)| (r * cols + c) as i64).collect();
        let want_portal: Vec<i64> = want["portal"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        assert_eq!(portal, want_portal, "{zone}: portals");
        assert_eq!(
            os.action_tile_keys().len() as i64,
            want["actionTiles"].as_i64().unwrap(),
            "{zone}: action tiles"
        );
        for (name, wanted) in [("footprint", &want["footprint"]), ("surface", &want["surface"])] {
            for cell in wanted.as_array().unwrap() {
                let key = cell[0].as_str().unwrap();
                let (c, r) = key.split_once(',').unwrap();
                let (c, r): (i32, i32) = (c.parse().unwrap(), r.parse().unwrap());
                let mut got: Vec<&str> = if name == "footprint" {
                    os.footprint_uids_at(c, r)
                } else {
                    os.surface_uids_at(c, r)
                };
                got.sort();
                let w: Vec<&str> = cell[1]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect();
                assert_eq!(got, w, "{zone}: {name} at {key}");
            }
        }
        assert_eq!(os.karts.len() as i64, want["karts"].as_i64().unwrap(), "{zone}: karts");
    }
}

#[test]
fn pathfinder_matches_both_branches() {
    let p = fixture("pure.json");
    let os = OfficeState::new(Some(layout("uponu")), catalog(), 1);
    for (n, case) in p["findPath"].as_array().unwrap().iter().enumerate() {
        let (ac, ar, bc, br) = (i(&case[0]), i(&case[1]), i(&case[2]), i(&case[3]));
        let avoid = case[4].as_i64() == Some(1);
        let max = case[5].as_i64().filter(|m| *m >= 0).map(|m| m as u32);
        let path = find_path(
            ac,
            ar,
            bc,
            br,
            &os.tile_map,
            &os.blocked_tiles,
            avoid.then(|| os.action_tile_keys()),
            os.walls(),
            max,
        );
        let got: Vec<(i32, i32)> = path.iter().map(|t| (t.col, t.row)).collect();
        assert_eq!(
            got,
            tiles(&case[6]),
            "case {n}: {ac},{ar} → {bc},{br} avoid={avoid} max={max:?}"
        );
    }
    for case in p["nearestWalkable"].as_array().unwrap() {
        let t =
            nearest_walkable_tile(i(&case[0]), i(&case[1]), &os.tile_map, &os.blocked_tiles).map(|t| (t.col, t.row));
        let want = case[2].as_array().map(|a| (i(&a[0]), i(&a[1])));
        assert_eq!(t, want);
    }
}

#[test]
fn orientation_tables() {
    use pa_sim::tile_orientation::*;
    let p = fixture("pure.json");
    let angle = |v: &Value| v.as_f64().or(if v.is_null() { None } else { Some(f64::NAN) });
    for c in p["turnedExtent"].as_array().unwrap() {
        if c[3]["w"].is_null() {
            // A NaN angle gives NaN sides, which JSON records as null (and NaN reads back absent).
            assert!(turned_extent(1.0, 2.0, Some(f64::NAN)).0.is_nan());
            continue;
        }
        let (w, h) = turned_extent(c[0].as_f64().unwrap(), c[1].as_f64().unwrap(), angle(&c[2]));
        // NaN serializes as null in JSON and reads back as an absent angle.
        assert_eq!(
            (w, h),
            (c[3]["w"].as_f64().unwrap(), c[3]["h"].as_f64().unwrap()),
            "{c}"
        );
    }
    for c in p["turnFacing"].as_array().unwrap() {
        assert_eq!(
            turn_facing(Direction::from_u8(c[0].as_u64().unwrap() as u8), angle(&c[1])) as u8 as u64,
            c[2].as_u64().unwrap(),
            "{c}"
        );
    }
    for c in p["quarterTurns"].as_array().unwrap() {
        if c[0].is_null() && c[1].is_null() {
            assert_eq!(quarter_turns_of(Some(f64::NAN)), None); // the NaN row
            continue;
        }
        assert_eq!(quarter_turns_of(angle(&c[0])).map(u64::from), c[1].as_u64(), "{c}");
    }
    for c in p["cellOrientation"].as_array().unwrap() {
        let o = cell_orientation(c[0].as_u64().unwrap() as u8);
        assert_eq!(o.flip_x, c[1]["flipX"].as_bool().unwrap());
        assert_eq!(o.flip_y, c[1]["flipY"].as_bool().unwrap());
        assert_eq!(o.angle as u64, c[1]["angle"].as_u64().unwrap());
    }
}

#[test]
fn pose_frame_tables() {
    use pa_sim::sprites::character_spec::resolve_character_spec;
    use pa_sim::sprites::pose_frames::*;
    let p = fixture("pure.json");
    let specs: Vec<_> = p["poseFrames"]["specs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| resolve_character_spec(Some(s)))
        .collect();
    for r in p["poseFrames"]["rows"].as_array().unwrap() {
        let spec = &specs[r[0].as_u64().unwrap() as usize];
        let (pose, frame, avail) = (
            r[1].as_str().unwrap(),
            r[2].as_i64().unwrap(),
            r[3].as_u64().unwrap() as u32,
        );
        let f = pose_frame(Some(spec), pose, frame, avail);
        assert_eq!(
            (f.col as u64, f.synth_sit),
            (r[4].as_u64().unwrap(), r[5].as_bool().unwrap()),
            "{r}"
        );
        assert_eq!(
            pose_playback_length(Some(spec), pose, avail) as u64,
            r[6].as_u64().unwrap(),
            "{r}"
        );
    }
    for c in p["poseChain"].as_array().unwrap() {
        let want: Vec<String> = serde_json::from_value(c[1].clone()).unwrap();
        assert_eq!(pose_chain(c[0].as_str().unwrap()), want);
    }
}

#[test]
fn config_and_protocol_tables() {
    use pa_sim::sprites::character_spec::*;
    let p = fixture("pure.json");
    for c in p["petConfig"].as_array().unwrap() {
        let got = resolve_pet_config(Some(&c[0]));
        let w = &c[1];
        assert_eq!(got.active, w["active"].as_bool().unwrap(), "{c}");
        assert_eq!(got.min_sec, w["minSec"].as_f64().unwrap(), "{c}");
        assert_eq!(got.max_sec, w["maxSec"].as_f64().unwrap(), "{c}");
        assert_eq!(got.max_concurrent as u64, w["maxConcurrent"].as_u64().unwrap(), "{c}");
        let b = &w["behaviors"];
        assert_eq!(
            [
                got.behaviors.rest,
                got.behaviors.chase,
                got.behaviors.flee,
                got.behaviors.feed_drink,
                got.behaviors.talk
            ],
            ["rest", "chase", "flee", "feedDrink", "talk"].map(|k| b[k].as_bool().unwrap()),
            "{c}"
        );
    }
    for c in p["characterSpec"].as_array().unwrap() {
        let got = resolve_character_spec(Some(&c[0]));
        assert_eq!(got.frame_w as u64, c[1]["frame"]["w"].as_u64().unwrap());
        assert_eq!(got.frame_h as u64, c[1]["frame"]["h"].as_u64().unwrap());
        let tracks: Vec<(String, u64, String)> = c[1]["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t["name"].as_str().unwrap().to_owned(),
                    t["frames"].as_u64().unwrap(),
                    t["play"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let got_t: Vec<(String, u64, String)> = got
            .tracks
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    t.frames as u64,
                    if t.play == TrackPlay::Pingpong {
                        "pingpong"
                    } else {
                        "loop"
                    }
                    .to_owned(),
                )
            })
            .collect();
        assert_eq!(got_t, tracks, "{c}");
    }
    for c in p["meetingSlug"].as_array().unwrap() {
        assert_eq!(
            pa_sim::protocol::meeting_slug(c[0].as_str()),
            c[1].as_str().unwrap(),
            "{c}"
        );
    }
    for c in p["agentCount"].as_array().unwrap() {
        let v = match c[1].as_str() {
            Some("NaN") => serde_json::json!(null),
            Some("Inf") => serde_json::json!(null),
            _ => c[0].clone(),
        };
        let got = if c[1].as_str() == Some("Inf") {
            pa_sim::protocol::agent_count(f64::INFINITY)
        } else {
            pa_sim::protocol::agent_count_value(&v)
        };
        assert_eq!(got.map(u64::from), c[2].as_u64(), "{c}");
    }
    for c in p["extractToolName"].as_array().unwrap() {
        assert_eq!(
            pa_sim::tool_utils::extract_tool_name(c[0].as_str().unwrap()).as_deref(),
            c[1].as_str(),
            "{c}"
        );
    }
}

#[test]
fn clock_and_quote_tables() {
    use pa_sim::engine::talking_objects::*;
    let p = fixture("pure.json");
    for c in p["hourStamps"].as_array().unwrap() {
        let ms = c[0].as_f64().unwrap();
        assert_eq!(hour_stamp(ms), c[1].as_i64().unwrap(), "{c}");
        assert_eq!(hour_text(ms), c[2].as_str().unwrap(), "{c}");
    }
    for c in p["quoteDelay"].as_array().unwrap() {
        assert_eq!(quote_delay_ms(c[0].as_f64().unwrap()), c[1].as_f64().unwrap());
    }
    let mut rng = Rng::from_fn(lcg(7));
    for c in p["shuffled"].as_array().unwrap() {
        let n = c[0].as_u64().unwrap() as usize;
        let items: Vec<u64> = (0..n as u64).collect();
        let want: Vec<u64> = serde_json::from_value(c[1].clone()).unwrap();
        assert_eq!(shuffled(&items, &mut rng), want);
    }
}

#[test]
fn small_tables() {
    let p = fixture("pure.json");
    for c in p["warpStyles"].as_array().unwrap() {
        let s = pa_sim::effects::warp_style(c[0].as_str().and_then(pa_sim::effects::WarpStyleId::parse));
        assert_eq!(s.key, c[1].as_str().unwrap());
        assert_eq!(s.duration_sec, c[2].as_f64().unwrap());
    }
    for c in p["poseFrameMs"].as_array().unwrap() {
        use pa_sim::pose_cadence::*;
        let kind = if c[1] == "pet" {
            PoseKind::Pet
        } else {
            PoseKind::Character
        };
        assert!(
            close(pose_frame_ms(c[0].as_str().unwrap(), kind), c[2].as_f64().unwrap()),
            "{c}"
        );
        assert!(
            close(preview_frame_ms(c[0].as_str().unwrap(), kind), c[3].as_f64().unwrap()),
            "{c}"
        );
    }
    // The species relation, against the live ring and two hypothetical tables.
    const CHAIN: ChaseTable = [
        (PetKind::Dog, &[PetKind::Cat]),
        (PetKind::Cat, &[PetKind::Bird]),
        (PetKind::Bird, &[]),
    ];
    const MUTUAL: ChaseTable = [
        (PetKind::Dog, &[PetKind::Cat]),
        (PetKind::Cat, &[PetKind::Dog]),
        (PetKind::Bird, &[]),
    ];
    for c in p["chases"].as_array().unwrap() {
        let table = match c[0].as_str().unwrap() {
            "ring" => &CHASES,
            "chain" => &CHAIN,
            _ => &MUTUAL,
        };
        for row in c[1].as_array().unwrap() {
            let kind = PetKind::parse(row[0].as_str().unwrap()).unwrap();
            let want: Vec<&str> = row[1].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            let got: Vec<&str> = flees_from(kind, table).iter().map(|k| k.as_str()).collect();
            assert_eq!(got, want, "{c}");
        }
    }
    use pa_sim::tv_screen::*;
    for c in p["tv"]["delay"].as_array().unwrap() {
        assert_eq!(
            tv_frame_delay(c[0].as_f64().unwrap_or(f64::NAN)) as u64,
            c[1].as_u64().unwrap()
        );
    }
    for c in p["tv"]["grid"].as_array().unwrap() {
        let (cols, rows, w, h) = tv_grid(
            c[0].as_u64().unwrap() as u32,
            c[1].as_u64().unwrap() as u32,
            c[2].as_u64().unwrap() as u32,
        );
        let g = &c[3];
        assert_eq!(
            [cols, rows, w, h].map(u64::from),
            ["cols", "rows", "width", "height"].map(|k| g[k].as_u64().unwrap())
        );
    }
    for c in p["tv"]["rect"].as_array().unwrap() {
        let got = parse_tv_screen_rect(c[0].as_str().unwrap());
        match (&got, c[1].is_null()) {
            (None, true) => {}
            (Some(r), false) => assert_eq!(
                [r.x, r.y, r.w, r.h],
                ["x", "y", "w", "h"].map(|k| c[1][k].as_f64().unwrap())
            ),
            _ => panic!("{c}: {got:?}"),
        }
    }
}

#[test]
fn entry_for_every_catalog_id() {
    let p = fixture("pure.json");
    let cat = catalog();
    for r in p["entryFor"].as_array().unwrap() {
        let item = pa_world::layout::PlacedFurniture {
            uid: "u".into(),
            id: r[0].as_str().unwrap().into(),
            width: r[1].as_f64(),
            height: r[2].as_f64(),
            angle: r[3].as_f64(),
            flipped_horizontally: r[4].as_bool().filter(|b| *b),
            flipped_vertically: r[5].as_bool().filter(|b| *b),
            ..Default::default()
        };
        let e = entry_for(&cat, &item).expect("catalog id");
        assert_eq!(
            (
                e.width,
                e.height,
                e.footprint_w as i64,
                e.footprint_h as i64,
                e.background_tiles as i64
            ),
            (
                r[6].as_f64().unwrap(),
                r[7].as_f64().unwrap(),
                r[8].as_i64().unwrap(),
                r[9].as_i64().unwrap(),
                r[10].as_i64().unwrap()
            ),
            "{r}"
        );
        assert_eq!(
            resolve_sit_facing(&item, Some(&e)) as u8 as i64,
            r[11].as_i64().unwrap(),
            "{r}"
        );
        assert_eq!(resolve_on_state(&item, Some(&e)), r[12].as_str().unwrap(), "{r}");
        assert_eq!(
            is_click_action(effective_action(&item, Some(&e))),
            r[13].as_bool().unwrap(),
            "{r}"
        );
    }
}

#[test]
fn catalog_from_tilesets_matches_the_server() {
    // Parse the committed tilesets the way the server does and compare with its recorded catalog.
    let dir = format!("{}/../../../assets/tiled", env!("CARGO_MANIFEST_DIR"));
    let mut texts = Vec::new();
    for e in std::fs::read_dir(&dir).expect("assets/tiled") {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".tsj") {
            texts.push((name, std::fs::read_to_string(e.path()).unwrap()));
        }
    }
    let (parsed, warnings) = pa_sim::FurnitureCatalog::from_tilesets(&texts);
    assert!(warnings.is_empty(), "{warnings:?}");
    let recorded = catalog();
    assert_eq!(parsed.len(), recorded.len());
    for want in recorded.entries() {
        let got = parsed.get(&want.id).unwrap_or_else(|| panic!("{} missing", want.id));
        assert_eq!(got, want, "{}", want.id);
    }
}

#[test]
fn flee_paths_match_on_every_sampled_tile() {
    let rows = fixture("flee.json");
    let mut os = OfficeState::new(Some(layout("uponu")), catalog(), 1);
    let mut rng = Rng::constant(0.5);
    let mut n = 0;
    for r in rows.as_array().unwrap() {
        let (c, rw, hc, hr) = (i(&r[0]), i(&r[1]), i(&r[2]), i(&r[3]));
        let mut pet = create_pet(1, PetKind::Cat, 0, Tile::new(c, rw), &mut rng);
        pet.flee_heading = r[4].as_array().map(|h| (i(&h[0]), i(&h[1])));
        let path = os
            .path_away_from(&mut pet, (hc, hr))
            .map(|p| p.iter().map(|t| (t.col, t.row)).collect::<Vec<_>>());
        let want = r[5].as_array().map(|_| tiles(&r[5]));
        assert_eq!(path, want, "pet {c},{rw} hunter {hc},{hr}");
        assert_eq!(
            pet.flee_heading,
            r[6].as_array().map(|h| (i(&h[0]), i(&h[1]))),
            "heading at {c},{rw}"
        );
        n += 1;
    }
    assert!(n > 500, "sampled {n}");
}
