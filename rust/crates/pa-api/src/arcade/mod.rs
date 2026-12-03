//! The arcade's server side — ports of `server/src/arcadeCatalog.ts`, `arcadeDefaults.ts`,
//! `arcadeSaveStore.ts`, `arcadeSaveRoom.ts` (as plain functions the world's message handlers
//! call), `arcadeTurn.ts` and `arcadeLobby.ts` (as a state machine that returns the messages to
//! send, so the world only has to deliver them).

pub mod api;
pub mod lobby;

pub use lobby::ArcadeLobby;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use hmac::{Hmac, Mac};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::app_store::AppStore;
use crate::db::{Db, now_ms};

/// One catalog entry (`ArcadeGame`, `shared/arcade/games.ts`).
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArcadeGame {
    pub id: String,
    pub title: String,
    pub blurb: String,
    pub emulator: String,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub multiplayer: bool,
    pub max_players: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core: Option<String>,
}

/// `parseArcadeCatalog`: unknown emulators, missing ids/files and duplicates are dropped.
pub fn parse_catalog(raw: &Value) -> Vec<ArcadeGame> {
    let Some(arr) = raw.as_array() else { return Vec::new() };
    let mut out: Vec<ArcadeGame> = Vec::new();
    for e in arr {
        let s = |k: &str| e.get(k).and_then(Value::as_str);
        let id = s("id").map(str::trim).unwrap_or("");
        let file = s("file").map(str::trim).unwrap_or("");
        let emulator = s("emulator").unwrap_or("");
        if id.is_empty() || file.is_empty() || !["jsdos", "emulatorjs"].contains(&emulator) {
            continue;
        }
        if out.iter().any(|g| g.id == id) {
            continue;
        }
        out.push(ArcadeGame {
            id: id.into(),
            title: s("title").filter(|t| !t.is_empty()).unwrap_or(id).into(),
            blurb: s("blurb").unwrap_or("").into(),
            emulator: emulator.into(),
            file: file.into(),
            version: s("version").map(str::to_owned),
            multiplayer: e.get("multiplayer") == Some(&Value::Bool(true)),
            max_players: e
                .get("maxPlayers")
                .and_then(Value::as_f64)
                .filter(|f| f.is_finite())
                .map(|f| f.floor().max(1.0) as u32)
                .unwrap_or(1),
            core: s("core").map(str::to_owned),
        });
    }
    out
}

/// The catalog, re-read when `catalog.json` changes (`getArcadeCatalog`).
#[derive(Default)]
pub struct Catalog(Mutex<Option<(SystemTime, Vec<ArcadeGame>)>>);

/// `arcadeContentDir`: the configured dir, else `<repo>/tmp/arcade-content` if it exists.
pub fn content_dir(configured: Option<&Path>, repo: &Path) -> Option<PathBuf> {
    if let Some(d) = configured {
        return Some(d.to_path_buf());
    }
    let dev = repo.join("tmp/arcade-content");
    dev.exists().then_some(dev)
}

impl Catalog {
    pub fn games(&self, dir: Option<&Path>) -> Vec<ArcadeGame> {
        let Some(dir) = dir else { return Vec::new() };
        let path = dir.join("catalog.json");
        let Ok(mtime) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
            *self.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
            return Vec::new();
        };
        let mut c = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((t, g)) = c.as_ref()
            && *t == mtime
        {
            return g.clone();
        }
        let games = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|v| parse_catalog(&v))
            .unwrap_or_else(|| {
                tracing::warn!("[arcade] cannot read {}", path.display());
                Vec::new()
            });
        *c = Some((mtime, games.clone()));
        games
    }
}

const DEFAULT_GAMES_KEY: &str = "arcadeDefaultGames";

/// The default game list unconfigured cabinets follow; `None` = never set (all games).
pub fn default_games(app: &AppStore) -> Option<Vec<String>> {
    match app.setting(DEFAULT_GAMES_KEY)? {
        Value::Array(a) => Some(a.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()),
        _ => None,
    }
}

pub fn set_default_games(app: &AppStore, ids: &[String]) {
    app.set_setting(DEFAULT_GAMES_KEY, &json!(ids));
}

/// `resolveAllowedGames`: the cabinet's override, else the default, else everything — filtered
/// to what the catalog actually has.
pub fn resolve_allowed_games(app: &AppStore, games: &[ArcadeGame], over: Option<Vec<String>>) -> Vec<String> {
    let ids = over
        .or_else(|| default_games(app))
        .unwrap_or_else(|| games.iter().map(|g| g.id.clone()).collect());
    ids.into_iter().filter(|id| games.iter().any(|g| g.id == *id)).collect()
}

// ── saves (per account, cascading) ──────────────────────────────

/// DOS savegames are kilobytes; this is a generous guard.
pub const ARCADE_SAVE_MAX_BYTES: usize = 4 * 1024 * 1024;

pub fn save_get(db: &Db, user: &str, game: &str) -> Option<Vec<u8>> {
    if user.is_empty() || game.is_empty() {
        return None;
    }
    db.lock()
        .query_row(
            "SELECT data FROM arcade_saves WHERE user_id = ?1 AND game = ?2",
            params![user, game],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
}

/// No-op for an empty or oversized save, and for an account that is gone (the foreign key).
pub fn save_set(db: &Db, user: &str, game: &str, data: &[u8]) {
    if user.is_empty() || game.is_empty() || data.is_empty() || data.len() > ARCADE_SAVE_MAX_BYTES {
        return;
    }
    let _ = db.lock().execute(
        "INSERT INTO arcade_saves (user_id, game, data, updated) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(user_id, game) DO UPDATE SET data = excluded.data, updated = excluded.updated",
        params![user, game, data, now_ms()],
    );
}

pub fn save_remove(db: &Db, user: &str, game: &str) {
    if !user.is_empty() && !game.is_empty() {
        let _ = db.lock().execute(
            "DELETE FROM arcade_saves WHERE user_id = ?1 AND game = ?2",
            params![user, game],
        );
    }
}

// ── TURN (`arcadeTurn.ts`) ─────────────────────────────────────

/// ICE servers for a match: STUN (explicit, else derived from the TURN hosts) and TURN with an
/// ephemeral credential (`username` = expiry, `credential` = base64 HMAC-SHA1 of it).
pub fn ice_servers(
    turn_urls: &[String],
    stun_urls: &[String],
    secret: Option<&str>,
    ttl: i64,
    now_ms: i64,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut stun: Vec<String> = stun_urls.to_vec();
    if stun.is_empty() {
        for t in turn_urls {
            let rest = t.strip_prefix("turns:").or_else(|| t.strip_prefix("turn:"));
            if let Some(r) = rest {
                let s = format!("stun:{r}");
                if !stun.contains(&s) {
                    stun.push(s);
                }
            }
        }
    }
    if !stun.is_empty() {
        out.push(json!({ "urls": stun }));
    }
    if let Some(secret) = secret.filter(|s| !s.is_empty())
        && !turn_urls.is_empty()
    {
        use base64::Engine;
        let username = (now_ms / 1000 + ttl).to_string();
        let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret.as_bytes()).expect("any key length");
        mac.update(username.as_bytes());
        let credential = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        out.push(json!({ "urls": turn_urls, "username": username, "credential": credential }));
    }
    out
}

/// `arcadeIceServers` from `ARCADE_TURN_URLS`, `ARCADE_STUN_URLS`, `ARCADE_TURN_SECRET`,
/// `ARCADE_TURN_TTL`.
pub fn ice_servers_from_env() -> Vec<Value> {
    let list = |k: &str| -> Vec<String> {
        std::env::var(k)
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let secret = std::env::var("ARCADE_TURN_SECRET").ok();
    let ttl = std::env::var("ARCADE_TURN_TTL")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|v| *v != 0)
        .unwrap_or(43200);
    ice_servers(
        &list("ARCADE_TURN_URLS"),
        &list("ARCADE_STUN_URLS"),
        secret.as_deref().map(str::trim),
        ttl,
        now_ms(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_parse_drops_bad_entries() {
        let g = parse_catalog(&json!([
            {"id": "doom", "file": "doom.jsdos", "emulator": "jsdos", "multiplayer": true, "maxPlayers": 4.7},
            {"id": "doom", "file": "x", "emulator": "jsdos"},
            {"id": "bad", "file": "x", "emulator": "mame"},
            {"id": "", "file": "x", "emulator": "jsdos"},
        ]));
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].max_players, 4);
        assert_eq!(g[0].title, "doom");
    }

    #[test]
    fn turn_credentials_like_typescript() {
        // arcadeTurn.int.test.ts: username is expiry seconds, credential base64(HMAC-SHA1).
        let s = ice_servers(&["turn:relay.example:3478".into()], &[], Some("s3cret"), 100, 1_000_000);
        assert_eq!(s[0]["urls"], json!(["stun:relay.example:3478"]));
        assert_eq!(s[1]["username"], "1100");
        assert_eq!(s[1]["credential"].as_str().unwrap().len(), 28);
        assert!(ice_servers(&[], &[], Some("s"), 1, 0).is_empty());
        let no_secret = ice_servers(&["turn:a:1".into()], &[], None, 1, 0);
        assert_eq!(no_secret.len(), 1, "no TURN without a secret, STUN still derived");
    }

    #[test]
    fn saves_are_bounded_and_cascade() {
        let (db, _d) = crate::db::testing::temp_db();
        db.lock()
            .execute_batch("INSERT INTO users(user_id, agent_token, created_at) VALUES('ann','t',0)")
            .unwrap();
        save_set(&db, "ann", "doom", b"abc");
        save_set(&db, "ann", "big", &vec![0; ARCADE_SAVE_MAX_BYTES + 1]);
        save_set(&db, "ghost", "doom", b"abc");
        assert_eq!(save_get(&db, "ann", "doom").as_deref(), Some(&b"abc"[..]));
        assert!(save_get(&db, "ann", "big").is_none());
        assert!(save_get(&db, "ghost", "doom").is_none());
        db.lock().execute("DELETE FROM users", []).unwrap();
        assert!(save_get(&db, "ann", "doom").is_none());
    }
}
