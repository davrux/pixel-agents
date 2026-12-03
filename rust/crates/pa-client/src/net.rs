//! The connection to the server: connect, receive the join payloads and events, send intent.
//!
//! Every panel talks to the server through two things only:
//! - [`ServerMsg`] — a Bevy message per `client.send('m', {type, …})`, read with
//!   `MessageReader<ServerMsg>` and matched on `ty`; the body is the TypeScript JSON shape.
//! - [`Outbox`] — `outbox.send("playerMove", json!({"col": 3, "row": 4}))`, the exact
//!   `room.send(type, payload)` of the Phaser client. The server validates everything.

use bevy::prelude::*;
use bevy::tasks::futures_lite::future::{block_on, poll_once};
use bevy::tasks::{IoTaskPool, Task};
use lightyear::netcode::{ConnectToken, NetcodeClient};
use lightyear::prelude::client::*;
use lightyear::prelude::*;
use lightyear::websocket::prelude::client::ClientConfig;
pub use pa_client_core::net::*;
use pa_proto::*;
use pa_world::catalog::Catalog;
use pa_world::layout::Layout;

use pa_client_core::app::{AppControl, AppPhase, is_leaving, last_zone};
use pa_client_core::server_io::{FetchError, ServerAccess, get};
use pa_client_core::{Endpoints, NetReceive};

pub struct NetPlugin;

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ZoneData>()
            .init_resource::<Connecting>()
            .init_resource::<Outbox>()
            .init_resource::<Viewer>()
            .init_resource::<Connection>()
            .add_systems(
                PreUpdate,
                (request_token, connect, receive, receive_events, track_connection)
                    .chain()
                    .in_set(NetReceive),
            )
            // After lightyear's receive (it buffers in PreUpdate and clears in Last).
            .configure_sets(PreUpdate, NetReceive.after(MessageSystems::Receive))
            .add_systems(PostUpdate, flush_outbox);
    }
}

/// The connect token being fetched, then the connection being made.
#[derive(Resource, Default)]
enum Connecting {
    #[default]
    Idle,
    Fetching(Task<Result<Vec<u8>, FetchError>>),
    Done,
}

/// Ask the server for a connect token — it only hands one to a signed-in session. Once we are in
/// the world phase (the desktop signs in first), for the zone we were in last time.
fn request_token(access: Res<ServerAccess>, phase: Res<AppPhase>, mut state: ResMut<Connecting>) {
    if *phase != AppPhase::World || !matches!(*state, Connecting::Idle) {
        return;
    }
    let path = token_path(last_zone().as_deref());
    let access = access.clone();
    *state = Connecting::Fetching(IoTaskPool::get().spawn(async move { get(&access, &path).await }));
}

/// `/rs/connect-token`, naming the zone to start in (the server validates it and falls back to
/// its default zone). Not `arrive`: a start resumes where we stood, as the Phaser client did.
pub fn token_path(zone: Option<&str>) -> String {
    match zone.filter(|z| {
        !z.is_empty() && z.len() <= 64 && z.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        Some(z) => format!("/rs/connect-token?zone={z}"),
        None => "/rs/connect-token".into(),
    }
}

fn connect(
    mut state: ResMut<Connecting>,
    endpoints: Res<Endpoints>,
    mut phase: ResMut<AppPhase>,
    mut access: ResMut<ServerAccess>,
    mut control: MessageWriter<AppControl>,
    mut commands: Commands,
) -> Result {
    let Connecting::Fetching(task) = &mut *state else {
        return Ok(());
    };
    let Some(result) = block_on(poll_once(task)) else {
        return Ok(());
    };
    *state = Connecting::Done;
    let bytes = match result {
        Ok(b) => b,
        Err(FetchError::Status(401)) => {
            warn!("not signed in (the session expired or was revoked)");
            // The desktop goes back to its sign-in screen in place (nothing is loaded yet); the
            // browser goes to the server's sign-in page.
            if cfg!(target_arch = "wasm32") {
                control.write(AppControl::SessionExpired);
            } else {
                let mut s = pa_client_core::app::saved_session();
                s.token = None;
                pa_client_core::app::save_session(&s);
                access.bearer = None;
                *phase = AppPhase::SignIn;
                *state = Connecting::Idle;
            }
            return Ok(());
        }
        Err(e) => {
            // The server is unreachable (or answered nonsense): say so through the reconnect
            // curtain, which keeps probing and — on the desktop — offers another server. Logging
            // it alone left the app on its loading screen with no way out.
            error!("connect token: {e}");
            commands.insert_resource(Connection::Lost(format!("Cannot reach the server: {e}")));
            return Ok(());
        }
    };
    if let Some(server) = token_protocol(&bytes)
        && server != PROTOCOL_ID
    {
        warn!("the server speaks protocol {server:#x}, this build {PROTOCOL_ID:#x}: not connecting");
        commands.insert_resource(Connection::Outdated(server as i64));
        return Ok(());
    }
    let token = ConnectToken::try_from_bytes(&bytes).map_err(|e| format!("connect token: {e:?}"))?;
    #[cfg(target_arch = "wasm32")]
    let config = ClientConfig;
    #[cfg(not(target_arch = "wasm32"))]
    let config = ClientConfig::builder().with_no_cert_validation();
    let client = commands
        .spawn((
            Name::new("client"),
            Client,
            ReplicationReceiver,
            NetcodeClient::new(
                Authentication::Token(token),
                lightyear::netcode::client_plugin::NetcodeConfig {
                    client_timeout_secs: 5,
                    ..default()
                },
            )?,
            WebSocketClientIo::from_url(config, endpoints.ws.clone()),
        ))
        .id();
    commands.trigger(Connect { entity: client });
    info!("connecting to {}", endpoints.ws);
    Ok(())
}

/// The protocol id a connect token was issued for. The token's public header is
/// `NETCODE_VERSION` (13 bytes) followed by the protocol id as a big-endian u64 (lightyear_netcode
/// `ConnectToken::write_to`); the field itself is crate-private, so it is read off the bytes.
/// `None` for a token that does not start with the netcode version this build knows.
pub fn token_protocol(bytes: &[u8]) -> Option<u64> {
    let v = lightyear::netcode::NETCODE_VERSION;
    if !bytes.starts_with(v) {
        return None;
    }
    let id: [u8; 8] = bytes.get(v.len()..v.len() + 8)?.try_into().ok()?;
    Some(u64::from_be_bytes(id))
}

fn receive(
    mut zone_rx: Query<&mut MessageReceiver<ZoneLoaded>, With<Client>>,
    mut cat_rx: Query<&mut MessageReceiver<CatalogLoaded>, With<Client>>,
    mut data: ResMut<ZoneData>,
) {
    for mut rx in &mut cat_rx {
        for m in rx.receive() {
            match pa_world::unpack(&m.catalog)
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<Catalog>(&b).map_err(|e| e.to_string()))
            {
                Ok(c) => {
                    info!("catalog: {} ids, {} sheets", c.entries.len(), c.sheets.len());
                    data.catalog = Some(c);
                    data.generation += 1;
                }
                Err(e) => error!("catalog: {e}"),
            }
        }
    }
    for mut rx in &mut zone_rx {
        for m in rx.receive() {
            match pa_world::unpack(&m.layout)
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<Layout>(&b).map_err(|e| e.to_string()))
            {
                Ok(l) => {
                    info!("zone {}: {}x{}", m.zone, l.cols, l.rows);
                    data.zone = Some(m.zone);
                    data.layout = Some(l);
                    data.generation += 1;
                }
                Err(e) => error!("zone: {e}"),
            }
        }
    }
}

fn receive_events(
    mut rx: Query<&mut MessageReceiver<ServerEvent>, With<Client>>,
    mut out: MessageWriter<ServerMsg>,
    mut viewer: ResMut<Viewer>,
    mut conn: ResMut<Connection>,
) {
    for mut rx in &mut rx {
        for m in rx.receive() {
            let Ok(body) = serde_json::from_str::<serde_json::Value>(&m.0) else {
                continue;
            };
            let ty = body.get("type").and_then(|t| t.as_str()).unwrap_or("").to_owned();
            match ty.as_str() {
                "viewerIdentity" => *viewer = viewer_from(&body),
                // The server says why before it closes: the end that follows is a kick, not a loss.
                "kicked" => {
                    let why = body.get("reason").and_then(|r| r.as_str()).unwrap_or("kicked");
                    *conn = Connection::Kicked(why.to_owned());
                }
                _ => {}
            }
            out.write(ServerMsg { ty, body });
        }
    }
}

fn viewer_from(b: &serde_json::Value) -> Viewer {
    let s = |k: &str| b.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
    let o = |k: &str| b.get(k).and_then(|v| v.as_str()).map(str::to_owned);
    Viewer {
        user_id: s("userId"),
        username: s("username"),
        is_admin: b.get("isAdmin").and_then(|v| v.as_bool()).unwrap_or(false),
        role: s("role"),
        zone_admin: b.get("zoneAdmin").and_then(|v| v.as_bool()).unwrap_or(false),
        agent_token: s("agentToken"),
        character_skin: o("characterSkin"),
        player_skin: o("playerSkin"),
        player_id: b.get("playerId").and_then(|v| v.as_i64()).map(|v| v as i32),
        version: s("version"),
        protocol: b.get("protocol").and_then(|v| v.as_i64()).unwrap_or(0),
    }
}

fn flush_outbox(
    mut outbox: ResMut<Outbox>,
    mut cmd: Query<&mut MessageSender<ClientCommand>, (With<Client>, With<Connected>)>,
    mut kart: Query<&mut MessageSender<KartControl>, (With<Client>, With<Connected>)>,
) {
    let Ok(mut tx) = cmd.single_mut() else { return };
    let (queue, kart_input) = outbox.take();
    for m in queue {
        tx.send::<Reliable>(ClientCommand(m));
    }
    if let (Some(k), Ok(mut tx)) = (kart_input, kart.single_mut()) {
        tx.send::<Latest>(KartControl(k));
    }
}

fn track_connection(
    mut conn: ResMut<Connection>,
    connected: Query<(), (With<Client>, With<Connected>)>,
    disconnected: Query<(), (With<Client>, With<Disconnected>)>,
    state: Res<Connecting>,
) {
    // A kick is final, and an end the app chose is no loss.
    if matches!(*conn, Connection::Kicked(_) | Connection::Outdated(_)) || is_leaving() {
        return;
    }
    let next = if !connected.is_empty() {
        Connection::Connected
    } else if !disconnected.is_empty() && matches!(*state, Connecting::Done) && *conn == Connection::Connected {
        Connection::Lost("The connection to the server was lost.".into())
    } else {
        return;
    };
    if *conn != next {
        *conn = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_names_a_plausible_zone_only() {
        assert_eq!(token_path(None), "/rs/connect-token");
        assert_eq!(token_path(Some("raceway")), "/rs/connect-token?zone=raceway");
        assert_eq!(token_path(Some("a&b=c")), "/rs/connect-token");
        assert_eq!(token_path(Some("")), "/rs/connect-token");
    }

    #[test]
    fn the_token_names_its_protocol() {
        let key = lightyear::netcode::generate_key();
        for id in [PROTOCOL_ID, 0x0102_0304_0506_0708] {
            let bytes = ConnectToken::build("127.0.0.1:1".parse::<std::net::SocketAddr>().unwrap(), id, 7, key)
                .generate()
                .unwrap()
                .try_into_bytes()
                .unwrap();
            assert_eq!(token_protocol(&bytes), Some(id));
        }
        assert_eq!(token_protocol(b"short"), None);
        assert_eq!(token_protocol(&[0u8; 64]), None, "not a netcode token");
    }
}
