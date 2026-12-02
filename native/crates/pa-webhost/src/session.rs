//! The helper's decisions, with no window, socket or webview in them.
//!
//! [`Session`] takes what arrives (a host message, a page message, a close request, a deadline)
//! and returns what to do about it. Everything that needs judgement is here so it can be tested
//! without opening a window: which `Open` is acceptable, what waits for the page, when to hide,
//! when to say `Closed`, what a page is not allowed to make the helper send.

use crate::Kind;
use crate::assets::is_https_url;
use crate::ipc::{HelperMsg, HostMsg, PageMsg};
use std::time::Duration;

/// How long the page gets to finish its closing snapshot before the helper leaves anyway.
pub const CLOSE_GRACE: Duration = Duration::from_secs(10);
/// Longest status text relayed to the host (characters).
pub const MAX_STATUS_CHARS: usize = 256;
/// Longest window title (characters).
pub const MAX_TITLE_CHARS: usize = 200;
/// Longest `Open` target: a game id or a catalog entry as JSON.
pub const MAX_TARGET_BYTES: usize = 64 * 1024;
/// A save over 4 MiB can never be stored (ARCADE-54): its base64 is never relayed.
pub const MAX_SNAPSHOT_B64: usize = (4 * 1024 * 1024 / 3 + 1) * 4;

/// Something for the shell around the session to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `window.__pa.onHost(value)`.
    ToPage(serde_json::Value),
    /// Send to the host.
    ToHost(HelperMsg),
    /// Set the title and show the window.
    Show {
        /// Window title.
        title: String,
    },
    /// Hide the window (the user sees it close at once).
    Hide,
    /// Window fullscreen on or off.
    SetFullscreen(bool),
    /// Call [`Session::on_deadline`] after this long.
    ArmDeadline(Duration),
    /// Leave the process.
    Exit,
}

/// One helper's state.
#[derive(Debug)]
pub struct Session {
    kind: Kind,
    ready: bool,
    opened: bool,
    leaving: bool,
    exited: bool,
    fullscreen: bool,
    queue: Vec<HostMsg>,
}

fn truncate_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Session {
    /// A fresh session for `kind`.
    pub fn new(kind: Kind) -> Session {
        Session {
            kind,
            ready: false,
            opened: false,
            leaving: false,
            exited: false,
            fullscreen: false,
            queue: Vec::new(),
        }
    }

    fn kind_str(&self) -> &'static str {
        match self.kind {
            Kind::Cabinet => "cabinet",
            Kind::Iframe => "iframe",
        }
    }

    fn fail(&mut self, message: &str) -> Vec<Action> {
        self.exited = true;
        vec![
            Action::Hide,
            Action::ToHost(HelperMsg::Error {
                message: message.to_owned(),
            }),
            Action::ToHost(HelperMsg::Closed),
            Action::Exit,
        ]
    }

    fn begin_leave(&mut self) -> Vec<Action> {
        if self.exited {
            return vec![];
        }
        if !self.ready {
            // Nothing is running: there is no tail to wait for.
            self.exited = true;
            return vec![
                Action::Hide,
                Action::ToHost(HelperMsg::Closed),
                Action::Exit,
            ];
        }
        if self.leaving {
            return vec![];
        }
        // The page runs its leave (hide, persist, stop) and answers `Leaving` then `Closed`; the
        // grace timer is armed now in case it never does.
        vec![
            Action::ToPage(serde_json::json!({ "type": "close" })),
            Action::ArmDeadline(CLOSE_GRACE),
        ]
    }

    /// A message from the host. `Content` is transport and never reaches here.
    pub fn on_host(&mut self, m: HostMsg) -> Vec<Action> {
        if self.exited {
            return vec![];
        }
        match m {
            HostMsg::Content { .. } => vec![],
            HostMsg::Close => self.begin_leave(),
            HostMsg::SaveSnapshotRequest { id } if !self.ready => {
                vec![Action::ToHost(HelperMsg::SaveSnapshot {
                    id,
                    data_b64: String::new(),
                })]
            }
            HostMsg::Open {
                ref kind,
                ref target,
                ref title,
            } => {
                if self.opened {
                    return vec![];
                }
                if kind != self.kind_str() {
                    let msg = format!("this helper hosts {}, not {kind:?}", self.kind_str());
                    return self.fail(&msg);
                }
                if target.len() > MAX_TARGET_BYTES || target.is_empty() {
                    return self.fail("the target is empty or too long");
                }
                if self.kind == Kind::Iframe && !is_https_url(target) {
                    return self.fail("only https pages can be opened");
                }
                self.opened = true;
                let title = truncate_chars(title, MAX_TITLE_CHARS);
                let mut out = vec![Action::Show { title }];
                out.extend(self.forward(m));
                out
            }
            other => self.forward(other),
        }
    }

    /// Passes a host message to the page, or holds it until the page is up. Order is kept: a
    /// `Launch` queued before its `Open` reaches the page before it.
    fn forward(&mut self, m: HostMsg) -> Vec<Action> {
        if self.ready {
            vec![Action::ToPage(
                serde_json::to_value(&m).expect("host messages serialise"),
            )]
        } else {
            self.queue.push(m);
            vec![]
        }
    }

    /// A message from the page.
    pub fn on_page(&mut self, m: PageMsg) -> Vec<Action> {
        if self.exited {
            return vec![];
        }
        let cabinet = self.kind == Kind::Cabinet;
        match m {
            PageMsg::Ready => {
                if self.ready {
                    return vec![];
                }
                self.ready = true;
                std::mem::take(&mut self.queue)
                    .into_iter()
                    .map(|q| {
                        Action::ToPage(serde_json::to_value(&q).expect("host messages serialise"))
                    })
                    .collect()
            }
            PageMsg::Status { text } if cabinet => {
                vec![Action::ToHost(HelperMsg::Status {
                    text: truncate_chars(&text, MAX_STATUS_CHARS),
                })]
            }
            PageMsg::SaveSnapshot { id, data_b64 } if cabinet => {
                if data_b64.len() > MAX_SNAPSHOT_B64 {
                    return vec![];
                }
                vec![Action::ToHost(HelperMsg::SaveSnapshot { id, data_b64 })]
            }
            PageMsg::Fullscreen if cabinet => {
                self.fullscreen = !self.fullscreen;
                vec![
                    Action::SetFullscreen(self.fullscreen),
                    Action::ToPage(
                        serde_json::json!({ "type": "fullscreen", "on": self.fullscreen }),
                    ),
                ]
            }
            PageMsg::Leaving => {
                if self.leaving {
                    return vec![];
                }
                self.leaving = true;
                vec![Action::Hide, Action::ArmDeadline(CLOSE_GRACE)]
            }
            PageMsg::Closed => {
                self.exited = true;
                vec![
                    Action::Hide,
                    Action::ToHost(HelperMsg::Closed),
                    Action::Exit,
                ]
            }
            PageMsg::Error { message } => {
                vec![Action::ToHost(HelperMsg::Error {
                    message: truncate_chars(&message, MAX_STATUS_CHARS),
                })]
            }
            // A status, snapshot or fullscreen request from an iframe window is not the cabinet's.
            PageMsg::Status { .. } | PageMsg::SaveSnapshot { .. } | PageMsg::Fullscreen => vec![],
        }
    }

    /// The user closed the window.
    pub fn on_window_close(&mut self) -> Vec<Action> {
        self.begin_leave()
    }

    /// The grace timer ran out: the page never finished, so go anyway.
    pub fn on_deadline(&mut self) -> Vec<Action> {
        if self.exited {
            return vec![];
        }
        self.exited = true;
        vec![
            Action::Hide,
            Action::ToHost(HelperMsg::Closed),
            Action::Exit,
        ]
    }

    /// The host went away (socket closed): nobody is listening, so just leave.
    pub fn on_host_gone(&mut self) -> Vec<Action> {
        if self.exited {
            return vec![];
        }
        self.exited = true;
        vec![Action::Hide, Action::Exit]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn open(kind: &str, target: &str) -> HostMsg {
        HostMsg::Open {
            kind: kind.into(),
            target: target.into(),
            title: "T".into(),
        }
    }

    fn sends(actions: &[Action]) -> Vec<&HelperMsg> {
        actions
            .iter()
            .filter_map(|a| {
                if let Action::ToHost(m) = a {
                    Some(m)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn open_shows_the_window_and_waits_for_the_page() {
        let mut s = Session::new(Kind::Cabinet);
        let a = s.on_host(open("cabinet", "doom"));
        assert_eq!(a, vec![Action::Show { title: "T".into() }]);
        // Launch after Open, before ready: queued in order, flushed on Ready.
        assert!(
            s.on_host(HostMsg::Launch {
                launch: json!({"host": true})
            })
            .is_empty()
        );
        let flushed = s.on_page(PageMsg::Ready);
        assert_eq!(
            flushed,
            vec![
                Action::ToPage(json!({"type":"open","kind":"cabinet","target":"doom","title":"T"})),
                Action::ToPage(json!({"type":"launch","launch":{"host":true}})),
            ]
        );
        // Afterwards messages go straight through.
        let a = s.on_host(HostMsg::Launch { launch: json!(1) });
        assert_eq!(a, vec![Action::ToPage(json!({"type":"launch","launch":1}))]);
    }

    #[test]
    fn launch_before_open_stays_before_open() {
        let mut s = Session::new(Kind::Cabinet);
        assert!(
            s.on_host(HostMsg::Launch {
                launch: json!({"alias":"a"})
            })
            .is_empty()
        );
        s.on_host(open("cabinet", "doom"));
        let f = s.on_page(PageMsg::Ready);
        assert_eq!(f.len(), 2);
        assert!(matches!(&f[0], Action::ToPage(v) if v["type"] == "launch"));
        assert!(matches!(&f[1], Action::ToPage(v) if v["type"] == "open"));
    }

    #[test]
    fn a_wrong_kind_or_a_non_https_page_is_refused_and_closed() {
        let mut s = Session::new(Kind::Cabinet);
        let a = s.on_host(open("iframe", "https://example.org"));
        assert!(matches!(sends(&a)[0], HelperMsg::Error { .. }));
        assert_eq!(sends(&a)[1], &HelperMsg::Closed);
        assert_eq!(a.last(), Some(&Action::Exit));

        for bad in [
            "http://example.org",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "",
            "https://",
        ] {
            let mut s = Session::new(Kind::Iframe);
            let a = s.on_host(open("iframe", bad));
            assert_eq!(a.last(), Some(&Action::Exit), "{bad}");
            assert!(!a.iter().any(|x| matches!(x, Action::Show { .. })), "{bad}");
        }
        let mut s = Session::new(Kind::Iframe);
        assert!(matches!(
            s.on_host(open("iframe", "https://example.org/p"))[0],
            Action::Show { .. }
        ));
    }

    #[test]
    fn only_one_open_per_helper_and_titles_are_bounded() {
        let mut s = Session::new(Kind::Cabinet);
        let long = HostMsg::Open {
            kind: "cabinet".into(),
            target: "doom".into(),
            title: "x".repeat(900),
        };
        match &s.on_host(long)[0] {
            Action::Show { title } => assert_eq!(title.chars().count(), MAX_TITLE_CHARS),
            a => panic!("{a:?}"),
        }
        assert!(s.on_host(open("cabinet", "keen")).is_empty());
    }

    #[test]
    fn page_relays_are_bounded_and_kind_gated() {
        let mut s = Session::new(Kind::Cabinet);
        s.on_page(PageMsg::Ready);
        let a = s.on_page(PageMsg::Status {
            text: "é".repeat(1000),
        });
        match sends(&a)[0] {
            HelperMsg::Status { text } => assert_eq!(text.chars().count(), MAX_STATUS_CHARS),
            m => panic!("{m:?}"),
        }
        let huge = PageMsg::SaveSnapshot {
            id: 1,
            data_b64: "A".repeat(MAX_SNAPSHOT_B64 + 1),
        };
        assert!(s.on_page(huge).is_empty());
        let ok = PageMsg::SaveSnapshot {
            id: 0,
            data_b64: "UEsDBA==".into(),
        };
        assert_eq!(
            s.on_page(ok),
            vec![Action::ToHost(HelperMsg::SaveSnapshot {
                id: 0,
                data_b64: "UEsDBA==".into()
            })]
        );
        // An iframe window relays none of those, whatever the page inside it says.
        let mut f = Session::new(Kind::Iframe);
        f.on_page(PageMsg::Ready);
        assert!(f.on_page(PageMsg::Status { text: "x".into() }).is_empty());
        assert!(f.on_page(PageMsg::Fullscreen).is_empty());
        assert!(
            f.on_page(PageMsg::SaveSnapshot {
                id: 0,
                data_b64: "x".into()
            })
            .is_empty()
        );
    }

    #[test]
    fn snapshot_request_before_ready_answers_empty() {
        let mut s = Session::new(Kind::Cabinet);
        assert_eq!(
            s.on_host(HostMsg::SaveSnapshotRequest { id: 9 }),
            vec![Action::ToHost(HelperMsg::SaveSnapshot {
                id: 9,
                data_b64: String::new()
            })]
        );
        s.on_page(PageMsg::Ready);
        assert!(matches!(
            &s.on_host(HostMsg::SaveSnapshotRequest { id: 9 })[0],
            Action::ToPage(v) if v["type"] == "saveSnapshotRequest" && v["id"] == 9
        ));
    }

    #[test]
    fn leaving_hides_at_once_and_closed_ends_in_exactly_one_closed() {
        let mut s = Session::new(Kind::Cabinet);
        s.on_host(open("cabinet", "doom"));
        s.on_page(PageMsg::Ready);
        // User closes the window: the page is asked to leave, nothing is said to the host yet.
        let a = s.on_window_close();
        assert!(matches!(&a[0], Action::ToPage(v) if v["type"] == "close"));
        assert!(sends(&a).is_empty());
        // Page: hide now, snapshot, then closed.
        assert_eq!(
            s.on_page(PageMsg::Leaving),
            vec![Action::Hide, Action::ArmDeadline(CLOSE_GRACE)]
        );
        let snap = s.on_page(PageMsg::SaveSnapshot {
            id: 0,
            data_b64: "UEs=".into(),
        });
        assert_eq!(sends(&snap).len(), 1);
        let done = s.on_page(PageMsg::Closed);
        assert_eq!(sends(&done), vec![&HelperMsg::Closed]);
        assert_eq!(done.last(), Some(&Action::Exit));
        // Nothing more after exit, and no second Closed from a late deadline.
        assert!(s.on_deadline().is_empty());
        assert!(s.on_page(PageMsg::Closed).is_empty());
    }

    #[test]
    fn a_hung_page_is_left_after_the_grace_period() {
        let mut s = Session::new(Kind::Cabinet);
        s.on_page(PageMsg::Ready);
        s.on_host(HostMsg::Close);
        let a = s.on_deadline();
        assert_eq!(sends(&a), vec![&HelperMsg::Closed]);
        assert_eq!(a.last(), Some(&Action::Exit));
    }

    #[test]
    fn closing_before_the_page_is_up_exits_at_once() {
        let mut s = Session::new(Kind::Cabinet);
        let a = s.on_window_close();
        assert_eq!(sends(&a), vec![&HelperMsg::Closed]);
        assert_eq!(a.last(), Some(&Action::Exit));
    }

    #[test]
    fn host_gone_exits_without_a_word() {
        let mut s = Session::new(Kind::Cabinet);
        let a = s.on_host_gone();
        assert!(sends(&a).is_empty());
        assert_eq!(a.last(), Some(&Action::Exit));
    }

    #[test]
    fn fullscreen_toggles_the_window_and_tells_the_page() {
        let mut s = Session::new(Kind::Cabinet);
        s.on_page(PageMsg::Ready);
        let on = s.on_page(PageMsg::Fullscreen);
        assert_eq!(on[0], Action::SetFullscreen(true));
        assert_eq!(
            on[1],
            Action::ToPage(json!({"type":"fullscreen","on":true}))
        );
        assert_eq!(
            s.on_page(PageMsg::Fullscreen)[0],
            Action::SetFullscreen(false)
        );
    }

    #[test]
    fn page_errors_are_relayed() {
        let mut s = Session::new(Kind::Iframe);
        s.on_page(PageMsg::Ready);
        let a = s.on_page(PageMsg::Error {
            message: "only https pages can be opened".into(),
        });
        assert!(matches!(sends(&a)[0], HelperMsg::Error { .. }));
    }
}
