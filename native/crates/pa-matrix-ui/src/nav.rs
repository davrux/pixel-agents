//! The navigation stack and its restore (MATRIX-94, matrix.md 4.9).
//!
//! `rooms` is the root; `room` (optionally in a thread) sits on it; `members`, `media`, `threads`
//! and `info` sit on a room; `newdm`, `newgroup`, `join`, `encryption` and `notifications` sit
//! directly on `rooms`. The top frame is what a restart restores (`pa-mx-view`).

use serde::{Deserialize, Serialize};

/// A view of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    /// The room list.
    Rooms,
    /// One room (or one thread of it).
    Room,
    /// The member list.
    Members,
    /// The media overview.
    Media,
    /// The threads list.
    Threads,
    /// Room info.
    Info,
    /// New chat.
    NewDm,
    /// New group.
    NewGroup,
    /// Join room.
    Join,
    /// Encryption and keys.
    Encryption,
    /// Notification preferences.
    Notifications,
}

impl View {
    /// Views that are about one room.
    pub fn is_room_scoped(self) -> bool {
        matches!(
            self,
            View::Room | View::Members | View::Media | View::Threads | View::Info
        )
    }
}

/// One frame of the stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    /// Which view.
    pub view: View,
    /// The room, for room-scoped views.
    #[serde(rename = "roomId", skip_serializing_if = "Option::is_none", default)]
    pub room_id: Option<String>,
    /// The thread root, for a room view inside a thread.
    #[serde(rename = "threadId", skip_serializing_if = "Option::is_none", default)]
    pub thread_id: Option<String>,
}

impl Frame {
    fn rooms() -> Frame {
        Frame {
            view: View::Rooms,
            room_id: None,
            thread_id: None,
        }
    }
}

/// What the host keeps between a zone travel and the next frame (`pa-mx-view`).
pub type NavSnapshot = Frame;

/// The stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavStack {
    frames: Vec<Frame>,
}

impl Default for NavStack {
    fn default() -> Self {
        NavStack::new()
    }
}

impl NavStack {
    /// `[rooms]`.
    pub fn new() -> NavStack {
        NavStack {
            frames: vec![Frame::rooms()],
        }
    }

    /// The top frame.
    pub fn top(&self) -> &Frame {
        self.frames.last().expect("the root frame is never popped")
    }

    /// The frames, root first.
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// `[rooms]`.
    pub fn go_root(&mut self) {
        self.frames.truncate(1);
    }

    /// `openRoomView`: `[rooms, room r]`; any open thread is left.
    pub fn open_room(&mut self, room_id: &str) {
        self.frames = vec![
            Frame::rooms(),
            Frame {
                view: View::Room,
                room_id: Some(room_id.to_owned()),
                thread_id: None,
            },
        ];
    }

    /// `openThreadView`: a thread frame already on top is replaced; the room frame (with its
    /// thread) goes on top of the room.
    pub fn open_thread(&mut self, room_id: &str, root: &str) {
        while self.top().thread_id.is_some() {
            self.frames.pop();
        }
        if !self
            .frames
            .iter()
            .any(|f| f.view == View::Room && f.room_id.as_deref() == Some(room_id))
        {
            self.open_room(room_id);
        }
        self.frames.push(Frame {
            view: View::Room,
            room_id: Some(room_id.to_owned()),
            thread_id: Some(root.to_owned()),
        });
    }

    /// `members` / `media` / `threads` / `info` on the current room.
    pub fn push_room_view(&mut self, view: View) {
        debug_assert!(matches!(
            view,
            View::Members | View::Media | View::Threads | View::Info
        ));
        let Some(room) = self.current_room().map(str::to_owned) else {
            return;
        };
        self.frames.push(Frame {
            view,
            room_id: Some(room),
            thread_id: None,
        });
    }

    /// `newdm` / `newgroup` / `join` / `encryption` / `notifications` directly on `rooms`.
    pub fn push_root_view(&mut self, view: View) {
        self.go_root();
        self.frames.push(Frame {
            view,
            room_id: None,
            thread_id: None,
        });
    }

    /// 🔐 and 🔔 toggle: a second press returns to the rooms.
    pub fn toggle_root_view(&mut self, view: View) {
        if self.top().view == view {
            self.go_root();
        } else {
            self.push_root_view(view);
        }
    }

    /// One frame back (never below the root). Returns the frame that was left.
    pub fn back(&mut self) -> Option<Frame> {
        if self.frames.len() > 1 {
            self.frames.pop()
        } else {
            None
        }
    }

    /// The room of the topmost room-scoped frame.
    pub fn current_room(&self) -> Option<&str> {
        self.frames
            .iter()
            .rev()
            .find(|f| f.view.is_room_scoped())
            .and_then(|f| f.room_id.as_deref())
    }

    /// The thread of the room frame on top, when the room view shows a thread.
    pub fn current_thread(&self) -> Option<&str> {
        let top = self.top();
        if top.view == View::Room {
            top.thread_id.as_deref()
        } else {
            None
        }
    }

    /// The room that is on screen (a room frame on top), and its thread.
    pub fn open_in_view(&self) -> Option<(&str, Option<&str>)> {
        let top = self.top();
        if top.view == View::Room {
            Some((top.room_id.as_deref()?, top.thread_id.as_deref()))
        } else {
            None
        }
    }

    /// The frame to persist: `room`(+thread), `members`, `media`, `threads`, `info`; anything else
    /// is `rooms`.
    pub fn snapshot(&self) -> NavSnapshot {
        let top = self.top();
        match top.view {
            View::Room | View::Members | View::Media | View::Threads | View::Info
                if top.room_id.is_some() =>
            {
                top.clone()
            }
            _ => Frame::rooms(),
        }
    }

    /// Builds the stack a snapshot stands for.
    pub fn restore(s: &NavSnapshot) -> NavStack {
        let mut n = NavStack::new();
        let Some(room) = s.room_id.as_deref() else {
            return n;
        };
        match s.view {
            View::Room => match s.thread_id.as_deref() {
                Some(t) => n.open_thread(room, t),
                None => n.open_room(room),
            },
            View::Members | View::Media | View::Threads | View::Info => {
                n.open_room(room);
                n.push_room_view(s.view);
            }
            _ => {}
        }
        n
    }
}

/// The JSON of `pa-mx-view`.
pub fn snapshot_json(s: &NavSnapshot) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// Reads `pa-mx-view`; anything unreadable is the root.
pub fn snapshot_from_json(s: &str) -> NavSnapshot {
    serde_json::from_str(s).unwrap_or_else(|_| Frame::rooms())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_94_stack_shapes() {
        let mut n = NavStack::new();
        n.open_room("!r:x");
        assert_eq!(n.frames().len(), 2);
        n.push_room_view(View::Members);
        assert_eq!(n.top().view, View::Members);
        n.back();
        assert_eq!(n.top().view, View::Room);
        n.open_thread("!r:x", "$t");
        assert_eq!(n.frames().len(), 3);
        // a second thread replaces the first
        n.open_thread("!r:x", "$u");
        assert_eq!(n.frames().len(), 3);
        assert_eq!(n.current_thread(), Some("$u"));
        // the rail would call open_room, which leaves the thread
        n.open_room("!s:x");
        assert_eq!(n.frames().len(), 2);
        assert_eq!(n.current_thread(), None);
    }

    #[test]
    fn matrix_94_toggle_returns_to_rooms() {
        let mut n = NavStack::new();
        n.toggle_root_view(View::Encryption);
        assert_eq!(n.top().view, View::Encryption);
        n.toggle_root_view(View::Encryption);
        assert_eq!(n.top().view, View::Rooms);
        n.toggle_root_view(View::Notifications);
        n.toggle_root_view(View::Encryption);
        assert_eq!(n.frames().len(), 2);
        assert_eq!(n.top().view, View::Encryption);
    }

    #[test]
    fn matrix_94_restore_round_trip() {
        for (view, thread) in [
            (View::Room, None),
            (View::Room, Some("$t")),
            (View::Members, None),
            (View::Media, None),
            (View::Threads, None),
            (View::Info, None),
        ] {
            let mut n = NavStack::new();
            match (view, thread) {
                (View::Room, Some(t)) => n.open_thread("!r:x", t),
                (View::Room, None) => n.open_room("!r:x"),
                (v, _) => {
                    n.open_room("!r:x");
                    n.push_room_view(v);
                }
            }
            let snap = n.snapshot();
            let json = snapshot_json(&snap);
            let back = NavStack::restore(&snapshot_from_json(&json));
            assert_eq!(back.top(), n.top(), "{json}");
        }
    }

    #[test]
    fn matrix_94_other_views_persist_as_rooms() {
        let mut n = NavStack::new();
        n.push_root_view(View::NewDm);
        assert_eq!(n.snapshot().view, View::Rooms);
        assert_eq!(snapshot_json(&n.snapshot()), r#"{"view":"rooms"}"#);
        assert_eq!(
            snapshot_from_json(r#"{"view":"room","roomId":"!a:b","threadId":"$c"}"#).thread_id,
            Some("$c".to_owned())
        );
        assert_eq!(snapshot_from_json("garbage").view, View::Rooms);
        assert_eq!(
            NavStack::restore(&snapshot_from_json(r#"{"view":"room"}"#))
                .top()
                .view,
            View::Rooms
        );
    }
}
