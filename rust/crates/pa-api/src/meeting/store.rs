//! `meeting_rooms` — a port of `server/src/meetingRoomStore.ts`. Rows cascade with their owner.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::db::{Db, now_ms};
use crate::pwhash::{hash_password, verify_hash};
use crate::text::random_b64url;

pub const MAX_ACTIVE_ROOMS_PER_OWNER: i64 = 100;
pub const MIN_MEETING_ROOM_PASSWORD_LEN: usize = 8;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingRoom {
    pub slug: String,
    pub owner_id: String,
    pub label: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub has_password: bool,
}

const COLS: &str = "slug, owner_id, label, created_at, expires_at, pw_hash";

fn to_room(r: &rusqlite::Row) -> rusqlite::Result<MeetingRoom> {
    Ok(MeetingRoom {
        slug: r.get(0)?,
        owner_id: r.get(1)?,
        label: r.get(2)?,
        created_at: r.get(3)?,
        expires_at: r.get(4)?,
        has_password: r.get::<_, Option<String>>(5)?.is_some_and(|h| !h.is_empty()),
    })
}

#[derive(Clone)]
pub struct MeetingRoomStore {
    db: Db,
}

impl MeetingRoomStore {
    pub fn new(db: Db) -> MeetingRoomStore {
        MeetingRoomStore { db }
    }

    pub fn count_active_by_owner(&self, owner: &str) -> i64 {
        self.db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM meeting_rooms WHERE owner_id = ?1 AND expires_at > ?2",
                params![owner, now_ms()],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }

    /// A fresh 128-bit slug. Slow when a password is set (scrypt).
    pub fn create(&self, owner: &str, ttl_ms: i64, label: &str, password: Option<&str>) -> Result<MeetingRoom, String> {
        let slug = (0..5)
            .map(|_| random_b64url(16))
            .find(|s| self.get(s).is_none())
            .ok_or("could not allocate a room slug")?;
        let now = now_ms();
        let pw = password.filter(|p| !p.is_empty()).map(hash_password);
        self.db
            .lock()
            .execute(
                "INSERT INTO meeting_rooms(slug, owner_id, label, created_at, expires_at, pw_hash) VALUES(?1,?2,?3,?4,?5,?6)",
                params![slug, owner, label, now, now + ttl_ms, pw],
            )
            .map_err(|e| e.to_string())?;
        self.get(&slug).ok_or_else(|| "room vanished".into())
    }

    pub fn get(&self, slug: &str) -> Option<MeetingRoom> {
        if slug.len() > 64 {
            return None;
        }
        self.db
            .lock()
            .query_row(
                &format!("SELECT {COLS} FROM meeting_rooms WHERE slug = ?1"),
                [slug],
                to_room,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn is_expired(room: &MeetingRoom) -> bool {
        now_ms() >= room.expires_at
    }

    /// Slow (scrypt).
    pub fn verify_password(&self, slug: &str, password: &str) -> bool {
        let row: Option<Option<String>> = self
            .db
            .lock()
            .query_row("SELECT pw_hash FROM meeting_rooms WHERE slug = ?1", [slug], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten();
        match row {
            None => false,
            Some(None) => true,
            Some(Some(h)) if h.is_empty() => true,
            Some(Some(h)) => verify_hash(Some(&h), password),
        }
    }

    fn list(&self, sql: &str, arg: Option<&str>) -> Vec<MeetingRoom> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare(sql) else { return Vec::new() };
        let rows = match arg {
            Some(a) => st.query_map([a], to_room),
            None => st.query_map([], to_room),
        };
        rows.map(|it| it.flatten().collect()).unwrap_or_default()
    }

    pub fn list_all(&self) -> Vec<MeetingRoom> {
        self.list(
            &format!("SELECT {COLS} FROM meeting_rooms ORDER BY created_at DESC"),
            None,
        )
    }

    pub fn list_by_owner(&self, owner: &str) -> Vec<MeetingRoom> {
        self.list(
            &format!("SELECT {COLS} FROM meeting_rooms WHERE owner_id = ?1 ORDER BY created_at DESC"),
            Some(owner),
        )
    }

    pub fn delete(&self, slug: &str) -> bool {
        self.db
            .lock()
            .execute("DELETE FROM meeting_rooms WHERE slug = ?1", [slug])
            .is_ok_and(|n| n > 0)
    }

    /// Rows expired for longer than the grace (default a day). The world or a timer calls this
    /// hourly; [`crate::ApiState::open`] once at boot.
    pub fn prune_expired(&self, grace_ms: i64) -> usize {
        self.db
            .lock()
            .execute("DELETE FROM meeting_rooms WHERE expires_at < ?1", [now_ms() - grace_ms])
            .unwrap_or(0)
    }
}
