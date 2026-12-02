//! The scripted scenes: the objects the TypeScript renderer was handed (`oracle/scenes.mjs`), turned into
//! this crate's views, and the bundled pawn art registered the way the loading phase does.
#![allow(dead_code, missing_docs, clippy::print_stderr)]

use pa_assets::ArtStore;
use pa_motion::anim::WarpPhase;
use pa_motion::interp::{Kart, KartSnap, Pawn};
use pa_scene::SceneView;
use pa_shared::enums::{CharacterPose, CharacterState, Direction, PetKind, PetState};
use serde_json::Value;

use super::real::{json, png};
use super::{character, kart, pet};

fn num(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.0)
}

fn dir_of(v: &Value) -> Direction {
    Direction::from_i32(v.as_i64().unwrap_or(0) as i32).unwrap_or(Direction::Down)
}

/// Registers the bundled character, pet, effect and vehicle sheets (as `fixtures/art/served` has them) and
/// puts their templates into the view, as `characterSpritesLoaded` / `petSpritesLoaded` would.
pub fn register_pawn_art(art: &ArtStore, view: &mut SceneView) {
    let skins = json("inputs/characterSpritesLoaded.json");
    let mut templates = Vec::new();
    for entry in skins["characters"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        let fr = &entry["data"]["artFrame"];
        art.register_sheet(
            id,
            png(&format!("art/served/art/character/{id}.png")),
            fr["w"].as_u64().unwrap() as u32,
            fr["h"].as_u64().unwrap() as u32,
            None,
        );
        templates.push((
            id.to_owned(),
            pa_shared::templates::TemplateData::from_wire(&entry["data"]),
        ));
    }
    view.templates.set_character_templates(templates);

    let pets = json("inputs/petSpritesLoaded.json");
    let mut groups: Vec<Vec<pa_shared::templates::TemplateData>> = Vec::new();
    for (key, kind) in [("dogs", "dog"), ("cats", "cat"), ("birds", "bird")] {
        let mut list = Vec::new();
        for (i, entry) in pets[key].as_array().unwrap().iter().enumerate() {
            let id = format!("{kind}_{i}");
            let fr = &entry["artFrame"];
            art.register_sheet(
                &id,
                png(&format!("art/served/art/pet/{id}.png")),
                fr["w"].as_u64().unwrap() as u32,
                fr["h"].as_u64().unwrap() as u32,
                None,
            );
            list.push(pa_shared::templates::TemplateData::from_wire(entry));
        }
        groups.push(list);
    }
    let mut it = groups.into_iter();
    view.templates
        .set_pet_templates(it.next().unwrap(), it.next().unwrap(), it.next().unwrap());

    // effects.ts: SCUFFLE_SHEET, MATRIX_RAIN_SHEET, BEAM_SHEET, PHOENIX_SHEET, IMPLODE_SHEET, SMOKE_SHEET, FOLD_SHEET.
    for (id, w, h) in [
        ("scuffle", 32, 32),
        ("matrix-rain", 32, 128),
        ("beam", 32, 128),
        ("phoenix", 24, 32),
        ("implode", 16, 16),
        ("smoke", 24, 24),
        ("fold", 32, 16),
    ] {
        art.register_sheet(
            &pa_assets::effect_sheet_id(id),
            png(&format!("art/served/art/effect/{id}.png")),
            w,
            h,
            None,
        );
    }
    // kartArt.ts: every vehicle is 40x32, two rows (back half, front half).
    for id in [
        "car-red",
        "car-blue",
        "car-yellow",
        "car-green",
        "car-orange",
        "car-violet",
        "car-cyan",
        "car-pink",
    ] {
        art.register_sheet(
            &pa_assets::vehicle_sheet_id(id),
            png(&format!("art/served/art/vehicle/{id}.png")),
            40,
            32,
            None,
        );
    }
}

/// Fills `view` with the script's characters, pets, karts and slicks (replacing what it had).
pub fn apply(view: &mut SceneView, script: &Value) {
    view.characters.clear();
    view.pets.clear();
    view.karts.clear();
    view.slicks.clear();
    for c in script["chars"].as_array().into_iter().flatten() {
        let id = c["id"].as_i64().unwrap() as i32;
        let mut v = character(
            id,
            num(c, "x"),
            num(c, "y"),
            c["skin"].as_str().unwrap_or("char_0"),
        );
        v.dir = dir_of(&c["dir"]);
        v.state = CharacterState::parse(c["state"].as_str().unwrap_or("idle"));
        v.pose = CharacterPose::parse(c["pose"].as_str().unwrap_or("idle"))
            .unwrap_or(CharacterPose::Idle);
        v.clock.frame = num(c, "frame") as u32;
        v.afk = c["afk"].as_bool().unwrap_or(false);
        v.helmet = c["helmet"].as_str().unwrap_or("").to_owned();
        v.bubble_type = c["bubbleType"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        v.bubble_timer = num(c, "bubbleTimer");
        v.warp.effect = c["matrixEffect"].as_str().and_then(WarpPhase::from_synced);
        v.warp.timer_s = num(c, "matrixEffectTimer");
        v.warp_style = c["warpStyle"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        view.characters.insert(id, v);
    }
    for p in script["pets"].as_array().into_iter().flatten() {
        let id = p["id"].as_i64().unwrap() as i32;
        let kind = PetKind::parse(p["kind"].as_str().unwrap_or("dog")).unwrap_or(PetKind::Dog);
        let mut v = pet(id, num(p, "x"), num(p, "y"), kind, num(p, "variant") as u8);
        v.dir = dir_of(&p["dir"]);
        v.state = PetState::parse(p["state"].as_str().unwrap_or("idle")).unwrap_or(PetState::Idle);
        v.frame = num(p, "frame") as u8;
        v.effect = p["effect"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        v.effect_timer = num(p, "effectTimer");
        v.rest_lift = num(p, "restLift") as u16;
        v.scuffle_partner = p["scufflePartnerId"]
            .as_i64()
            .filter(|n| *n != 0)
            .map(|n| n as i32);
        view.pets.insert(id, v);
    }
    for k in script["karts"].as_array().into_iter().flatten() {
        let id = k["id"].as_i64().unwrap() as i32;
        let mut v = kart(id, num(k, "x"), num(k, "y"), num(k, "heading"));
        v.driver_id = k["driverId"].as_i64().unwrap_or(0) as i32;
        v.sliding = k["sliding"].as_bool().unwrap_or(false);
        v.art = num(k, "art") as u8;
        let snap = KartSnap {
            tx: num(k, "x"),
            ty: num(k, "y"),
            vx: 0.0,
            vy: 0.0,
            heading: num(k, "heading"),
            snap_at_ms: 0.0,
        };
        v.snap = snap;
        v.drawn = Kart::at(&snap);
        view.karts.insert(id, v);
    }
    view.slicks = script["slicks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_u64().map(|n| n as u32))
        .collect();
    let _ = Pawn::at(0.0, 0.0);
}
