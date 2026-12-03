//! The arcade's pure logic, with no Bevy, no DOM and no network: the catalog parser
//! (`parseArcadeCatalog`), the cabinet's allow-list filter, content URLs, NET.BAT, the stored ZIP
//! js-dos' `initFs` accepts (`zip.ts`), the lobby messages and the save-load broker. Everything here
//! is unit-tested against the TypeScript's behaviour (native/docs/spec/arcade.md §3).

use std::collections::HashMap;

use serde_json::{Value, json};

/// ARCADE-54: the server drops a save over this, and a larger message costs the player the session.
pub const MAX_SAVE_BYTES: usize = 4 * 1024 * 1024;
/// ARCADE-28: an unanswered `arcadeSaveGet` resolves to "no save" after this long.
pub const SAVE_LOAD_TIMEOUT_SEC: f64 = 8.0;
/// ARCADE-10: the delete-save button stays armed this long.
pub const RESET_ARM_SEC: f64 = 2.5;
/// NET.BAT for a multiplayer-capable game played alone (ARCADE-23). The literal DOOM.EXE is the
/// oracle's too: the bundle build packages every DOOM-family engine under that name.
pub const NET_BAT_SINGLE: &str = "@echo off\r\nDOOM.EXE\r\n";

/// Which emulator loads a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emulator {
    JsDos,
    EmulatorJs,
}

impl Emulator {
    pub fn as_str(self) -> &'static str {
        match self {
            Emulator::JsDos => "jsdos",
            Emulator::EmulatorJs => "emulatorjs",
        }
    }
}

/// One catalog entry (`shared/src/arcade/games.ts` `ArcadeGame`), normalised.
#[derive(Clone, Debug, PartialEq)]
pub struct ArcadeGame {
    pub id: String,
    pub title: String,
    pub blurb: String,
    pub emulator: Emulator,
    pub file: String,
    pub version: Option<String>,
    pub multiplayer: bool,
    pub max_players: u32,
    pub core: Option<String>,
}

impl ArcadeGame {
    /// The entry as the host page reads it.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "title": self.title, "blurb": self.blurb,
            "emulator": self.emulator.as_str(), "file": self.file, "version": self.version,
            "multiplayer": self.multiplayer, "maxPlayers": self.max_players,
            "core": self.core.clone().unwrap_or_else(|| "nes".into()),
        })
    }

    /// The picker row's second line (ARCADE-07).
    pub fn subtitle(&self) -> String {
        if self.multiplayer {
            format!("{} \u{b7} up to {}P", self.blurb, self.max_players)
        } else {
            self.blurb.clone()
        }
    }
}

/// `parseArcadeCatalog`, exactly: `[]` unless an array; non-objects skipped; `id`/`file` trimmed
/// and non-empty; `emulator` one of the two; first wins on a duplicate id; `title` falls back to
/// the id (untrimmed otherwise); `maxPlayers` only from a finite NUMBER, floored, at least 1.
pub fn parse_catalog(raw: &Value) -> Vec<ArcadeGame> {
    let Some(arr) = raw.as_array() else { return Vec::new() };
    let mut out: Vec<ArcadeGame> = Vec::new();
    for e in arr {
        let Some(o) = e.as_object() else { continue };
        let s = |k: &str| o.get(k).and_then(Value::as_str);
        let id = s("id").map(str::trim).unwrap_or("");
        let file = s("file").map(str::trim).unwrap_or("");
        let emulator = match s("emulator") {
            Some("jsdos") => Emulator::JsDos,
            Some("emulatorjs") => Emulator::EmulatorJs,
            _ => continue,
        };
        if id.is_empty() || file.is_empty() || out.iter().any(|g| g.id == id) {
            continue;
        }
        let max_players = o
            .get("maxPlayers")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .map_or(1, |n| n.floor().max(1.0).min(u32::MAX as f64) as u32);
        out.push(ArcadeGame {
            id: id.to_owned(),
            title: s("title").filter(|t| !t.is_empty()).unwrap_or(id).to_owned(),
            blurb: s("blurb").unwrap_or("").to_owned(),
            emulator,
            file: file.to_owned(),
            version: s("version").map(str::to_owned),
            multiplayer: o.get("multiplayer").and_then(Value::as_bool) == Some(true),
            max_players,
            core: s("core").map(str::to_owned),
        });
    }
    out
}

/// `{gameIds: string[]}` → the set, or `None` ("no restriction") for anything malformed.
pub fn parse_allowed(raw: &Value) -> Option<Vec<String>> {
    let ids = raw.get("gameIds")?.as_array()?;
    Some(ids.iter().filter_map(Value::as_str).map(str::to_owned).collect())
}

/// ARCADE-05: catalog order, restricted to the allow-list when there is one.
pub fn filter_allowed(games: &[ArcadeGame], allowed: Option<&[String]>) -> Vec<ArcadeGame> {
    match allowed {
        Some(ids) => games.iter().filter(|g| ids.contains(&g.id)).cloned().collect(),
        None => games.to_vec(),
    }
}

/// JavaScript's `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// ARCADE-17: `/arcade/content/<file>[?v=<version>]`, without the origin.
pub fn content_path(game: &ArcadeGame) -> String {
    let v = game
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|v| format!("?v={}", encode_uri_component(v)))
        .unwrap_or_default();
    format!("/arcade/content/{}{v}", encode_uri_component(&game.file))
}

/// The cabinet query (`/arcade/allowed-games?zone=…&cabinet=…`).
pub fn allowed_path(zone: &str, cabinet: &str) -> String {
    format!(
        "/arcade/allowed-games?zone={}&cabinet={}",
        encode_uri_component(zone),
        encode_uri_component(cabinet)
    )
}

/// ARCADE-23: the IPXSETUP command for a match; `nodes = Number(m.nodes) || 2`.
pub fn net_bat_for_launch(nodes: Option<f64>, mode: &str) -> String {
    let nodes = nodes.filter(|n| n.is_finite() && *n != 0.0).unwrap_or(2.0);
    let nodes = if nodes.fract() == 0.0 {
        format!("{}", nodes as i64)
    } else {
        format!("{nodes}")
    };
    format!(
        "@echo off\r\nIPXSETUP -nodes {nodes}{}\r\n",
        if mode == "dm" { " -deathmatch" } else { "" }
    )
}

/// ARCADE-19: a js-dos bundle starts with the ZIP magic.
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x50 && bytes[1] == 0x4b
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    c ^ 0xffff_ffff
}

/// `storeZip` (zip.ts), byte for byte: STORED entries, time 0, date 0x0021, made-by 20.
pub fn store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let name = name.as_bytes();
        let crc = crc32(data);
        let offset = out.len() as u32;
        let len = data.len() as u32;
        let push16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let push32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        push32(&mut out, 0x0403_4b50);
        for x in [20u16, 0, 0, 0, 0x21] {
            push16(&mut out, x);
        }
        push32(&mut out, crc);
        push32(&mut out, len);
        push32(&mut out, len);
        push16(&mut out, name.len() as u16);
        push16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        push32(&mut central, 0x0201_4b50);
        for x in [20u16, 20, 0, 0, 0, 0x21] {
            push16(&mut central, x);
        }
        push32(&mut central, crc);
        push32(&mut central, len);
        push32(&mut central, len);
        push16(&mut central, name.len() as u16);
        for _ in 0..4 {
            push16(&mut central, 0);
        }
        push32(&mut central, 0);
        push32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

/// What `arcadeLobby` says (§3.2).
#[derive(Clone, Debug, PartialEq)]
pub enum LobbyMsg {
    State {
        members: Vec<String>,
        max: u32,
        you_are_host: bool,
        coop: bool,
        started: bool,
    },
    Busy {
        running: bool,
    },
    Closed,
}

/// Parse an `arcadeLobby` body; `None` for another cabinet's.
pub fn parse_lobby(body: &Value, cabinet: &str) -> Option<LobbyMsg> {
    if body.get("cabinet").and_then(Value::as_str) != Some(cabinet) {
        return None;
    }
    if body.get("closed").and_then(Value::as_bool) == Some(true) {
        return Some(LobbyMsg::Closed);
    }
    if body.get("busy").and_then(Value::as_bool) == Some(true) {
        return Some(LobbyMsg::Busy {
            running: body.get("reason").and_then(Value::as_str) == Some("running"),
        });
    }
    let members = body
        .get("members")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let max = body
        .get("max")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
        .map_or(4, |n| n as u32);
    Some(LobbyMsg::State {
        members,
        max,
        you_are_host: body.get("youAreHost").and_then(Value::as_bool) == Some(true),
        coop: body.get("mode").and_then(Value::as_str) == Some("coop"),
        started: body.get("started").and_then(Value::as_bool) == Some(true),
    })
}

/// What a launch tells the cabinet to do (ARCADE-39), from `arcadeLaunch`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NetLaunch {
    pub cabinet: String,
    pub alias: Option<String>,
    pub host: bool,
    pub net_bat: String,
    pub ice_servers: Vec<Value>,
}

impl NetLaunch {
    pub fn from_msg(body: &Value) -> NetLaunch {
        NetLaunch {
            cabinet: body.get("cabinet").and_then(Value::as_str).unwrap_or("").to_owned(),
            alias: body.get("alias").and_then(Value::as_str).map(str::to_owned),
            host: body.get("host").and_then(Value::as_bool).unwrap_or(false),
            net_bat: net_bat_for_launch(
                body.get("nodes").and_then(Value::as_f64),
                body.get("mode").and_then(Value::as_str).unwrap_or(""),
            ),
            ice_servers: body
                .get("iceServers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        }
    }
}

/// The host page's boot configuration. The filesystem seeds are already assembled here, in the
/// order of ARCADE-22 (saved changes, then NET.BAT last), so the page only decodes them.
pub fn boot_config(
    game: &ArcadeGame,
    content_url: &str,
    jsdos_base: &str,
    ejs_base: &str,
    init_fs: &[Vec<u8>],
    launch: Option<&NetLaunch>,
) -> Value {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let host = launch.is_some_and(|l| l.host);
    let alias = launch.and_then(|l| l.alias.clone());
    json!({
        "game": game.to_json(),
        "contentUrl": content_url,
        "jsdosBase": jsdos_base,
        "ejsBase": ejs_base,
        "initFs": init_fs.iter().map(|b| b64.encode(b)).collect::<Vec<_>>(),
        "startIpxServer": host,
        "connectIpxAddress": if host { None } else { alias.clone() },
        "registerAlias": if host { alias } else { None },
        "iceServers": launch.map(|l| l.ice_servers.clone()).unwrap_or_default(),
        "maxSaveBytes": MAX_SAVE_BYTES,
    })
}

/// The filesystem overlay for a js-dos boot: the saved changes, then NET.BAT re-asserted LAST for
/// a multiplayer-capable game (ARCADE-22/23) — the match's IPXSETUP command, or single player.
pub fn init_fs(game: &ArcadeGame, save: Option<Vec<u8>>, launch: Option<&NetLaunch>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if let Some(s) = save.filter(|s| !s.is_empty()) {
        out.push(s);
    }
    let net_bat = launch
        .map(|l| l.net_bat.clone())
        .or_else(|| game.multiplayer.then(|| NET_BAT_SINGLE.to_owned()));
    if let Some(bat) = net_bat {
        out.push(store_zip(&[("NET.BAT", bat.as_bytes())]));
    }
    out
}

/// ARCADE-28 + 4.4: one pending load per game; a newer load supersedes an older one, an answer
/// resolves it, and the deadline resolves it to "no save".
#[derive(Default, Debug)]
pub struct SaveLoads {
    pending: HashMap<String, (u64, f64)>,
    next: u64,
}

impl SaveLoads {
    /// Register a load; returns its ticket. A previous load for the game is dropped (= `null`).
    pub fn begin(&mut self, game: &str, now: f64) -> u64 {
        self.next += 1;
        self.pending
            .insert(game.to_owned(), (self.next, now + SAVE_LOAD_TIMEOUT_SEC));
        self.next
    }
    /// An `arcadeSaveData` arrived: the ticket it answers, if a load was waiting.
    pub fn answer(&mut self, game: &str) -> Option<u64> {
        self.pending.remove(game).map(|(t, _)| t)
    }
    /// Tickets whose deadline passed (each resolves to "no save").
    pub fn expired(&mut self, now: f64) -> Vec<u64> {
        let gone: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, (_, d))| now >= *d)
            .map(|(g, _)| g.clone())
            .collect();
        gone.iter()
            .filter_map(|g| self.pending.remove(g))
            .map(|(t, _)| t)
            .collect()
    }
    pub fn cancel(&mut self, ticket: u64) {
        self.pending.retain(|_, (t, _)| *t != ticket);
    }
}

/// Decode a save from `arcadeSaveData` (base64 on the Rust wire; a byte array is accepted too).
pub fn decode_save(data: &Value) -> Option<Vec<u8>> {
    use base64::Engine;
    match data {
        Value::String(s) => base64::engine::general_purpose::STANDARD.decode(s).ok(),
        Value::Array(a) => a
            .iter()
            .map(|v| v.as_u64().filter(|n| *n < 256).map(|n| n as u8))
            .collect(),
        _ => None,
    }
    .filter(|b| !b.is_empty())
}

/// The `arcadeSavePut` payload, or `None` when there is nothing storable (ARCADE-29/54).
pub fn save_put(game: &str, data: &[u8]) -> Option<Value> {
    use base64::Engine;
    if data.is_empty() || data.len() > MAX_SAVE_BYTES {
        return None;
    }
    Some(json!({ "game": game, "data": base64::engine::general_purpose::STANDARD.encode(data) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_parses_like_the_shared_validator() {
        let raw = json!([
            {"id": " doom ", "file": " doom.jsdos ", "emulator": "jsdos", "title": "", "multiplayer": true, "maxPlayers": 4.7},
            {"id": "doom", "file": "x", "emulator": "jsdos"},
            {"id": "nes", "file": "nova.nes", "emulator": "emulatorjs", "maxPlayers": "4", "core": "nes", "version": "abc", "blurb": " b "},
            {"id": "bad", "file": "x", "emulator": "mame"},
            {"id": "", "file": "x", "emulator": "jsdos"},
            "junk",
            {"id": "z", "file": "z", "emulator": "jsdos", "maxPlayers": -3}
        ]);
        let g = parse_catalog(&raw);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].id, "doom");
        assert_eq!(g[0].file, "doom.jsdos");
        assert_eq!(g[0].title, "doom");
        assert!(g[0].multiplayer);
        assert_eq!(g[0].max_players, 4);
        assert_eq!(g[1].max_players, 1, "a string is not a finite number");
        assert_eq!(g[1].blurb, " b ", "blurb is not trimmed");
        assert_eq!(g[1].emulator, Emulator::EmulatorJs);
        assert_eq!(g[2].max_players, 1);
        assert!(parse_catalog(&json!({"games": []})).is_empty());
    }

    #[test]
    fn allow_list_keeps_catalog_order() {
        let g = parse_catalog(&json!([
            {"id": "a", "file": "a", "emulator": "jsdos"},
            {"id": "b", "file": "b", "emulator": "jsdos"},
            {"id": "c", "file": "c", "emulator": "jsdos"}
        ]));
        let allowed = parse_allowed(&json!({"gameIds": ["c", "a", 3]})).unwrap();
        let ids: Vec<_> = filter_allowed(&g, Some(&allowed)).into_iter().map(|g| g.id).collect();
        assert_eq!(ids, ["a", "c"]);
        assert_eq!(filter_allowed(&g, None).len(), 3);
        assert_eq!(parse_allowed(&json!({"error": "x"})), None);
    }

    #[test]
    fn urls_encode_like_javascript() {
        let mut g =
            parse_catalog(&json!([{"id": "a", "file": "my game&.jsdos", "emulator": "jsdos", "version": "1 2"}]))
                .remove(0);
        assert_eq!(content_path(&g), "/arcade/content/my%20game%26.jsdos?v=1%202");
        g.version = None;
        assert_eq!(content_path(&g), "/arcade/content/my%20game%26.jsdos");
        assert_eq!(
            allowed_path("main", "3,4"),
            "/arcade/allowed-games?zone=main&cabinet=3%2C4"
        );
        assert_eq!(encode_uri_component("a-b_c.d!~*'()é"), "a-b_c.d!~*'()%C3%A9");
    }

    #[test]
    fn net_bat_matches_the_oracle() {
        assert_eq!(
            net_bat_for_launch(Some(3.0), "dm"),
            "@echo off\r\nIPXSETUP -nodes 3 -deathmatch\r\n"
        );
        assert_eq!(
            net_bat_for_launch(Some(2.0), "coop"),
            "@echo off\r\nIPXSETUP -nodes 2\r\n"
        );
        assert_eq!(
            net_bat_for_launch(None, "dm"),
            "@echo off\r\nIPXSETUP -nodes 2 -deathmatch\r\n"
        );
        assert_eq!(net_bat_for_launch(Some(0.0), "x"), "@echo off\r\nIPXSETUP -nodes 2\r\n");
    }

    #[test]
    fn store_zip_layout() {
        let z = store_zip(&[("NET.BAT", NET_BAT_SINGLE.as_bytes())]);
        let data = NET_BAT_SINGLE.as_bytes();
        assert_eq!(z.len(), 30 + 7 + data.len() + 46 + 7 + 22);
        assert!(is_zip(&z));
        assert_eq!(&z[8..10], &[0, 0], "method stored");
        assert_eq!(&z[12..14], &[0x21, 0], "date word");
        assert_eq!(u32::from_le_bytes(z[14..18].try_into().unwrap()), crc32(data));
        let eocd = &z[z.len() - 22..];
        assert_eq!(&eocd[..4], &0x0605_4b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([eocd[8], eocd[9]]), 1);
        assert_eq!(
            u32::from_le_bytes(eocd[16..20].try_into().unwrap()),
            (30 + 7 + data.len()) as u32
        );
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn init_fs_reasserts_net_bat_last() {
        let mp = parse_catalog(&json!([{"id": "d", "file": "d", "emulator": "jsdos", "multiplayer": true}])).remove(0);
        let sp = parse_catalog(&json!([{"id": "k", "file": "k", "emulator": "jsdos"}])).remove(0);
        let fs = init_fs(&mp, Some(vec![0x50, 0x4b, 1]), None);
        assert_eq!(fs.len(), 2);
        assert_eq!(fs[0], vec![0x50, 0x4b, 1]);
        assert!(fs[1].windows(8).any(|w| w == b"DOOM.EXE"));
        let launch =
            NetLaunch::from_msg(&json!({"cabinet": "1,1", "alias": "ar-x", "nodes": 2, "mode": "dm", "host": false}));
        let fs = init_fs(&mp, None, Some(&launch));
        assert!(fs[0].windows(8).any(|w| w == b"IPXSETUP"));
        assert!(init_fs(&sp, Some(Vec::new()), None).is_empty());
        let cfg = boot_config(&mp, "/c", "/j/", "/e/", &fs, Some(&launch));
        assert_eq!(cfg["connectIpxAddress"], "ar-x");
        assert_eq!(cfg["registerAlias"], Value::Null);
        assert_eq!(cfg["startIpxServer"], false);
    }

    #[test]
    fn lobby_messages() {
        assert_eq!(parse_lobby(&json!({"cabinet": "2,2", "closed": true}), "1,1"), None);
        assert_eq!(
            parse_lobby(&json!({"cabinet": "1,1", "closed": true}), "1,1"),
            Some(LobbyMsg::Closed)
        );
        assert_eq!(
            parse_lobby(&json!({"cabinet": "1,1", "busy": true, "reason": "running"}), "1,1"),
            Some(LobbyMsg::Busy { running: true })
        );
        let s = parse_lobby(
            &json!({"cabinet": "1,1", "members": ["a", "b"], "max": 4, "youAreHost": true, "mode": "coop", "started": false}),
            "1,1",
        );
        assert_eq!(
            s,
            Some(LobbyMsg::State {
                members: vec!["a".into(), "b".into()],
                max: 4,
                you_are_host: true,
                coop: true,
                started: false
            })
        );
    }

    #[test]
    fn save_loads_supersede_and_expire() {
        let mut s = SaveLoads::default();
        let a = s.begin("doom", 0.0);
        let b = s.begin("doom", 1.0);
        assert_ne!(a, b);
        assert_eq!(s.answer("doom"), Some(b));
        assert_eq!(s.answer("doom"), None);
        let c = s.begin("keen", 0.0);
        assert!(s.expired(7.9).is_empty());
        assert_eq!(s.expired(8.0), vec![c]);
    }

    #[test]
    fn save_payloads() {
        assert_eq!(decode_save(&json!("UEsBAg==")), Some(vec![0x50, 0x4b, 1, 2]));
        assert_eq!(decode_save(&Value::Null), None);
        assert_eq!(decode_save(&json!([80, 75])), Some(vec![80, 75]));
        assert_eq!(save_put("k", &[]), None);
        assert_eq!(save_put("k", &vec![0; MAX_SAVE_BYTES + 1]), None);
        assert_eq!(save_put("k", &[0x50, 0x4b, 1, 2]).unwrap()["data"], "UEsBAg==");
    }
}
