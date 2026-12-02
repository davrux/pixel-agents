//! The edit model against the TypeScript original (acceptance 1 and 2): scripted sessions recorded
//! from `CharacterEditor.ts` (`native/oracle/pa-editor/gen.mts`), replayed step by step with a
//! state snapshot compared after each one, plus the pure tables.
#![allow(missing_docs)]

use std::path::PathBuf;
use std::sync::Mutex;

use pa_editor::Category;
use pa_editor::import::{ImportPlan, PickedFile, apply_import, confirm_message, plan_import};
use pa_editor::model::{
    AGENT_TRACKS, Carry, Dir, EditSession, PET_TRACKS, Template, Work, derive_spec_tracks,
    frame_label_for, new_char_id, sanitize_name, spec_slots,
};
use pa_editor::sprite::{
    Frame, PixelRect, clipboard, copy_region, paste_region, rect_from_corners,
};
use pa_shared::spec::{CharacterSpec, PetBehaviors};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The clipboard is process-global (as in the TS), so tests that touch it take turns.
static CLIP: Mutex<()> = Mutex::new(());

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn load(name: &str) -> Value {
    let p = fixtures().join(name);
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

fn frames_from(v: &Value) -> Vec<Frame> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let rows: Vec<Vec<String>> = f
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    r.as_array()
                        .unwrap()
                        .iter()
                        .map(|c| c.as_str().unwrap().to_owned())
                        .collect()
                })
                .collect();
            Frame::from_rows(&rows)
        })
        .collect()
}

fn template_from(t: &Value) -> Template {
    let d = &t["data"];
    Template {
        id: t["id"].as_str().unwrap().to_owned(),
        name: d.get("name").and_then(Value::as_str).map(str::to_owned),
        spec: d.get("spec").and_then(CharacterSpec::from_wire),
        pet_config: d.get("petConfig").filter(|c| !c.is_null()).cloned(),
        work: Work {
            down: frames_from(&d["down"]),
            up: frames_from(&d["up"]),
            right: frames_from(&d["right"]),
            left: d.get("left").map(frames_from),
        },
    }
}

fn category(key: &str) -> Category {
    Category::from_key(key).unwrap()
}

fn dir_of(s: &str) -> Dir {
    Dir::ALL.into_iter().find(|d| d.key() == s).unwrap()
}

fn sha(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn png_summary(png: &[u8]) -> Value {
    let img = pa_media::png::decode_png(png, Default::default()).expect("the PNG decodes");
    let mut h = Sha256::new();
    h.update(&img.pixels);
    serde_json::json!({
        "width": img.width, "height": img.height,
        "rgbaSha256": h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>(),
    })
}

fn snapshot_matches(s: &EditSession, restarts: u32, want: &Value, ctx: &str) {
    let w = &s.work;
    assert_eq!(s.w as u64, want["W"].as_u64().unwrap(), "{ctx}: W");
    assert_eq!(s.h as u64, want["H"].as_u64().unwrap(), "{ctx}: H");
    assert_eq!(s.dirty, want["dirty"].as_bool().unwrap(), "{ctx}: dirty");
    assert_eq!(
        s.frame as u64,
        want["frame"].as_u64().unwrap(),
        "{ctx}: frame"
    );
    assert_eq!(s.dir.key(), want["dir"].as_str().unwrap(), "{ctx}: dir");
    let sel = s.selection.map_or(
        Value::Null,
        |r: PixelRect| serde_json::json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h}),
    );
    assert_eq!(sel, want["selection"], "{ctx}: selection");
    assert_eq!(
        s.preview_pose,
        want["previewPose"].as_str().unwrap(),
        "{ctx}: pose"
    );
    assert_eq!(
        restarts as u64,
        want["previewRestarts"].as_u64().unwrap(),
        "{ctx}: restarts"
    );
    assert_eq!(
        s.name
            .as_deref()
            .map_or(Value::Null, |n| Value::String(n.to_owned())),
        want["name"],
        "{ctx}: name"
    );
    assert_eq!(s.id, want["id"].as_str().unwrap(), "{ctx}: id");
    assert_eq!(s.spec.to_json(), want["spec"], "{ctx}: spec");
    assert_eq!(
        s.pet_config.map_or(Value::Null, |p| p.to_json()),
        want["petConfig"],
        "{ctx}: petConfig"
    );
    let counts = serde_json::json!([
        w.down.len(),
        w.up.len(),
        w.right.len(),
        w.left.as_ref().map(Vec::len)
    ]);
    assert_eq!(counts, want["counts"], "{ctx}: counts");
    assert_eq!(
        sha(&serde_json::to_string(&w.to_json()).unwrap()),
        want["workHash"].as_str().unwrap(),
        "{ctx}: pixels"
    );
    let seq: Vec<u64> = s
        .pose_frames(&s.preview_pose)
        .iter()
        .map(|&i| i as u64)
        .collect();
    let want_seq: Vec<u64> = want["poseSeq"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(seq, want_seq, "{ctx}: pose sequence");
    assert_eq!(
        u64::from(s.preview_frame_ms(&s.preview_pose)),
        want["previewMs"].as_u64().unwrap(),
        "{ctx}: preview ms"
    );
}

#[test]
fn editor_2_scripted_sessions_match_the_typescript_step_by_step() {
    let _g = CLIP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clipboard::clear();
    let fx = load("editor_ops.json");
    let mut steps_run = 0;
    for sc in fx["scenarios"].as_array().unwrap() {
        let name = sc["name"].as_str().unwrap();
        let cat = category(sc["cat"].as_str().unwrap());
        let tpls: Vec<Template> = sc["templates"]
            .as_array()
            .unwrap()
            .iter()
            .map(template_from)
            .collect();
        let mut session: Option<EditSession> = None;
        let mut restarts_base = 0u32;
        let mut carry = Carry::default();
        for (n, step) in sc["steps"].as_array().unwrap().iter().enumerate() {
            let op = &step["op"];
            let kind = op["op"].as_str().unwrap();
            let ctx = format!("{name} #{n} {kind}");
            let mut statuses: Vec<String> = Vec::new();
            let mut extra = serde_json::Map::new();
            macro_rules! s {
                () => {
                    session.as_mut().expect("a session is open")
                };
            }
            let replace =
                |old: Option<EditSession>, new: EditSession, base: &mut u32, carry: &mut Carry| {
                    if let Some(o) = old {
                        *base += o.preview_restarts;
                        *carry = o.carry();
                    }
                    new
                };
            match kind {
                "load" => {
                    let t = &tpls[op["index"].as_u64().unwrap() as usize];
                    let new = EditSession::from_template(cat, t, &carry);
                    session = Some(replace(session.take(), new, &mut restarts_base, &mut carry));
                }
                "new" => {
                    let ids: Vec<String> = tpls.iter().map(|t| t.id.clone()).collect();
                    let new = EditSession::blank(cat, &new_char_id(&ids), &carry);
                    session = Some(replace(session.take(), new, &mut restarts_base, &mut carry));
                }
                "copy" => {
                    let ids: Vec<String> = tpls.iter().map(|t| t.id.clone()).collect();
                    let src = &tpls[op["index"].as_u64().unwrap() as usize];
                    let new = EditSession::copy_of(cat, &new_char_id(&ids), src, &carry);
                    session = Some(replace(session.take(), new, &mut restarts_base, &mut carry));
                }
                "size" => {
                    if let Err(e) =
                        s!().commit_size(op["w"].as_str().unwrap(), op["h"].as_str().unwrap())
                    {
                        statuses.push(e);
                    }
                }
                "add" => {
                    if let Err(e) = s!().add_track_frame(op["name"].as_str().unwrap()) {
                        statuses.push(e);
                    }
                }
                "remove" => {
                    s!().remove_track_frame(op["name"].as_str().unwrap());
                }
                "play" => s!().toggle_track_play(op["name"].as_str().unwrap()),
                "pose" => s!().set_preview_pose(op["name"].as_str().unwrap()),
                "poseOptions" => {
                    let o = s!().pose_options();
                    extra.insert(
                        "options".into(),
                        Value::Array(
                            o.into_iter()
                                .map(|(a, b)| serde_json::json!([a, b]))
                                .collect(),
                        ),
                    );
                }
                "dir" => s!().set_dir(dir_of(op["dir"].as_str().unwrap())),
                "frame" => s!().frame = op["i"].as_u64().unwrap() as usize,
                "ensureLeft" => s!().ensure_left(),
                "name" => {
                    let field = s!().set_name(op["value"].as_str().unwrap());
                    extra.insert("field".into(), Value::String(field));
                }
                "clear" => s!().clear_current_frame(),
                "select" => {
                    s!().selection = Some(PixelRect {
                        x: op["x"].as_i64().unwrap() as i32,
                        y: op["y"].as_i64().unwrap() as i32,
                        w: op["w"].as_i64().unwrap() as i32,
                        h: op["h"].as_i64().unwrap() as i32,
                    });
                }
                "copyRegion" => {
                    s!().copy_selection();
                }
                "paste" => statuses.push(s!().paste()),
                "config" => {
                    let b = &op["behaviors"];
                    s!().apply_pet_config(
                        op["active"].as_bool().unwrap(),
                        op["min"].as_str().unwrap(),
                        op["max"].as_str().unwrap(),
                        op["conc"].as_str().unwrap(),
                        PetBehaviors {
                            rest: b["rest"].as_bool().unwrap(),
                            chase: b["chase"].as_bool().unwrap(),
                            flee: b["flee"].as_bool().unwrap(),
                            feed_drink: b["feedDrink"].as_bool().unwrap(),
                            talk: b["talk"].as_bool().unwrap(),
                        },
                    );
                }
                "save" => {
                    let sess = s!();
                    let ans = &op["answer"];
                    match sess.prepare_save() {
                        Err(e) => {
                            statuses.push(e);
                            extra.insert("timers".into(), serde_json::json!([]));
                        }
                        Ok(()) => {
                            let png = sess.sheet_png().unwrap();
                            let header = sess.sheet_header();
                            let parsed: Value = serde_json::from_str(&header).unwrap();
                            extra.insert(
                                "saved".into(),
                                serde_json::json!({
                                    "name": sess.id,
                                    "png": png_summary(&png),
                                    "sheet": {
                                        "name": parsed["name"], "spec": parsed.get("spec").cloned().unwrap_or(Value::Null),
                                        "petConfig": parsed.get("petConfig").cloned().unwrap_or(Value::Null),
                                    },
                                }),
                            );
                            let want_reqs = &step["extra"]["requests"];
                            // The request's header is exactly JSON.stringify({name, spec?, petConfig?}).
                            assert_eq!(
                                want_reqs[0]["headers"]["x-pixel-sheet"].as_str().unwrap(),
                                header,
                                "{ctx}: x-pixel-sheet"
                            );
                            assert_eq!(
                                want_reqs[0]["headers"]["content-type"], "application/octet-stream",
                                "{ctx}: content-type"
                            );
                            let outcome = pa_editor::save_answer(
                                ans.get("status").and_then(Value::as_u64).map(|s| s as u16),
                                ans.get("body").map(|b| b.to_string()).as_deref(),
                                ans.get("throws").and_then(Value::as_str),
                            );
                            match outcome {
                                Ok(()) => {
                                    statuses.push(sess.saved_ok());
                                    extra.insert("timers".into(), serde_json::json!([250]));
                                }
                                Err(e) => {
                                    statuses.push(format!("Not saved: {e}"));
                                    extra.insert("timers".into(), serde_json::json!([]));
                                }
                            }
                        }
                    }
                }
                "export" => {
                    let sess = s!();
                    sess.ensure_left();
                    let png = sess.sheet_png().unwrap();
                    let mut downloads = vec![serde_json::json!({
                        "name": format!("{}.png", sess.export_stem()), "type": "image/png", "png": png_summary(&png)
                    })];
                    if !sess.is_default_layout() {
                        downloads.push(serde_json::json!({
                            "name": format!("{}.json", sess.export_stem()), "type": "application/json",
                            "text": sess.export_manifest(),
                        }));
                    }
                    statuses.push(sess.export_status().to_owned());
                    extra.insert("downloads".into(), Value::Array(downloads));
                }
                "import" => {
                    let picked: Vec<PickedFile> = op["files"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|f| PickedFile {
                            name: f["name"].as_str().unwrap().to_owned(),
                            mime: f["type"].as_str().unwrap().to_owned(),
                            bytes: match f.get("file") {
                                Some(p) => {
                                    std::fs::read(fixtures().join("png").join(p.as_str().unwrap()))
                                        .unwrap()
                                }
                                None => f
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .as_bytes()
                                    .to_vec(),
                            },
                        })
                        .collect();
                    let sess = s!();
                    match plan_import(sess, &picked) {
                        Err(e) => statuses.push(e),
                        Ok(plan) => {
                            let plan: ImportPlan = plan;
                            extra.insert(
                                "confirm".into(),
                                serde_json::json!([{"message": confirm_message(sess, &plan),
                                    "opts": {"danger": true, "confirmLabel": "Replace"}}]),
                            );
                            if op["confirm"].as_bool().unwrap() {
                                statuses.push(apply_import(sess, &plan));
                            }
                        }
                    }
                    if !extra.contains_key("confirm") {
                        extra.insert("confirm".into(), serde_json::json!([]));
                    }
                }
                "reload" => {
                    let sess = s!();
                    let id = sess.id.clone();
                    if let Some(t) = tpls.iter().find(|t| t.id == id) {
                        sess.reload_from(t);
                    }
                }
                other => panic!("unknown op {other}"),
            }
            let sess = session.as_ref().unwrap();
            assert_eq!(
                statuses,
                step["statuses"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_owned())
                    .collect::<Vec<_>>(),
                "{ctx}: statuses"
            );
            for key in ["options", "field", "timers", "confirm"] {
                if let Some(w) = step["extra"].get(key) {
                    assert_eq!(extra.get(key), Some(w), "{ctx}: extra.{key}");
                }
            }
            if let Some(w) = step["extra"]
                .get("saved")
                .filter(|v| v.as_object().is_some_and(|o| !o.is_empty()))
            {
                assert_eq!(
                    extra.get("saved"),
                    Some(w),
                    "{ctx}: saved sheet and metadata"
                );
            }
            if let Some(w) = step["extra"].get("downloads") {
                let key = |v: &Value| v["name"].as_str().unwrap().to_owned();
                let mut want = w.as_array().unwrap().clone();
                want.sort_by_key(key);
                let mut got = extra["downloads"].as_array().unwrap().clone();
                got.sort_by_key(key);
                assert_eq!(got, want, "{ctx}: downloads");
            }
            snapshot_matches(
                sess,
                restarts_base + sess.preview_restarts,
                &step["snap"],
                &ctx,
            );
            steps_run += 1;
        }
    }
    assert!(steps_run >= 100, "ran {steps_run} steps");
}

#[test]
fn editor_30_track_tables_match_the_typescript() {
    let fx = load("editor_spec.json");
    for c in fx["cases"].as_array().unwrap() {
        let defs = if c["cat"] == "agent" {
            AGENT_TRACKS
        } else {
            PET_TRACKS
        };
        let n = c["frames"].as_u64().unwrap() as usize;
        let tracks = derive_spec_tracks(n, defs);
        let spec = CharacterSpec {
            frame_w: 16,
            frame_h: 32,
            tracks,
        };
        let got = spec.to_json();
        assert_eq!(got["tracks"], c["tracks"], "{} {n}: tracks", c["cat"]);
        let slots: Vec<Value> = spec_slots(&spec, defs)
            .into_iter()
            .map(|s| serde_json::json!({"name": s.name, "label": s.label, "start": s.start, "count": s.count, "play": s.play.as_str()}))
            .collect();
        assert_eq!(Value::Array(slots), c["slots"], "{} {n}: slots", c["cat"]);
        let labels: Vec<Value> = (0..n + 2)
            .map(|i| Value::String(frame_label_for(&spec, i, defs)))
            .collect();
        assert_eq!(
            Value::Array(labels),
            c["labels"],
            "{} {n}: labels",
            c["cat"]
        );
    }
}

#[test]
fn editor_34_names_are_sanitised_like_the_typescript() {
    let fx = load("editor_spec.json");
    for c in fx["sanitize"].as_array().unwrap() {
        assert_eq!(
            sanitize_name(c["input"].as_str().unwrap()),
            c["output"].as_str().unwrap(),
            "{:?}",
            c["input"]
        );
    }
}

#[test]
fn editor_40_preview_cadence_matches_the_typescript() {
    use pa_shared::cadence::{PawnKind, preview_frame_ms_str};
    let fx = load("editor_spec.json");
    for c in fx["previewMs"].as_array().unwrap() {
        let kind = if c["kind"] == "pet" {
            PawnKind::Pet
        } else {
            PawnKind::Character
        };
        assert_eq!(
            u64::from(preview_frame_ms_str(c["pose"].as_str().unwrap(), kind)),
            c["ms"].as_u64().unwrap(),
            "{} {}",
            c["kind"],
            c["pose"]
        );
    }
}

#[test]
fn editor_39_the_pixel_clipboard_matches_the_typescript() {
    let _g = CLIP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fx = load("pixel_selection.json");
    for c in fx["cases"].as_array().unwrap() {
        if c["kind"] == "rect" {
            let a: Vec<i32> = c["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect();
            let r = rect_from_corners(a[0], a[1], a[2], a[3]);
            assert_eq!(
                serde_json::json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h}),
                c["out"]
            );
            continue;
        }
        let sprite = frames_from(&Value::Array(vec![c["sprite"].clone()])).remove(0);
        let target = frames_from(&Value::Array(vec![c["target"].clone()])).remove(0);
        let r = &c["rect"];
        let rect = PixelRect {
            x: r["x"].as_i64().unwrap() as i32,
            y: r["y"].as_i64().unwrap() as i32,
            w: r["w"].as_i64().unwrap() as i32,
            h: r["h"].as_i64().unwrap() as i32,
        };
        let clip = copy_region(&sprite, rect);
        clipboard::set(clip.clone());
        for p in c["pastes"].as_array().unwrap() {
            let at = p["at"].as_array().unwrap();
            let mut t = target.clone();
            paste_region(
                &mut t,
                &clip,
                at[0].as_i64().unwrap() as i32,
                at[1].as_i64().unwrap() as i32,
            );
            let want = frames_from(&Value::Array(vec![p["out"].clone()])).remove(0);
            assert_eq!(t, want, "paste at {at:?}");
        }
    }
}

#[test]
fn editor_2_sheet_templates_match_the_typescript() {
    let fx = load("sheet_cells.json");
    for c in fx["cases"].as_array().unwrap() {
        let bytes =
            std::fs::read(fixtures().join("png").join(c["file"].as_str().unwrap())).unwrap();
        let img = pa_media::png::decode_png(&bytes, Default::default()).unwrap();
        let w = pa_editor::model::sheet_template(
            &img,
            c["frameW"].as_u64().unwrap() as u32,
            c["frameH"].as_u64().unwrap() as u32,
        );
        let left = w.left.as_ref().unwrap();
        assert_eq!(
            serde_json::json!([w.down.len(), w.up.len(), w.right.len(), left.len()]),
            c["counts"],
            "{}",
            c["name"]
        );
        let rows = |v: &[Frame]| {
            Value::Array(
                v.iter()
                    .map(|f| {
                        Value::Array(
                            f.to_rows()
                                .into_iter()
                                .map(|r| Value::Array(r.into_iter().map(Value::String).collect()))
                                .collect(),
                        )
                    })
                    .collect(),
            )
        };
        let json = serde_json::to_string(&Value::Array(vec![
            rows(&w.down),
            rows(&w.up),
            rows(&w.right),
            rows(left),
        ]))
        .unwrap();
        assert_eq!(sha(&json), c["hash"].as_str().unwrap(), "{}", c["name"]);
    }
}
