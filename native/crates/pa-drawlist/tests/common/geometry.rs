//! The geometry oracle's two halves: the TypeScript capture (`oracle/capture-geometry.mjs`, committed as
//! `tests/fixtures/geometry/*.json.gz`) and this crate's own list, projected, sorted and culled by pa-render.
//! Both are reduced to the same record and compared run by run.
#![allow(dead_code, missing_docs, clippy::print_stderr)]

use std::collections::BTreeMap;
use std::io::Read;

use pa_render::{CapturedQuad, SpriteKind, TexRef};
use serde_json::Value;

use super::{Atlas, HostLog};

/// One drawn quad, as either side saw it.
#[derive(Debug, Clone, PartialEq)]
pub struct Quad {
    pub depth: f64,
    /// TL, TR, BR, BL screen corners.
    pub q: [f64; 8],
    pub sig: String,
    pub fx: bool,
    pub fy: bool,
    pub tint: [u8; 3],
    pub alpha: u8,
    /// Where it came from, for the report.
    pub who: String,
    /// Moves (a kart, character, pet or effect): equal-depth runs holding one compare as sets.
    pub moving: bool,
    pub tile: bool,
    /// A rasterised string (Phaser `Text` on the TS side, a map label on this one): compared by box only.
    pub text: bool,
    /// A head marker or a pet badge (a canvas-drawn glyph over the pawns): compared by box, to half a pixel.
    pub marker: bool,
    pub kind: String,
}

impl Quad {
    /// The four vertices as (x, y, u, v) with u, v in {0, 1} naming the edge of the picture they sample, sorted:
    /// a mirror drawn as swapped vertices (Phaser's negative scale) and one drawn as swapped texture
    /// coordinates (this renderer) are the same picture.
    pub fn verts(&self) -> [[f64; 4]; 4] {
        let u = |right: bool| f64::from(u8::from(right ^ self.fx));
        let v = |bottom: bool| f64::from(u8::from(bottom ^ self.fy));
        let mut out = [
            [self.q[0], self.q[1], u(false), v(false)],
            [self.q[2], self.q[3], u(true), v(false)],
            [self.q[4], self.q[5], u(true), v(true)],
            [self.q[6], self.q[7], u(false), v(true)],
        ];
        out.sort_by(|a, b| {
            (a[0], a[1], a[2], a[3])
                .partial_cmp(&(b[0], b[1], b[2], b[3]))
                .unwrap()
        });
        out
    }
}

/// `MARKER_DEPTH` of PhaserRenderer.ts: BUBBLE_DEPTH + 1.
pub const MARKER_DEPTH: f64 = 1_000_001.0;

pub struct Capture {
    pub name: String,
    pub now: f64,
    pub cull_off: bool,
    /// Settled on the frames before it (the default) or on the same instant (a scene whose clock matters).
    pub settle: bool,
    pub scroll: (f64, f64),
    pub zoom: f64,
    pub size: (u32, u32),
    pub quads: Vec<Quad>,
    pub drawn: (u64, u64),
    pub raw: Value,
}

pub struct Doc {
    pub scene: String,
    pub zone: String,
    pub script: Value,
    /// The map the page was given instead of the zone's own (the synthetic scenes), or null.
    pub layout: Value,
    /// A television the page was given a picture for (`target`, the PNG it decoded, the synced entry).
    pub tv: Value,
    pub captures: Vec<Capture>,
}

pub fn load(name: &str) -> Doc {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/geometry")
        .join(format!("{name}.json.gz"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut text = String::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .read_to_string(&mut text)
        .unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let captures = doc["captures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let quads = c["quads"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| {
                    let qq = q["q"].as_array().unwrap();
                    let t = q["tint"].as_array().unwrap();
                    Quad {
                        depth: f(&q["d"]),
                        q: std::array::from_fn(|i| f(&qq[i])),
                        sig: if q["key"].as_str() == Some("__WHITE") {
                            "solid".to_owned()
                        } else {
                            q["sig"].as_str().unwrap().to_owned()
                        },
                        fx: q["fx"].as_bool().unwrap(),
                        fy: q["fy"].as_bool().unwrap(),
                        tint: [f(&t[0]) as u8, f(&t[1]) as u8, f(&t[2]) as u8],
                        alpha: f(&q["a"]) as u8,
                        who: format!(
                            "{} {}:{}",
                            q["o"].as_str().unwrap_or("?"),
                            q["key"].as_str().unwrap_or("?"),
                            q["fr"].as_str().unwrap_or("?")
                        ),
                        moving: false,
                        tile: q["k"] == "tile",
                        text: q["o"] == "Text",
                        marker: f(&q["d"]) >= MARKER_DEPTH,
                        kind: String::new(),
                    }
                })
                .collect();
            let cam = &c["camera"];
            Capture {
                name: c["name"].as_str().unwrap().to_owned(),
                now: f(&c["now"]),
                cull_off: c["cullOff"].as_bool().unwrap_or(false),
                settle: c["settle"].as_bool().unwrap_or(true),
                scroll: (f(&cam["scrollX"]), f(&cam["scrollY"])),
                zoom: f(&cam["zoom"]),
                size: (f(&cam["width"]) as u32, f(&cam["height"]) as u32),
                quads,
                drawn: (
                    c["drawn"]["drawn"].as_u64().unwrap_or(0),
                    c["drawn"]["total"].as_u64().unwrap_or(0),
                ),
                raw: c.clone(),
            }
        })
        .collect();
    Doc {
        scene: doc["scene"].as_str().unwrap().to_owned(),
        zone: doc["zone"].as_str().unwrap().to_owned(),
        script: doc["script"].clone(),
        layout: doc["layout"].clone(),
        tv: doc["tv"].clone(),
        captures,
    }
}

/// The signature `capture-geometry.mjs` computes (FNV-1a over the alpha class of every pixel and the RGB of
/// the opaque ones).
pub fn sig_of(rgba: &[u8], w: u32, h: u32) -> String {
    // A uniform opaque white picture is "the solid" whatever its size (Phaser's `__WHITE` is 4x4, ours 1x1):
    // flat fills are tinted copies of it.
    if rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == [255, 255, 255, 255])
    {
        return "solid".into();
    }
    let mut hash: u32 = 0x811c_9dc5;
    let mut mix = |b: u32| {
        hash ^= b;
        hash = hash.wrapping_mul(0x0100_0193);
    };
    mix(w & 255);
    mix(w >> 8);
    mix(h & 255);
    mix(h >> 8);
    let mut opaque = 0u32;
    for px in rgba.as_chunks::<4>().0 {
        match px[3] {
            0 => mix(0),
            255 => {
                mix(255);
                mix(u32::from(px[0]));
                mix(u32::from(px[1]));
                mix(u32::from(px[2]));
                opaque += 1;
            }
            _ => mix(1),
        }
    }
    format!("{hash:x}:{w}x{h}:{opaque}")
}

pub fn to_quad(q: &CapturedQuad, atlas: &Atlas, host: &HostLog) -> Quad {
    let r = q.src;
    let (rx, ry, rw, rh) = (
        r[0].round() as u32,
        r[1].round() as u32,
        r[2].round().max(1.0) as u32,
        r[3].round().max(1.0) as u32,
    );
    let tile = matches!(q.tex, TexRef::Texture(_)) && q.src[2] as u32 > 0 && is_repeat(q, host);
    let sig = match q.tex {
        TexRef::Page(p) => sig_of(&atlas.region(p.0, rx, ry, rw, rh), rw, rh),
        TexRef::Texture(id) => {
            let i = host
                .created
                .iter()
                .position(|(t, ..)| *t == id)
                .expect("texture");
            let (_, w, h, _) = host.created[i];
            if tile {
                format!("tile:{w}x{h}")
            } else {
                let px = &host.pixels[i];
                let mut out = Vec::with_capacity((rw * rh * 4) as usize);
                for row in 0..rh {
                    let a = (((ry + row) * w + rx) * 4) as usize;
                    out.extend_from_slice(&px[a..a + (rw * 4) as usize]);
                }
                sig_of(&out, rw, rh)
            }
        }
    };
    let moving = !matches!(
        q.kind,
        SpriteKind::Ground
            | SpriteKind::Decal
            | SpriteKind::Image
            | SpriteKind::Wall
            | SpriteKind::Label
            | SpriteKind::Furniture
    );
    Quad {
        depth: q.depth,
        q: [
            f64::from(q.quad[0][0]),
            f64::from(q.quad[0][1]),
            f64::from(q.quad[1][0]),
            f64::from(q.quad[1][1]),
            f64::from(q.quad[2][0]),
            f64::from(q.quad[2][1]),
            f64::from(q.quad[3][0]),
            f64::from(q.quad[3][1]),
        ],
        sig,
        fx: q.flags.flip_x,
        fy: q.flags.flip_y,
        tint: [
            (q.tint[0] * 255.0).round() as u8,
            (q.tint[1] * 255.0).round() as u8,
            (q.tint[2] * 255.0).round() as u8,
        ],
        // Phaser truncates the alpha to a byte (`getTintAppendFloatAlpha`); the epsilon undoes the f32 undershoot.
        alpha: (f64::from(q.alpha) * 255.0 + 1e-3).floor() as u8,
        who: format!("{:?}#{} {:?}", q.kind, q.id, q.tex),
        moving,
        tile,
        text: matches!(q.kind, SpriteKind::Label),
        marker: q.depth >= MARKER_DEPTH,
        kind: format!("{:?}", q.kind),
    }
}

fn is_repeat(q: &CapturedQuad, host: &HostLog) -> bool {
    let TexRef::Texture(id) = q.tex else {
        return false;
    };
    host.created
        .iter()
        .any(|(t, _, _, s)| *t == id && *s == pa_render::Sampling::Repeat)
}

/// What differs between two single quads, or `None` when they agree.
pub fn quad_diff(ts: &Quad, rs: &Quad, pos_tol: f64) -> Option<String> {
    let mut why = Vec::new();
    let (tv, rv) = (ts.verts(), rs.verts());
    let worst = tv
        .iter()
        .zip(&rv)
        .flat_map(|(a, b)| (0..2).map(move |i| (a[i] - b[i]).abs()))
        .fold(0.0, f64::max);
    let uv_same = tv
        .iter()
        .zip(&rv)
        .all(|(a, b)| a[2] == b[2] && a[3] == b[3]);
    if worst.partial_cmp(&pos_tol) != Some(std::cmp::Ordering::Less)
        && worst.partial_cmp(&pos_tol) != Some(std::cmp::Ordering::Equal)
    {
        why.push(format!("corners differ by {worst:.3}"));
    }
    if !uv_same {
        why.push(format!(
            "mirroring differs ({},{}) vs ({},{})",
            ts.fx, ts.fy, rs.fx, rs.fy
        ));
    }
    if ts.sig != rs.sig && !ts.tile {
        why.push(format!("picture {} vs {}", ts.sig, rs.sig));
    }
    if ts.tint != rs.tint {
        why.push(format!("tint {:?} vs {:?}", ts.tint, rs.tint));
    }
    if ts.alpha.abs_diff(rs.alpha) > 1 {
        why.push(format!("alpha {} vs {}", ts.alpha, rs.alpha));
    }
    if why.is_empty() {
        None
    } else {
        Some(why.join("; "))
    }
}

fn key(q: &Quad) -> String {
    // 1/64 px buckets are finer than any tolerance used and coarse enough to survive f32 rounding.
    let c = |v: f64| (v * 16.0).round() as i64;
    let v = q
        .verts()
        .map(|p| [c(p[0]), c(p[1]), p[2] as i64, p[3] as i64]);
    format!("{:?}|{}|{:?}|{}", v, q.sig, q.tint, q.alpha)
}

#[derive(Debug, Default)]
pub struct Report {
    pub ts: usize,
    pub rs: usize,
    pub mismatches: usize,
    /// Quads that agree in everything but a half-pixel snap: the web client rounded the corners because the
    /// camera zoom times the piece's own scale is exactly 1, pa-render's rule only knows zoom 1 (see OPEN.md).
    pub snap_known: usize,
    pub first: Vec<String>,
}

impl Report {
    fn note(&mut self, s: String) {
        self.mismatches += 1;
        if self.first.len() < 12 {
            self.first.push(s);
        }
    }
}

/// Splits a draw-ordered list into runs of equal depth.
fn runs(list: &[Quad]) -> Vec<&[Quad]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < list.len() {
        let mut j = i + 1;
        while j < list.len() && (list[j].depth - list[i].depth).abs() < 1e-9 {
            j += 1;
        }
        out.push(&list[i..j]);
        i = j;
    }
    out
}

/// Bounding box centre and size of a quad.
fn boxof(q: &Quad) -> (f64, f64, f64, f64) {
    let xs = [q.q[0], q.q[2], q.q[4], q.q[6]];
    let ys = [q.q[1], q.q[3], q.q[5], q.q[7]];
    let (x0, x1) = (
        xs.iter().cloned().fold(f64::MAX, f64::min),
        xs.iter().cloned().fold(f64::MIN, f64::max),
    );
    let (y0, y1) = (
        ys.iter().cloned().fold(f64::MAX, f64::min),
        ys.iter().cloned().fold(f64::MIN, f64::max),
    );
    ((x0 + x1) / 2.0, (y0 + y1) / 2.0, x1 - x0, y1 - y0)
}

/// How far apart two rasterised strings are allowed to sit: their raster differs (Skia against swash, and the
/// canvas's padding), so only where the string is and roughly how big it is can be held to the original.
pub const TEXT_CENTRE_TOL: f64 = 1.0;
pub const TEXT_SIZE_TOL: f64 = 1.0 + 1e-6;
/// A marker box may be one pixel wider at resolution 1: pa-text lays the emoji out at 7.5 px with an advance
/// of 10.2 where Chromium measures 9.36 (DEV-DRAWLIST-8).
pub const MARKER_SIZE_TOL: f64 = 1.5;
/// ...which moves the centre of a bottom-anchored, centred box by up to half of that plus the rounding of the row.
pub const MARKER_CENTRE_TOL: f64 = 1.0;

/// Compares two draw-ordered lists: counts, then equal-depth runs. A run holding anything that moves, or more
/// than one kind of thing, is compared as a set (DEV-23: the TypeScript order inside such a run is history); a
/// run of one kind of static is compared in order. Rasterised strings are matched by box only.
/// `pos_tol` is the corner tolerance in screen px.
pub fn compare(
    ts_all: &[Quad],
    rs_all: &[Quad],
    pos_tol: f64,
    sets_only: bool,
    text_tol: (f64, f64),
) -> Report {
    let ts: Vec<Quad> = ts_all
        .iter()
        .filter(|q| !q.text && !q.marker)
        .cloned()
        .collect();
    let rs: Vec<Quad> = rs_all
        .iter()
        .filter(|q| !q.text && !q.marker)
        .cloned()
        .collect();
    let (ts, rs) = (&ts[..], &rs[..]);
    let mut rep = Report {
        ts: ts_all.len(),
        rs: rs_all.len(),
        ..Report::default()
    };
    // Strings.
    for markers in [false, true] {
        let pick = |q: &&Quad| {
            if markers {
                q.marker
            } else {
                q.text && !q.marker
            }
        };
        let (c_tol, s_tol) = if markers {
            (MARKER_CENTRE_TOL, MARKER_SIZE_TOL)
        } else {
            text_tol
        };
        let tt: Vec<&Quad> = ts_all.iter().filter(pick).collect();
        let mut rt: Vec<&Quad> = rs_all.iter().filter(pick).collect();
        for t in tt {
            let (tx, ty, tw, th) = boxof(t);
            let best = rt
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let (x, y, w, h) = boxof(r);
                    (
                        i,
                        ((x - tx).powi(2) + (y - ty).powi(2)).sqrt(),
                        (w - tw).abs().max((h - th).abs()),
                        (w, h),
                    )
                })
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
            match best {
                Some((i, d, ds, _)) if d <= c_tol && ds <= s_tol => {
                    rt.remove(i);
                }
                Some((_, d, ds, (w, h))) => rep.note(format!(
                    "string {}: at ({tx:.1},{ty:.1}) {tw:.1}x{th:.1}; nearest RS string is {d:.1} px away, {w:.1}x{h:.1} ({ds:.1} different in size)",
                    t.who
                )),
                None => rep.note(format!("string {}: RS has none", t.who)),
            }
        }
        for r in rt {
            let (x, y, w, h) = boxof(r);
            rep.note(format!(
                "string {}: no TS string (RS box at ({x:.1},{y:.1}) {w:.1}x{h:.1}, depth {})",
                r.who, r.depth
            ));
        }
    }
    let (tr, rr) = (runs(ts), runs(rs));
    if ts.len() != rs.len() {
        rep.note(format!(
            "shape: {} quads in {} runs (TS) vs {} quads in {} runs (RS)",
            ts.len(),
            tr.len(),
            rs.len(),
            rr.len()
        ));
    }
    // Walk both run lists by depth, not by index, so one missing quad does not shift everything after it.
    let (mut i, mut j) = (0, 0);
    while i < tr.len() || j < rr.len() {
        let td = tr.get(i).map(|r| r[0].depth);
        let rd = rr.get(j).map(|r| r[0].depth);
        match (td, rd) {
            (Some(a), Some(b)) if (a - b).abs() < 1e-9 => {
                let (t, r) = (tr[i], rr[j]);
                let moving = r.iter().any(|q| q.moving);
                let mixed = r.iter().any(|q| q.kind != r[0].kind);
                if sets_only || moving || mixed || t.len() != r.len() {
                    let mut pool: BTreeMap<String, Vec<&Quad>> = BTreeMap::new();
                    for q in r {
                        pool.entry(key(q)).or_default().push(q);
                    }
                    for q in t {
                        let hit = pool.get_mut(&key(q)).and_then(Vec::pop);
                        if hit.is_none() {
                            // A half-pixel snap and nothing else?
                            let integral = q.q.iter().all(|v| (v - v.round()).abs() < 1e-6);
                            let cand = pool
                                .iter()
                                .flat_map(|(k, v)| v.iter().map(move |x| (k.clone(), *x)))
                                .filter(|(_, x)| {
                                    x.sig == q.sig && x.tint == q.tint && x.alpha == q.alpha
                                })
                                .find(|(_, x)| {
                                    integral
                                        && x.verts().iter().zip(q.verts()).all(|(a, b)| {
                                            a[2] == b[2]
                                                && a[3] == b[3]
                                                && (a[0] - b[0]).abs() <= 0.5 + 1e-3
                                                && (a[1] - b[1]).abs() <= 0.5 + 1e-3
                                        })
                                });
                            if let Some((k, x)) = cand {
                                let list = pool.get_mut(&k).unwrap();
                                if let Some(pos) = list.iter().position(|y| std::ptr::eq(*y, x)) {
                                    list.remove(pos);
                                    rep.snap_known += 1;
                                    continue;
                                }
                            }
                            let dist = |x: &Quad| {
                                x.q.iter()
                                    .zip(&q.q)
                                    .map(|(a, b)| (a - b).abs())
                                    .fold(0.0, f64::max)
                            };
                            let near = r
                                .iter()
                                .filter(|x| x.sig == q.sig)
                                .min_by(|a, b| dist(a).partial_cmp(&dist(b)).unwrap());
                            let why = near
                                .and_then(|n| quad_diff(q, n, pos_tol))
                                .unwrap_or_else(|| "no partner".into());
                            rep.note(format!(
                                "depth {a}: TS {} sig {} a{} at {:?} -> {why}",
                                q.who,
                                q.sig,
                                q.alpha,
                                &q.q[..2]
                            ));
                        }
                    }
                    for left in pool.values().flatten() {
                        rep.note(format!(
                            "depth {a}: RS {} sig {} a{} at {:?} has no TS partner",
                            left.who,
                            left.sig,
                            left.alpha,
                            &left.q[..2]
                        ));
                    }
                } else {
                    for (x, y) in t.iter().zip(r) {
                        if let Some(why) = quad_diff(x, y, pos_tol) {
                            rep.note(format!("depth {a}: TS {} / RS {}: {why}", x.who, y.who));
                        }
                    }
                }
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a < b => {
                for q in tr[i] {
                    rep.note(format!("depth {a}: TS {} has no RS run", q.who));
                }
                i += 1;
            }
            (Some(_), Some(b)) => {
                for q in rr[j] {
                    rep.note(format!("depth {b}: RS {} has no TS run", q.who));
                }
                j += 1;
            }
            (Some(a), None) => {
                for q in tr[i] {
                    rep.note(format!("depth {a}: TS {} has no RS run", q.who));
                }
                i += 1;
            }
            (None, Some(b)) => {
                for q in rr[j] {
                    rep.note(format!("depth {b}: RS {} has no TS run", q.who));
                }
                j += 1;
            }
            (None, None) => break,
        }
    }
    rep
}

/// Standard base64 (the capture carries a PNG that way).
pub fn b64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| *c != b'=') {
        acc = (acc << 6) | u32::from(val(c));
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}
