//! Changing zones (ui.md §3.5, UI-25, UI-26) on the Rust server's wire. Reloading is an
//! [`pa_client_core::app::AppControl`].
//!
//! The Phaser client reloaded the whole app to travel (each zone was its own Colyseus room). The
//! Rust server keeps the connection and moves the session: the client sends `joinZone {zone,
//! arrive, password?}` and the server re-runs the join sequence (new map, `zoneList`,
//! `chatHistory`, `viewerIdentity`, …). Answers:
//! - `zoneTransition {zone, moved: true}` — already moved (our `joinZone`, a deleted zone): nothing
//!   to send;
//! - `zoneTransition {zone}` without `moved`, and `zoneInviteAccepted {zoneId}` — go there: send
//!   `joinZone`;
//! - `zoneJoinRefused {zone, reason}` — `forbidden` explains the access list; `zone-locked` asks
//!   for the entry password and sends `joinZone` again with it.
//!
//! Everything in this crate that travels writes a [`GoToZone`]; this module is the one place that
//! turns it into `joinZone`.

use bevy::prelude::*;
use pa_client_core::net::{Outbox, ServerMsg};
use serde_json::{Value, json};

use crate::common::{DialogTag, Primitives, is_zone_id, js_str};

/// "Take me to this zone" (arrive = land on the zone's arrival point, as every Phaser travel did).
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct GoToZone {
    pub zone: String,
}

/// `localStorage['pa-last-zone']` in the browser; the desktop's session file (see
/// [`pa_client_core::app::remember_zone`]).
pub use pa_client_core::app::LAST_ZONE_KEY;

/// The alert for a zone the access list keeps us out of.
pub const PRIVATE_ZONE: &str =
    "This zone is private \u{2014} ask its owner to add you to the access list or invite you in.";

pub struct NavPlugin;

impl Plugin for NavPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<GoToZone>()
            .add_systems(Update, (receive, password_answers))
            .add_systems(Last, travel);
    }
}

/// The `joinZone` payload.
pub fn join_zone(zone: &str, password: Option<&str>) -> Value {
    let mut v = json!({ "zone": zone, "arrive": true });
    if let Some(p) = password {
        v["password"] = json!(p);
    }
    v
}

/// Remember the last zone: the next start (browser or desktop) lands there.
pub fn remember_zone(zone: &str) {
    if is_zone_id(zone) {
        pa_client_core::app::remember_zone(zone);
    }
}

fn receive(mut rx: MessageReader<ServerMsg>, mut go: MessageWriter<GoToZone>, mut prims: ResMut<Primitives>) {
    for m in rx.read() {
        match m.ty.as_str() {
            "zoneTransition" => {
                let zone = js_str(&m.body, "zone");
                let moved = m.body.get("moved").and_then(Value::as_bool).unwrap_or(false);
                if moved {
                    remember_zone(&zone);
                } else if is_zone_id(&zone) {
                    go.write(GoToZone { zone });
                }
            }
            "zoneInviteAccepted" => {
                let zone = js_str(&m.body, "zoneId");
                if is_zone_id(&zone) {
                    go.write(GoToZone { zone });
                }
            }
            "zoneJoinRefused" => {
                let zone = js_str(&m.body, "zone");
                match js_str(&m.body, "reason").as_str() {
                    "zone-locked" if is_zone_id(&zone) => prims.password(
                        DialogTag::ZonePassword(zone.clone()),
                        format!("The zone \u{201c}{zone}\u{201d} is locked. Enter its password:"),
                    ),
                    "forbidden" => prims.alert(PRIVATE_ZONE),
                    other => prims.alert(format!("Could not enter that zone: {other}.")),
                }
            }
            _ => {}
        }
    }
}

fn password_answers(mut prims: ResMut<Primitives>, mut out: ResMut<Outbox>) {
    for a in prims.take(|t| matches!(t, DialogTag::ZonePassword(_))) {
        if let (DialogTag::ZonePassword(zone), true, Some(pw)) = (&a.tag, a.confirmed, &a.value)
            && !pw.is_empty()
        {
            out.send("joinZone", join_zone(zone, Some(pw)));
        }
    }
}

fn travel(mut rx: MessageReader<GoToZone>, mut out: ResMut<Outbox>) {
    let Some(m) = rx.read().last() else { return };
    if !is_zone_id(&m.zone) {
        return;
    }
    remember_zone(&m.zone);
    out.send("joinZone", join_zone(&m.zone, None));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_zone_payload() {
        assert_eq!(join_zone("den", None), json!({"zone": "den", "arrive": true}));
        assert_eq!(
            join_zone("den", Some("pw")),
            json!({"zone": "den", "arrive": true, "password": "pw"})
        );
    }
}
