//! `tv_screens`: one picture per (zone, anchor tile) — a port of `server/src/tvScreenStore.ts`.

use rusqlite::{OptionalExtension, params};
use sha2::Digest;

use crate::db::{Db, now_ms};

#[derive(Clone, Debug, PartialEq)]
pub struct TvScreen {
    pub key: String,
    pub png: Vec<u8>,
    pub frame_w: i64,
    pub frame_h: i64,
    pub delays: Vec<i64>,
    pub hash: String,
}

fn delays_of(raw: &str) -> Option<Vec<i64>> {
    let v: Vec<serde_json::Value> = serde_json::from_str(raw).ok()?;
    v.iter()
        .map(|d| d.as_i64().filter(|n| (0..=65535).contains(n)))
        .collect()
}

/// The hash covers the delays and frame size too: the same pixels at another speed are a
/// different thing to fetch.
pub fn set(db: &Db, zone: &str, key: &str, png: &[u8], fw: i64, fh: i64, delays: &[i64]) -> TvScreen {
    let mut h = sha2::Sha256::new();
    h.update(png);
    h.update(
        format!(
            "|{fw}x{fh}|{}",
            delays.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
        )
        .as_bytes(),
    );
    let hash = crate::text::hex(&h.finalize())[..24].to_owned();
    let _ = db.lock().execute(
        "INSERT INTO tv_screens (zone_id, screen, png, frame_w, frame_h, delays, hash, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT (zone_id, screen) DO UPDATE SET png = excluded.png, frame_w = excluded.frame_w, \
         frame_h = excluded.frame_h, delays = excluded.delays, hash = excluded.hash, updated_at = excluded.updated_at",
        params![
            zone,
            key,
            png,
            fw,
            fh,
            serde_json::to_string(delays).unwrap_or_default(),
            hash,
            now_ms()
        ],
    );
    TvScreen {
        key: key.into(),
        png: png.to_vec(),
        frame_w: fw,
        frame_h: fh,
        delays: delays.to_vec(),
        hash,
    }
}

pub fn get(db: &Db, zone: &str, key: &str) -> Option<TvScreen> {
    let (png, fw, fh, d, hash): (Vec<u8>, i64, i64, String, String) = db
        .lock()
        .query_row(
            "SELECT png, frame_w, frame_h, delays, hash FROM tv_screens WHERE zone_id = ?1 AND screen = ?2",
            params![zone, key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .ok()??;
    Some(TvScreen {
        key: key.into(),
        png,
        frame_w: fw,
        frame_h: fh,
        delays: delays_of(&d)?,
        hash,
    })
}

/// Every picture in a zone, without the bytes — what a room syncs (`png` left empty).
pub fn list(db: &Db, zone: &str) -> Vec<TvScreen> {
    try_list(db, zone).unwrap_or_default()
}

/// `list`, telling "the zone has no pictures" (`Some` of nothing) from "the question could not be
/// asked" (`None`): a caller that asks again and again must not blank every television because
/// one read met a lock.
pub fn try_list(db: &Db, zone: &str) -> Option<Vec<TvScreen>> {
    let conn = db.lock();
    let mut st = conn
        .prepare("SELECT screen, frame_w, frame_h, delays, hash FROM tv_screens WHERE zone_id = ?1")
        .ok()?;
    st.query_map([zone], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })
    .map(|it| {
        it.flatten()
            .filter_map(|(key, frame_w, frame_h, d, hash)| {
                Some(TvScreen {
                    key,
                    png: Vec::new(),
                    frame_w,
                    frame_h,
                    delays: delays_of(&d)?,
                    hash,
                })
            })
            .collect()
    })
    .ok()
}

pub fn clear(db: &Db, zone: &str, key: &str) -> bool {
    db.lock()
        .execute(
            "DELETE FROM tv_screens WHERE zone_id = ?1 AND screen = ?2",
            params![zone, key],
        )
        .is_ok_and(|n| n > 0)
}

/// `syncTvScreens`: a television that moved or disappeared loses its picture — up to 3 MB
/// nothing could reach. The world calls this with the anchor tiles its map has.
pub fn retain_screens(db: &Db, zone: &str, keep: &[String]) {
    for s in list(db, zone) {
        if !keep.contains(&s.key) {
            clear(db, zone, &s.key);
        }
    }
}
