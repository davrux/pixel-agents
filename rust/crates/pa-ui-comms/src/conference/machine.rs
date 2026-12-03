//! Who is in which call, as `OfficeScene`'s conference half kept it (conference.md 4.1, 4.2):
//! the monitor call (`toggleConference`, `onConferenceMembers`, `onConferenceToken`) and the
//! walk-in meeting area (`onMeetingAreaMembers`, `joinMeetingAreaVideo`, `leaveMeetingAreaLocal`,
//! `onMeetingAreaToken`). Pure: inputs are the server's messages and the viewer's actions, the
//! output is a list of [`Effect`]s the plugin carries out (a room message, connect or tear down
//! the media). The server is the authority on membership; this only follows it.

use serde_json::{Value, json};

/// Which of the two calls (only one runs at a time, CONFERENCE-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallKind {
    /// A conference monitor (`source: 'furniture'`).
    Monitor,
    /// A walk-in meeting area (`source: 'tile'`).
    Area,
}

impl CallKind {
    /// The Mumble suspend reason this call holds while it runs (MUMBLE-12).
    pub fn suspend_reason(self) -> &'static str {
        match self {
            CallKind::Monitor => "conference",
            CallKind::Area => "meetingArea",
        }
    }
}

/// A monitor's anchor tile and its name (`action.meetingRoomName ?? placement.name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub col: i32,
    pub row: i32,
    pub name: Option<String>,
}

impl Anchor {
    fn key(&self) -> (i32, i32) {
        (self.col, self.row)
    }
}

/// `conferenceLabel(name, col, row)`: the trimmed name, else `Monitor (<col>, <row>)`.
pub fn conference_label(name: Option<&str>, col: i32, row: i32) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_owned(),
        None => format!("Monitor ({col}, {row})"),
    }
}

/// What the plugin must do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A room message (`room.send(type, payload)`).
    Send(&'static str, Value),
    /// Ask `Join the conference “<label>”?` (CONFERENCE-01); a yes is [`Calls::confirm_join`].
    Confirm(Anchor),
    /// Connect the media of `kind` with a minted token (Mumble is suspended for it).
    Connect {
        kind: CallKind,
        url: String,
        token: String,
        video: bool,
    },
    /// The server has no LiveKit (`Video not configured on the server.`, CONFERENCE-10).
    NotConfigured(CallKind),
    /// Tear the local call of `kind` down (and resume Mumble for it).
    TearDown(CallKind),
}

/// One `meetingRoomMembers` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub id: i64,
    pub name: String,
    /// The member's own area anchor (meeting areas only, CONFERENCE-12).
    pub at: Option<(i64, i64)>,
}

/// Parse the `members` array (entries without a numeric id are skipped).
pub fn parse_members(body: &Value) -> Vec<Member> {
    body.get("members")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let id = m.get("id")?.as_i64()?;
                    let name = m.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
                    let at = match (
                        m.get("col").and_then(Value::as_i64),
                        m.get("row").and_then(Value::as_i64),
                    ) {
                        (Some(c), Some(r)) => Some((c, r)),
                        _ => None,
                    };
                    Some(Member { id, name, at })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn key_of(body: &Value) -> Option<(i32, i32)> {
    let c = body.get("col")?.as_i64()?;
    let r = body.get("row")?.as_i64()?;
    Some((i32::try_from(c).ok()?, i32::try_from(r).ok()?))
}

/// The state.
#[derive(Debug, Default, Clone)]
pub struct Calls {
    /// The monitor call we are in (`myConference`).
    pub conference: Option<Anchor>,
    /// The monitor we walk to (`pendingConference`).
    pub pending: Option<Anchor>,
    /// The area whose roster holds us right now (`myMeetingAreaKey`), call or not.
    pub area_key: Option<(i32, i32)>,
    /// The area call we are in (`myMeetingArea`).
    pub area: Option<(i32, i32)>,
    /// The area call shows in the full window instead of the popup.
    pub expanded: bool,
    /// Who is in this call but in another area of the same name (CONFERENCE-12). Not cleared
    /// when the call ends (CONFERENCE-135).
    pub elsewhere: Vec<String>,
}

impl Calls {
    /// The call that runs, if any.
    pub fn active(&self) -> Option<CallKind> {
        if self.conference.is_some() {
            Some(CallKind::Monitor)
        } else if self.area.is_some() {
            Some(CallKind::Area)
        } else {
            None
        }
    }

    /// A click on a `meetingRoom` piece (CONFERENCE-01, 02).
    pub fn click_monitor(&mut self, anchor: Anchor) -> Vec<Effect> {
        if self.conference.as_ref().is_some_and(|c| c.key() == anchor.key()) {
            return self.leave_monitor();
        }
        vec![Effect::Confirm(anchor)]
    }

    /// The confirm said Join: leave whatever call runs, walk to the monitor (CONFERENCE-07).
    pub fn confirm_join(&mut self, anchor: Anchor) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.conference.is_some() {
            out.extend(self.leave_monitor());
        }
        if self.area.is_some() {
            out.extend(self.leave_area());
        }
        out.push(Effect::Send(
            "actionApproach",
            json!({ "col": anchor.col, "row": anchor.row }),
        ));
        self.pending = Some(anchor);
        out
    }

    /// Leave the monitor call (the window's Leave, a second click): `meetingRoomLeave` + teardown.
    pub fn leave_monitor(&mut self) -> Vec<Effect> {
        let Some(c) = self.conference.take() else {
            self.pending = None;
            return Vec::new();
        };
        self.pending = None;
        vec![
            Effect::Send("meetingRoomLeave", json!({ "col": c.col, "row": c.row })),
            Effect::TearDown(CallKind::Monitor),
        ]
    }

    /// Hang up the area call. Sends nothing: membership is where you stand, and you are not
    /// re-joined until you walk out and back in (CONFERENCE-05).
    pub fn leave_area(&mut self) -> Vec<Effect> {
        if self.area.take().is_none() {
            return Vec::new();
        }
        self.expanded = false;
        vec![Effect::TearDown(CallKind::Area)]
    }

    /// `meetingRoomMembers`. `me` is our own pawn id.
    pub fn members(&mut self, body: &Value, me: Option<i64>) -> Vec<Effect> {
        let Some(key) = key_of(body) else { return Vec::new() };
        let members = parse_members(body);
        let i_am_in = me.is_some_and(|me| members.iter().any(|m| m.id == me));
        if body.get("source").and_then(Value::as_str) == Some("tile") {
            self.area_members(key, &members, me, i_am_in)
        } else {
            self.monitor_members(key, i_am_in)
        }
    }

    fn monitor_members(&mut self, key: (i32, i32), i_am_in: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        // CONFERENCE-03: arrived and admitted by the server, for the monitor we walk to.
        if i_am_in && self.conference.is_none() && self.pending.as_ref().is_some_and(|p| p.key() == key) {
            let c = self.pending.take().expect("checked");
            out.push(Effect::Send(
                "meetingRoomToken",
                json!({ "col": c.col, "row": c.row, "source": "furniture" }),
            ));
            self.conference = Some(c);
        }
        // CONFERENCE-06: the server dropped us from our own call.
        if !i_am_in && self.conference.as_ref().is_some_and(|c| c.key() == key) {
            self.conference = None;
            self.pending = None;
            out.push(Effect::TearDown(CallKind::Monitor));
        }
        out
    }

    fn area_members(&mut self, key: (i32, i32), members: &[Member], me: Option<i64>, i_am_in: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        if i_am_in {
            let mine = members.iter().find(|m| Some(m.id) == me).and_then(|m| m.at);
            self.elsewhere = members
                .iter()
                .filter(|m| Some(m.id) != me)
                .filter(|m| matches!((m.at, mine), (Some(a), Some(b)) if a != b))
                .map(|m| m.name.clone())
                .collect();
            let entering = self.area_key != Some(key);
            self.area_key = Some(key);
            if entering && self.area != Some(key) {
                // `joinMeetingAreaVideo`: leaves a MONITOR call only (CONFERENCE-16).
                if self.conference.is_some() {
                    out.extend(self.leave_monitor());
                }
                self.area = Some(key);
                self.expanded = false;
                out.push(Effect::Send(
                    "meetingRoomToken",
                    json!({ "col": key.0, "row": key.1, "source": "tile" }),
                ));
            }
        } else if self.area_key == Some(key) {
            self.area_key = None;
        }
        if !i_am_in && self.area == Some(key) {
            out.extend(self.leave_area());
        }
        out
    }

    /// `meetingRoomToken`: applied only to the call it answers (CONFERENCE-09).
    pub fn token(&mut self, body: &Value) -> Vec<Effect> {
        let Some(key) = key_of(body) else { return Vec::new() };
        let kind = if body.get("source").and_then(Value::as_str) == Some("tile") {
            if self.area != Some(key) {
                return Vec::new();
            }
            CallKind::Area
        } else {
            if self.conference.as_ref().map(Anchor::key) != Some(key) {
                return Vec::new();
            }
            CallKind::Monitor
        };
        let url = body.get("url").and_then(Value::as_str);
        let token = body.get("token").and_then(Value::as_str);
        match (body.get("error").and_then(Value::as_str), url, token) {
            (Some("not-configured"), _, _) | (_, None, _) | (_, _, None) => vec![Effect::NotConfigured(kind)],
            (_, Some(url), Some(token)) => vec![Effect::Connect {
                kind,
                url: url.to_owned(),
                token: token.to_owned(),
                video: body.get("video") != Some(&Value::Bool(false)),
            }],
        }
    }

    /// `expandMeetingArea` (also forced by a screen share, CONFERENCE-107).
    pub fn expand(&mut self) -> bool {
        if self.area.is_none() || self.expanded {
            return false;
        }
        self.expanded = true;
        true
    }

    /// `minimizeMeetingArea`.
    pub fn minimize(&mut self) -> bool {
        if self.area.is_none() || !self.expanded {
            return false;
        }
        self.expanded = false;
        true
    }

    /// The zone changed (a new room connection): every call ends, as the server forgets us there.
    pub fn reset(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.conference.take().is_some() {
            out.push(Effect::TearDown(CallKind::Monitor));
        }
        if self.area.take().is_some() {
            out.push(Effect::TearDown(CallKind::Area));
        }
        self.pending = None;
        self.area_key = None;
        self.expanded = false;
        out
    }
}

/// The "elsewhere" line (CONFERENCE-135): hidden when empty, else the first three names and
/// ` +<rest>`.
pub fn elsewhere_line(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    let rest = names.len().saturating_sub(3);
    Some(format!(
        "📍 elsewhere in this room: {shown}{}",
        if rest > 0 { format!(" +{rest}") } else { String::new() }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(col: i32, row: i32) -> Anchor {
        Anchor {
            col,
            row,
            name: Some("Big screen".into()),
        }
    }

    fn roster(source: &str, col: i32, row: i32, ids: &[(i64, Option<(i64, i64)>)]) -> Value {
        let members: Vec<Value> = ids
            .iter()
            .map(|(id, at)| match at {
                Some((c, r)) => json!({ "id": id, "name": format!("p{id}"), "col": c, "row": r }),
                None => json!({ "id": id, "name": format!("p{id}") }),
            })
            .collect();
        json!({ "type": "meetingRoomMembers", "source": source, "col": col, "row": row, "members": members })
    }

    fn sends(e: &[Effect]) -> Vec<&'static str> {
        e.iter()
            .filter_map(|e| if let Effect::Send(t, _) = e { Some(*t) } else { None })
            .collect()
    }

    #[test]
    fn conference_01_03_click_confirms_walks_then_requests_a_token_on_arrival() {
        let mut c = Calls::default();
        assert_eq!(c.click_monitor(monitor(3, 4)), vec![Effect::Confirm(monitor(3, 4))]);
        let e = c.confirm_join(monitor(3, 4));
        assert_eq!(e, vec![Effect::Send("actionApproach", json!({ "col": 3, "row": 4 }))]);
        // someone else's roster for that monitor: nothing yet
        assert!(c.members(&roster("furniture", 3, 4, &[(9, None)]), Some(7)).is_empty());
        let e = c.members(&roster("furniture", 3, 4, &[(7, None)]), Some(7));
        assert_eq!(
            e,
            vec![Effect::Send(
                "meetingRoomToken",
                json!({ "col": 3, "row": 4, "source": "furniture" })
            )]
        );
        assert_eq!(c.active(), Some(CallKind::Monitor));
        // a later roster for the same key does not ask again
        assert!(
            c.members(&roster("furniture", 3, 4, &[(7, None), (9, None)]), Some(7))
                .is_empty()
        );
    }

    #[test]
    fn conference_02_06_leaving_and_being_dropped_tear_down() {
        let mut c = Calls::default();
        c.confirm_join(monitor(1, 1));
        c.members(&roster("furniture", 1, 1, &[(7, None)]), Some(7));
        let e = c.click_monitor(monitor(1, 1));
        assert_eq!(sends(&e), vec!["meetingRoomLeave"]);
        assert!(e.contains(&Effect::TearDown(CallKind::Monitor)));
        assert_eq!(c.active(), None);
        c.confirm_join(monitor(1, 1));
        c.members(&roster("furniture", 1, 1, &[(7, None)]), Some(7));
        let e = c.members(&roster("furniture", 1, 1, &[]), Some(7));
        assert_eq!(
            e,
            vec![Effect::TearDown(CallKind::Monitor)],
            "server drop sends nothing back"
        );
    }

    #[test]
    fn conference_15_an_admission_without_a_pending_monitor_does_nothing() {
        let mut c = Calls::default();
        assert!(c.members(&roster("furniture", 1, 1, &[(7, None)]), Some(7)).is_empty());
        assert_eq!(c.active(), None);
    }

    #[test]
    fn conference_04_05_area_joins_on_entry_once_and_hangup_does_not_rejoin() {
        let mut c = Calls::default();
        let e = c.members(&roster("tile", 5, 5, &[(7, Some((5, 5)))]), Some(7));
        assert_eq!(
            e,
            vec![Effect::Send(
                "meetingRoomToken",
                json!({ "col": 5, "row": 5, "source": "tile" })
            )]
        );
        assert!(
            c.members(&roster("tile", 5, 5, &[(7, Some((5, 5))), (8, Some((5, 5)))]), Some(7))
                .is_empty()
        );
        assert_eq!(c.leave_area(), vec![Effect::TearDown(CallKind::Area)]);
        // still standing there: a roster update does not re-join
        assert!(
            c.members(&roster("tile", 5, 5, &[(7, Some((5, 5)))]), Some(7))
                .is_empty()
        );
        // walk out and back in: joins again
        assert!(c.members(&roster("tile", 5, 5, &[]), Some(7)).is_empty());
        assert_eq!(
            sends(&c.members(&roster("tile", 5, 5, &[(7, Some((5, 5)))]), Some(7))),
            vec!["meetingRoomToken"]
        );
    }

    #[test]
    fn conference_16_walking_from_area_a_into_b() {
        let mut c = Calls::default();
        c.members(&roster("tile", 1, 1, &[(7, Some((1, 1)))]), Some(7));
        let e = c.members(&roster("tile", 1, 1, &[]), Some(7));
        assert_eq!(e, vec![Effect::TearDown(CallKind::Area)]);
        let e = c.members(&roster("tile", 9, 9, &[(7, Some((9, 9)))]), Some(7));
        assert_eq!(sends(&e), vec!["meetingRoomToken"]);
        assert_eq!(c.area, Some((9, 9)));
    }

    #[test]
    fn conference_07_one_call_at_a_time() {
        let mut c = Calls::default();
        c.confirm_join(monitor(1, 1));
        c.members(&roster("furniture", 1, 1, &[(7, None)]), Some(7));
        let e = c.members(&roster("tile", 5, 5, &[(7, Some((5, 5)))]), Some(7));
        assert_eq!(sends(&e), vec!["meetingRoomLeave", "meetingRoomToken"]);
        assert!(e.contains(&Effect::TearDown(CallKind::Monitor)));
        let e = c.confirm_join(monitor(1, 1));
        assert!(e.contains(&Effect::TearDown(CallKind::Area)));
        assert_eq!(sends(&e), vec!["actionApproach"], "an area hang-up sends nothing");
    }

    #[test]
    fn conference_09_10_11_tokens() {
        let mut c = Calls::default();
        c.members(&roster("tile", 5, 5, &[(7, Some((5, 5)))]), Some(7));
        let ok = json!({ "source": "tile", "col": 5, "row": 5, "url": "wss://lk", "token": "t", "video": false });
        assert_eq!(
            c.token(&ok),
            vec![Effect::Connect {
                kind: CallKind::Area,
                url: "wss://lk".into(),
                token: "t".into(),
                video: false
            }]
        );
        assert!(
            c.token(&json!({ "source": "tile", "col": 6, "row": 5, "url": "u", "token": "t" }))
                .is_empty()
        );
        assert!(
            c.token(&json!({ "source": "furniture", "col": 5, "row": 5, "url": "u", "token": "t" }))
                .is_empty()
        );
        assert_eq!(
            c.token(&json!({ "source": "tile", "col": 5, "row": 5, "error": "not-configured" })),
            vec![Effect::NotConfigured(CallKind::Area)]
        );
        assert_eq!(
            c.token(&json!({ "source": "tile", "col": 5, "row": 5, "url": 1, "token": "t" })),
            vec![Effect::NotConfigured(CallKind::Area)]
        );
    }

    #[test]
    fn conference_12_135_elsewhere() {
        let mut c = Calls::default();
        c.members(
            &roster(
                "tile",
                5,
                5,
                &[(7, Some((5, 5))), (8, Some((5, 5))), (9, Some((20, 2))), (10, None)],
            ),
            Some(7),
        );
        assert_eq!(c.elsewhere, vec!["p9".to_owned()]);
        assert_eq!(elsewhere_line(&c.elsewhere).unwrap(), "📍 elsewhere in this room: p9");
        let many: Vec<String> = (1..=5).map(|i| format!("n{i}")).collect();
        assert_eq!(
            elsewhere_line(&many).unwrap(),
            "📍 elsewhere in this room: n1, n2, n3 +2"
        );
        assert_eq!(elsewhere_line(&[]), None);
    }

    #[test]
    fn conference_13_label() {
        assert_eq!(conference_label(Some("  Lobby "), 1, 2), "Lobby");
        assert_eq!(conference_label(Some("  "), 1, 2), "Monitor (1, 2)");
        assert_eq!(conference_label(None, 3, 4), "Monitor (3, 4)");
    }

    #[test]
    fn expand_and_minimise_need_an_area_call() {
        let mut c = Calls::default();
        assert!(!c.expand());
        c.members(&roster("tile", 5, 5, &[(7, Some((5, 5)))]), Some(7));
        assert!(c.expand() && !c.expand());
        assert!(c.minimize() && !c.minimize());
    }
}
