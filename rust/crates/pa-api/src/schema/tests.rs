//! Ports of `schemaTables.int.test.ts`, `userDataCascade.int.test.ts` and `dbIsolation.int.test.ts`.

use super::*;
use crate::db::testing::temp_db;

fn tables(conn: &Connection) -> Vec<String> {
    let mut st = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap();
    st.query_map([], |r| r.get(0)).unwrap().flatten().collect()
}

#[test]
fn live_tables_are_exactly_what_a_fresh_database_gets() {
    let (db, _dir) = temp_db();
    let got = tables(&db.lock());
    let mut want: Vec<String> = LIVE_TABLES.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(got, want, "LIVE_TABLES drifted from the DDL");
    for t in RETIRED_TABLES {
        assert!(!LIVE_TABLES.contains(t), "{t} is both live and retired");
    }
}

#[test]
fn every_user_column_cascades_and_deleting_an_account_takes_its_rows() {
    let (db, _dir) = temp_db();
    let conn = db.lock();
    // Any table with a user-ish column must declare the cascade (or be named here with a reason).
    let exempt = ["users", "zones"]; // zones.owner_id is SET NULL by hand (deleting an owner keeps the world)
    for t in tables(&conn) {
        if exempt.contains(&t.as_str()) {
            continue;
        }
        let cols = columns_of(&conn, &t);
        for c in ["user_id", "owner_id"] {
            if cols.iter().any(|x| x == c) {
                let mut st = conn.prepare(&format!("PRAGMA foreign_key_list({t})")).unwrap();
                let ok = st
                    .query_map([], |r| {
                        Ok((r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(6)?))
                    })
                    .unwrap()
                    .flatten()
                    .any(|(tbl, from, del)| tbl == "users" && from == c && del == "CASCADE");
                assert!(ok, "{t}.{c} holds an account id without ON DELETE CASCADE");
            }
        }
    }
    conn.execute_batch(
        "INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0);
         INSERT INTO sessions VALUES('s','ann',9999999999999);
         INSERT INTO user_prefs VALUES('ann','viewer','{}');
         INSERT INTO player_pos VALUES('ann','uponu',1,2,3,NULL,0,0,0);
         INSERT INTO zone_admins VALUES('z','ann');
         INSERT INTO race_points(zone_id,user_id) VALUES('z','ann');
         INSERT INTO meeting_rooms VALUES('m','ann','',0,0,NULL);
         DELETE FROM users WHERE user_id='ann';",
    )
    .unwrap();
    for t in [
        "sessions",
        "user_prefs",
        "player_pos",
        "zone_admins",
        "race_points",
        "meeting_rooms",
    ] {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{t} kept a deleted account's row");
    }
    // player_pos.dir keeps an integer an integer.
    let ty: String = conn
        .query_row(
            "SELECT type FROM pragma_table_info('player_pos') WHERE name='dir'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ty, "INTEGER");
}

#[test]
fn an_old_unconstrained_table_is_rebuilt_with_a_backup_and_orphans_go() {
    let dir = std::env::temp_dir().join(format!("pa-api-fk-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pixel.db");
    let db = crate::db::Db::open(&path).unwrap();
    {
        let conn = db.lock();
        conn.execute_batch(USERS_DDL).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (sid TEXT PRIMARY KEY, user_id TEXT NOT NULL, expires INTEGER NOT NULL);
             INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0);
             INSERT INTO sessions VALUES('a','ann',1), ('b','ghost',1);",
        )
        .unwrap();
        ensure_schema(&conn, &path);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "the orphan is gone, the live row stays");
        assert!(user_fk::up_to_date(&conn, &USER_CHILD_TABLES[0]));
    }
    let backups = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("pixel-before-fk-"))
        .count();
    assert_eq!(backups, 1);
}

#[test]
fn a_users_table_that_is_empty_while_children_hold_rows_is_refused() {
    let dir = std::env::temp_dir().join(format!("pa-api-fk2-{}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pixel.db");
    let db = crate::db::Db::open(&path).unwrap();
    let conn = db.lock();
    conn.execute_batch(USERS_DDL).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (sid TEXT PRIMARY KEY, user_id TEXT NOT NULL, expires INTEGER NOT NULL);
         INSERT INTO sessions VALUES('b','ghost',1);",
    )
    .unwrap();
    ensure_user_foreign_keys(&conn, &path);
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "broken evidence must not delete anything");
}

#[test]
fn retired_tables_are_dropped_and_unknown_ones_are_left_alone() {
    let (db, _dir) = temp_db();
    let conn = db.lock();
    conn.execute_batch(
        "CREATE TABLE voxel_signs (x INTEGER); CREATE TABLE mystery (x INTEGER);
         INSERT INTO settings VALUES('soundEnabled','true'), ('voiceNs','\"v1\"');",
    )
    .unwrap();
    drop_retired_tables(&conn);
    assert!(!table_exists(&conn, "voxel_signs"));
    assert!(table_exists(&conn, "mystery"));
    let keys: i64 = conn
        .query_row("SELECT COUNT(*) FROM settings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(keys, 1, "only the retired key goes");
}

#[test]
fn tests_never_open_the_developers_world() {
    let (db, _dir) = temp_db();
    assert!(!db.path().to_string_lossy().contains("tmp/data"));
}
