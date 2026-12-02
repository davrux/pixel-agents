//! The two call models of scene.md 3.25, as a state machine that sends room messages and emits
//! media intents (SCENE-29 subset). The media itself (LiveKit) belongs to pa-conference / pa-call.
//!
//! * A conference (a monitor, `meetingRoom` click action): click, confirm, walk there, the server
//!   adds the viewer to the membership, then the viewer asks for a token.
//! * A meeting area (a `meetingRoom` TILE action): purely reactive. Walking onto the tile is
//!   membership; the first roster that lists the viewer for a key they were not recorded in
//!   starts the call.
//!
//! Hanging up a meeting-area call sends nothing and keeps the membership, so the call is not
//! rejoined until the viewer walks out of the area and back in.

use crate::Scene;
use crate::intent::{CallIntent, CallKind, DialogRequest, SceneIntent};
use pa_shared::names::conference_label;
use pa_wire::{CallSource, ClientMsg, Tile};
use serde_json::Value;
use std::collections::HashMap;

/// A conference record `{col, row, name}` as the scene stores it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfRecord {
    /// Anchor column.
    pub col: i32,
    /// Anchor row.
    pub row: i32,
    /// The room name (the key is present on the wire even when the value is undefined).
    pub name: Option<String>,
}

impl ConfRecord {
    fn key(&self) -> String {
        format!("{},{}", self.col, self.row)
    }
    fn tile(&self) -> Tile {
        Tile {
            col: self.col,
            row: self.row,
        }
    }
}

/// A roster member.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// Pawn id.
    pub id: i32,
    /// Display name.
    pub name: String,
}

/// Call state.
#[derive(Debug, Clone, Default)]
pub struct CallState {
    /// The conference this viewer is in.
    pub(crate) my_conference: Option<ConfRecord>,
    /// A confirmed join waiting for the arrival roster.
    pub(crate) pending_conference: Option<ConfRecord>,
    /// Rosters by `"col,row"` key.
    pub(crate) conference_members: HashMap<String, Vec<Member>>,
    /// The meeting area whose call this viewer is in.
    pub(crate) my_meeting_area: Option<(i32, i32)>,
    /// The meeting-area key this viewer is recorded as standing in.
    pub(crate) my_meeting_area_key: Option<String>,
    /// The host reports an active LiveKit call (what `M` toggles).
    pub(crate) media_connected: bool,
}

impl CallState {
    /// The conference this viewer is in, if any.
    pub fn conference(&self) -> Option<&ConfRecord> {
        self.my_conference.as_ref()
    }
    /// A confirmed join that has not arrived yet.
    pub fn pending(&self) -> Option<&ConfRecord> {
        self.pending_conference.as_ref()
    }
    /// The meeting area whose call this viewer is in.
    pub fn meeting_area(&self) -> Option<(i32, i32)> {
        self.my_meeting_area
    }
    /// The meeting-area key the viewer is recorded in.
    pub fn meeting_area_key(&self) -> Option<&str> {
        self.my_meeting_area_key.as_deref()
    }
}

fn num(v: &Value, k: &str) -> Option<i32> {
    let f = v.get(k)?.as_f64()?;
    (f.fract() == 0.0 && f >= f64::from(i32::MIN) && f <= f64::from(i32::MAX)).then_some(f as i32)
}

fn roster(m: &Value) -> Vec<(i32, String, Option<i32>, Option<i32>)> {
    m.get("members")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some((
                        num(p, "id")?,
                        p.get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        num(p, "col"),
                        num(p, "row"),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Scene {
    /// The host reports whether a LiveKit call is connected (what `M` mutes).
    pub fn set_media_connected(&mut self, connected: bool) {
        self.calls.media_connected = connected;
    }

    /// The call state, read-only.
    pub fn calls(&self) -> &CallState {
        &self.calls
    }

    /// A click on a conference monitor from outside the world view (the chrome's own list):
    /// the same decision as clicking the piece.
    pub fn toggle_conference_at(
        &mut self,
        col: i32,
        row: i32,
        name: Option<String>,
    ) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        self.toggle_conference(col, row, name, &mut out);
        out
    }

    /// `toggleConference`: leave when already in that call, else ask the viewer to confirm.
    pub(crate) fn toggle_conference(
        &mut self,
        col: i32,
        row: i32,
        name: Option<String>,
        out: &mut Vec<SceneIntent>,
    ) {
        let key = format!("{col},{row}");
        if self
            .calls
            .my_conference
            .as_ref()
            .is_some_and(|c| c.key() == key)
        {
            out.push(SceneIntent::Send(ClientMsg::MeetingRoomLeave(Tile {
                col,
                row,
            })));
            self.leave_conference_local(out);
            return;
        }
        // Confirm before joining (it turns the camera and microphone on).
        let label = conference_label(name.as_deref(), col, row);
        out.push(SceneIntent::Open(DialogRequest::ConfirmConference {
            col,
            row,
            name,
            label,
        }));
    }

    /// The viewer confirmed "Join the conference ...?": leave any current call, remember the
    /// pending join and walk to the monitor; the server joins the viewer on arrival.
    pub fn confirm_conference(
        &mut self,
        col: i32,
        row: i32,
        name: Option<String>,
    ) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        if let Some(cur) = self.calls.my_conference.clone() {
            out.push(SceneIntent::Send(ClientMsg::MeetingRoomLeave(cur.tile())));
            self.leave_conference_local(&mut out);
        }
        if self.calls.my_meeting_area.is_some() {
            self.leave_meeting_area_local(&mut out);
        }
        self.calls.pending_conference = Some(ConfRecord { col, row, name });
        out.push(SceneIntent::Send(ClientMsg::ActionApproach(Tile {
            col,
            row,
        })));
        out
    }

    /// The conference window's hang-up: toggles the call the viewer is in (a leave message and a
    /// local teardown). Nothing when in no conference.
    pub fn leave_conference(&mut self) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        if let Some(c) = self.calls.my_conference.clone() {
            self.toggle_conference(c.col, c.row, c.name, &mut out);
        }
        out
    }

    /// Hanging up a meeting-area call: a local teardown only, nothing is sent.
    pub fn leave_meeting_area(&mut self) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        self.leave_meeting_area_local(&mut out);
        out
    }

    fn leave_conference_local(&mut self, out: &mut Vec<SceneIntent>) {
        self.calls.my_conference = None;
        self.calls.pending_conference = None;
        self.calls.media_connected = false;
        out.push(SceneIntent::Call(CallIntent::Leave(CallKind::Conference)));
        out.push(SceneIntent::Call(CallIntent::MumbleSuspend {
            kind: CallKind::Conference,
            suspend: false,
        }));
    }

    fn leave_meeting_area_local(&mut self, out: &mut Vec<SceneIntent>) {
        self.calls.my_meeting_area = None;
        self.calls.media_connected = false;
        out.push(SceneIntent::Call(CallIntent::Leave(CallKind::MeetingArea)));
        out.push(SceneIntent::Call(CallIntent::MumbleSuspend {
            kind: CallKind::MeetingArea,
            suspend: false,
        }));
    }

    /// `meetingRoomMembers` with a source other than `tile`: a conference roster.
    pub(crate) fn on_conference_members(&mut self, m: &Value) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        let (Some(col), Some(row)) = (num(m, "col"), num(m, "row")) else {
            return out;
        };
        let key = format!("{col},{row}");
        let members: Vec<Member> = roster(m)
            .into_iter()
            .map(|(id, name, _, _)| Member { id, name })
            .collect();
        let i_am_in = self
            .view
            .my_player_id
            .is_some_and(|me| members.iter().any(|p| p.id == me));
        if members.is_empty() {
            self.calls.conference_members.remove(&key);
        } else {
            self.calls.conference_members.insert(key.clone(), members);
        }
        // Arrived and joined by the server (walk-to-monitor): connect the media now.
        if i_am_in
            && self.calls.my_conference.is_none()
            && self
                .calls
                .pending_conference
                .as_ref()
                .is_some_and(|p| p.key() == key)
        {
            let mine = self.calls.pending_conference.take();
            self.calls.my_conference = mine;
            out.push(SceneIntent::Send(ClientMsg::MeetingRoomToken {
                source: CallSource::Furniture,
                at: Tile { col, row },
            }));
        }
        // The server dropped the viewer from the call (despawn, zone change): tear down.
        if !i_am_in
            && self
                .calls
                .my_conference
                .as_ref()
                .is_some_and(|c| c.key() == key)
        {
            self.leave_conference_local(&mut out);
        }
        out
    }

    /// `meetingRoomMembers` with `source === 'tile'`: a meeting-area roster.
    pub(crate) fn on_meeting_area_members(&mut self, m: &Value) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        let (Some(col), Some(row)) = (num(m, "col"), num(m, "row")) else {
            return out;
        };
        let key = format!("{col},{row}");
        let members = roster(m);
        let me = self.view.my_player_id;
        let i_am_in = me.is_some_and(|me| members.iter().any(|p| p.0 == me));
        if i_am_in {
            // Same-named areas share one call, so somebody in this roster may be standing
            // somewhere the viewer cannot see: list them by name as "elsewhere".
            let mine = members.iter().find(|p| Some(p.0) == me);
            let elsewhere: Vec<String> = members
                .iter()
                .filter(|p| {
                    Some(p.0) != me
                        && p.2.is_some()
                        && mine.is_some_and(|mi| mi.2.is_some())
                        && mine.is_some_and(|mi| p.2 != mi.2 || p.3 != mi.3)
                })
                .map(|p| p.1.clone())
                .collect();
            out.push(SceneIntent::Call(CallIntent::Elsewhere(elsewhere)));
            let entering = self.calls.my_meeting_area_key.as_deref() != Some(key.as_str());
            self.calls.my_meeting_area_key = Some(key.clone());
            if entering {
                self.join_meeting_area_video(col, row, &mut out);
            }
        } else if self.calls.my_meeting_area_key.as_deref() == Some(key.as_str()) {
            self.calls.my_meeting_area_key = None;
        }
        // The server dropped the viewer from their own call's area (walked out, despawn): tear down.
        if !i_am_in && self.calls.my_meeting_area == Some((col, row)) {
            self.leave_meeting_area_local(&mut out);
        }
        out
    }

    /// Auto-join on entering a meeting area's tile: request a token for this area's own call and
    /// open the small ambient popup.
    fn join_meeting_area_video(&mut self, col: i32, row: i32, out: &mut Vec<SceneIntent>) {
        if self.calls.my_meeting_area == Some((col, row)) {
            return;
        }
        if let Some(cur) = self.calls.my_conference.clone() {
            out.push(SceneIntent::Send(ClientMsg::MeetingRoomLeave(cur.tile())));
            self.leave_conference_local(out);
        }
        self.calls.my_meeting_area = Some((col, row));
        out.push(SceneIntent::Call(CallIntent::ShowMeetingArea {
            title: self.meeting_room_name_at(col, row),
        }));
        out.push(SceneIntent::Send(ClientMsg::MeetingRoomToken {
            source: CallSource::Tile,
            at: Tile { col, row },
        }));
    }

    /// The `meetingRoomName` on the meeting-area action at this tile, read from the layout the
    /// scene already holds.
    fn meeting_room_name_at(&self, col: i32, row: i32) -> Option<String> {
        let layout = self.view.layout.as_ref()?;
        pa_shared::layout::tile_queries::meeting_room_name_at(layout, col, row).map(str::to_owned)
    }

    /// `meetingRoomToken` for a conference: connect the media for the call the viewer is in, or
    /// say the server has no video. A token for a call already left is ignored.
    pub(crate) fn on_conference_token(&mut self, m: &Value) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        let Some(c) = self.calls.my_conference.clone() else {
            return out;
        };
        if num(m, "col") != Some(c.col) || num(m, "row") != Some(c.row) {
            return out;
        }
        let title = conference_label(c.name.as_deref(), c.col, c.row);
        match token_of(m) {
            Some((url, token, video)) => {
                out.push(SceneIntent::Call(CallIntent::MumbleSuspend {
                    kind: CallKind::Conference,
                    suspend: true,
                }));
                out.push(SceneIntent::Call(CallIntent::Connect {
                    kind: CallKind::Conference,
                    title,
                    url,
                    token,
                    video,
                }));
            }
            None => out.push(SceneIntent::Call(CallIntent::NotConfigured {
                kind: CallKind::Conference,
                title,
            })),
        }
        out
    }

    /// `meetingRoomToken` for a meeting area. A token for a non-matching area is ignored.
    pub(crate) fn on_meeting_area_token(&mut self, m: &Value) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        let Some((col, row)) = self.calls.my_meeting_area else {
            return out;
        };
        if num(m, "col") != Some(col) || num(m, "row") != Some(row) {
            return out;
        }
        let title = self
            .meeting_room_name_at(col, row)
            .unwrap_or_else(|| "Meeting area".to_owned());
        match token_of(m) {
            Some((url, token, video)) => {
                out.push(SceneIntent::Call(CallIntent::MumbleSuspend {
                    kind: CallKind::MeetingArea,
                    suspend: true,
                }));
                out.push(SceneIntent::Call(CallIntent::Connect {
                    kind: CallKind::MeetingArea,
                    title,
                    url,
                    token,
                    video,
                }));
            }
            None => out.push(SceneIntent::Call(CallIntent::NotConfigured {
                kind: CallKind::MeetingArea,
                title,
            })),
        }
        out
    }
}

/// `url`, `token` and `video !== false` of a token message; `None` when the server reported
/// `not-configured` or sent no url or token.
fn token_of(m: &Value) -> Option<(String, String, bool)> {
    if m.get("error").and_then(Value::as_str) == Some("not-configured") {
        return None;
    }
    let url = m.get("url")?.as_str()?.to_owned();
    let token = m.get("token")?.as_str()?.to_owned();
    let video = m.get("video") != Some(&Value::Bool(false));
    Some((url, token, video))
}
