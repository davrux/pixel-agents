//! Multiplayer arcade matches per cabinet — a port of `server/src/arcadeLobby.ts`.
//!
//! The TypeScript registered room message handlers; here each handler is a method that returns
//! the messages to send (`(session id, message)`), so the world validates the sender's session
//! and delivers. Matches are keyed by cabinet and deleted when they dissolve or empty, and a
//! leaving session is removed from every match ([`ArcadeLobby::leave`]) — bounded by live players.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use super::ArcadeGame;

#[derive(Clone, Debug)]
struct Member {
    session: String,
    name: String,
}

#[derive(Clone, Debug)]
struct Match {
    game: String,
    cabinet: String,
    mode: &'static str,
    alias: String,
    host: String,
    members: Vec<Member>,
    max: u32,
    started: bool,
}

pub type Outbox = Vec<(String, Value)>;

/// A cabinet key: two signed coordinates, `col,row`.
pub fn is_cabinet(c: &str) -> bool {
    let ok = |p: &str| {
        let d = p.strip_prefix('-').unwrap_or(p);
        !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
    };
    c.split_once(',').is_some_and(|(a, b)| ok(a) && ok(b))
}

#[derive(Default)]
pub struct ArcadeLobby(Mutex<HashMap<String, Match>>);

fn lobby_msgs(m: &Match) -> Outbox {
    let names: Vec<&str> = m.members.iter().map(|x| x.name.as_str()).collect();
    let host = m
        .members
        .iter()
        .find(|x| x.session == m.host)
        .map(|x| x.name.clone())
        .unwrap_or_default();
    m.members
        .iter()
        .map(|mem| {
            (
                mem.session.clone(),
                json!({ "type": "arcadeLobby", "cabinet": m.cabinet, "game": m.game, "mode": m.mode,
                    "members": names, "host": host, "youAreHost": mem.session == m.host,
                    "max": m.max, "started": m.started }),
            )
        })
        .collect()
}

impl ArcadeLobby {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Match>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `arcadeLobbyJoin`. `game` is the catalog entry the world resolved from the requested id.
    pub fn join(&self, session: &str, name: &str, game: Option<&ArcadeGame>, cabinet: &str) -> Outbox {
        let Some(game) = game.filter(|g| g.multiplayer) else {
            return vec![];
        };
        if !is_cabinet(cabinet) {
            return vec![];
        }
        let mut m = self.map();
        if let Some(cur) = m.get(cabinet)
            && !cur.members.iter().any(|x| x.session == session)
            && (cur.game != game.id || cur.started)
        {
            return vec![(
                session.to_owned(),
                json!({ "type": "arcadeLobby", "cabinet": cabinet, "busy": true,
                    "reason": if cur.started { "running" } else { "othergame" }, "game": cur.game }),
            )];
        }
        let entry = m.entry(cabinet.to_owned()).or_insert_with(|| {
            let mut b = [0u8; 6];
            rand::RngCore::fill_bytes(&mut rand::rng(), &mut b);
            Match {
                game: game.id.clone(),
                cabinet: cabinet.to_owned(),
                mode: "dm",
                alias: format!("ar-{}", crate::text::hex(&b)),
                host: session.to_owned(),
                members: vec![],
                max: game.max_players.max(1),
                started: false,
            }
        });
        if !entry.members.iter().any(|x| x.session == session) {
            if entry.members.len() as u32 >= entry.max {
                return vec![];
            }
            entry.members.push(Member {
                session: session.to_owned(),
                name: name.to_owned(),
            });
        }
        lobby_msgs(entry)
    }

    /// A session leaves (message or disconnect). The host leaving before start dissolves it.
    pub fn leave(&self, session: &str) -> Outbox {
        let mut m = self.map();
        let Some(cab) = m
            .iter()
            .find(|(_, x)| x.members.iter().any(|y| y.session == session))
            .map(|(k, _)| k.clone())
        else {
            return vec![];
        };
        let entry = m.get_mut(&cab).expect("found above");
        if entry.started {
            entry.members.retain(|x| x.session != session);
            if entry.members.is_empty() {
                m.remove(&cab);
            }
            vec![]
        } else if entry.host == session {
            let gone = m.remove(&cab).expect("found above");
            gone.members
                .iter()
                .map(|x| {
                    (
                        x.session.clone(),
                        json!({ "type": "arcadeLobby", "cabinet": cab, "closed": true }),
                    )
                })
                .collect()
        } else {
            entry.members.retain(|x| x.session != session);
            lobby_msgs(entry)
        }
    }

    /// `arcadeLobbyLeave`: only for a member of that cabinet's match.
    pub fn leave_cabinet(&self, session: &str, cabinet: &str) -> Outbox {
        let member = is_cabinet(cabinet)
            && self
                .map()
                .get(cabinet)
                .is_some_and(|m| m.members.iter().any(|x| x.session == session));
        if member { self.leave(session) } else { vec![] }
    }

    /// `arcadeLobbyMode`: host only, before start.
    pub fn set_mode(&self, session: &str, cabinet: &str, mode: &str) -> Outbox {
        let mut m = self.map();
        let Some(e) = m.get_mut(cabinet).filter(|e| e.host == session && !e.started) else {
            return vec![];
        };
        e.mode = if mode == "coop" { "coop" } else { "dm" };
        lobby_msgs(e)
    }

    /// `arcadeLobbyStart`: host only, two or more players. One ICE set for the whole match.
    pub fn start(&self, session: &str, cabinet: &str, ice_servers: Vec<Value>) -> Outbox {
        let mut m = self.map();
        let Some(e) = m
            .get_mut(cabinet)
            .filter(|e| e.host == session && !e.started && e.members.len() >= 2)
        else {
            return vec![];
        };
        e.started = true;
        let nodes = e.members.len();
        e.members
            .iter()
            .map(|mem| {
                (
                    mem.session.clone(),
                    json!({ "type": "arcadeLaunch", "cabinet": e.cabinet, "game": e.game, "alias": e.alias,
                        "nodes": nodes, "mode": e.mode, "host": mem.session == e.host, "iceServers": ice_servers }),
                )
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.map().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> ArcadeGame {
        ArcadeGame {
            id: "doom".into(),
            title: "Doom".into(),
            blurb: String::new(),
            emulator: "jsdos".into(),
            file: "d".into(),
            version: None,
            multiplayer: true,
            max_players: 2,
            core: None,
        }
    }

    #[test]
    fn lobby_flow() {
        let l = ArcadeLobby::default();
        let g = game();
        assert!(l.join("a", "Ann", Some(&g), "nope").is_empty());
        assert_eq!(l.join("a", "Ann", Some(&g), "3,4").len(), 1);
        assert_eq!(l.join("b", "Bob", Some(&g), "3,4").len(), 2);
        assert!(l.join("c", "Cid", Some(&g), "3,4").is_empty(), "full");
        assert!(l.start("b", "3,4", vec![]).is_empty(), "host only");
        let launch = l.start("a", "3,4", vec![]);
        assert_eq!(launch.len(), 2);
        assert_eq!(launch[0].1["type"], "arcadeLaunch");
        let busy = l.join("c", "Cid", Some(&g), "3,4");
        assert_eq!(busy[0].1["reason"], "running");
        l.leave("a");
        l.leave("b");
        assert!(l.is_empty(), "an emptied match is deleted");
        l.join("a", "Ann", Some(&g), "1,1");
        l.join("b", "Bob", Some(&g), "1,1");
        let closed = l.leave("a");
        assert_eq!(closed.len(), 2);
        assert!(l.is_empty(), "the host leaving dissolves it");
    }
}
