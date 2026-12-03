//! The types every part of the client shares to talk to the server — see the crate doc.

use bevy::prelude::*;
use pa_world::catalog::Catalog;
use pa_world::layout::Layout;

/// The map and catalog of the zone we are in, once both have arrived.
#[derive(Resource, Default)]
pub struct ZoneData {
    pub zone: Option<String>,
    pub layout: Option<Layout>,
    pub catalog: Option<Catalog>,
    /// Bumped whenever either changes, so the scene knows to rebuild.
    pub generation: u32,
}

/// One server event (`{type, …}`), as the Phaser client's `room.onMessage('m', …)` saw it.
#[derive(Message, Clone, Debug)]
pub struct ServerMsg {
    pub ty: String,
    pub body: serde_json::Value,
}

impl ServerMsg {
    pub fn str(&self, key: &str) -> &str {
        self.body.get(key).and_then(|v| v.as_str()).unwrap_or("")
    }
    pub fn i64(&self, key: &str) -> Option<i64> {
        self.body.get(key).and_then(|v| v.as_i64())
    }
    pub fn bool(&self, key: &str) -> bool {
        self.body.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }
}

/// Commands waiting to go out (`room.send(type, payload)`), flushed every frame.
#[derive(Resource, Default)]
pub struct Outbox {
    queue: Vec<String>,
    kart: Option<String>,
}

impl Outbox {
    /// Queue `{"type": ty, …payload}`. `payload` must be a JSON object (or null).
    pub fn send(&mut self, ty: &str, payload: serde_json::Value) {
        let mut obj = match payload {
            serde_json::Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        obj.insert("type".into(), serde_json::Value::String(ty.into()));
        self.queue.push(serde_json::Value::Object(obj).to_string());
    }

    /// The latest kart controls (`kartInput`); only the newest is sent, unreliably.
    pub fn kart_input(&mut self, payload: serde_json::Value) {
        self.kart = Some(payload.to_string());
    }

    /// For the transport: everything queued since the last flush.
    pub fn take(&mut self) -> (Vec<String>, Option<String>) {
        (std::mem::take(&mut self.queue), self.kart.take())
    }
}

/// Who we are, from `viewerIdentity` (sent on every join).
#[derive(Resource, Default, Clone, Debug)]
pub struct Viewer {
    pub user_id: String,
    pub username: String,
    pub is_admin: bool,
    pub role: String,
    pub zone_admin: bool,
    pub agent_token: String,
    pub character_skin: Option<String>,
    pub player_skin: Option<String>,
    /// Our own pawn's engine id — the pawn whose `Pawn.id` equals this is us.
    pub player_id: Option<i32>,
    pub version: String,
    pub protocol: i64,
}

/// The connection's lifecycle, for the loading overlay and the reconnect / kicked curtains.
///
/// An end the app chose (reload, sign-out — see [`crate::app::is_leaving`]) never becomes
/// `Lost`, so it never raises the reconnect curtain; zone travel keeps the connection altogether.
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub enum Connection {
    #[default]
    Connecting,
    Connected,
    /// Lost; the string says why (for the curtain). The client reconnects by reloading.
    Lost(String),
    /// The server put us out on purpose (an admin's kick, a second session); the string is the
    /// server's reason. No reconnect: the curtain offers a reload.
    Kicked(String),
    /// Never connected: the server's connect token names another protocol than this build's
    /// `pa_proto::PROTOCOL_ID` (the server's id, carried in the token). lightyear's client takes the
    /// id from the token and checks nothing itself, so without this a mismatched build would join
    /// and misdecode the world. The version gate offers the release page (desktop) or a reload.
    Outdated(i64),
}
