//! The live-event driver of the notification pipeline and the verification listeners
//! (MATRIX-90..92, MATRIX-31, MATRIX-33; store.ts:559-574, 615-630, 840-928).
//!
//! `/sync` delivers each event to the handlers registered here. What reaches the pipeline is the
//! decision order of §4.6: not prepared (first complete sync) drops; still ciphertext is parked
//! (bounded, no eviction) and comes back when its key arrives; a failure is dropped; own, not a
//! message, redacted and not-joined events are dropped; the homeserver's push rules, which the SDK
//! evaluates and hands to the handler, must say notify. [`crate::notify::Notifier`] does the rest.

use std::sync::Arc;

use futures_util::StreamExt;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::event_handler::RawEvent;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::ruma::events::room::encrypted::OriginalSyncRoomEncryptedEvent;
use matrix_sdk::ruma::events::room::message::{MessageType, SyncRoomMessageEvent};
use matrix_sdk::ruma::push::{Action, Tweak};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::sync::SyncResponse;
use matrix_sdk::{Client, Room, RoomState};
use tokio::sync::watch;

use crate::engine::{Engine, lock_notif};
use crate::notify::{COALESCE, Candidate, InviteCandidate, Kind, Prefs};
use crate::texts;
use crate::types::SessionSignal;

/// A ciphertext event waiting for its key.
#[derive(Clone)]
pub(crate) struct ParkedEvent {
    pub event_id: String,
    pub room_id: OwnedRoomId,
    pub session_id: Option<String>,
    pub raw: Raw<OriginalSyncRoomEncryptedEvent>,
}

fn prefs_of(eng: &Engine) -> Prefs {
    let p = lock_notif(eng).prefs;
    Prefs {
        enabled: p.notify,
        show_body: p.notify_body,
    }
}

/// Registers the handlers (after the client exists, before the first sync).
pub(crate) fn wire(eng: &Arc<Engine>, client: &Client) {
    let e = eng.clone();
    client.add_event_handler(
        move |ev: SyncRoomMessageEvent, room: Room, actions: Vec<Action>| {
            let e = e.clone();
            async move {
                on_message(&e, &ev, &room, &actions, false).await;
            }
        },
    );
    let e = eng.clone();
    client.add_event_handler(
        move |ev: matrix_sdk::ruma::events::room::encrypted::SyncRoomEncryptedEvent,
              room: Room,
              raw: RawEvent| {
            let e = e.clone();
            async move {
                let Some(original) = ev.as_original() else {
                    return;
                };
                on_ciphertext(&e, &room, original.event_id.to_string(), &raw);
            }
        },
    );
    // MATRIX-31: an incoming verification request is never accepted; the app is told so it can
    // toast and show the persistent line.
    let e = eng.clone();
    client.add_event_handler(
        move |ev: matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent| {
            let e = e.clone();
            async move {
                e.emit(SessionSignal::VerificationRequest { from: ev.sender.to_string() });
            }
        },
    );
    let e = eng.clone();
    client.add_event_handler(move |ev: SyncRoomMessageEvent, client: Client| {
        let e = e.clone();
        async move {
            if let Some(o) = ev.as_original()
                && matches!(o.content.msgtype, MessageType::VerificationRequest(_))
                && Some(&o.sender) != client.user_id().map(|u| u.to_owned()).as_ref()
            {
                e.emit(SessionSignal::VerificationRequest {
                    from: o.sender.to_string(),
                });
            }
        }
    });
}

fn on_ciphertext(eng: &Engine, room: &Room, event_id: String, raw: &RawEvent) {
    let mut n = lock_notif(eng);
    if !n.ever_prepared {
        return;
    }
    let Ok(typed) = serde_json::from_str::<Raw<OriginalSyncRoomEncryptedEvent>>(raw.get()) else {
        return;
    };
    let session_id = serde_json::from_str::<serde_json::Value>(raw.get())
        .ok()
        .and_then(|v| {
            v.pointer("/content/session_id")
                .and_then(|s| s.as_str().map(str::to_owned))
        });
    // Bounded, and no eviction: while the park is full a further ciphertext event is not parked at
    // all, so it can never notify (store.ts:856).
    if n.parked.park(&event_id) {
        n.parked_events.push(ParkedEvent {
            event_id,
            room_id: room.room_id().to_owned(),
            session_id,
            raw: typed,
        });
    }
}

fn kind_of(msgtype: &MessageType) -> Kind {
    Kind::of_msgtype(msgtype.msgtype())
}

/// One readable live event, either straight from sync or after its key arrived.
pub(crate) async fn on_message(
    eng: &Arc<Engine>,
    ev: &SyncRoomMessageEvent,
    room: &Room,
    actions: &[Action],
    decrypted_late: bool,
) {
    let _ = decrypted_late;
    if !lock_notif(eng).ever_prepared {
        return;
    }
    let Some(o) = ev.as_original() else { return };
    let client = {
        let v = eng.view_read();
        v.client.as_ref().map(|c| c.sdk.clone())
    };
    let Some(client) = client else { return };
    if Some(o.sender.as_ref()) == client.user_id() {
        return;
    }
    if room.state() != RoomState::Joined {
        return;
    }
    let notify_flag = actions.iter().any(|a| matches!(a, Action::Notify));
    if !notify_flag {
        return;
    }
    let is_highlight = actions.iter().any(|a| {
        matches!(
            a,
            Action::SetTweak(Tweak::Highlight(
                matrix_sdk::ruma::push::HighlightTweakValue::Yes
            ))
        )
    });
    let names = eng.names();
    let cand = Candidate {
        event_id: o.event_id.to_string(),
        room_id: room.room_id().to_string(),
        room_name: names.room_name(room).await,
        is_dm: names.is_dm(room).await,
        sender_name: names.member_name(room, &o.sender).await,
        push_notify: true,
        is_highlight,
        preview: o.content.body().to_owned(),
        kind: kind_of(&o.content.msgtype),
    };
    consider(eng, &cand);
}

fn consider(eng: &Arc<Engine>, cand: &Candidate) {
    let arm = {
        let mut n = lock_notif(eng);
        let prefs = Prefs {
            enabled: n.prefs.notify,
            show_body: n.prefs.notify_body,
        };
        let at = n.attention.clone();
        n.pipeline.consider(cand, prefs, &at);
        let arm = n.pipeline.wants_timer() && !n.timer_armed;
        if arm {
            n.timer_armed = true;
        }
        arm
    };
    if arm {
        let e = eng.clone();
        eng.handle.spawn(async move {
            tokio::time::sleep(COALESCE).await;
            flush(&e);
        });
    }
}

/// Fires everything gathered, one OS notification per room.
pub(crate) fn flush(eng: &Arc<Engine>) {
    let outs = {
        let mut n = lock_notif(eng);
        n.timer_armed = false;
        let prefs = Prefs {
            enabled: n.prefs.notify,
            show_body: n.prefs.notify_body,
        };
        n.pipeline.flush(prefs)
    };
    if outs.is_empty() {
        return;
    }
    for o in outs {
        if let Err(e) = eng
            .services
            .notifier
            .notify_ext(&o.title, &o.body, None, false)
        {
            tracing::debug!("matrix: notification not shown: {e}");
        }
    }
    (eng.services.attention)();
}

/// After each sync: announce the invitations that arrived with it (§4.7). The first sync of a run
/// replays what was already known and announces nothing.
pub(crate) async fn after_sync(
    eng: &Arc<Engine>,
    client: &Client,
    resp: &SyncResponse,
    was_prepared: bool,
) {
    if !was_prepared {
        return;
    }
    for room_id in resp.rooms.invited.keys() {
        let Some(room) = client.get_room(room_id) else {
            continue;
        };
        if room.state() != RoomState::Invited {
            continue;
        }
        let names = eng.names();
        let room_name = names.room_name(&room).await;
        let (inviter_name, is_dm) = match room.invite_details().await {
            Ok(inv) => {
                let name = match &inv.inviter {
                    Some(m) => names.member_name(&room, m.user_id()).await,
                    None => inv.inviter_id.to_string(),
                };
                let is_dm = invitee_is_direct(&inv.invitee);
                (name, is_dm)
            }
            Err(_) => (String::new(), false),
        };
        let out = {
            let mut n = lock_notif(eng);
            let prefs = Prefs {
                enabled: n.prefs.notify,
                show_body: n.prefs.notify_body,
            };
            let at = n.attention.clone();
            n.pipeline.invite(
                &InviteCandidate {
                    room_name,
                    inviter_name,
                    is_dm,
                },
                prefs,
                &at,
            )
        };
        if let Some(o) = out {
            let _ = eng
                .services
                .notifier
                .notify_ext(&o.title, &o.body, None, false);
            (eng.services.attention)();
        }
    }
    let _ = prefs_of;
}

/// MATRIX-33: when a room key arrives later (backup, import, forwarded), a parked event that was
/// waiting for it is decrypted and goes through the same checks, with the push actions
/// recalculated.
pub(crate) async fn keys_task(eng: Arc<Engine>, client: Client, mut stop: watch::Receiver<bool>) {
    let Some(mut stream) = client.encryption().room_keys_received_stream().await else {
        return;
    };
    loop {
        let batch = tokio::select! {
            _ = crate::engine::stopped(&mut stop) => return,
            b = stream.next() => match b { Some(Ok(b)) => b, Some(Err(_)) => continue, None => return },
        };
        let sessions: Vec<String> = batch.iter().map(|k| k.session_id.clone()).collect();
        let waiting: Vec<ParkedEvent> = {
            let n = lock_notif(&eng);
            n.parked_events
                .iter()
                .filter(|p| p.session_id.as_ref().is_some_and(|s| sessions.contains(s)))
                .cloned()
                .collect()
        };
        for p in waiting {
            let Some(room) = client.get_room(&p.room_id) else {
                continue;
            };
            let push_ctx = room.push_context().await.ok().flatten();
            let Ok(decrypted) = room.decrypt_event(&p.raw, push_ctx.as_ref()).await else {
                continue;
            };
            if decrypted_ok(&decrypted) {
                {
                    let mut n = lock_notif(&eng);
                    n.parked.take(&p.event_id);
                    n.parked_events.retain(|x| x.event_id != p.event_id);
                }
                let actions: Vec<Action> = decrypted
                    .push_actions()
                    .map(<[Action]>::to_vec)
                    .unwrap_or_default();
                if let Ok(ev) =
                    serde_json::from_str::<SyncRoomMessageEvent>(decrypted.raw().json().get())
                {
                    on_message(&eng, &ev, &room, &actions, true).await;
                }
            }
        }
    }
}

/// Our own invite member event said `is_direct: true` (not the MATRIX-37 rule, MATRIX-92).
fn invitee_is_direct(m: &matrix_sdk::room::RoomMember) -> bool {
    use matrix_sdk::deserialized_responses::SyncOrStrippedState;
    use matrix_sdk::ruma::events::SyncStateEvent;
    match m.event().as_ref() {
        SyncOrStrippedState::Sync(SyncStateEvent::Original(ev)) => {
            ev.content.is_direct == Some(true)
        }
        SyncOrStrippedState::Stripped(ev) => ev.content.is_direct == Some(true),
        _ => false,
    }
}

fn decrypted_ok(ev: &TimelineEvent) -> bool {
    !matches!(
        ev.kind,
        matrix_sdk::deserialized_responses::TimelineEventKind::UnableToDecrypt { .. }
    )
}

#[allow(dead_code)]
fn _text_use() -> &'static str {
    texts::DECRYPTING
}
