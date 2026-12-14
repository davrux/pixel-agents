//! The "real account" of the fixture homeserver (`bench-homeserver --profile real`): what a Matrix account that
//! has been used for years looks like to the client, as far as the client's memory is concerned. The daily
//! fixture (40 rooms, two members each, one-line messages) holds the SDK's structures at a tenth of that and
//! never serves a picture.
//!
//! Everything is generated, deterministically (a seeded generator, so two runs of a bench see one account):
//!
//! * **rooms**: a few hundred, a share of them direct chats and a share encrypted, with names, topics, avatars
//!   and a power-level table; a member count from three to a few hundred (the sync's `summary`; the state events
//!   are lazy-loaded, as the client's filter asks, so only the senders of the timeline and the heroes arrive, and
//!   `/members` answers with the whole list on demand);
//! * **a history per room** that `/messages` pages through, and a timeline of twenty events in the first sync:
//!   text, emoji (ZWJ sequences and flags among them), formatted bodies, replies, pictures, files, notices,
//!   reactions; in an encrypted room `m.room.encrypted` events this device holds no keys for;
//! * **ephemeral and account data**: typing, read receipts with several readers, fully-read markers, tags, the
//!   push rules (the default set plus per-room and keyword rules), breadcrumbs, `m.direct`; **presence** for a share
//!   of the users;
//! * **the keys**: `/keys/query` answers with signed device keys (vodozemac accounts, so the signatures verify and the
//!   SDK keeps the devices) for every user it asks about, three devices each;
//! * **media**: avatars (cropped PNG thumbnails of the size asked for) and pictures of the sizes phones and
//!   screenshots have (640x480 to 4032x3024), on the authenticated and the legacy routes. The pictures are PNG with
//!   large smooth blocks, because no JPEG encoder is in the dependency graph and a noisy 12-megapixel PNG would
//!   be ten times the size of its JPEG; the decoded size, which is what the client holds, is the same.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

pub const ME: &str = "@alice:localhost";
const BASE_TS: u64 = 1_764_000_000_000;

/// What the account looks like.
#[derive(Clone, Debug)]
pub struct Cfg {
    pub rooms: usize,
    pub dms: usize,
    pub invites: usize,
    pub users: usize,
    pub history: usize,
    pub encrypted_pct: u64,
    pub image_pct: u64,
    pub max_members: usize,
    pub devices: usize,
    pub seed: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            rooms: 260,
            dms: 50,
            invites: 3,
            users: 900,
            history: 300,
            encrypted_pct: 45,
            image_pct: 5,
            max_members: 400,
            devices: 3,
            seed: 7,
        }
    }
}

impl Cfg {
    pub fn from_args(args: &[String]) -> Cfg {
        let num = |n: &str, d: u64| {
            args.iter()
                .position(|a| a == n)
                .and_then(|i| args.get(i + 1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
        };
        let d = Cfg::default();
        Cfg {
            rooms: num("--rooms", d.rooms as u64) as usize,
            dms: num("--dms", d.dms as u64) as usize,
            invites: num("--invites", d.invites as u64) as usize,
            users: num("--users", d.users as u64) as usize,
            history: num("--history", d.history as u64) as usize,
            encrypted_pct: num("--encrypted-pct", d.encrypted_pct),
            image_pct: num("--image-pct", d.image_pct),
            max_members: num("--max-members", d.max_members as u64) as usize,
            devices: num("--devices", d.devices as u64) as usize,
            seed: num("--seed", d.seed),
        }
    }
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A deterministic draw from a few keys.
fn h(seed: u64, a: u64, b: u64, c: u64) -> u64 {
    mix(mix(mix(seed ^ a) ^ b) ^ c)
}

const FIRST: &[&str] = &[
    "Ada", "Ben", "Cleo", "Dara", "Eli", "Fay", "Gus", "Hana", "Ivo", "Jun", "Kai", "Lena", "Milo", "Nora", "Omar",
    "Pia", "Quin", "Rhea", "Sam", "Tess", "Uma", "Vik", "Wren", "Xan", "Yara", "Zed", "Alma", "Bruno", "Cem", "Dina",
];
const LAST: &[&str] = &[
    "Weber", "Okafor", "Lindqvist", "Marsh", "Tanaka", "Silva", "Novak", "Haddad", "Reyes", "Kowalski", "Brandt",
    "Ito", "Petrov", "Moreau", "Singh", "Larsen", "Costa", "Yilmaz", "Becker", "Duarte",
];
const WORDS: &[&str] = &[
    "the", "build", "is", "green", "again", "so", "I", "pushed", "a", "fix", "for", "the", "flaky", "test", "that",
    "keeps", "failing", "on", "CI", "can", "someone", "review", "it", "today", "maybe", "after", "lunch", "we", "could",
    "sync", "about", "the", "release", "notes", "and", "the", "migration", "plan", "thanks", "looks", "good", "to", "me",
    "will", "merge", "when", "checks", "pass", "agreed", "let's", "ship", "it", "tomorrow", "morning", "unless", "the",
    "staging", "environment", "is", "still", "broken", "which", "it", "probably", "is", "see", "the", "thread", "above",
];
const TOPICS: &[&str] = &[
    "General chatter and announcements",
    "Release planning, roadmap questions and who is on call this week",
    "Help channel: ask anything, be kind, search before you post",
    "Off topic. Memes, music, food and the occasional rant",
    "Design reviews every Tuesday, files in the shared drive",
    "Rust, async and the borrow checker: questions welcome",
];
const EMOJI: &[&str] = &[
    "\u{1F44D}", "\u{1F389}", "\u{2764}\u{FE0F}", "\u{1F602}", "\u{1F680}", "\u{1F914}", "\u{1F64F}", "\u{1F525}",
    "\u{1F468}\u{200D}\u{1F4BB}", "\u{1F469}\u{200D}\u{1F680}", "\u{1F1E9}\u{1F1EA}", "\u{1F1FA}\u{1F1F8}",
    "\u{1F44B}\u{1F3FD}", "\u{1F9D1}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}", "\u{2705}", "\u{1F440}", "\u{1F973}",
    "\u{1F62D}", "\u{1F91D}", "\u{1F4AF}", "\u{2615}", "\u{1F355}", "\u{1F3B5}", "\u{1F9E1}",
];
/// Picture sizes and their weights (per hundred): phone photos, screenshots, small memes.
const PICTURES: &[(u32, u32, u64)] = &[(640, 480, 30), (1280, 960, 30), (1600, 1200, 20), (2048, 1536, 10), (3264, 2448, 6), (4032, 3024, 4)];

#[derive(Clone)]
pub struct Room {
    pub id: String,
    pub dm: bool,
    pub encrypted: bool,
    pub name: String,
    pub topic: Option<String>,
    pub avatar: Option<String>,
    pub joined: usize,
    /// Users (indices) with a member event in the first sync: the senders of the timeline.
    pub senders: Vec<usize>,
    /// For a direct chat: the other party.
    pub peer: usize,
    pub history: usize,
}

pub struct Real {
    pub cfg: Cfg,
    names: Vec<String>,
    has_avatar: Vec<bool>,
    pub rooms: Vec<Room>,
    media: Mutex<HashMap<(u32, u32, bool), Arc<Vec<u8>>>>,
    devices: Mutex<HashMap<String, Vec<Value>>>,
}

fn mxid(u: usize) -> String {
    format!("@u{u}:localhost")
}

pub fn room_id(i: usize) -> String {
    format!("!room{i}:localhost")
}

impl Real {
    pub fn new(cfg: Cfg) -> Arc<Real> {
        let s = cfg.seed;
        let names: Vec<String> = (0..cfg.users)
            .map(|u| {
                format!(
                    "{} {}",
                    FIRST[h(s, 1, u as u64, 0) as usize % FIRST.len()],
                    LAST[h(s, 2, u as u64, 0) as usize % LAST.len()]
                )
            })
            .collect();
        let has_avatar = (0..cfg.users).map(|u| h(s, 3, u as u64, 0) % 100 < 70).collect();
        let mut rooms = Vec::new();
        for r in 0..cfg.rooms {
            let dm = r < cfg.dms;
            let encrypted = if dm { h(s, 4, r as u64, 0) % 100 < 70 } else { h(s, 4, r as u64, 0) % 100 < cfg.encrypted_pct };
            // Group sizes: many small, a long tail of big rooms.
            let joined = if dm {
                2
            } else {
                let x = h(s, 5, r as u64, 0) % 1000;
                let n = match x {
                    0..=399 => 3 + (x as usize % 10),
                    400..=799 => 12 + (x as usize % 40),
                    800..=949 => 50 + (x as usize % 150),
                    _ => 200 + (x as usize % 800),
                };
                n.min(cfg.max_members.max(3))
            };
            let peer = h(s, 6, r as u64, 0) as usize % cfg.users;
            let n_senders = if dm { 1 } else { 2 + h(s, 7, r as u64, 0) as usize % 9 }.min(joined.max(1));
            let senders: Vec<usize> = (0..n_senders)
                .map(|k| if dm { peer } else { h(s, 8, r as u64, k as u64) as usize % cfg.users })
                .collect();
            let name = if dm {
                names[peer].clone()
            } else {
                format!("{} {}", ["Team", "Project", "Guild", "Club", "Lounge", "Ops", "Dev", "Design"][r % 8], r)
            };
            rooms.push(Room {
                id: room_id(r),
                dm,
                encrypted,
                name,
                topic: (!dm && h(s, 9, r as u64, 0) % 100 < 60).then(|| TOPICS[r % TOPICS.len()].to_owned()),
                avatar: (!dm && h(s, 10, r as u64, 0) % 100 < 60).then(|| format!("mxc://localhost/avr{r}")),
                joined,
                senders,
                peer,
                history: cfg.history,
            });
        }
        Arc::new(Real {
            cfg,
            names,
            has_avatar,
            rooms,
            media: Mutex::new(HashMap::new()),
            devices: Mutex::new(HashMap::new()),
        })
    }

    fn user_avatar(&self, u: usize) -> Option<String> {
        self.has_avatar[u].then(|| format!("mxc://localhost/avu{u}"))
    }

    fn member_event(&self, room: usize, u: usize) -> Value {
        let mut c = json!({"membership": "join", "displayname": self.names[u]});
        if let Some(a) = self.user_avatar(u) {
            c["avatar_url"] = json!(a);
        }
        json!({"type": "m.room.member", "state_key": mxid(u), "sender": mxid(u), "content": c,
               "event_id": format!("$m{room}u{u}"), "origin_server_ts": BASE_TS + u as u64})
    }

    fn state(&self, r: usize, kind: &str, key: &str, sender: &str, content: Value) -> Value {
        json!({"type": kind, "state_key": key, "sender": sender, "content": content,
               "event_id": format!("$s{r}{}", kind.replace('.', "")), "origin_server_ts": BASE_TS})
    }

    fn sentence(&self, a: u64, b: u64, words: usize) -> String {
        let mut out = String::new();
        for k in 0..words {
            if k > 0 {
                out.push(' ');
            }
            out.push_str(WORDS[h(self.cfg.seed, 20 + a, b, k as u64) as usize % WORDS.len()]);
        }
        out
    }

    /// Event `idx` of room `r` (0 = the oldest).
    pub fn event(&self, r: usize, idx: usize) -> Value {
        let room = &self.rooms[r];
        let s = self.cfg.seed;
        let who = if h(s, 30, r as u64, idx as u64) % 4 == 0 {
            ME.to_owned()
        } else {
            mxid(room.senders[h(s, 31, r as u64, idx as u64) as usize % room.senders.len()])
        };
        let ts = BASE_TS + 60_000 * (idx as u64 + 1) + (r as u64) * 1000;
        let id = format!("$r{r}e{idx}");
        let kind = h(s, 32, r as u64, idx as u64) % 100;
        if room.encrypted {
            let len = 160 + h(s, 33, r as u64, idx as u64) as usize % 700;
            let noise: String = (0..len).map(|k| (b'A' + ((k * 7 + idx * 13 + r) % 26) as u8) as char).collect();
            return json!({"type": "m.room.encrypted", "sender": who, "event_id": id, "origin_server_ts": ts,
                          "content": {"algorithm": "m.megolm.v1.aes-sha2", "ciphertext": noise, "device_id": "OTHERDEV",
                                      "sender_key": "c2VuZGVya2V5Zml4dHVyZQ", "session_id": format!("session{r}")}});
        }
        let msg = |content: Value| json!({"type": "m.room.message", "sender": who, "event_id": id, "origin_server_ts": ts, "content": content});
        let image_cut = 100 - self.cfg.image_pct.min(30);
        if kind >= image_cut {
            let class = pick_picture(h(s, 34, r as u64, idx as u64) % 100);
            let (w, hh, _) = PICTURES[class];
            return msg(json!({"msgtype": "m.image", "body": format!("IMG_{}.png", 2000 + idx),
                              "url": format!("mxc://localhost/img{class}x{r}x{idx}"),
                              "info": {"w": w, "h": hh, "mimetype": "image/png", "size": 600_000 + (w as u64 * hh as u64) / 8,
                                       "thumbnail_url": format!("mxc://localhost/img{class}x{r}x{idx}"),
                                       "thumbnail_info": {"w": 800.min(w), "h": 600.min(hh), "mimetype": "image/png", "size": 90_000}}}));
        }
        match kind {
            0..=54 => msg(json!({"msgtype": "m.text", "body": self.sentence(r as u64, idx as u64, 4 + (kind as usize % 28))})),
            55..=66 => {
                let e = EMOJI[h(s, 35, r as u64, idx as u64) as usize % EMOJI.len()];
                let e2 = EMOJI[h(s, 36, r as u64, idx as u64) as usize % EMOJI.len()];
                msg(json!({"msgtype": "m.text", "body": format!("{} {e} {} {e2}", self.sentence(r as u64, idx as u64, 4), self.sentence(1, idx as u64, 3))}))
            }
            67..=76 => {
                let t = self.sentence(r as u64, idx as u64, 10);
                msg(json!({"msgtype": "m.text", "body": format!("**{t}** see https://example.org/{r}/{idx}"),
                           "format": "org.matrix.custom.html",
                           "formatted_body": format!("<p><strong>{t}</strong> see <a href=\"https://example.org/{r}/{idx}\">the link</a></p><pre><code>let x = {idx};</code></pre>")}))
            }
            77..=85 if idx > 6 => {
                let to = idx - 1 - h(s, 37, r as u64, idx as u64) as usize % 5;
                msg(json!({"msgtype": "m.text", "body": self.sentence(r as u64, idx as u64, 9),
                           "m.relates_to": {"m.in_reply_to": {"event_id": format!("$r{r}e{to}")}}}))
            }
            86..=89 => msg(json!({"msgtype": "m.file", "body": format!("report-{idx}.pdf"), "url": format!("mxc://localhost/file{r}x{idx}"),
                                  "info": {"mimetype": "application/pdf", "size": 120_000 + idx * 37}})),
            90..=92 => msg(json!({"msgtype": "m.notice", "body": self.sentence(r as u64, idx as u64, 6)})),
            93..=95 => msg(json!({"msgtype": "m.emote", "body": self.sentence(r as u64, idx as u64, 3)})),
            _ if idx > 3 => json!({"type": "m.reaction", "sender": who, "event_id": id, "origin_server_ts": ts,
                                   "content": {"m.relates_to": {"rel_type": "m.annotation", "event_id": format!("$r{r}e{}", idx - 2),
                                                                "key": EMOJI[idx % EMOJI.len()]}}}),
            _ => msg(json!({"msgtype": "m.text", "body": self.sentence(r as u64, idx as u64, 5)})),
        }
    }

    /// A message that arrives while the client runs, in room `r`.
    pub fn live_event(&self, r: usize, k: u64) -> Value {
        self.event(r, self.cfg.history + 10 + k as usize)
    }

    pub fn first_sync(&self, limit: usize) -> Value {
        let s = self.cfg.seed;
        let mut join = serde_json::Map::new();
        let mut direct: HashMap<String, Vec<String>> = HashMap::new();
        for (r, room) in self.rooms.iter().enumerate() {
            let mut state = vec![
                self.state(r, "m.room.create", "", &mxid(room.senders[0]), json!({"creator": mxid(room.senders[0]), "room_version": "11"})),
                self.state(r, "m.room.member", ME, ME, json!({"membership": "join", "displayname": "Alice"})),
            ];
            let mut users = serde_json::Map::new();
            users.insert(mxid(room.senders[0]), json!(100));
            for k in 1..room.senders.len().min(6) {
                users.insert(mxid(room.senders[k]), json!(50));
            }
            state.push(self.state(r, "m.room.power_levels", "", &mxid(room.senders[0]), json!({
                "users": users, "users_default": 0, "events_default": 0, "state_default": 50, "ban": 50, "kick": 50, "redact": 50, "invite": 0,
                "events": {"m.room.name": 50, "m.room.avatar": 50, "m.room.power_levels": 100, "m.room.history_visibility": 100, "m.room.canonical_alias": 50, "m.room.tombstone": 100, "m.room.encryption": 100},
                "notifications": {"room": 50}})));
            state.push(self.state(r, "m.room.join_rules", "", &mxid(room.senders[0]), json!({"join_rule": if room.dm { "invite" } else { "public" }})));
            state.push(self.state(r, "m.room.history_visibility", "", &mxid(room.senders[0]), json!({"history_visibility": "shared"})));
            state.push(self.state(r, "m.room.guest_access", "", &mxid(room.senders[0]), json!({"guest_access": "forbidden"})));
            if room.encrypted {
                state.push(self.state(r, "m.room.encryption", "", &mxid(room.senders[0]), json!({"algorithm": "m.megolm.v1.aes-sha2", "rotation_period_ms": 604_800_000, "rotation_period_msgs": 100})));
            }
            if !room.dm {
                state.push(self.state(r, "m.room.name", "", &mxid(room.senders[0]), json!({"name": room.name})));
                state.push(self.state(r, "m.room.canonical_alias", "", &mxid(room.senders[0]), json!({"alias": format!("#room{r}:localhost")})));
            }
            if let Some(t) = &room.topic {
                state.push(self.state(r, "m.room.topic", "", &mxid(room.senders[0]), json!({"topic": t})));
            }
            if let Some(a) = &room.avatar {
                state.push(self.state(r, "m.room.avatar", "", &mxid(room.senders[0]), json!({"url": a, "info": {"w": 256, "h": 256, "mimetype": "image/png"}})));
            }
            // Lazy-loaded members: the senders of the timeline, and the heroes.
            for &u in &room.senders {
                state.push(self.member_event(r, u));
            }
            let first = room.history.saturating_sub(limit);
            let timeline: Vec<Value> = (first..room.history).map(|i| self.event(r, i)).collect();
            let heroes: Vec<String> = room.senders.iter().take(5).map(|&u| mxid(u)).collect();
            let mut ephemeral = Vec::new();
            if h(s, 40, r as u64, 0) % 5 == 0 {
                ephemeral.push(json!({"type": "m.typing", "content": {"user_ids": [mxid(room.senders[0])]}}));
            }
            let last_id = format!("$r{r}e{}", room.history - 1);
            let mut readers = serde_json::Map::new();
            for (k, &u) in room.senders.iter().take(8).enumerate() {
                readers.insert(mxid(u), json!({"ts": BASE_TS + 60_000 * room.history as u64 + k as u64, "thread_id": "main"}));
            }
            ephemeral.push(json!({"type": "m.receipt", "content": {last_id.clone(): {"m.read": readers}}}));
            let mut acct = vec![json!({"type": "m.fully_read", "content": {"event_id": format!("$r{r}e{}", room.history.saturating_sub(4))}})];
            if r % 9 == 0 {
                acct.push(json!({"type": "m.tag", "content": {"tags": {"m.favourite": {"order": 0.5}}}}));
            }
            join.insert(
                room.id.clone(),
                json!({
                    "summary": {"m.heroes": heroes, "m.joined_member_count": room.joined, "m.invited_member_count": h(s, 41, r as u64, 0) % 3},
                    "state": {"events": state},
                    "timeline": {"events": timeline, "prev_batch": format!("t{r}x{first}"), "limited": first > 0},
                    "ephemeral": {"events": ephemeral},
                    "account_data": {"events": acct},
                    "unread_notifications": {"highlight_count": u64::from(h(s, 42, r as u64, 0) % 17 == 0), "notification_count": h(s, 43, r as u64, 0) % 9},
                    "unread_thread_notifications": {},
                }),
            );
            if room.dm {
                direct.entry(mxid(room.peer)).or_default().push(room.id.clone());
            }
        }
        let mut invite = serde_json::Map::new();
        for i in 0..self.cfg.invites {
            let id = format!("!invite{i}:localhost");
            invite.insert(id, json!({"invite_state": {"events": [
                {"type": "m.room.name", "state_key": "", "sender": mxid(i), "content": {"name": format!("Invitation {i}")}},
                {"type": "m.room.member", "state_key": ME, "sender": mxid(i), "content": {"membership": "invite", "is_direct": false}}]}}));
        }
        let presence: Vec<Value> = (0..self.cfg.users)
            .filter(|u| h(s, 44, *u as u64, 0) % 3 == 0)
            .map(|u| {
                let state = ["online", "unavailable", "offline"][h(s, 45, u as u64, 0) as usize % 3];
                json!({"type": "m.presence", "sender": mxid(u), "content": {
                    "presence": state, "last_active_ago": h(s, 46, u as u64, 0) % 3_600_000, "currently_active": u % 7 == 0}})
            })
            .collect();
        let mut account = vec![
            json!({"type": "m.direct", "content": direct}),
            json!({"type": "m.push_rules", "content": self.push_rules()}),
            json!({"type": "m.ignored_user_list", "content": {"ignored_users": {"@spam1:localhost": {}, "@spam2:localhost": {}}}}),
            json!({"type": "im.vector.setting.breadcrumbs", "content": {"recent_rooms": self.rooms.iter().take(20).map(|r| r.id.clone()).collect::<Vec<_>>()}}),
            json!({"type": "im.vector.web.settings", "content": {"Spaces.enabledMetaSpaces": {"home_all_rooms": true}, "layout": "group", "useCompactLayout": false,
                    "custom_themes": [], "showChatEffects": true, "breadcrumbs": true}}),
            json!({"type": "m.accepted_terms", "content": {"accepted": ["https://example.org/terms/1"]}}),
        ];
        account.push(json!({"type": "im.vector.analytics", "content": {"pseudonymousAnalyticsOptIn": false}}));
        json!({
            "next_batch": "s1",
            "rooms": {"join": join, "invite": invite},
            "presence": {"events": presence},
            "account_data": {"events": account},
            "device_lists": {"changed": (0..30).map(|u| mxid(u * 7 % self.cfg.users)).collect::<Vec<_>>(), "left": []},
            "device_one_time_keys_count": {"signed_curve25519": 50},
            "device_unused_fallback_key_types": ["signed_curve25519"],
        })
    }

    pub fn push_rules(&self) -> Value {
        let rule = |id: &str, actions: Value, conditions: Value| json!({"rule_id": id, "default": true, "enabled": true, "conditions": conditions, "actions": actions});
        let notify = json!(["notify", {"set_tweak": "sound", "value": "default"}]);
        let quiet = json!(["notify"]);
        let mut room_rules = Vec::new();
        for r in (0..self.cfg.rooms).step_by(11) {
            room_rules.push(json!({"rule_id": room_id(r), "default": false, "enabled": true, "actions": []}));
        }
        let content_rules: Vec<Value> = ["deploy", "outage", "alice", "standup", "oncall", "release"]
            .iter()
            .map(|k| json!({"rule_id": k, "default": false, "enabled": true, "pattern": k, "actions": ["notify", {"set_tweak": "highlight"}]}))
            .collect();
        json!({"global": {
            "override": [
                {"rule_id": ".m.rule.master", "default": true, "enabled": false, "conditions": [], "actions": []},
                rule(".m.rule.suppress_notices", json!([]), json!([{"kind": "event_match", "key": "content.msgtype", "pattern": "m.notice"}])),
                rule(".m.rule.invite_for_me", json!(["notify", {"set_tweak": "sound", "value": "default"}]), json!([{"kind": "event_match", "key": "type", "pattern": "m.room.member"}, {"kind": "event_match", "key": "content.membership", "pattern": "invite"}, {"kind": "event_match", "key": "state_key", "pattern": ME}])),
                rule(".m.rule.member_event", json!([]), json!([{"kind": "event_match", "key": "type", "pattern": "m.room.member"}])),
                rule(".m.rule.is_user_mention", json!(["notify", {"set_tweak": "highlight"}]), json!([{"kind": "event_property_contains", "key": "content.m\\.mentions.user_ids", "value": ME}])),
                rule(".m.rule.contains_display_name", json!(["notify", {"set_tweak": "highlight"}]), json!([{"kind": "contains_display_name"}])),
                rule(".m.rule.is_room_mention", json!(["notify", {"set_tweak": "highlight"}]), json!([{"kind": "event_property_is", "key": "content.m\\.mentions.room", "value": true}, {"kind": "sender_notification_permission", "key": "room"}])),
                rule(".m.rule.roomnotif", json!(["notify", {"set_tweak": "highlight"}]), json!([{"kind": "event_match", "key": "content.body", "pattern": "@room"}, {"kind": "sender_notification_permission", "key": "room"}])),
                rule(".m.rule.tombstone", json!(["notify", {"set_tweak": "highlight"}]), json!([{"kind": "event_match", "key": "type", "pattern": "m.room.tombstone"}, {"kind": "event_match", "key": "state_key", "pattern": ""}])),
                rule(".m.rule.reaction", json!([]), json!([{"kind": "event_match", "key": "type", "pattern": "m.reaction"}])),
                rule(".m.rule.room.server_acl", json!([]), json!([{"kind": "event_match", "key": "type", "pattern": "m.room.server_acl"}, {"kind": "event_match", "key": "state_key", "pattern": ""}])),
                rule(".org.matrix.msc3930.rule.poll_response", json!([]), json!([{"kind": "event_match", "key": "type", "pattern": "org.matrix.msc3381.poll.response"}])),
            ],
            "content": content_rules,
            "room": room_rules,
            "sender": [],
            "underride": [
                rule(".m.rule.call", json!(["notify", {"set_tweak": "sound", "value": "ring"}]), json!([{"kind": "event_match", "key": "type", "pattern": "m.call.invite"}])),
                rule(".m.rule.encrypted_room_one_to_one", notify.clone(), json!([{"kind": "room_member_count", "is": "2"}, {"kind": "event_match", "key": "type", "pattern": "m.room.encrypted"}])),
                rule(".m.rule.room_one_to_one", notify.clone(), json!([{"kind": "room_member_count", "is": "2"}, {"kind": "event_match", "key": "type", "pattern": "m.room.message"}])),
                rule(".m.rule.message", quiet.clone(), json!([{"kind": "event_match", "key": "type", "pattern": "m.room.message"}])),
                rule(".m.rule.encrypted", quiet, json!([{"kind": "event_match", "key": "type", "pattern": "m.room.encrypted"}])),
            ]}})
    }

    pub fn messages(&self, room: &str, from: Option<&str>, limit: usize) -> Value {
        let Some(r) = room_index(room).filter(|r| *r < self.rooms.len()) else {
            return json!({"chunk": [], "start": "t0"});
        };
        // `t<room>x<idx>`: the events before idx, newest first.
        let idx = from
            .and_then(|f| f.rsplit('x').next())
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(self.rooms[r].history)
            .min(self.rooms[r].history);
        let lo = idx.saturating_sub(limit.clamp(1, 100));
        let chunk: Vec<Value> = (lo..idx).rev().map(|i| self.event(r, i)).collect();
        let mut out = json!({"chunk": chunk, "start": from.unwrap_or("t0")});
        if lo > 0 {
            out["end"] = json!(format!("t{r}x{lo}"));
        }
        let mut state = Vec::new();
        for &u in &self.rooms[r].senders {
            state.push(self.member_event(r, u));
        }
        out["state"] = json!(state);
        out
    }

    pub fn members(&self, room: &str) -> Vec<Value> {
        let Some(r) = room_index(room).filter(|r| *r < self.rooms.len()) else {
            return Vec::new();
        };
        let n = self.rooms[r].joined.min(self.cfg.users);
        let mut out = vec![self.state(r, "m.room.member", ME, ME, json!({"membership": "join", "displayname": "Alice"}))];
        let mut seen: Vec<usize> = Vec::new();
        for &u in &self.rooms[r].senders {
            if !seen.contains(&u) {
                seen.push(u);
            }
        }
        let mut k = 0u64;
        while seen.len() + 1 < n {
            let u = h(self.cfg.seed, 50 + r as u64, k, 0) as usize % self.cfg.users;
            k += 1;
            if !seen.contains(&u) {
                seen.push(u);
            }
        }
        out.extend(seen.into_iter().map(|u| self.member_event(r, u)));
        out
    }

    /// `/keys/query`: signed device keys for every user asked about (the account's own included).
    pub fn keys_query(&self, users: &[String]) -> Value {
        let mut out = serde_json::Map::new();
        let mut cache = self.devices.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for u in users {
            let devs = cache.entry(u.clone()).or_insert_with(|| (0..self.cfg.devices).map(|d| device_keys(u, &format!("DEV{d}"))).collect());
            let mut m = serde_json::Map::new();
            for d in devs.iter() {
                m.insert(d["device_id"].as_str().unwrap_or("D").to_owned(), d.clone());
            }
            out.insert(u.clone(), Value::Object(m));
        }
        json!({"device_keys": out, "failures": {}})
    }

    /// A media answer: `(content type, body)`. Avatars are PNG thumbnails of the size asked for, pictures PNG of
    /// their class's size (thumbnails of a picture are scaled down to the size asked for).
    pub fn media(&self, id: &str, thumb: Option<(u32, u32)>) -> Option<(&'static str, Arc<Vec<u8>>)> {
        let (w, hh, avatar) = if let Some(rest) = id.strip_prefix("img") {
            let class: usize = rest.split('x').next()?.parse().ok()?;
            let (w, hh, _) = *PICTURES.get(class)?;
            match thumb {
                Some((tw, th)) => (w.min(tw.max(16)), hh.min(th.max(16)), false),
                None => (w, hh, false),
            }
        } else if id.starts_with("avu") || id.starts_with("avr") {
            let (tw, th) = thumb.unwrap_or((256, 256));
            (tw.clamp(16, 512), th.clamp(16, 512), true)
        } else if id.starts_with("file") {
            return Some(("application/pdf", Arc::new(vec![b'%'; 120_000])));
        } else {
            return None;
        };
        let seed = h(self.cfg.seed, id.bytes().fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(u64::from(b))), 0, 0);
        let key = (w, hh, avatar);
        let mut cache = self.media.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() > 64 {
            cache.clear();
        }
        let body = cache.entry(key).or_insert_with(|| Arc::new(encode_png(w, hh, avatar, seed))).clone();
        Some(("image/png", body))
    }
}

fn room_index(room: &str) -> Option<usize> {
    room.strip_prefix("!room")?.split(':').next()?.parse().ok()
}

fn pick_picture(x: u64) -> usize {
    let mut acc = 0;
    for (i, (_, _, w)) in PICTURES.iter().enumerate() {
        acc += w;
        if x < acc {
            return i;
        }
    }
    PICTURES.len() - 1
}

/// A picture that looks like one to a PNG encoder as little as it can get away with: a gradient with large blocks
/// of low-amplitude variation (smooth enough to compress to a few percent, like a JPEG would).
fn encode_png(w: u32, hh: u32, avatar: bool, seed: u64) -> Vec<u8> {
    use image::ImageEncoder as _;
    let block = if avatar { 4 } else { 16 };
    let mut px = vec![0u8; (w * hh * 3) as usize];
    for y in 0..hh {
        for x in 0..w {
            let n = (h(seed, u64::from(x / block), u64::from(y / block), 0) % 24) as u32;
            let i = ((y * w + x) * 3) as usize;
            px[i] = ((x * 255 / w.max(1)) / 2 + n + (seed % 64) as u32) as u8;
            px[i + 1] = ((y * 255 / hh.max(1)) / 2 + n) as u8;
            px[i + 2] = (((x + y) * 255 / (w + hh).max(1)) / 2 + n + 40) as u8;
        }
    }
    let mut out = Vec::new();
    let _ = image::codecs::png::PngEncoder::new_with_quality(&mut out, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub)
        .write_image(&px, w, hh, image::ExtendedColorType::Rgb8);
    out
}

/// Signed device keys of `user`'s device `device`: a vodozemac account whose Ed25519 key signs the canonical
/// JSON of the key object, which is what the SDK verifies before it keeps a device.
fn device_keys(user: &str, device: &str) -> Value {
    let account = vodozemac::olm::Account::new();
    let keys = account.identity_keys();
    let mut obj = json!({
        "user_id": user, "device_id": device,
        "algorithms": ["m.olm.v1.curve25519-aes-sha2", "m.megolm.v1.aes-sha2"],
        "keys": {format!("curve25519:{device}"): keys.curve25519.to_base64(), format!("ed25519:{device}"): keys.ed25519.to_base64()},
    });
    let sig = account.sign(canonical(&obj)).to_base64();
    obj["signatures"] = json!({user: {format!("ed25519:{device}"): sig}});
    obj
}

/// Canonical JSON (sorted keys, no whitespace), whatever serde_json's map is.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys.into_iter().map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}
