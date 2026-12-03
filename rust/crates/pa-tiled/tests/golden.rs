//! The Rust pipeline against fixtures the TypeScript one wrote (`tools/golden.mts`): every bundled
//! zone map, hand-made maps covering each notice and refusal, sanitize and migrate cases, and the
//! size check. Numbers compare by value (1 == 1.0, as JSON means them); uids are random on both
//! stacks and are compared as "a string is there", nothing more.

use std::path::{Path, PathBuf};

use pa_tiled::layout_migrate::migrate_layout;
use pa_tiled::layout_sanitize::sanitize_layout_value;
use pa_tiled::zone_import::finish_import;
use pa_tiled::zone_push::map_size_refusal;
use pa_tiled::{TiledRegistry, import_tmj_to_layout};
use pa_world::catalog::Catalog;
use pa_world::layout::Layout;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn tiled_dir() -> PathBuf {
    repo().join("assets/tiled")
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    let packed = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let text = miniz_oxide::inflate::decompress_to_vec(&packed).expect("raw deflate");
    serde_json::from_slice(&text).unwrap()
}

/// The catalog as the server builds it: every tileset plus the atlas manifest.
fn catalog() -> Catalog {
    let dir = tiled_dir();
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "tsj"))
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    let atlas = std::fs::read_to_string(dir.join("png/baked/atlas-furniture.json")).ok();
    Catalog::from_tilesets(&files, atlas.as_deref()).0
}

fn run_import(tmj: &Value, registry: &TiledRegistry, catalog: &Catalog) -> Value {
    let dir = tiled_dir();
    let mut read = |rel: &str| std::fs::read(dir.join(rel)).ok();
    let r = import_tmj_to_layout(tmj, registry, catalog, &mut read);
    let images: Vec<Value> = r
        .images
        .iter()
        .map(|i| {
            let sha: String = Sha256::digest(&i.bytes).iter().map(|b| format!("{b:02x}")).collect();
            json!({ "imageId": i.image_id, "label": i.label, "src": i.src, "bytes": i.bytes.len(), "sha256": sha })
        })
        .collect();
    let sanitized = finish_import(r.layout.clone());
    json!({
        "layout": r.layout,
        "images": images,
        "mapName": r.map_name,
        "notices": r.notices,
        "sanitized": sanitized,
    })
}

/// Numbers by value, uids as a placeholder.
fn normalize(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let v = if k == "uid" && v.is_string() {
                        json!("<uid>")
                    } else {
                        normalize(v)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        x => x.clone(),
    }
}

fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => diff(&format!("{path}.{k}"), p, q, out),
                    (p, q) => out.push(format!("{path}.{k}: ts {p:?} vs rs {q:?}")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), p, q, out);
            }
        }
        _ if a != b => {
            let s = |v: &Value| {
                let t = v.to_string();
                if t.len() > 300 { format!("{}…", &t[..300]) } else { t }
            };
            out.push(format!("{path}: ts {} vs rs {}", s(a), s(b)))
        }
        _ => {}
    }
}

fn assert_same(what: &str, ts: &Value, rs: &Value) {
    let mut d = Vec::new();
    diff("", &normalize(ts), &normalize(rs), &mut d);
    assert!(
        d.is_empty(),
        "{what}: {} difference(s):\n{}",
        d.len(),
        d[..d.len().min(20)].join("\n")
    );
}

#[test]
fn every_bundled_zone_imports_as_the_typescript_does() {
    let registry = TiledRegistry::load(&repo()).unwrap();
    let catalog = catalog();
    let zones = fixture("zones.json.deflate");
    let zones = zones.as_object().unwrap();
    assert!(zones.len() >= 3, "the fixture lost its maps");
    for (file, expected) in zones {
        let tmj: Value =
            serde_json::from_str(&std::fs::read_to_string(tiled_dir().join("zones").join(file)).unwrap()).unwrap();
        assert_same(file, expected, &run_import(&tmj, &registry, &catalog));
    }
}

#[test]
fn hand_made_maps_import_as_the_typescript_does() {
    let registry = TiledRegistry::load(&repo()).unwrap();
    let catalog = catalog();
    let synth = fixture("synthetic.json.deflate");
    for (name, case) in synth["maps"].as_object().unwrap() {
        assert_same(name, &case["result"], &run_import(&case["tmj"], &registry, &catalog));
    }
}

#[test]
fn sanitize_matches() {
    for (i, case) in fixture("sanitize.json.deflate").as_array().unwrap().iter().enumerate() {
        let mut v = case["input"].clone();
        sanitize_layout_value(v.as_object_mut().unwrap());
        assert_same(&format!("sanitize case {i}"), &case["output"], &v);
    }
}

#[test]
fn migrate_matches() {
    let f = fixture("migrate.json.deflate");
    let columns = f["columns"].clone();
    let srcs = f["srcs"].clone();
    let columns_of = |n: &str| columns.get(n).and_then(Value::as_i64);
    let src_for = |id: &str| srcs.get(id).and_then(Value::as_str).map(str::to_owned);
    for (i, case) in f["cases"].as_array().unwrap().iter().enumerate() {
        let input: Layout = serde_json::from_value(case["input"].clone()).unwrap();
        let (out, unresolved) = migrate_layout(input, &columns_of, &src_for);
        assert_same(
            &format!("migrate case {i}"),
            &case["output"],
            &serde_json::to_value(&out).unwrap(),
        );
        assert_eq!(json!(unresolved), case["unresolved"], "migrate case {i}: unresolved");
    }
}

#[test]
fn size_refusals_match() {
    for case in fixture("sizes.json.deflate").as_array().unwrap() {
        assert_eq!(
            json!(map_size_refusal(&case["input"])),
            case["refusal"],
            "{}",
            case["input"]
        );
    }
}
