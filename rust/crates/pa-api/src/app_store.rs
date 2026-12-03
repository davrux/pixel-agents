//! Sessions, global settings, per-user preferences, player spots and stored asset rows — a port
//! of `server/src/appStore.ts` over the same tables.
//!
//! **Assets are handled as STORED rows** (`data` JSON + the `png` BLOB, joined as [`AssetRow`]).
//! The TypeScript store also unpacked character-shaped art into one hex string per pixel for its
//! old callers; nothing in this server works on pixels, so the row is the only shape here — which
//! is the shape a bundled sheet already has (AGENTS.md: "stored and bundled art are one type").

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::db::{Db, now_ms};
use crate::prefs;
use crate::schema::pref_kinds;
use crate::text::random_b64url;

pub const SESSION_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// One stored asset row: the metadata that belongs in JSON, and the sheet that does not.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetRow {
    pub meta: Value,
    pub png: Option<Vec<u8>>,
}

/// One viewer's presentation preferences — what they see, never what they may do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerSettings {
    pub sound_enabled: bool,
    pub always_show_labels: bool,
    pub alert_volume: f64,
    pub camera_follow: bool,
    pub iframe_overlay: bool,
}

impl Default for ViewerSettings {
    /// The one copy of the defaults (`VIEWER_SETTING_DEFAULTS`).
    fn default() -> Self {
        ViewerSettings {
            sound_enabled: true,
            always_show_labels: false,
            alert_volume: 1.0,
            camera_follow: true,
            iframe_overlay: false,
        }
    }
}

/// Where a player left off in a zone (`PlayerSpot`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSpot {
    pub col: i64,
    pub row: i64,
    /// `Direction`: DOWN 0, LEFT 1, RIGHT 2, UP 3.
    pub dir: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sit: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub afk: bool,
}

#[derive(Clone)]
pub struct AppStore {
    db: Db,
}

impl AppStore {
    pub fn new(db: Db) -> AppStore {
        let s = AppStore { db };
        s.cleanup_expired();
        s
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    // ── sessions ─────────────────────────────────────────────────

    /// A 256-bit opaque id: the cookie value AND the desktop bearer.
    pub fn create_session(&self, user_id: &str) -> Result<String, String> {
        let sid = random_b64url(32);
        self.db
            .lock()
            .execute(
                "INSERT INTO sessions(sid, user_id, expires) VALUES(?1, ?2, ?3)",
                params![sid, user_id, now_ms() + SESSION_TTL_MS],
            )
            .map_err(|e| e.to_string())?;
        Ok(sid)
    }

    /// The account of a live session (expired ones are deleted lazily).
    pub fn session_user_id(&self, sid: &str) -> Option<String> {
        if sid.is_empty() || sid.len() > 128 {
            return None;
        }
        let db = self.db.lock();
        let (user_id, expires): (String, i64) = db
            .query_row("SELECT user_id, expires FROM sessions WHERE sid = ?1", [sid], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()
            .ok()??;
        if now_ms() > expires {
            let _ = db.execute("DELETE FROM sessions WHERE sid = ?1", [sid]);
            return None;
        }
        Some(user_id)
    }

    pub fn delete_session(&self, sid: &str) {
        let _ = self.db.lock().execute("DELETE FROM sessions WHERE sid = ?1", [sid]);
    }

    /// Kill every session of an account (deletion, disable, password change).
    pub fn delete_sessions_for_user(&self, user_id: &str) {
        let _ = self
            .db
            .lock()
            .execute("DELETE FROM sessions WHERE user_id = ?1", [user_id]);
    }

    pub fn cleanup_expired(&self) {
        let _ = self
            .db
            .lock()
            .execute("DELETE FROM sessions WHERE expires < ?1", [now_ms()]);
    }

    // ── assets ───────────────────────────────────────────────────

    /// Every stored row of a type. A corrupt row is skipped.
    pub fn list_assets(&self, ty: &str) -> Vec<(String, AssetRow)> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare("SELECT name, data, png FROM assets WHERE type = ?1") else {
            return Vec::new();
        };
        st.query_map([ty], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<Vec<u8>>>(2)?,
            ))
        })
        .map(|it| {
            it.flatten()
                .filter_map(|(n, d, png)| {
                    Some((
                        n,
                        AssetRow {
                            meta: serde_json::from_str(&d).ok()?,
                            png,
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
    }

    /// The stored row exactly as it is on disk.
    pub fn asset_row(&self, ty: &str, name: &str) -> Option<AssetRow> {
        let (data, png): (String, Option<Vec<u8>>) = self
            .db
            .lock()
            .query_row(
                "SELECT data, png FROM assets WHERE type = ?1 AND name = ?2",
                params![ty, name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()??;
        Some(AssetRow {
            meta: serde_json::from_str(&data).ok()?,
            png,
        })
    }

    /// Write a row. A `png` field left inside `meta` (base64, from an older caller) is moved into
    /// the BLOB column, as `splitArt` does.
    pub fn save_asset(&self, ty: &str, name: &str, row: &AssetRow) -> Result<(), String> {
        let (meta, png) = split_art(row);
        self.db
            .lock()
            .execute(
                "INSERT INTO assets(type,name,data,updatedAt,png) VALUES(?1,?2,?3,?4,?5) \
                 ON CONFLICT(type,name) DO UPDATE SET data=excluded.data, updatedAt=excluded.updatedAt, png=excluded.png",
                params![ty, name, meta.to_string(), now_ms(), png],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Revert an asset to its bundled default. True if a row was removed.
    pub fn delete_asset(&self, ty: &str, name: &str) -> bool {
        self.db
            .lock()
            .execute("DELETE FROM assets WHERE type = ?1 AND name = ?2", params![ty, name])
            .is_ok_and(|n| n > 0)
    }

    pub fn player_avatar(&self, user_id: &str) -> Option<AssetRow> {
        self.asset_row(crate::art::PLAYER_AVATAR, user_id)
    }

    pub fn delete_player_avatar(&self, user_id: &str) -> bool {
        self.delete_asset(crate::art::PLAYER_AVATAR, user_id)
    }

    // ── per-user preferences (one row per (user, kind)) ─────────────

    fn pref(&self, user_id: &str, kind: &str) -> Option<String> {
        if user_id.is_empty() {
            return None;
        }
        self.db
            .lock()
            .query_row(
                "SELECT value FROM user_prefs WHERE user_id = ?1 AND kind = ?2",
                params![user_id, kind],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    /// A failure means the account was deleted meanwhile; the foreign key refusing the row is
    /// the right outcome and must not become an error in a message handler.
    fn put_pref(&self, user_id: &str, kind: &str, value: &str) {
        if user_id.is_empty() {
            return;
        }
        let _ = self.db.lock().execute(
            "INSERT INTO user_prefs(user_id, kind, value) VALUES(?1, ?2, ?3) \
             ON CONFLICT(user_id, kind) DO UPDATE SET value = excluded.value",
            params![user_id, kind, value],
        );
    }

    fn drop_pref(&self, user_id: &str, kind: &str) {
        let _ = self.db.lock().execute(
            "DELETE FROM user_prefs WHERE user_id = ?1 AND kind = ?2",
            params![user_id, kind],
        );
    }

    fn all_prefs(&self, kind: &str) -> Vec<(String, String)> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare("SELECT user_id, value FROM user_prefs WHERE kind = ?1") else {
            return Vec::new();
        };
        st.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|it| it.flatten().collect())
            .unwrap_or_default()
    }

    pub fn char_prefs(&self) -> Vec<(String, String)> {
        self.all_prefs(pref_kinds::CHAR_SKIN)
    }
    pub fn char_pref(&self, user_id: &str) -> Option<String> {
        self.pref(user_id, pref_kinds::CHAR_SKIN)
    }
    pub fn set_char_pref(&self, user_id: &str, skin: &str) {
        self.put_pref(user_id, pref_kinds::CHAR_SKIN, skin);
    }
    pub fn clear_char_pref(&self, user_id: &str) {
        self.drop_pref(user_id, pref_kinds::CHAR_SKIN);
    }
    pub fn player_pref(&self, user_id: &str) -> Option<String> {
        self.pref(user_id, pref_kinds::PLAYER_SKIN)
    }
    pub fn clear_player_pref(&self, user_id: &str) {
        self.drop_pref(user_id, pref_kinds::PLAYER_SKIN);
    }

    /// Validated on read as well as on write: the row is reachable by a restore or a hand edit.
    pub fn warp_styles(&self) -> Vec<(String, String)> {
        self.all_prefs(pref_kinds::WARP_STYLE)
            .into_iter()
            .filter(|(_, v)| prefs::is_warp_style_id(v))
            .collect()
    }
    pub fn warp_style(&self, user_id: &str) -> Option<String> {
        self.pref(user_id, pref_kinds::WARP_STYLE)
            .filter(|v| prefs::is_warp_style_id(v))
    }
    /// Refuses an unknown id — the gate for what a client asks for.
    pub fn set_warp_style(&self, user_id: &str, style: &str) -> bool {
        if !prefs::is_warp_style_id(style) {
            return false;
        }
        self.put_pref(user_id, pref_kinds::WARP_STYLE, style);
        true
    }

    pub fn set_helmet(&self, user_id: &str, id: &str) -> bool {
        if !prefs::is_helmet_id(id) {
            return false;
        }
        self.put_pref(user_id, pref_kinds::HELMET, id);
        true
    }
    pub fn helmets(&self) -> Vec<(String, String)> {
        self.all_prefs(pref_kinds::HELMET)
            .into_iter()
            .filter(|(_, v)| prefs::is_helmet_id(v))
            .collect()
    }
    pub fn helmet(&self, user_id: &str) -> String {
        self.pref(user_id, pref_kinds::HELMET)
            .filter(|v| prefs::is_helmet_id(v))
            .unwrap_or_default()
    }

    pub fn kart_spec(&self, user_id: &str) -> String {
        self.pref(user_id, pref_kinds::KART_SPEC)
            .filter(|v| prefs::is_kart_spec_id(v))
            .unwrap_or_else(|| prefs::DEFAULT_KART_SPEC.to_owned())
    }
    pub fn set_kart_spec(&self, user_id: &str, id: &str) -> bool {
        if !prefs::is_kart_spec_id(id) {
            return false;
        }
        self.put_pref(user_id, pref_kinds::KART_SPEC, id);
        true
    }
    pub fn kart_specs(&self) -> Vec<(String, String)> {
        self.all_prefs(pref_kinds::KART_SPEC)
            .into_iter()
            .filter(|(_, v)| prefs::is_kart_spec_id(v))
            .collect()
    }

    // ── viewer settings ──────────────────────────────────────────

    fn viewer_row(&self, user_id: &str) -> Map<String, Value> {
        match self
            .pref(user_id, pref_kinds::VIEWER)
            .and_then(|r| serde_json::from_str::<Value>(&r).ok())
        {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }

    pub fn viewer_settings(&self, user_id: &str) -> ViewerSettings {
        let s = self.viewer_row(user_id);
        let d = ViewerSettings::default();
        let b = |k: &str, dv: bool| s.get(k).and_then(Value::as_bool).unwrap_or(dv);
        ViewerSettings {
            sound_enabled: b("soundEnabled", d.sound_enabled),
            always_show_labels: b("alwaysShowLabels", d.always_show_labels),
            alert_volume: s.get("alertVolume").and_then(Value::as_f64).unwrap_or(d.alert_volume),
            camera_follow: b("cameraFollow", d.camera_follow),
            iframe_overlay: b("iframeOverlay", d.iframe_overlay),
        }
    }

    /// One switch, keyed by the SENDER's account. `key` must be one of the five field names.
    pub fn set_viewer_setting(&self, user_id: &str, key: &str, value: Value) -> bool {
        const KEYS: [&str; 5] = [
            "soundEnabled",
            "alwaysShowLabels",
            "alertVolume",
            "cameraFollow",
            "iframeOverlay",
        ];
        let ok = match key {
            "alertVolume" => value.as_f64().is_some_and(|v| v.is_finite()),
            k if KEYS.contains(&k) => value.is_boolean(),
            _ => false,
        };
        if !ok || user_id.is_empty() {
            return false;
        }
        let mut row = self.viewer_row(user_id);
        let value = if key == "alertVolume" {
            Value::from(value.as_f64().unwrap_or(1.0).clamp(0.0, 1.0))
        } else {
            value
        };
        row.insert(key.to_owned(), value);
        self.put_pref(user_id, pref_kinds::VIEWER, &Value::Object(row).to_string());
        true
    }

    /// Per-deployment LiveKit room namespace, created once.
    pub fn voice_ns(&self) -> String {
        let ns = self.setting("voiceNs").and_then(|v| v.as_str().map(str::to_owned));
        match ns.filter(|s| !s.is_empty()) {
            Some(ns) => ns,
            None => {
                let mut b = [0u8; 4];
                rand::RngCore::fill_bytes(&mut rand::rng(), &mut b);
                let ns = format!("v{}", crate::text::hex(&b));
                self.set_setting("voiceNs", &Value::String(ns.clone()));
                ns
            }
        }
    }

    // ── player spots ─────────────────────────────────────────────

    /// Validated field by field; a non-tile means "nothing stored".
    pub fn player_spot(&self, user_id: &str, zone: &str) -> Option<PlayerSpot> {
        if user_id.is_empty() {
            return None;
        }
        type Raw = (
            rusqlite::types::Value,
            rusqlite::types::Value,
            rusqlite::types::Value,
            Option<String>,
            i64,
            i64,
        );
        let raw: Raw = self
            .db
            .lock()
            .query_row(
                "SELECT col, row, dir, point_id, sit, afk FROM player_pos WHERE user_id = ?1 AND zone = ?2",
                params![user_id, zone],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .ok()??;
        use rusqlite::types::Value as V;
        let (V::Integer(col), V::Integer(row)) = (raw.0, raw.1) else {
            return None;
        };
        let dir = match raw.2 {
            V::Integer(d @ 0..=3) => d as u8,
            _ => 0,
        };
        Some(PlayerSpot {
            col,
            row,
            dir,
            point_id: raw.3.filter(|p| !p.is_empty() && p.len() <= 128),
            sit: raw.4 != 0,
            afk: raw.5 != 0,
        })
    }

    /// The hot path (every 5 s per moving player): one row by primary key.
    pub fn set_player_spot(&self, user_id: &str, zone: &str, spot: &PlayerSpot) {
        if user_id.is_empty() {
            return;
        }
        let _ = self.db.lock().execute(
            "INSERT INTO player_pos(user_id, zone, col, row, dir, point_id, sit, afk, updated_at) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
             ON CONFLICT(user_id, zone) DO UPDATE SET col = excluded.col, row = excluded.row, dir = excluded.dir, \
             point_id = excluded.point_id, sit = excluded.sit, afk = excluded.afk, updated_at = excluded.updated_at",
            params![
                user_id,
                zone,
                spot.col,
                spot.row,
                spot.dir as i64,
                spot.point_id,
                spot.sit as i64,
                spot.afk as i64,
                now_ms()
            ],
        );
    }

    // ── global settings (JSON values) ───────────────────────────

    pub fn setting(&self, key: &str) -> Option<Value> {
        let raw: String = self
            .db
            .lock()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()??;
        serde_json::from_str(&raw).ok()
    }

    pub fn set_setting(&self, key: &str, value: &Value) {
        let _ = self.db.lock().execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value.to_string()],
        );
    }
}

/// `splitArt`: the BLOB wins; a base64 `png` string left in the metadata is decoded into it.
fn split_art(row: &AssetRow) -> (Value, Option<Vec<u8>>) {
    use base64::Engine;
    let mut meta = row.meta.clone();
    let mut png = row.png.clone();
    if let Value::Object(m) = &mut meta
        && let Some(v) = m.remove("png")
        && png.is_none()
        && let Some(s) = v.as_str()
    {
        png = base64::engine::general_purpose::STANDARD.decode(s).ok();
    }
    (meta, png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::temp_db;

    fn with_user() -> (AppStore, std::path::PathBuf) {
        let (db, d) = temp_db();
        db.lock()
            .execute_batch("INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0)")
            .unwrap();
        (AppStore::new(db), d)
    }

    #[test]
    fn viewer_settings_default_and_per_user() {
        let (s, _d) = with_user();
        assert_eq!(s.viewer_settings("ann"), ViewerSettings::default());
        assert!(s.set_viewer_setting("ann", "soundEnabled", Value::Bool(false)));
        assert!(
            !s.set_viewer_setting("ann", "isAdmin", Value::Bool(true)),
            "unknown key refused"
        );
        assert!(
            !s.set_viewer_setting("ann", "cameraFollow", Value::from(1)),
            "type checked"
        );
        assert!(s.set_viewer_setting("ann", "alertVolume", Value::from(7.0)));
        let v = s.viewer_settings("ann");
        assert!(!v.sound_enabled);
        assert_eq!(v.alert_volume, 1.0);
        assert_eq!(s.viewer_settings("bob"), ViewerSettings::default());
        // A preference for an account that does not exist is refused by the foreign key, silently.
        s.set_char_pref("ghost", "char_1");
        assert!(s.char_pref("ghost").is_none());
    }

    #[test]
    fn player_spot_round_trip_keeps_direction_an_integer() {
        let (s, _d) = with_user();
        let spot = PlayerSpot {
            col: 3,
            row: 4,
            dir: 1,
            point_id: Some("chair-1".into()),
            sit: true,
            afk: false,
        };
        s.set_player_spot("ann", "uponu", &spot);
        assert_eq!(s.player_spot("ann", "uponu"), Some(spot));
        assert!(s.player_spot("ann", "other").is_none());
    }

    #[test]
    fn prefs_validated_both_ways() {
        let (s, _d) = with_user();
        assert!(!s.set_warp_style("ann", "teleport"));
        assert!(s.set_warp_style("ann", "phoenix"));
        assert_eq!(s.warp_style("ann").as_deref(), Some("phoenix"));
        assert!(s.set_helmet("ann", "cherry-stripe"));
        assert!(s.set_helmet("ann", ""));
        assert!(!s.set_helmet("ann", "gold-plain"));
        assert_eq!(s.kart_spec("ann"), "balanced");
        assert!(s.set_kart_spec("ann", "sprinter"));
        assert_eq!(s.kart_spec("ann"), "sprinter");
    }

    #[test]
    fn sessions_expire_and_die_with_the_account() {
        let (s, _d) = with_user();
        let sid = s.create_session("ann").unwrap();
        assert_eq!(s.session_user_id(&sid).as_deref(), Some("ann"));
        s.db.lock()
            .execute("DELETE FROM users WHERE user_id='ann'", [])
            .unwrap();
        assert!(s.session_user_id(&sid).is_none(), "cascade took the session");
    }

    #[test]
    fn asset_rows_keep_the_sheet_in_the_blob() {
        let (s, _d) = with_user();
        let row = AssetRow {
            meta: serde_json::json!({"name": "x", "png": "iVBORw0KGgo="}),
            png: None,
        };
        s.save_asset("character", "x", &row).unwrap();
        let back = s.asset_row("character", "x").unwrap();
        assert_eq!(back.meta, serde_json::json!({"name": "x"}));
        assert_eq!(back.png.unwrap()[..4], [0x89, b'P', b'N', b'G']);
        assert!(s.delete_asset("character", "x"));
    }
}
