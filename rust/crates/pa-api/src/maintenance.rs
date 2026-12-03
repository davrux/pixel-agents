//! Boot housekeeping — a port of `server/src/maintenance/startupCleanup.ts` and its tasks
//! (`orphanAvatars.ts`, `orphanAssets.ts`, `retireFurniture.ts`, the unpacked-art report).
//!
//! The contract every task honours, because nobody is watching a boot: two independent sources
//! of evidence; a refusal when the evidence looks broken (an unreadable registry makes everything
//! look unused); a grace period so recent work is never touched; only what nothing can reach is
//! destroyed; and a task can never keep the server from starting (a failure is logged and skipped).
//!
//! Not repeated here: `art-left-row` (a one-time data migration the Node server ran; it is
//! remembered in `_migrations` there).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use rusqlite::params;
use serde_json::{Value, json};

use crate::db::{Db, now_ms};

pub const ORPHAN_GRACE_DAYS: i64 = 7;
/// Below this, a `users` table is treated as unreadable rather than as empty.
pub const MIN_HEALTHY_USERS: usize = 1;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, PartialEq)]
pub struct StoredAsset {
    pub name: String,
    pub bytes: i64,
    pub updated_at: i64,
}

#[derive(Debug, Default, PartialEq)]
pub struct AvatarPrune {
    pub refused: Option<String>,
    pub deletable: Vec<StoredAsset>,
    pub too_young: Vec<StoredAsset>,
    pub owned: Vec<StoredAsset>,
}

/// `decideAvatarPrune`: an avatar whose account is gone, old enough to be sure.
pub fn decide_avatar_prune(rows: Vec<StoredAsset>, users: &HashSet<String>, now: i64, grace_days: i64) -> AvatarPrune {
    let (owned, orphans): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| users.contains(&r.name));
    if users.len() < MIN_HEALTHY_USERS {
        return AvatarPrune {
            refused: Some(format!(
                "the users table lists {} account(s) — it looks unreadable, so no avatar is deleted",
                users.len()
            )),
            deletable: vec![],
            too_young: orphans,
            owned,
        };
    }
    let cutoff = now - grace_days * DAY_MS;
    let (deletable, too_young) = orphans
        .into_iter()
        .partition(|r| r.updated_at > 0 && r.updated_at < cutoff);
    AvatarPrune {
        refused: None,
        deletable,
        too_young,
        owned,
    }
}

pub fn stored_assets(db: &Db, ty: &str) -> Vec<StoredAsset> {
    let conn = db.lock();
    let Ok(mut st) =
        conn.prepare("SELECT name, length(data) + COALESCE(length(png), 0), updatedAt FROM assets WHERE type = ?1")
    else {
        return Vec::new();
    };
    st.query_map([ty], |r| {
        Ok(StoredAsset {
            name: r.get(0)?,
            bytes: r.get(1)?,
            updated_at: r.get(2)?,
        })
    })
    .map(|it| it.flatten().collect())
    .unwrap_or_default()
}

fn account_ids(db: &Db) -> HashSet<String> {
    let conn = db.lock();
    let Ok(mut st) = conn.prepare("SELECT user_id FROM users") else {
        return HashSet::new();
    };
    st.query_map([], |r| r.get(0))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

fn delete_assets(db: &Db, ty: &str, names: &[String]) -> usize {
    let conn = db.lock();
    names
        .iter()
        .map(|n| {
            conn.execute("DELETE FROM assets WHERE type = ?1 AND name = ?2", params![ty, n])
                .unwrap_or(0)
        })
        .sum()
}

/// Every id any Tiled tileset offers (a tile's `id` property) — the definition of "not an orphan".
pub fn known_asset_ids(repo: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(dir) = std::fs::read_dir(repo.join("assets/tiled")) else {
        return out;
    };
    for e in dir.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("tsj") {
            continue;
        }
        let Some(ts) = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            continue;
        };
        for tile in ts.get("tiles").and_then(Value::as_array).into_iter().flatten() {
            for prop in tile.get("properties").and_then(Value::as_array).into_iter().flatten() {
                if prop.get("name").and_then(Value::as_str) == Some("id")
                    && let Some(id) = prop.get("value").and_then(Value::as_str).filter(|s| !s.is_empty())
                {
                    out.insert(id.to_owned());
                }
            }
        }
    }
    out
}

/// Every id the stored maps place, with where.
pub fn placed_asset_ids(db: &Db) -> BTreeMap<String, Vec<String>> {
    let rows: Vec<(String, String)> = {
        let conn = db.lock();
        conn.prepare("SELECT name, data FROM layouts")
            .and_then(|mut st| {
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|it| it.flatten().collect())
            })
            .unwrap_or_default()
    };
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (zone, data) in rows {
        let Ok(layout) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        for key in ["furniture", "decals"] {
            for item in layout.get(key).and_then(Value::as_array).into_iter().flatten() {
                if let Some(id) = item.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    let w = out.entry(id.to_owned()).or_default();
                    let where_ = format!("zone {zone}");
                    if !w.contains(&where_) {
                        w.push(where_);
                    }
                }
            }
        }
    }
    out
}

fn mb(bytes: i64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes / 1024).max(1))
    } else {
        format!("{:.2} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

fn prune_orphan_avatars(db: &Db, _repo: &Path) -> Option<String> {
    let d = decide_avatar_prune(
        stored_assets(db, crate::art::PLAYER_AVATAR),
        &account_ids(db),
        now_ms(),
        ORPHAN_GRACE_DAYS,
    );
    if let Some(why) = d.refused {
        tracing::warn!("[cleanup] prune-orphan-avatars skipped: {why}");
        return None;
    }
    if d.deletable.is_empty() {
        return None;
    }
    let names: Vec<String> = d.deletable.iter().map(|r| r.name.clone()).collect();
    let n = delete_assets(db, crate::art::PLAYER_AVATAR, &names);
    let bytes: i64 = d.deletable.iter().map(|r| r.bytes).sum();
    Some(format!(
        "pruned {n} avatar(s) whose account is gone, {} freed",
        mb(bytes)
    ))
}

/// `furniture` is not an asset type any more: the remaining rows are retired, with a copy of them
/// written beside the database first (a row a tileset still carries had been overriding that art).
fn retire_furniture(db: &Db, repo: &Path) -> Option<String> {
    let rows = stored_assets(db, "furniture");
    if rows.is_empty() {
        return None;
    }
    let known = known_asset_ids(repo);
    let shadowing = rows.iter().filter(|r| known.contains(&r.name)).count();
    let names: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
    let dump: Vec<Value> = {
        let conn = db.lock();
        names
            .iter()
            .map(|n| {
                let (data, at): (String, Option<i64>) = conn
                    .query_row(
                        "SELECT data, updatedAt FROM assets WHERE type = 'furniture' AND name = ?1",
                        [n],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap_or_default();
                json!({ "name": n, "updatedAt": at, "encoding": "text", "data": data })
            })
            .collect()
    };
    let stamp = now_ms();
    let dir = db.path().parent().unwrap_or(Path::new(".")).to_path_buf();
    let file = dir.join(format!("retired-furniture-{stamp}.json"));
    let body = json!({ "type": "furniture", "retiredAt": stamp, "rows": dump });
    if let Err(e) = std::fs::write(&file, serde_json::to_vec_pretty(&body).unwrap_or_default()) {
        tracing::warn!("[cleanup] retire-furniture-overrides skipped: could not write the copy ({e})");
        return None;
    }
    let n = delete_assets(db, "furniture", &names);
    Some(format!(
        "retired {n} furniture override(s), {shadowing} of them had been overriding tileset art; copy at {}",
        file.display()
    ))
}

fn report_unavailable_placements(db: &Db, repo: &Path) -> Option<String> {
    let known = known_asset_ids(repo);
    if known.is_empty() {
        return None; // no evidence; a broken registry would accuse every map
    }
    let missing: Vec<String> = placed_asset_ids(db)
        .into_iter()
        .filter(|(id, _)| !known.contains(id))
        .map(|(id, w)| format!("{id} ({})", w.join(", ")))
        .collect();
    if !missing.is_empty() {
        tracing::warn!(
            "[cleanup] {} placed id(s) no tileset carries any more: {}",
            missing.len(),
            missing.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
        );
    }
    None
}

fn report_unpacked_art(db: &Db, _repo: &Path) -> Option<String> {
    let (n, bytes): (i64, i64) = db
        .lock()
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(length(data)), 0) FROM assets \
             WHERE type IN ('character', 'pet', 'playerAvatar') AND png IS NULL \
             AND json_valid(data) AND json_extract(data, '$.png') IS NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, 0));
    if n > 0 {
        tracing::warn!(
            "[cleanup] {n} art row(s) are still stored as pixels ({}); scripts/repack-art.sh --apply converts them. \
             This server serves only packed rows.",
            mb(bytes)
        );
    }
    None
}

type Task = (&'static str, fn(&Db, &Path) -> Option<String>);

/// Everything that runs at boot, in order.
pub const CLEANUP_TASKS: &[Task] = &[
    ("retire-furniture-overrides", retire_furniture),
    ("report-unavailable-placements", report_unavailable_placements),
    ("report-unpacked-art", report_unpacked_art),
    ("prune-orphan-avatars", prune_orphan_avatars),
];

/// Never fails: a task that errors (or panics) is logged and skipped.
pub fn run_startup_cleanup(db: &Db, repo: &Path) {
    for (name, task) in CLEANUP_TASKS {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task(db, repo))) {
            Ok(Some(said)) => tracing::info!("[cleanup] {name}: {said}"),
            Ok(None) => {}
            Err(_) => tracing::warn!("[cleanup] {name} failed, skipping"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(name: &str, at: i64) -> StoredAsset {
        StoredAsset {
            name: name.into(),
            bytes: 100,
            updated_at: at,
        }
    }

    #[test]
    fn avatar_prune_rules() {
        let now = 100 * DAY_MS;
        let users: HashSet<String> = ["ann".to_string()].into();
        let d = decide_avatar_prune(
            vec![a("ann", 1), a("gone", 1), a("fresh", now - DAY_MS), a("zero", 0)],
            &users,
            now,
            7,
        );
        assert_eq!(d.deletable, vec![a("gone", 1)]);
        assert_eq!(d.too_young.len(), 2, "recent and undated are held back");
        assert_eq!(d.owned, vec![a("ann", 1)]);
        let refused = decide_avatar_prune(vec![a("gone", 1)], &HashSet::new(), now, 7);
        assert!(
            refused.refused.is_some() && refused.deletable.is_empty(),
            "an empty users table is broken evidence"
        );
    }

    #[test]
    fn startup_cleanup_prunes_only_old_orphans() {
        let (db, _d) = crate::db::testing::temp_db();
        db.lock()
            .execute_batch(
                "INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0);
                 INSERT INTO assets(type,name,data,updatedAt) VALUES('playerAvatar','ann','{}',1),
                   ('playerAvatar','gone','{}',1),('playerAvatar','new','{}',99999999999999);",
            )
            .unwrap();
        run_startup_cleanup(&db, Path::new("/nonexistent"));
        let names: Vec<String> = stored_assets(&db, "playerAvatar").into_iter().map(|r| r.name).collect();
        assert!(names.contains(&"ann".into()) && names.contains(&"new".into()) && !names.contains(&"gone".into()));
    }
}
