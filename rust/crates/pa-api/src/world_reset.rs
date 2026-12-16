//! `PIXEL_RESET_WORLD=<token>` — a port of `server/src/worldReset.ts`.
//!
//! Empties everything except the accounts and what belongs to them, once per token. Survivors are
//! an ALLOW-list ([`KEEP_TABLES`] plus the personal `playerAvatar` rows of `assets`): a table added
//! later is wiped by default, so a new table holding account data must be added here in the same
//! change. A `VACUUM INTO` backup is written first — no backup, no wipe.

use std::path::Path;

use rusqlite::Connection;

use crate::db::vacuum_backup;

/// Tables whose contents survive the wipe.
pub const KEEP_TABLES: &[&str] = &[
    "users",
    "_migrations",
    "user_prefs",
    "oauth_identities",
    "user_totp",
    "agent_contacts",
    "agent_links",
    "agent_messages",
];
const KEEP_ASSET_TYPE: &str = "playerAvatar";
const MARKER: &str = "world_reset";

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0)
}

/// Returns how many rows were removed (`None` when nothing ran or it was refused).
pub fn maybe_reset_world(conn: &Connection, db_path: &Path, token: &str) -> Option<i64> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let done: Option<String> = conn
        .query_row("SELECT value FROM _migrations WHERE key = ?1", [MARKER], |r| r.get(0))
        .ok();
    if done.as_deref().and_then(|v| v.split('|').next()) == Some(token) {
        return None;
    }
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .and_then(|mut st| st.query_map([], |r| r.get(0)).map(|it| it.flatten().collect()))
        .unwrap_or_default();
    if !tables.iter().any(|t| t == "users") {
        record_done(conn, token, 0);
        return Some(0);
    }
    match vacuum_backup(conn, db_path, "before-reset") {
        Ok(b) => tracing::info!("[reset] backup written: {}", b.display()),
        Err(e) => {
            tracing::error!("[reset] ABORTED — could not write a backup: {e}");
            return None;
        }
    }
    let mut removed = 0;
    let res = (|| -> rusqlite::Result<()> {
        conn.execute_batch("BEGIN")?;
        for t in &tables {
            if KEEP_TABLES.contains(&t.as_str()) {
                continue;
            }
            let quoted = format!("\"{}\"", t.replace('"', "\"\""));
            let filter = if t == "assets" {
                format!(" WHERE type <> '{KEEP_ASSET_TYPE}'")
            } else {
                String::new()
            };
            let n = count(conn, &format!("SELECT count(*) FROM {quoted}{filter}"));
            if n == 0 {
                continue;
            }
            conn.execute_batch(&format!("DELETE FROM {quoted}{filter}"))?;
            removed += n;
            tracing::info!("[reset]   {t}: {n} row(s) deleted");
        }
        record_done(conn, token, removed);
        conn.execute_batch("COMMIT")
    })();
    if let Err(e) = res {
        let _ = conn.execute_batch("ROLLBACK");
        tracing::error!("[reset] FAILED, database unchanged: {e}");
        return None;
    }
    let _ = conn.execute_batch("VACUUM");
    tracing::info!("[reset] done — {removed} row(s) removed");
    Some(removed)
}

fn record_done(conn: &Connection, token: &str, removed: i64) {
    let _ = conn.execute(
        "INSERT OR REPLACE INTO _migrations(key, value) VALUES(?1, ?2)",
        [MARKER, &format!("{token}|{}|{removed}", crate::db::now_ms())],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::temp_db;

    #[test]
    fn wipes_the_world_keeps_accounts_once_per_token() {
        let (db, dir) = temp_db();
        let conn = db.lock();
        conn.execute_batch(
            "INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0);
             INSERT INTO user_prefs VALUES('ann','viewer','{}');
             INSERT INTO sessions VALUES('s','ann',1);
             INSERT INTO assets(type,name,data,updatedAt) VALUES('playerAvatar','ann','{}',0),('character','char_9','{}',0);
             INSERT INTO layouts VALUES('uponu','{}',0);",
        )
        .unwrap();
        assert!(maybe_reset_world(&conn, db.path(), "t1").unwrap() >= 3);
        let n = |sql: &str| count(&conn, sql);
        assert_eq!(n("SELECT count(*) FROM users"), 1);
        assert_eq!(n("SELECT count(*) FROM user_prefs"), 1);
        assert_eq!(n("SELECT count(*) FROM sessions"), 0);
        assert_eq!(n("SELECT count(*) FROM layouts"), 0);
        assert_eq!(n("SELECT count(*) FROM assets"), 1, "only the avatar stays");
        assert!(maybe_reset_world(&conn, db.path(), "t1").is_none(), "once per token");
        let backups = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("before-reset"))
            .count();
        assert_eq!(backups, 1);
    }
}
