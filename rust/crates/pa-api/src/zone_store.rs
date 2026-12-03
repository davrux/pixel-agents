//! The zone registry — a port of `server/src/zoneStore.ts`. A zone row is everything about a
//! zone that is NOT its map: label, arrival tile, owner, privacy and ACL, password, pet set, and
//! the per-cabinet arcade overrides. The map is one row per zone in [`crate::zone_map_store`].
//!
//! The default zone always exists and can never be deleted: it is where a client that names no
//! zone lands. Zone-keyed rows in other tables are deleted by hand on zone deletion, because a
//! foreign key to `zones` would reach `player_pos`, which the tick writes — an admin action must
//! not be able to turn a checkpoint into a constraint error.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::db::{Db, now_ms};
use crate::permissions::PolicyEnv;
use crate::pwhash::{hash_password, verify_hash};
use crate::text::{MAX_NAME_LEN, clean_name};

/// `DEFAULT_ZONE` (`shared/protocol.ts`).
pub const DEFAULT_ZONE: &str = "uponu";
/// How many zones one owner may have outstanding at once.
pub const MAX_ZONES_PER_OWNER: i64 = 20;
const MIN_SIZE: i64 = 6;
/// `MAX_COLS` / `MAX_ROWS` (`shared/office/constants.ts`).
pub const MAX_COLS: i64 = 200;
pub const MAX_ROWS: i64 = 160;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Arrive {
    pub col: i64,
    pub row: i64,
}

/// `ZoneConfig` as the client receives it.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ZoneConfig {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrive: Option<Arrive>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<i64>,
    /// `None` = every active pet variant.
    pub pets: Option<Vec<String>>,
    pub locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
    pub private: bool,
}

/// `LABEL_RE`: 1..=32 printable ASCII.
fn label_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_NAME_LEN && s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

fn json_string_list(raw: &str) -> Option<Vec<String>> {
    match serde_json::from_str::<serde_json::Value>(raw).ok()? {
        serde_json::Value::Array(a) => Some(a.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()),
        _ => None,
    }
}

#[derive(Clone)]
pub struct ZoneStore {
    db: Db,
}

const COLS: &str = "id, label, arrive_col, arrive_row, cols, rows, pets, pw_hash, owner_id, is_private";

fn to_config(r: &rusqlite::Row) -> rusqlite::Result<ZoneConfig> {
    let ac: Option<i64> = r.get(2)?;
    let ar: Option<i64> = r.get(3)?;
    let pets: Option<String> = r.get(6)?;
    let pw: Option<String> = r.get(7)?;
    Ok(ZoneConfig {
        id: r.get(0)?,
        label: r.get(1)?,
        arrive: ac.zip(ar).map(|(col, row)| Arrive { col, row }),
        cols: r.get(4)?,
        rows: r.get(5)?,
        // Corrupt JSON reads as "all".
        pets: pets.as_deref().and_then(json_string_list),
        locked: pw.is_some_and(|p| !p.is_empty()),
        owner_id: r.get(8)?,
        private: r.get::<_, i64>(9)? != 0,
    })
}

impl ZoneStore {
    /// Opens the registry and makes sure the default zone exists (nothing else is seeded).
    pub fn new(db: Db) -> ZoneStore {
        let s = ZoneStore { db };
        if !s.has(DEFAULT_ZONE) {
            let _ = s.db.lock().execute(
                "INSERT INTO zones(id,label,created_at,pets) VALUES(?1,?1,?2,'[]')",
                params![DEFAULT_ZONE, now_ms()],
            );
        }
        s
    }

    pub fn has(&self, id: &str) -> bool {
        self.db
            .lock()
            .query_row("SELECT 1 FROM zones WHERE id = ?1", [id], |_| Ok(()))
            .is_ok()
    }

    pub fn get(&self, id: &str) -> Option<ZoneConfig> {
        self.db
            .lock()
            .query_row(&format!("SELECT {COLS} FROM zones WHERE id = ?1"), [id], to_config)
            .optional()
            .ok()
            .flatten()
    }

    pub fn list(&self) -> Vec<ZoneConfig> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare(&format!(
            "SELECT {COLS} FROM zones ORDER BY (id = ?1) DESC, created_at ASC, label COLLATE NOCASE"
        )) else {
            return Vec::new();
        };
        st.query_map([DEFAULT_ZONE], to_config)
            .map(|it| it.flatten().collect())
            .unwrap_or_default()
    }

    pub fn slugify(label: &str) -> String {
        let mut s = String::new();
        let mut dash = false;
        for c in label.to_lowercase().chars() {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                s.push(c);
                dash = false;
            } else if !dash {
                s.push('-');
                dash = true;
            }
        }
        let s = s.trim_matches('-');
        if s.is_empty() {
            "zone".into()
        } else {
            s.chars().take(32).collect()
        }
    }

    fn clamp_size(n: i64) -> i64 {
        n.clamp(MIN_SIZE, MAX_COLS.max(MAX_ROWS))
    }

    fn unique_id(&self, base: &str) -> String {
        let mut id = base.to_owned();
        let mut i = 2;
        while self.has(&id) {
            id = format!("{base}-{i}");
            i += 1;
        }
        id
    }

    pub fn count_by_owner(&self, owner: &str) -> i64 {
        self.db
            .lock()
            .query_row("SELECT COUNT(*) FROM zones WHERE owner_id = ?1", [owner], |r| r.get(0))
            .unwrap_or(0)
    }

    /// Create a zone. `None` for an invalid label or an owner at their cap.
    pub fn create(&self, label: &str, cols: i64, rows: i64, owner: Option<&str>) -> Option<String> {
        let clean = clean_name(label, MAX_NAME_LEN);
        if !label_ok(&clean) {
            return None;
        }
        if let Some(o) = owner.filter(|o| !o.is_empty())
            && self.count_by_owner(o) >= MAX_ZONES_PER_OWNER
        {
            return None;
        }
        let (c, r) = (Self::clamp_size(cols), Self::clamp_size(rows));
        let id = self.unique_id(&Self::slugify(&clean));
        self.db
            .lock()
            .execute(
                "INSERT INTO zones(id,label,arrive_col,arrive_row,cols,rows,created_at,pets,owner_id) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,'[]',?8)",
                params![id, clean, c / 2, r / 2, c, r, now_ms(), owner.filter(|o| !o.is_empty())],
            )
            .ok()?;
        Some(id)
    }

    /// Which pet variants spawn. `None` = all active variants.
    pub fn set_pets(&self, id: &str, variants: Option<&[String]>) -> bool {
        if !self.has(id) {
            return false;
        }
        let v = variants.map(|v| serde_json::to_string(v).unwrap_or_else(|_| "[]".into()));
        let _ = self
            .db
            .lock()
            .execute("UPDATE zones SET pets = ?1 WHERE id = ?2", params![v, id]);
        true
    }

    pub fn edit(&self, id: &str, label: Option<&str>, arrive: Option<(i64, i64)>) -> bool {
        let Some(cur) = self.get(id) else { return false };
        let label = label.map(|l| clean_name(l, MAX_NAME_LEN)).unwrap_or(cur.label);
        if !label_ok(&label) {
            return false;
        }
        let (ac, ar) = match arrive {
            Some((c, r)) => (Some(c), Some(r)),
            None => (cur.arrive.as_ref().map(|a| a.col), cur.arrive.as_ref().map(|a| a.row)),
        };
        self.db
            .lock()
            .execute(
                "UPDATE zones SET label=?1, arrive_col=?2, arrive_row=?3 WHERE id=?4",
                params![label, ac, ar, id],
            )
            .is_ok()
    }

    /// Delete a zone and its zone-keyed rows. The default zone never goes.
    pub fn delete(&self, id: &str) -> bool {
        if id == DEFAULT_ZONE || !self.has(id) {
            return false;
        }
        let db = self.db.lock();
        for t in [
            "zone_admins",
            "zone_acl",
            "arcade_cabinet_games",
            "pet_scores",
            "race_records",
            "race_points",
            "tv_screens",
        ] {
            let _ = db.execute(&format!("DELETE FROM {t} WHERE zone_id = ?1"), [id]);
        }
        db.execute("DELETE FROM zones WHERE id = ?1", [id]).is_ok()
    }

    // ── passwords (slow: scrypt) ─────────────────────────────────

    pub fn has_password(&self, id: &str) -> bool {
        self.pw_hash(id).is_some()
    }

    fn pw_hash(&self, id: &str) -> Option<String> {
        self.db
            .lock()
            .query_row("SELECT pw_hash FROM zones WHERE id = ?1", [id], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()
            .ok()
            .flatten()
            .flatten()
            .filter(|h| !h.is_empty())
    }

    /// Empty/None clears the lock.
    pub fn set_password(&self, id: &str, password: Option<&str>) -> bool {
        if !self.has(id) {
            return false;
        }
        let h = password.filter(|p| !p.is_empty()).map(hash_password);
        let _ = self
            .db
            .lock()
            .execute("UPDATE zones SET pw_hash = ?1 WHERE id = ?2", params![h, id]);
        true
    }

    pub fn check_password(&self, id: &str, password: &str) -> bool {
        if !self.has(id) {
            return false;
        }
        match self.pw_hash(id) {
            None => true,
            Some(h) => verify_hash(Some(&h), password),
        }
    }

    // ── arcade cabinet overrides ─────────────────────────────────

    pub fn cabinet_games_override(&self, zone: &str, cabinet: &str) -> Option<Vec<String>> {
        let raw: String = self
            .db
            .lock()
            .query_row(
                "SELECT game_ids FROM arcade_cabinet_games WHERE zone_id = ?1 AND cabinet_key = ?2",
                params![zone, cabinet],
                |r| r.get(0),
            )
            .optional()
            .ok()??;
        json_string_list(&raw)
    }

    pub fn set_cabinet_games(&self, zone: &str, cabinet: &str, ids: Option<&[String]>) {
        if zone.is_empty() || cabinet.is_empty() {
            return;
        }
        let db = self.db.lock();
        let _ = match ids {
            Some(ids) => db.execute(
                "INSERT INTO arcade_cabinet_games(zone_id, cabinet_key, game_ids) VALUES(?1,?2,?3) \
                 ON CONFLICT(zone_id, cabinet_key) DO UPDATE SET game_ids=excluded.game_ids",
                params![zone, cabinet, serde_json::to_string(ids).unwrap_or_default()],
            ),
            None => db.execute(
                "DELETE FROM arcade_cabinet_games WHERE zone_id = ?1 AND cabinet_key = ?2",
                params![zone, cabinet],
            ),
        };
    }

    pub fn cabinet_keys_with_override(&self, zone: &str) -> Vec<String> {
        self.strings("SELECT cabinet_key FROM arcade_cabinet_games WHERE zone_id = ?1", zone)
    }

    fn strings(&self, sql: &str, arg: &str) -> Vec<String> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare(sql) else { return Vec::new() };
        st.query_map([arg], |r| r.get(0))
            .map(|it| it.flatten().collect())
            .unwrap_or_default()
    }

    // ── per-zone admins ──────────────────────────────────────────

    pub fn is_zone_admin(&self, zone: &str, user: &str) -> bool {
        !zone.is_empty()
            && !user.is_empty()
            && self
                .db
                .lock()
                .query_row(
                    "SELECT 1 FROM zone_admins WHERE zone_id = ?1 AND user_id = ?2",
                    params![zone, user],
                    |_| Ok(()),
                )
                .is_ok()
    }

    pub fn set_zone_admin(&self, zone: &str, user: &str, on: bool) {
        if zone.is_empty() || user.is_empty() {
            return;
        }
        let sql = if on {
            "INSERT OR IGNORE INTO zone_admins(zone_id, user_id) VALUES(?1, ?2)"
        } else {
            "DELETE FROM zone_admins WHERE zone_id = ?1 AND user_id = ?2"
        };
        let _ = self.db.lock().execute(sql, params![zone, user]);
    }

    pub fn list_zone_admins(&self, zone: &str) -> Vec<String> {
        self.strings(
            "SELECT user_id FROM zone_admins WHERE zone_id = ?1 ORDER BY user_id",
            zone,
        )
    }

    /// A deleted account's zones become ownerless (SET NULL by hand) — deleting an owner must not
    /// delete everyone else's world. Grants are gone already, by the cascade.
    pub fn disown_zones_of(&self, user: &str) {
        let _ = self
            .db
            .lock()
            .execute("UPDATE zones SET owner_id = NULL WHERE owner_id = ?1", [user]);
    }

    // ── ownership + privacy ──────────────────────────────────────

    pub fn zone_owner(&self, zone: &str) -> Option<String> {
        self.db
            .lock()
            .query_row("SELECT owner_id FROM zones WHERE id = ?1", [zone], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()
            .ok()
            .flatten()
            .flatten()
    }

    /// Admin-only (see `adminApi`): take, transfer or clear ownership.
    pub fn set_owner(&self, zone: &str, owner: Option<&str>) -> bool {
        self.has(zone)
            && self
                .db
                .lock()
                .execute("UPDATE zones SET owner_id = ?1 WHERE id = ?2", params![owner, zone])
                .is_ok()
    }

    pub fn is_private(&self, zone: &str) -> bool {
        self.db
            .lock()
            .query_row("SELECT is_private FROM zones WHERE id = ?1", [zone], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok_and(|v| v != 0)
    }

    pub fn set_private(&self, zone: &str, on: bool) -> bool {
        self.has(zone)
            && self
                .db
                .lock()
                .execute(
                    "UPDATE zones SET is_private = ?1 WHERE id = ?2",
                    params![on as i64, zone],
                )
                .is_ok()
    }

    pub fn is_acl_member(&self, zone: &str, user: &str) -> bool {
        !zone.is_empty()
            && !user.is_empty()
            && self
                .db
                .lock()
                .query_row(
                    "SELECT 1 FROM zone_acl WHERE zone_id = ?1 AND user_id = ?2",
                    params![zone, user],
                    |_| Ok(()),
                )
                .is_ok()
    }

    pub fn acl_add(&self, zone: &str, user: &str) {
        if !zone.is_empty() && !user.is_empty() {
            let _ = self.db.lock().execute(
                "INSERT OR IGNORE INTO zone_acl(zone_id, user_id) VALUES(?1, ?2)",
                params![zone, user],
            );
        }
    }

    pub fn acl_remove(&self, zone: &str, user: &str) {
        let _ = self.db.lock().execute(
            "DELETE FROM zone_acl WHERE zone_id = ?1 AND user_id = ?2",
            params![zone, user],
        );
    }

    pub fn list_acl(&self, zone: &str) -> Vec<String> {
        self.strings("SELECT user_id FROM zone_acl WHERE zone_id = ?1 ORDER BY user_id", zone)
    }

    /// Owner, zone-admin or ACL member (a global admin is checked by the caller).
    pub fn can_enter_private_zone(&self, zone: &str, user: &str) -> bool {
        if !self.is_private(zone) {
            return true;
        }
        if user.is_empty() {
            return false;
        }
        self.zone_owner(zone).as_deref() == Some(user)
            || self.is_zone_admin(zone, user)
            || self.is_acl_member(zone, user)
    }
}

impl PolicyEnv for ZoneStore {
    fn is_zone_admin(&self, zone_id: &str, user_id: &str) -> bool {
        ZoneStore::is_zone_admin(self, zone_id, user_id)
    }
    fn zone_owner(&self, zone_id: &str) -> Option<String> {
        ZoneStore::zone_owner(self, zone_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::temp_db;

    #[test]
    fn zones_lifecycle() {
        let (db, _d) = temp_db();
        db.lock()
            .execute_batch("INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0)")
            .unwrap();
        let z = ZoneStore::new(db.clone());
        assert!(z.has(DEFAULT_ZONE));
        assert!(!z.delete(DEFAULT_ZONE), "the default zone never goes");
        let id = z.create("  My  Room! ", 3, 999, Some("ann")).unwrap();
        assert_eq!(id, "my-room");
        let c = z.get(&id).unwrap();
        assert_eq!((c.cols, c.rows), (Some(6), Some(200)));
        assert_eq!(c.pets, Some(vec![]));
        assert_eq!(z.create("My Room!", 10, 10, None).unwrap(), "my-room-2");
        assert!(z.create("\u{7}", 10, 10, None).is_none());
        z.set_zone_admin(&id, "ann", true);
        z.acl_add(&id, "ann");
        assert!(z.is_zone_admin(&id, "ann"));
        z.set_private(&id, true);
        assert!(!z.can_enter_private_zone(&id, "bob"));
        assert!(z.can_enter_private_zone(&id, "ann"));
        assert!(z.set_password(&id, Some("pw")));
        assert!(z.get(&id).unwrap().locked);
        assert!(z.check_password(&id, "pw") && !z.check_password(&id, "nope"));
        z.disown_zones_of("ann");
        assert_eq!(z.zone_owner(&id), None);
        assert!(z.delete(&id));
        assert!(z.list_zone_admins(&id).is_empty() && z.list_acl(&id).is_empty());
    }

    #[test]
    fn slugify_like_typescript() {
        assert_eq!(ZoneStore::slugify("Hello, World!"), "hello-world");
        assert_eq!(ZoneStore::slugify("!!!"), "zone");
        assert_eq!(ZoneStore::slugify("Ünïcode"), "n-code");
    }
}
