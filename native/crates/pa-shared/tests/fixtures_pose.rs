//! Golden fixtures for poses, specs, cadence, warp, orientation and the template store.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_shared::cadence::{self, PawnKind};
use pa_shared::layout::{
    cell_orientation, orientation_of, quarter_turns_of, turn_facing, turned_extent,
};
use pa_shared::posesel::{self, ToolCaps};
use pa_shared::spec::{self, CharacterSpec};
use pa_shared::templates::{TemplateData, TemplateStore};
use pa_shared::{enums, js, pose, warp};
use serde_json::{Value, json};

fn spec_of(v: &Value) -> Option<CharacterSpec> {
    if v.is_null() {
        None
    } else {
        Some(CharacterSpec::from_wire(v).expect("fixture spec decodes"))
    }
}

/// The JS number a fixture value stands for (`undefined` arrives as `null` here).
fn num(v: &Value) -> f64 {
    js::to_number(v)
}

fn opt_num(v: &Value) -> Option<f64> {
    if v.is_null() { None } else { Some(num(v)) }
}

/// SHAREDLOGIC-25: every pose x sheet width x frame x spec of `pose.json`, `standColumn`,
/// `poseChain` and `sheetRowForDir`.
#[test]
fn sharedlogic_25_pose_to_column() {
    let root = load("sharedlogic/pose.json");
    let specs = root["specs"].as_object().unwrap();
    let mut checked = 0usize;
    for row in cases(&root, "rows") {
        let name = row["spec"].as_str().unwrap();
        // `undefinedSpec` is recorded as `undefined`, which decodes away: no spec, the default.
        let spec = specs.get(name).and_then(spec_of);
        let (pose_name, avail) = (
            row["pose"].as_str().unwrap(),
            row["available"].as_u64().unwrap() as u32,
        );
        let frames: Vec<i64> = row["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_f64().unwrap() as i64)
            .collect();
        let cols = row["cols"].as_array().unwrap();
        let synth = row["synthSit"].as_array().unwrap();
        for (i, f) in frames.iter().enumerate() {
            let got = pose::pose_frame(spec.as_ref(), pose_name, *f, avail);
            assert_eq!(
                (u64::from(got.col), got.synth_sit),
                (cols[i].as_u64().unwrap(), synth[i].as_bool().unwrap()),
                "poseFrame({name}, {pose_name:?}, frame {f}, available {avail})"
            );
            checked += 1;
        }
        assert_eq!(
            u64::from(pose::pose_playback_length(spec.as_ref(), pose_name, avail)),
            row["playbackLength"].as_u64().unwrap(),
            "posePlaybackLength({name}, {pose_name:?}, {avail})"
        );
    }
    assert!(checked > 70_000, "only {checked} cells compared");
    for c in cases(&root, "sheetRowForDir") {
        assert_eq!(
            u64::from(pose::sheet_row_for_dir(num(&c["input"]) as i32)),
            c["expect"].as_u64().unwrap()
        );
    }
    for (name, want) in root["poseChain"].as_object().unwrap() {
        let got = pose::pose_chain(name);
        let want: Vec<&str> = want
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(got, want, "poseChain({name:?})");
    }
    for (name, want) in root["standColumn"].as_object().unwrap() {
        let spec = spec_of(&specs[name]);
        let got = pose::stand_column(spec.as_ref().unwrap_or(spec::default_character_spec()));
        assert_eq!(
            u64::from(got),
            want["value"].as_u64().unwrap(),
            "standColumn({name})"
        );
    }
    for sheet in root["realSheets"].as_array().unwrap() {
        let w = sheet["widthPx"].as_u64().unwrap() as u32;
        let fw = sheet["frame"]["w"].as_u64().unwrap() as u32;
        assert_eq!(
            u64::from(pose::sheet_columns(w, fw)),
            sheet["available"].as_u64().unwrap(),
            "{sheet}"
        );
    }
}

/// SHAREDLOGIC-26: the tolerant resolvers over junk, strings as numbers, `-0`, 1e308.
#[test]
fn sharedlogic_26_resolve_spec_and_pet_config() {
    let root = load("sharedlogic/spec.json");
    for c in cases(&root, "resolveCharacterSpec") {
        let input = c.get("input");
        let got = spec::resolve_character_spec(input).to_json();
        assert_json_eq(
            &format!("resolveCharacterSpec({})", c["input"]),
            &got,
            &c["expect"],
        );
    }
    for c in cases(&root, "resolvePetConfig") {
        let got = spec::resolve_pet_config(c.get("input")).to_json();
        assert_json_eq(
            &format!("resolvePetConfig({})", c["input"]),
            &got,
            &c["expect"],
        );
    }
    for c in cases(&root, "specFrameCount") {
        let s = CharacterSpec::from_wire(&c["input"]).expect("spec");
        assert_eq!(
            u64::from(spec::spec_frame_count(&s)),
            c["expect"].as_u64().unwrap()
        );
    }
    // The defaults are the recorded constants.
    let k = load("sharedlogic/constants.json");
    let cs = &k["modules"]["office/sprites/characterSpec"];
    assert_json_eq(
        "DEFAULT_CHARACTER_SPEC",
        &spec::default_character_spec().to_json(),
        &cs["DEFAULT_CHARACTER_SPEC"],
    );
    assert_json_eq(
        "PET_SPRITE_SPEC",
        &spec::pet_sprite_spec().to_json(),
        &cs["PET_SPRITE_SPEC"],
    );
    assert_json_eq(
        "DEFAULT_PET_CONFIG",
        &spec::DEFAULT_PET_CONFIG.to_json(),
        &cs["DEFAULT_PET_CONFIG"],
    );
    assert_eq!(
        u64::from(spec::MAX_SHEET_CELLS),
        cs["MAX_SHEET_CELLS"].as_u64().unwrap()
    );
}

/// SHAREDLOGIC-28/29: cadences, preview cadences, pet poses, the fallback character pose and the
/// tool taxonomy, from the recorded provider capabilities.
#[test]
fn sharedlogic_28_29_cadence_and_pose_selection() {
    let root = load("sharedlogic/cadence.json");
    let kind = |s: &str| {
        if s == "pet" {
            PawnKind::Pet
        } else {
            PawnKind::Character
        }
    };
    for c in cases(&root, "poseFrameMs") {
        let i = &c["input"];
        let got = cadence::pose_frame_ms_str(
            i["pose"].as_str().unwrap(),
            kind(i["kind"].as_str().unwrap()),
        );
        assert_eq!(u64::from(got), c["expect"].as_u64().unwrap(), "{i}");
    }
    for c in cases(&root, "previewFrameMs") {
        let i = &c["input"];
        let got = cadence::preview_frame_ms_str(
            i["pose"].as_str().unwrap(),
            kind(i["kind"].as_str().unwrap()),
        );
        assert_eq!(u64::from(got), c["expect"].as_u64().unwrap(), "{i}");
    }
    for c in cases(&root, "petPose") {
        assert_eq!(
            posesel::pet_pose(c["input"]["state"].as_str().unwrap_or("\u{0}")),
            c["expect"].as_str().unwrap(),
            "{}",
            c["input"]
        );
    }
    let caps = ToolCaps::from_message(&root["meta"]["providerCapabilities"]);
    for c in cases(&root, "getCharacterPose") {
        let i = &c["input"];
        let appliance = i["appliance"]
            .as_str()
            .and_then(enums::ApplianceKind::parse);
        let got = posesel::character_pose(
            i["state"].as_str().unwrap(),
            i["tool"].as_str(),
            !i["atPointId"].is_null(),
            appliance,
            &caps,
        );
        assert_eq!(got, c["expect"].as_str().unwrap(), "{i}");
    }
    for c in cases(&root, "isReadingToolName") {
        assert_eq!(
            caps.is_reading_tool_name(c["input"].as_str()),
            c["expect"],
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "isSubagentToolName") {
        assert_eq!(
            caps.is_subagent_tool_name(c["input"].as_str()),
            c["expect"],
            "{}",
            c["input"]
        );
    }
    let k = load("sharedlogic/constants.json");
    let pc = &k["modules"]["office/poseCadence"];
    for (p, ms) in pc["CHARACTER_POSE_FRAME_MS"].as_object().unwrap() {
        assert_eq!(
            u64::from(cadence::pose_frame_ms_str(p, PawnKind::Character)),
            ms.as_u64().unwrap(),
            "{p}"
        );
    }
    for (p, ms) in pc["PET_POSE_FRAME_MS"].as_object().unwrap() {
        assert_eq!(
            u64::from(cadence::pose_frame_ms_str(p, PawnKind::Pet)),
            ms.as_u64().unwrap(),
            "{p}"
        );
    }
    assert_eq!(
        u64::from(cadence::PREVIEW_FALLBACK_FRAME_MS),
        pc["PREVIEW_FALLBACK_FRAME_MS"].as_u64().unwrap()
    );
    assert_eq!(
        u64::from(cadence::PREVIEW_SLOWDOWN),
        pc["PREVIEW_SLOWDOWN"].as_u64().unwrap()
    );
}

/// SHAREDLOGIC-30: warp styles and the shared curves.
#[test]
fn sharedlogic_30_warp() {
    let root = load("sharedlogic/warp.json");
    for c in cases(&root, "warpStyle") {
        let st = warp::warp_style(c["input"].as_str().unwrap_or(""));
        let e = &c["expect"];
        assert_eq!(
            (
                e["id"].as_str().unwrap(),
                e["label"].as_str().unwrap(),
                e["durationSec"].as_f64().unwrap()
            ),
            (st.id, st.label, st.duration_sec)
        );
        assert_eq!(e["sheet"]["id"], st.sheet.id);
        assert_eq!(
            e["sheet"]["frameW"].as_u64().unwrap(),
            u64::from(st.sheet.frame_w)
        );
        assert_eq!(
            e["sheet"]["frameH"].as_u64().unwrap(),
            u64::from(st.sheet.frame_h)
        );
        assert_eq!(
            e["sheet"]["frames"].as_u64().unwrap(),
            u64::from(st.sheet.frames)
        );
    }
    for c in cases(&root, "isWarpStyleId") {
        assert_eq!(
            c["input"].as_str().is_some_and(warp::is_warp_style_id),
            c["expect"],
            "{}",
            c["input"]
        );
    }
    for c in cases(&root, "warpProgress") {
        let style = warp::warp_style(c["input"]["warpStyle"].as_str().unwrap_or(""));
        let got = warp::warp_progress(num(&c["input"]["matrixEffectTimer"]), style);
        assert_eq!(got, c["expect"].as_f64().unwrap(), "{}", c["input"]);
    }
    let mut nan_seen = 0;
    for c in cases(&root, "matrixRainScrollY") {
        let got =
            warp::matrix_rain_scroll_y(num(&c["input"]["progress"]), num(&c["input"]["frameH"]));
        match c["expect"].as_f64() {
            Some(want) => assert_eq!(got, want, "{}", c["input"]),
            None => {
                assert!(got.is_nan(), "{}", c["input"]);
                nan_seen += 1;
            }
        }
    }
    assert!(nan_seen > 0);
    for c in cases(&root, "matrixRainDim") {
        let got = warp::matrix_rain_dim(
            num(&c["input"]["id"]),
            num(&c["input"]["matrixEffectTimer"]),
        );
        assert_eq!(got, c["expect"].as_f64().unwrap(), "{}", c["input"]);
    }
    let k = load("sharedlogic/constants.json");
    let fx = &k["modules"]["office/effects"];
    for (w, g) in fx["WARP_STYLES"]
        .as_array()
        .unwrap()
        .iter()
        .zip(warp::warp_styles())
    {
        assert_eq!(w["id"], g.id);
        assert_eq!(w["durationSec"].as_f64().unwrap(), g.duration_sec);
    }
    for (w, g) in fx["EFFECT_SHEETS"]
        .as_array()
        .unwrap()
        .iter()
        .zip(warp::EFFECT_SHEETS)
    {
        assert_eq!(
            (
                w["id"].as_str().unwrap(),
                w["frameW"].as_u64().unwrap(),
                w["frameH"].as_u64().unwrap(),
                w["frames"].as_u64().unwrap()
            ),
            (
                g.id,
                u64::from(g.frame_w),
                u64::from(g.frame_h),
                u64::from(g.frames)
            )
        );
    }
    assert_eq!(
        fx["MATRIX_RAIN_BAND_PX"].as_f64().unwrap(),
        warp::MATRIX_RAIN_BAND_PX
    );
    assert_eq!(fx["BEAM_BAND_PX"].as_f64().unwrap(), warp::BEAM_BAND_PX);
    assert_eq!(fx["DEFAULT_WARP_STYLE"], warp::DEFAULT_WARP_STYLE);
}

/// SHAREDLOGIC-13: the orientation algebra over masks, angles and sizes (f64 results, exact).
#[test]
fn sharedlogic_13_orientation() {
    let root = load("sharedlogic/orientation.json");
    let o = |x: pa_shared::layout::Orientation| json!({"flipX": x.flip_x, "flipY": x.flip_y, "angle": x.angle});
    for c in cases(&root, "cellOrientation") {
        assert_json_eq(
            &format!("cellOrientation({})", c["input"]),
            &o(cell_orientation(num(&c["input"]))),
            &c["expect"],
        );
    }
    for c in cases(&root, "orientationOf") {
        let i = &c["input"];
        let got = orientation_of(
            i["h"].as_bool().unwrap_or(false),
            i["v"].as_bool().unwrap_or(false),
            i["d"].as_bool().unwrap_or(false),
        );
        assert_json_eq(&format!("orientationOf({i})"), &o(got), &c["expect"]);
    }
    for c in cases(&root, "quarterTurnsOf") {
        let got = quarter_turns_of(opt_num(&c["input"]));
        assert_eq!(
            got.map(u64::from),
            c["expect"].as_u64(),
            "quarterTurnsOf({})",
            c["input"]
        );
    }
    let mut n = 0;
    for c in cases(&root, "turnedExtent") {
        let i = &c["input"];
        let (w, h) = turned_extent(num(&i["w"]), num(&i["h"]), opt_num(&i["angle"]));
        match (c["expect"]["w"].as_f64(), c["expect"]["h"].as_f64()) {
            (Some(ew), Some(eh)) => assert_eq!((w, h), (ew, eh), "turnedExtent({i})"),
            _ => assert!(w.is_nan() && h.is_nan(), "turnedExtent({i}) expected NaN"),
        }
        n += 1;
    }
    assert_eq!(n, 1035);
    for c in cases(&root, "turnFacing") {
        let i = &c["input"];
        let got = turn_facing(num(&i["dir"]) as i32, opt_num(&i["angle"]));
        assert_eq!(
            f64::from(got),
            c["expect"].as_f64().unwrap(),
            "turnFacing({i})"
        );
    }
}

/// SHAREDLOGIC-27: the template store through the recorded four-step sequence.
#[test]
fn sharedlogic_27_template_store() {
    let root = load("sharedlogic/spritedata.json");
    let chars = load("inputs/characterSpritesLoaded.json");
    let pets = load("inputs/petSpritesLoaded.json");
    let entries: Vec<(String, TemplateData)> = chars["characters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_owned(),
                TemplateData::from_wire(&c["data"]),
            )
        })
        .collect();
    let pet_list = |k: &str| -> Vec<TemplateData> {
        pets[k]
            .as_array()
            .unwrap()
            .iter()
            .map(TemplateData::from_wire)
            .collect()
    };

    let seq = cases(&root, "sequence");
    let mut store = TemplateStore::new();
    // Step 0: before any load.
    let s0 = &seq[0];
    assert!(store.skin_ids().is_empty() && store.character_templates().is_none());
    assert_eq!(store.first_skin_id(), s0["firstSkinId"].as_str().unwrap());
    assert_eq!(
        store.loaded_character_count() as u64,
        s0["loadedCharacterCount"].as_u64().unwrap()
    );
    assert_json_eq(
        "skinSpecUnknown",
        &store.skin_spec("char_0").to_json(),
        &s0["skinSpecUnknown"],
    );
    assert_eq!(store.character_size("char_0"), (16, 32));
    assert_json_eq(
        "petSpecUnloaded",
        &store.pet_spec("dog", 0).to_json(),
        &s0["petSpecUnloaded"]["value"],
    );
    assert_eq!(
        store.loaded_pet_variant_count("dog") as u64,
        s0["petCountUnloaded"].as_u64().unwrap()
    );

    let check = |store: &TemplateStore, snap: &Value| {
        let label = snap["label"].as_str().unwrap();
        let ids: Vec<&str> = snap["skinIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(store.skin_ids(), ids, "{label}");
        assert_eq!(
            store.first_skin_id(),
            snap["firstSkinId"].as_str().unwrap(),
            "{label}"
        );
        assert_eq!(
            store.loaded_character_count() as u64,
            snap["loadedCharacterCount"].as_u64().unwrap(),
            "{label}"
        );
        for (id, want) in snap["specs"].as_object().unwrap() {
            assert_json_eq(
                &format!("{label}: getSkinSpec({id})"),
                &store.skin_spec(id).to_json(),
                want,
            );
        }
        for (id, want) in snap["sizes"].as_object().unwrap() {
            let (w, h) = store.character_size(id);
            assert_eq!(
                (u64::from(w), u64::from(h)),
                (want["w"].as_u64().unwrap(), want["h"].as_u64().unwrap()),
                "{label}: size {id}"
            );
        }
        for (key, want) in snap["petSpecs"].as_object().unwrap() {
            let (k, v) = key.split_once(':').unwrap();
            let got = store.pet_spec(k, v.parse().unwrap()).to_json();
            assert_json_eq(&format!("{label}: getPetSpec({key})"), &got, &want["value"]);
        }
        for (k, want) in snap["petCounts"].as_object().unwrap() {
            assert_eq!(
                store.loaded_pet_variant_count(k) as u64,
                want.as_u64().unwrap(),
                "{label}: count {k}"
            );
        }
        for (key, want) in snap["petConfigs"].as_object().unwrap() {
            let (k, v) = key.split_once(':').unwrap();
            assert_json_eq(
                &format!("{label}: getPetConfig({key})"),
                &store.pet_config(k, v.parse().unwrap()).to_json(),
                &want["value"],
            );
        }
        let roster = store.pet_roster();
        let want = snap["petRoster"].as_array().unwrap();
        assert_eq!(roster.len(), want.len(), "{label}: roster");
        for (g, w) in roster.iter().zip(want) {
            assert_eq!(
                (g.kind.as_str(), g.variant as u64),
                (w["kind"].as_str().unwrap(), w["variant"].as_u64().unwrap())
            );
            assert_eq!(g.data.name.as_deref(), w["data"]["name"].as_str());
            assert_json_eq(
                "roster spec",
                &g.data.spec.as_ref().unwrap().to_json(),
                &w["data"]["spec"],
            );
        }
        for (key, want) in snap["petPlayback"].as_object().unwrap() {
            let mut it = key.split(':');
            let (k, v, p) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
            let got = store.pet_pose_playback_length(k, v.parse().unwrap(), p, None);
            assert_eq!(
                u64::from(got),
                want["value"].as_u64().unwrap(),
                "{label}: playback {key}"
            );
        }
    };

    store.set_character_templates(entries);
    store.set_pet_templates(pet_list("dogs"), pet_list("cats"), pet_list("birds"));
    check(&store, &seq[1]);
    // The two upserts of the generator: an append and a replace in place.
    let first_spec = store.character_templates().unwrap()[0].1.spec.clone();
    store.upsert_character_template(
        "pa:fixtureuser",
        TemplateData {
            spec: first_spec,
            name: Some("fixtureuser".into()),
            ..TemplateData::default()
        },
    );
    let walk_only = json!({"spec":{"frame":{"w":16,"h":32},"tracks":[{"name":"walk","frames":3,"play":"pingpong"}]},"name":"replaced"});
    store.upsert_character_template("char_1", TemplateData::from_wire(&walk_only));
    check(&store, &seq[2]);
    store.remove_character_template("pa:fixtureuser");
    store.remove_character_template("does-not-exist");
    check(&store, &seq[3]);
}
