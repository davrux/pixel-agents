//! Tallies and records — ports of `server/src/petScoreStore.ts`, `raceRecordStore.ts` and
//! `championshipStore.ts`.
//!
//! Pet scores and track records are zone facts (no foreign key; `ZoneStore::delete` clears them);
//! a pet is tallied per SLOT (`dog_0`), resolved to a name only for display. The season table is
//! personal data and cascades with the account.

use rusqlite::params;
use serde::Serialize;

use crate::db::{Db, now_ms};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PetScore {
    pub pet: String,
    pub wins: i64,
    pub losses: i64,
}

/// One fight, reported once by the room (the winner's `SCUFFLE → WIN`).
pub fn record_scuffle(db: &Db, zone: &str, winner: &str, loser: &str) {
    if zone.is_empty() || winner.is_empty() || loser.is_empty() {
        return;
    }
    let conn = db.lock();
    let sql = "INSERT INTO pet_scores (zone_id, pet, wins, losses) VALUES (?1, ?2, ?3, ?4) \
               ON CONFLICT (zone_id, pet) DO UPDATE SET wins = wins + excluded.wins, losses = losses + excluded.losses";
    let _ = conn.execute(sql, params![zone, winner, 1, 0]);
    let _ = conn.execute(sql, params![zone, loser, 0, 1]);
}

/// Best first; ties to fewer losses, then by slot, so the order is stable.
pub fn pet_table(db: &Db, zone: &str) -> Vec<PetScore> {
    let conn = db.lock();
    let Ok(mut st) = conn
        .prepare("SELECT pet, wins, losses FROM pet_scores WHERE zone_id = ?1 ORDER BY wins DESC, losses ASC, pet ASC")
    else {
        return Vec::new();
    };
    st.query_map([zone], |r| {
        Ok(PetScore {
            pet: r.get(0)?,
            wins: r.get(1)?,
            losses: r.get(2)?,
        })
    })
    .map(|it| it.flatten().collect())
    .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceRecords {
    pub laps: i64,
    pub lap_ms: i64,
    pub lap_by: String,
    pub race_ms: i64,
    pub race_by: String,
}

/// What stands for this track at this lap count; zeroes when nobody has set one.
pub fn race_records(db: &Db, zone: &str, laps: i64) -> RaceRecords {
    all_race_records(db, zone)
        .into_iter()
        .find(|r| r.laps == laps)
        .unwrap_or(RaceRecords {
            laps,
            ..Default::default()
        })
}

/// A record only replaces a slower one. `kind` is `lap` or `race`.
pub fn offer_record(db: &Db, zone: &str, laps: i64, kind: &str, ms: f64, holder: &str) -> bool {
    if !ms.is_finite() || ms <= 0.0 || !matches!(kind, "lap" | "race") {
        return false;
    }
    let holder: String = holder.chars().take(64).collect();
    db.lock()
        .execute(
            "INSERT INTO race_records (zone_id, laps, kind, ms, holder, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(zone_id, laps, kind) DO UPDATE SET ms = excluded.ms, holder = excluded.holder, at = excluded.at \
             WHERE excluded.ms < race_records.ms",
            params![zone, laps, kind, ms.round() as i64, holder, now_ms()],
        )
        .is_ok_and(|n| n > 0)
}

pub fn all_race_records(db: &Db, zone: &str) -> Vec<RaceRecords> {
    let conn = db.lock();
    let Ok(mut st) =
        conn.prepare("SELECT laps, kind, ms, holder FROM race_records WHERE zone_id = ?1 ORDER BY laps ASC")
    else {
        return Vec::new();
    };
    let rows: Vec<(i64, String, i64, String)> = st
        .query_map([zone], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default();
    let mut out: Vec<RaceRecords> = Vec::new();
    for (laps, kind, ms, holder) in rows {
        if out.last().is_none_or(|e| e.laps != laps) {
            out.push(RaceRecords {
                laps,
                ..Default::default()
            });
        }
        let e = out.last_mut().expect("pushed");
        if kind == "lap" {
            e.lap_ms = ms;
            e.lap_by = holder;
        } else {
            e.race_ms = ms;
            e.race_by = holder;
        }
    }
    out
}

pub fn clear_race_records(db: &Db, zone: &str) {
    let _ = db.lock().execute("DELETE FROM race_records WHERE zone_id = ?1", [zone]);
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingRow {
    pub user_id: String,
    /// The login id until the caller resolves a display name.
    pub name: String,
    pub points: i64,
    pub starts: i64,
    pub wins: i64,
    pub best_place: i64,
}

/// `bySeason`: points, then wins, then best place (0 = none sorts last).
fn by_season(a: &StandingRow, b: &StandingRow) -> std::cmp::Ordering {
    let bp = |r: &StandingRow| if r.best_place == 0 { 99 } else { r.best_place };
    b.points
        .cmp(&a.points)
        .then(b.wins.cmp(&a.wins))
        .then(bp(a).cmp(&bp(b)))
}

/// One finish. `place` is 1-based; 0 = did not finish. `best_place` keeps the smallest non-zero.
pub fn score_finish(db: &Db, zone: &str, user: &str, place: i64, points: i64) {
    if user.is_empty() {
        return;
    }
    let _ = db.lock().execute(
        "INSERT INTO race_points (zone_id, user_id, points, starts, wins, best_place) VALUES (?1, ?2, ?3, 1, ?4, ?5) \
         ON CONFLICT(zone_id, user_id) DO UPDATE SET points = race_points.points + excluded.points, \
         starts = race_points.starts + 1, wins = race_points.wins + excluded.wins, best_place = CASE \
         WHEN excluded.best_place = 0 THEN race_points.best_place WHEN race_points.best_place = 0 THEN excluded.best_place \
         ELSE MIN(race_points.best_place, excluded.best_place) END",
        params![zone, user, points, (place == 1) as i64, place.max(0)],
    );
}

fn standings(db: &Db, sql: &str, arg: Option<&str>) -> Vec<StandingRow> {
    let conn = db.lock();
    let Ok(mut st) = conn.prepare(sql) else {
        return Vec::new();
    };
    let map = |r: &rusqlite::Row| -> rusqlite::Result<StandingRow> {
        let user_id: String = r.get(0)?;
        Ok(StandingRow {
            name: user_id.clone(),
            user_id,
            points: r.get(1)?,
            starts: r.get(2)?,
            wins: r.get(3)?,
            best_place: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
        })
    };
    let rows = match arg {
        Some(a) => st.query_map([a], map),
        None => st.query_map([], map),
    };
    let mut v: Vec<StandingRow> = rows.map(|it| it.flatten().collect()).unwrap_or_default();
    v.sort_by(by_season);
    v
}

pub fn season_table(db: &Db, zone: &str) -> Vec<StandingRow> {
    standings(
        db,
        "SELECT user_id, points, starts, wins, best_place FROM race_points WHERE zone_id = ?1",
        Some(zone),
    )
}

/// Across every zone.
pub fn championship_table(db: &Db) -> Vec<StandingRow> {
    standings(
        db,
        "SELECT user_id, SUM(points), SUM(starts), SUM(wins), MIN(NULLIF(best_place, 0)) FROM race_points GROUP BY user_id",
        None,
    )
}

pub fn tracks_raced(db: &Db, user: &str) -> i64 {
    db.lock()
        .query_row(
            "SELECT COUNT(*) FROM race_points WHERE user_id = ?1 AND starts > 0",
            [user],
            |r| r.get(0),
        )
        .unwrap_or(0)
}

pub fn clear_season(db: &Db, zone: &str) {
    let _ = db.lock().execute("DELETE FROM race_points WHERE zone_id = ?1", [zone]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::temp_db;

    #[test]
    fn pet_scores_per_zone_and_ordered() {
        let (db, _d) = temp_db();
        record_scuffle(&db, "z", "dog_0", "cat_0");
        record_scuffle(&db, "z", "dog_0", "cat_0");
        record_scuffle(&db, "z", "cat_0", "bird_0");
        record_scuffle(&db, "other", "bird_0", "dog_0");
        let t = pet_table(&db, "z");
        assert_eq!(
            t[0],
            PetScore {
                pet: "dog_0".into(),
                wins: 2,
                losses: 0
            }
        );
        assert_eq!(t[1].pet, "cat_0");
        assert_eq!(
            t[2],
            PetScore {
                pet: "bird_0".into(),
                wins: 0,
                losses: 1
            }
        );
        assert_eq!(pet_table(&db, "other").len(), 2);
    }

    #[test]
    fn records_only_improve() {
        let (db, _d) = temp_db();
        assert!(offer_record(&db, "z", 3, "lap", 30_000.4, "ann"));
        assert!(!offer_record(&db, "z", 3, "lap", 31_000.0, "bob"));
        assert!(offer_record(&db, "z", 3, "lap", 29_000.0, "bob"));
        assert!(!offer_record(&db, "z", 3, "lap", -1.0, "bob"));
        let r = race_records(&db, "z", 3);
        assert_eq!((r.lap_ms, r.lap_by.as_str()), (29_000, "bob"));
        assert_eq!(race_records(&db, "z", 5).lap_ms, 0);
    }

    #[test]
    fn season_and_championship() {
        let (db, _d) = temp_db();
        db.lock()
            .execute_batch("INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0),('bob','u',0)")
            .unwrap();
        score_finish(&db, "a", "ann", 1, 10);
        score_finish(&db, "a", "ann", 0, 0);
        score_finish(&db, "a", "bob", 2, 10);
        score_finish(&db, "b", "bob", 3, 5);
        let s = season_table(&db, "a");
        assert_eq!(s[0].user_id, "ann", "same points, more wins");
        assert_eq!(s[0].best_place, 1);
        assert_eq!(s[0].starts, 2);
        let c = championship_table(&db);
        assert_eq!(c[0].user_id, "bob");
        assert_eq!(c[0].best_place, 2);
        assert_eq!(tracks_raced(&db, "bob"), 2);
    }
}
