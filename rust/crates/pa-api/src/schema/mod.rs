//! The schema of `pixel.db`, identical to what the Node server creates — a port of
//! `server/src/schema/tables.ts`, `userForeignKeys.ts`, `dropRetiredTables.ts`, `movePngToBlob.ts`
//! and the `CREATE TABLE` / column migrations each TypeScript store runs in its constructor.
//!
//! Both servers open the same file, so the DDL here is byte-for-byte the TypeScript one: a table
//! created by either must be the table the other expects. A fresh database gets every table with
//! its constraints; an older one gets the cheap, idempotent column migrations and the account
//! cascade. The one-time DATA migrations of the Node server (`migrateUserBlobs`,
//! `renameDuckToBird`, `renamePetConfigField`, `migrateLeftRow`, `migrateFromSplitDbs`) are not
//! repeated here: they ran on every world the Node server has opened since 2026-09, and a database
//! older than that is opened by the Node server once before this one.

mod drop_retired;
mod user_fk;

pub use drop_retired::{LIVE_TABLES, RETIRED_SETTINGS, RETIRED_TABLES, drop_retired_tables};
pub use user_fk::ensure_user_foreign_keys;

use std::path::Path;

use rusqlite::Connection;

use crate::db::{columns_of, table_exists};

/// The parent of every account-owned table, created before any of them (SQLite resolves a foreign
/// key at DML time, so a child whose parent is missing fails on its first INSERT).
pub const USERS_DDL: &str = "
  CREATE TABLE IF NOT EXISTS users (
    user_id TEXT PRIMARY KEY,
    username TEXT,
    pw_hash TEXT,
    pw_algo TEXT,
    is_admin INTEGER NOT NULL DEFAULT 0,
    agent_token TEXT NOT NULL,
    created_at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS users_agent_token ON users(agent_token);
";

/// One account-owned table: how to create it, and which column points at the account.
pub struct ChildTable {
    pub table: &'static str,
    pub column: &'static str,
    pub ddl: &'static str,
    pub indexes: Option<&'static str>,
    /// A column whose declared type is load-bearing (`player_pos.dir`, `user_totp.last_step`):
    /// SQLite's affinity would silently turn an integer into text.
    pub require_type: Option<(&'static str, &'static str)>,
    pub holds: &'static str,
}

/// Every table whose rows belong to one account — the contract `ensure_user_foreign_keys`
/// rebuilds and `userDataCascade` tests. `race_points` cascades too but is created by its store
/// (it was born with the constraint, so no database ever needed rebuilding for it).
pub const USER_CHILD_TABLES: &[ChildTable] = &[
    ChildTable {
        table: "sessions",
        column: "user_id",
        holds: "login sessions (the cookie sid and the desktop bearer token)",
        ddl: "
      CREATE TABLE IF NOT EXISTS sessions (
        sid TEXT PRIMARY KEY,
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        expires INTEGER NOT NULL
      )",
        indexes: None,
        require_type: None,
    },
    ChildTable {
        table: "arcade_saves",
        column: "user_id",
        holds: "arcade game saves",
        ddl: "
      CREATE TABLE IF NOT EXISTS arcade_saves (
        user_id TEXT REFERENCES users(user_id) ON DELETE CASCADE,
        game TEXT,
        data BLOB NOT NULL,
        updated INTEGER NOT NULL,
        PRIMARY KEY (user_id, game)
      )",
        indexes: None,
        require_type: None,
    },
    ChildTable {
        table: "zone_admins",
        column: "user_id",
        holds: "per-zone admin grants",
        ddl: "
      CREATE TABLE IF NOT EXISTS zone_admins (
        zone_id TEXT NOT NULL,
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        PRIMARY KEY (zone_id, user_id)
      )",
        indexes: None,
        require_type: None,
    },
    ChildTable {
        table: "zone_acl",
        column: "user_id",
        holds: "private-zone allow-list membership",
        ddl: "
      CREATE TABLE IF NOT EXISTS zone_acl (
        zone_id TEXT NOT NULL,
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        PRIMARY KEY (zone_id, user_id)
      )",
        indexes: None,
        require_type: None,
    },
    ChildTable {
        table: "meeting_rooms",
        column: "owner_id",
        holds: "meeting rooms the user owns",
        ddl: "
      CREATE TABLE IF NOT EXISTS meeting_rooms (
        slug TEXT PRIMARY KEY,
        owner_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        label TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL,
        pw_hash TEXT
      )",
        indexes: Some(
            "
      CREATE INDEX IF NOT EXISTS meeting_rooms_owner ON meeting_rooms(owner_id);
      CREATE INDEX IF NOT EXISTS meeting_rooms_expires ON meeting_rooms(expires_at);
    ",
        ),
        require_type: None,
    },
    ChildTable {
        table: "player_pos",
        column: "user_id",
        holds: "where the user last stood in each zone",
        ddl: "
      CREATE TABLE IF NOT EXISTS player_pos (
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        zone TEXT NOT NULL,
        col INTEGER NOT NULL,
        row INTEGER NOT NULL,
        -- Direction is 0..3 (shared/office/types.ts), so INTEGER. A TEXT column would have
        -- SQLite's TEXT affinity turn Direction.LEFT into the string '1', which the reader's
        -- isDirection() then rejects — every resumed player would face DOWN.
        dir INTEGER NOT NULL,
        point_id TEXT,
        sit INTEGER NOT NULL DEFAULT 0,
        afk INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (user_id, zone)
      )",
        indexes: None,
        require_type: Some(("dir", "INTEGER")),
    },
    ChildTable {
        table: "oauth_identities",
        column: "user_id",
        holds: "the link from an identity provider's subject to this account (OIDC / Zitadel login)",
        ddl: "
      CREATE TABLE IF NOT EXISTS oauth_identities (
        -- Which provider the subject belongs to, so a second one can be added without the
        -- subjects colliding. One row per (provider, subject): the provider's subject is the
        -- identity, and it is immutable there, which is why the account is keyed off it rather
        -- than off a username or an email that its owner can change.
        provider TEXT NOT NULL,
        subject TEXT NOT NULL,
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (provider, subject)
      )",
        indexes: Some(
            "
      CREATE INDEX IF NOT EXISTS oauth_identities_user ON oauth_identities(user_id);
    ",
        ),
        require_type: None,
    },
    ChildTable {
        table: "user_totp",
        column: "user_id",
        holds: "the authenticator-app secret, its last used step and hashed recovery codes (2FA)",
        ddl: "
      CREATE TABLE IF NOT EXISTS user_totp (
        user_id TEXT PRIMARY KEY REFERENCES users(user_id) ON DELETE CASCADE,
        -- Base32, as the authenticator app holds it. A row with enabled = 0 is an enrolment in
        -- progress: the secret was shown but no code has proved the app has it yet.
        secret TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 0,
        -- The last 30-second step a code was accepted for; only later steps are accepted, so a
        -- code seen over a shoulder cannot be replayed inside its validity window.
        last_step INTEGER NOT NULL DEFAULT -1,
        -- JSON array of SHA-256 hex digests, one per unused recovery code.
        recovery TEXT NOT NULL DEFAULT '[]',
        created_at INTEGER NOT NULL
      )",
        indexes: None,
        require_type: Some(("last_step", "INTEGER")),
    },
    ChildTable {
        table: "user_prefs",
        column: "user_id",
        holds: "pinned skins and viewer settings",
        ddl: "
      CREATE TABLE IF NOT EXISTS user_prefs (
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY (user_id, kind)
      )",
        indexes: None,
        require_type: None,
    },
    ChildTable {
        table: "agent_contacts",
        column: "user_id",
        holds: "whose agents may send messages to this user's agents (the owner allows each person)",
        ddl: "
      CREATE TABLE IF NOT EXISTS agent_contacts (
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        -- The person being ALLOWED. One direction only: user_id lets allowed_id write to them.
        allowed_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (user_id, allowed_id)
      )",
        indexes: Some(
            "
      CREATE INDEX IF NOT EXISTS agent_contacts_allowed ON agent_contacts(allowed_id);
    ",
        ),
        require_type: None,
    },
    ChildTable {
        table: "agent_links",
        column: "user_id",
        holds: "the hashed messaging token of this user's Claude Code mod",
        ddl: "
      CREATE TABLE IF NOT EXISTS agent_links (
        user_id TEXT PRIMARY KEY REFERENCES users(user_id) ON DELETE CASCADE,
        -- SHA-256 of a random 256-bit token, shown once. A new one replaces (revokes) the old.
        token_hash TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL
      )",
        indexes: None,
        require_type: None,
    },
    ChildTable {
        table: "agent_messages",
        column: "user_id",
        holds: "messages waiting for this user to accept or dismiss them",
        ddl: "
      CREATE TABLE IF NOT EXISTS agent_messages (
        id TEXT PRIMARY KEY,
        -- The recipient. A row is deleted the moment they accept or dismiss it.
        user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        from_user TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
        from_agent TEXT NOT NULL,
        to_agent TEXT,
        text TEXT NOT NULL,
        created_at INTEGER NOT NULL
      )",
        indexes: Some(
            "
      CREATE INDEX IF NOT EXISTS agent_messages_to ON agent_messages(user_id, created_at);
      CREATE INDEX IF NOT EXISTS agent_messages_from ON agent_messages(from_user);
    ",
        ),
        require_type: None,
    },
];

/// The kinds stored in `user_prefs` (`PREF_KINDS`).
pub mod pref_kinds {
    pub const CHAR_SKIN: &str = "char_skin";
    pub const PLAYER_SKIN: &str = "player_skin";
    pub const VIEWER: &str = "viewer";
    pub const WARP_STYLE: &str = "warp_style";
    pub const HELMET: &str = "helmet";
    pub const KART_SPEC: &str = "kart_spec";
}

/// The CREATE (plus indexes) for one account-owned table (`userChildDdl`).
pub fn user_child_ddl(table: &str) -> String {
    let spec = USER_CHILD_TABLES
        .iter()
        .find(|t| t.table == table)
        .unwrap_or_else(|| panic!("no DDL for account-owned table \"{table}\" (see USER_CHILD_TABLES)"));
    format!("{};{}", spec.ddl, spec.indexes.unwrap_or(""))
}

/// The tables that are not account-owned, exactly as their TypeScript stores create them.
const STORE_DDL: &str = "
  CREATE TABLE IF NOT EXISTS _migrations (key TEXT PRIMARY KEY, value TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS settings ( key TEXT PRIMARY KEY, value TEXT NOT NULL );
  CREATE TABLE IF NOT EXISTS assets (
        type TEXT NOT NULL, name TEXT NOT NULL, data TEXT NOT NULL, updatedAt INTEGER NOT NULL,
        -- Character-shaped art keeps its sheet HERE, not inside the data column. See splitArt
        -- below; an existing database gets this column from schema/movePngToBlob.ts.
        png BLOB,
        PRIMARY KEY (type, name)
      );
  CREATE TABLE IF NOT EXISTS zones (
        id TEXT PRIMARY KEY,
        label TEXT NOT NULL,
        arrive_col INTEGER, arrive_row INTEGER,
        cols INTEGER, rows INTEGER,
        created_at INTEGER NOT NULL DEFAULT 0,
        pets TEXT
      );
  CREATE TABLE IF NOT EXISTS arcade_cabinet_games (
        zone_id TEXT NOT NULL, cabinet_key TEXT NOT NULL, game_ids TEXT NOT NULL,
        PRIMARY KEY (zone_id, cabinet_key)
      );
  CREATE TABLE IF NOT EXISTS layouts (
        name TEXT PRIMARY KEY, data TEXT NOT NULL, updated_at INTEGER NOT NULL
      );
  CREATE TABLE IF NOT EXISTS meta ( key TEXT PRIMARY KEY, value TEXT NOT NULL );
  CREATE TABLE IF NOT EXISTS pet_scores (
    zone_id TEXT NOT NULL,
    pet TEXT NOT NULL,
    wins INTEGER NOT NULL DEFAULT 0,
    losses INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (zone_id, pet)
  );
  CREATE TABLE IF NOT EXISTS race_records (
    zone_id TEXT NOT NULL,
    laps INTEGER NOT NULL,
    kind TEXT NOT NULL,
    ms INTEGER NOT NULL,
    holder TEXT NOT NULL DEFAULT '',
    at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (zone_id, laps, kind)
  );
  CREATE TABLE IF NOT EXISTS race_points (
    zone_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    points INTEGER NOT NULL DEFAULT 0,
    starts INTEGER NOT NULL DEFAULT 0,
    wins INTEGER NOT NULL DEFAULT 0,
    best_place INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (zone_id, user_id)
  );
  CREATE TABLE IF NOT EXISTS tv_screens (
    zone_id TEXT NOT NULL,
    screen TEXT NOT NULL,
    png BLOB NOT NULL,
    frame_w INTEGER NOT NULL,
    frame_h INTEGER NOT NULL,
    delays TEXT NOT NULL,
    hash TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (zone_id, screen)
  );
";

/// Bring a database to this build's schema, in the order `db.ts` and the stores do it. Failures
/// are logged, never fatal: housekeeping never keeps the world down.
pub fn ensure_schema(conn: &Connection, db_path: &Path) {
    let step = |what: &str, r: rusqlite::Result<()>| {
        if let Err(e) = r {
            tracing::error!("[schema] {what}: {e}");
        }
    };
    step("users", conn.execute_batch(USERS_DDL));
    ensure_user_foreign_keys(conn, db_path);
    drop_retired_tables(conn);
    move_png_to_blob(conn);
    // A legacy username-keyed sessions table is invalid under the account model (appStore).
    let cols = columns_of(conn, "sessions");
    if cols.iter().any(|c| c == "username") && !cols.iter().any(|c| c == "user_id") {
        step("drop legacy sessions", conn.execute_batch("DROP TABLE sessions"));
    }
    step("stores", conn.execute_batch(STORE_DDL));
    for t in USER_CHILD_TABLES {
        step(t.table, conn.execute_batch(&user_child_ddl(t.table)));
    }
    migrate_user_columns(conn);
    migrate_zone_columns(conn);
}

/// `userStore`'s column migrations: `role` (backfilled from `is_admin`) and `disabled`.
fn migrate_user_columns(conn: &Connection) {
    let cols = columns_of(conn, "users");
    if !cols.iter().any(|c| c == "role") {
        let _ = conn.execute_batch(
            "ALTER TABLE users ADD COLUMN role TEXT;
             UPDATE users SET role = CASE WHEN is_admin != 0 THEN 'admin' ELSE 'user' END WHERE role IS NULL;",
        );
    }
    if !cols.iter().any(|c| c == "disabled") {
        let _ = conn.execute_batch("ALTER TABLE users ADD COLUMN disabled INTEGER NOT NULL DEFAULT 0");
    }
}

/// `zoneStore.migrateColumns`: `npc` was renamed `pets` (renamed, never re-added — it holds each
/// zone's authored pet selection), then the password, owner and privacy columns.
fn migrate_zone_columns(conn: &Connection) {
    let cols = columns_of(conn, "zones");
    let has = |n: &str| cols.iter().any(|c| c == n);
    if has("npc") && !has("pets") {
        let _ = conn.execute_batch("ALTER TABLE zones RENAME COLUMN npc TO pets");
    } else if !has("pets") {
        let _ = conn.execute_batch("ALTER TABLE zones ADD COLUMN pets TEXT");
        let _ = conn.execute(
            "UPDATE zones SET pets = '[]' WHERE id != ?1",
            [crate::zone_store::DEFAULT_ZONE],
        );
    }
    if !has("pw_hash") {
        let _ = conn.execute_batch("ALTER TABLE zones ADD COLUMN pw_hash TEXT");
    }
    if !has("owner_id") {
        let _ = conn.execute_batch("ALTER TABLE zones ADD COLUMN owner_id TEXT");
    }
    if !has("is_private") {
        let _ = conn.execute_batch("ALTER TABLE zones ADD COLUMN is_private INTEGER NOT NULL DEFAULT 0");
    }
}

/// `movePngToBlob`: an art sheet still stored as base64 inside the JSON moves into the
/// `assets.png` BLOB column. A row whose field is not a PNG is left as it was.
fn move_png_to_blob(conn: &Connection) {
    use base64::Engine;
    if !table_exists(conn, "assets") {
        return;
    }
    if !columns_of(conn, "assets").iter().any(|c| c == "png") {
        let _ = conn.execute_batch("ALTER TABLE assets ADD COLUMN png BLOB");
    }
    let rows: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT type, name, data FROM assets WHERE json_valid(data) AND json_extract(data, '$.png') IS NOT NULL",
        )
        .and_then(|mut st| {
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map(|it| it.flatten().collect())
        })
        .unwrap_or_default();
    let (mut moved, mut failed) = (0, 0);
    for (ty, name, data) in rows {
        let Ok(serde_json::Value::Object(mut meta)) = serde_json::from_str::<serde_json::Value>(&data) else {
            failed += 1;
            continue;
        };
        let Some(serde_json::Value::String(b64)) = meta.remove("png") else {
            failed += 1;
            continue;
        };
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
            failed += 1;
            continue;
        };
        if bytes.len() < 8 || bytes[..4] != [0x89, 0x50, 0x4e, 0x47] {
            failed += 1;
            continue;
        }
        let meta_json = serde_json::Value::Object(meta).to_string();
        if conn
            .execute(
                "UPDATE assets SET data = ?1, png = ?2 WHERE type = ?3 AND name = ?4",
                rusqlite::params![meta_json, bytes, ty, name],
            )
            .is_ok()
        {
            moved += 1;
        }
    }
    if moved > 0 {
        tracing::info!("[schema] moved {moved} art sheet(s) out of JSON into the assets.png column");
    }
    if failed > 0 {
        tracing::warn!("[schema] {failed} art row(s) left as they were, their png field is not a PNG");
    }
}

#[cfg(test)]
mod tests;

/// Every table and column this build reads or writes, as [`ensure_schema`] would create them.
fn expected_schema() -> Vec<(String, Vec<String>)> {
    let mem = Connection::open_in_memory().expect("in-memory sqlite");
    ensure_schema(&mem, Path::new(":memory:"));
    let mut stmt = mem
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .expect("list tables");
    let tables: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .expect("list tables")
        .filter_map(Result::ok)
        .collect();
    tables
        .into_iter()
        .map(|t| {
            let c = columns_of(&mem, &t);
            (t, c)
        })
        .collect()
}

/// The guest check (`PIXEL_RS_SHARED_DB`): the database must already hold everything this build
/// needs. Extra tables and columns are fine — a newer Node server may own more. Changes nothing.
pub fn verify_schema(conn: &Connection) -> Result<(), String> {
    let mut missing = Vec::new();
    for (table, cols) in expected_schema() {
        let have = columns_of(conn, &table);
        if have.is_empty() {
            missing.push(format!("table {table}"));
            continue;
        }
        for c in cols.iter().filter(|c| !have.contains(c)) {
            missing.push(format!("{table}.{c}"));
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "shared database is missing what this build needs ({}); start or update the Node server that owns it first",
            missing.join(", ")
        ))
    }
}

#[cfg(test)]
mod verify_tests {
    use super::*;

    #[test]
    fn a_full_schema_passes_and_a_missing_column_is_named() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(verify_schema(&conn).unwrap_err().contains("table users"));
        ensure_schema(&conn, Path::new(":memory:"));
        verify_schema(&conn).unwrap();
        conn.execute_batch("ALTER TABLE users DROP COLUMN disabled").unwrap();
        let e = verify_schema(&conn).unwrap_err();
        assert!(e.contains("users.disabled"), "{e}");
    }
}
