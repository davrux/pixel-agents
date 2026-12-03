//! One map per zone, keyed by the zone id, in the `layouts` table — a port of
//! `server/src/zoneMapStore.ts`.
//!
//! The map is stored as the `OfficeLayout` JSON the Tiled import produced. This store hands it out
//! as it is stored: the format migration (`migrateLayout`, v1/v2 → v3) is the world crate's
//! business (`pa-world` reads layout version 3 and nothing else), and a migration that cannot be
//! completed must never be written back — which is easiest to guarantee by not writing here at all.

use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::db::{Db, now_ms};

#[derive(Clone)]
pub struct ZoneMapStore {
    db: Db,
}

impl ZoneMapStore {
    pub fn new(db: Db) -> ZoneMapStore {
        let s = ZoneMapStore { db };
        s.migrate_from_named_layouts();
        s
    }

    /// The zone's map JSON, or `None` if none was pushed (or the row is not JSON).
    pub fn get(&self, zone: &str) -> Option<Value> {
        let raw: String = self
            .db
            .lock()
            .query_row("SELECT data FROM layouts WHERE name = ?1", [zone], |r| r.get(0))
            .optional()
            .ok()??;
        serde_json::from_str(&raw).ok()
    }

    /// The raw stored text and its `updated_at` (when a HUMAN last pushed it).
    pub fn get_raw(&self, zone: &str) -> Option<(String, i64)> {
        self.db
            .lock()
            .query_row("SELECT data, updated_at FROM layouts WHERE name = ?1", [zone], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()
            .ok()?
    }

    pub fn has(&self, zone: &str) -> bool {
        self.db
            .lock()
            .query_row("SELECT 1 FROM layouts WHERE name = ?1", [zone], |_| Ok(()))
            .is_ok()
    }

    /// Replace the zone's map (a push is the only caller).
    pub fn put(&self, zone: &str, data: &Value) -> Result<(), String> {
        self.db
            .lock()
            .execute(
                "INSERT INTO layouts(name,data,updated_at) VALUES(?1,?2,?3) \
                 ON CONFLICT(name) DO UPDATE SET data=excluded.data, updated_at=excluded.updated_at",
                params![zone, data.to_string(), now_ms()],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn delete(&self, zone: &str) {
        let _ = self.db.lock().execute("DELETE FROM layouts WHERE name = ?1", [zone]);
    }

    /// Every zone id that has a map.
    pub fn zones(&self) -> Vec<String> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare("SELECT name FROM layouts ORDER BY name") else {
            return Vec::new();
        };
        st.query_map([], |r| r.get(0))
            .map(|it| it.flatten().collect())
            .unwrap_or_default()
    }

    /// One-time, idempotent: what each zone's `active/<zone>` pointer named becomes its single map.
    fn migrate_from_named_layouts(&self) {
        let db = self.db.lock();
        let pointers: Vec<(String, String)> = db
            .prepare("SELECT key, value FROM meta WHERE key LIKE 'active/%'")
            .and_then(|mut st| {
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|it| it.flatten().collect())
            })
            .unwrap_or_default();
        for (key, value) in pointers {
            let zone = &key["active/".len()..];
            if zone.is_empty() {
                continue;
            }
            let row: Option<(String, i64)> = db
                .query_row(
                    "SELECT data, updated_at FROM layouts WHERE name = ?1",
                    [format!("{zone}/{value}")],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .ok()
                .flatten();
            let has: bool = db
                .query_row("SELECT 1 FROM layouts WHERE name = ?1", [zone], |_| Ok(()))
                .is_ok();
            if let (Some((data, at)), false) = (row, has) {
                let _ = db.execute(
                    "INSERT INTO layouts(name,data,updated_at) VALUES(?1,?2,?3)",
                    params![zone, data, at],
                );
            }
            let _ = db.execute("DELETE FROM layouts WHERE name LIKE ?1", [format!("{zone}/%")]);
            let _ = db.execute("DELETE FROM meta WHERE key = ?1", [&key]);
        }
        let _ = db.execute("DELETE FROM layouts WHERE name LIKE '%/%'", []);
    }
}
