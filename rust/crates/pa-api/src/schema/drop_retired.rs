//! Drop the tables a pre-fork database brought along that nothing creates, reads or writes — a
//! port of `server/src/schema/dropRetiredTables.ts`.
//!
//! **Two independent pieces of evidence**: the name is on [`RETIRED_TABLES`] (a decision written
//! down after searching the repo) AND not on [`LIVE_TABLES`] (what this server creates; a test
//! compares it against the DDL). A table on neither list is reported and left alone — the unknown
//! case must never resolve to "delete". No snapshot is taken, deliberately (asked for explicitly).

use rusqlite::Connection;

pub const LIVE_TABLES: &[&str] = &[
    "_migrations",
    "agent_contacts",
    "agent_links",
    "agent_messages",
    "arcade_cabinet_games",
    "arcade_saves",
    "assets",
    "layouts",
    "meeting_rooms",
    "meta",
    "oauth_identities",
    "pet_scores",
    "player_pos",
    "race_points",
    "race_records",
    "sessions",
    "settings",
    "tv_screens",
    "user_prefs",
    "user_totp",
    "users",
    "zone_acl",
    "zone_admins",
    "zones",
];

pub const RETIRED_TABLES: &[&str] = &[
    "voxel_boats",
    "voxel_chests",
    "voxel_durability",
    "voxel_inventory",
    "voxel_monitors",
    "voxel_positions",
    "voxel_settings",
    "voxel_signs",
    "portals",
    "dm_keys",
    "dm_messages",
    "monitor_locks",
    "arcade_wads",
    "zone_customers",
    "zone_meta",
];

/// Global keys in `settings` that look exactly like live per-account viewer settings and are not.
pub const RETIRED_SETTINGS: &[&str] = &[
    "soundEnabled",
    "alwaysShowLabels",
    "alertVolume",
    "nonWalkableFloorTypes",
];

fn tables_in(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .and_then(|mut st| st.query_map([], |r| r.get(0)).map(|it| it.flatten().collect()))
        .unwrap_or_default()
}

pub fn drop_retired_tables(conn: &Connection) {
    let present = tables_in(conn);
    if present.iter().any(|t| t == "settings") {
        for k in RETIRED_SETTINGS {
            let _ = conn.execute("DELETE FROM settings WHERE key = ?1", [k]);
        }
    }
    // `__fkmig` leftovers are ours (an interrupted rebuild rolls back, so they should not exist).
    let unknown: Vec<&String> = present
        .iter()
        .filter(|t| !RETIRED_TABLES.contains(&t.as_str()) && !LIVE_TABLES.contains(&t.as_str()))
        .collect();
    if !unknown.is_empty() {
        tracing::warn!(
            "[schema] {} table(s) belong to neither the live schema nor the retired list and were left alone: {:?}",
            unknown.len(),
            unknown
        );
    }
    let doomed: Vec<&String> = present
        .iter()
        .filter(|t| RETIRED_TABLES.contains(&t.as_str()) && !LIVE_TABLES.contains(&t.as_str()))
        .collect();
    if doomed.is_empty() {
        return;
    }
    let mut sql = String::from("BEGIN;");
    for t in &doomed {
        sql.push_str(&format!("DROP TABLE IF EXISTS \"{t}\";"));
    }
    sql.push_str("COMMIT;");
    if let Err(e) = conn.execute_batch(&sql) {
        let _ = conn.execute_batch("ROLLBACK");
        tracing::error!("[schema] retired tables NOT dropped: {e}");
        return;
    }
    tracing::info!(
        "[schema] dropped {} retired table(s) from a pre-fork database",
        doomed.len()
    );
}
