//! The threads list of a room (MATRIX-82) and the thread summaries/unread it shares with the root
//! rows (MATRIX-79, MATRIX-83): the server's thread list fetched once per room per run (two
//! requests in parallel), merged with the threads the loaded events show, unread first.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use matrix_sdk::Room;
use pa_matrix_session::{MatrixClient, ServerFeatures};
use serde_json::Value;

use crate::compat::MemberNames;
use crate::compat::unread::Counts;
use crate::counts::CountsHub;
use crate::events;
use crate::room_list::{loaded_events, name_input, room_counts};
use crate::text::{self, PreviewSource};
use crate::vm::{ModelError, ThreadInfoVm};

/// The page of one threads request (`limit=30`, no `from`, no "load more").
pub const THREADS_LIMIT: u32 = 30;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the homeserver said about one thread root.
#[derive(Debug, Clone, Default)]
struct Fetched {
    root: Value,
    count: u32,
    latest: Option<Value>,
    participated: bool,
}

#[derive(Default)]
struct Shared {
    /// Rooms whose list was fetched this run: the SDK's `threadsReady`, the reason a room's list is
    /// requested at most once per run.
    ready: HashSet<String>,
    /// The single-slot "already fetched" mark of the store.
    last_room: Option<String>,
    fetched: HashMap<String, HashMap<String, Fetched>>,
    loading: bool,
    error: String,
}

/// The threads of rooms, for one session.
#[derive(Clone)]
pub struct ThreadsVm {
    client: MatrixClient,
    http: reqwest::Client,
    features: ServerFeatures,
    counts: Arc<CountsHub>,
    shared: Arc<Mutex<Shared>>,
}

impl ThreadsVm {
    /// `http` is the app's TLS-configured client; `features` is what `/versions` said about
    /// threads (MATRIX-102).
    pub fn new(
        client: &MatrixClient,
        http: reqwest::Client,
        features: ServerFeatures,
    ) -> ThreadsVm {
        ThreadsVm {
            client: client.clone(),
            http,
            features,
            counts: CountsHub::local_only(),
            shared: Arc::default(),
        }
    }

    /// Reads thread counts from the session's hub (the one the room list keeps current), so a
    /// thread whose replies are not loaded still shows its server count (MATRIX-83).
    #[must_use]
    pub fn with_counts(mut self, hub: Arc<CountsHub>) -> ThreadsVm {
        self.counts = hub;
        self
    }

    /// Whether the list is being fetched, and the last error (`Couldn't load older threads — <error>`).
    pub fn status(&self) -> (bool, String) {
        let s = lock(&self.shared);
        (s.loading, s.error.clone())
    }

    /// Forgets the "fetched" marks (sign-out, room forgotten).
    pub fn clear(&self) {
        *lock(&self.shared) = Shared::default();
    }

    fn base(&self) -> String {
        let b = self.client.homeserver_base_url();
        match b.find("://") {
            Some(i) => {
                let rest = &b[i + 3..];
                format!(
                    "{}{}",
                    &b[..i + 3],
                    &rest[..rest.find('/').unwrap_or(rest.len())]
                )
            }
            None => b.to_owned(),
        }
    }

    fn token(&self) -> String {
        self.client.sdk().access_token().unwrap_or_default()
    }

    async fn get_json(&self, url: &str, query: &[(&str, String)]) -> Result<Value, ModelError> {
        let qs: Vec<String> = query
            .iter()
            .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
            .collect();
        let full = if qs.is_empty() {
            url.to_owned()
        } else {
            format!("{url}?{}", qs.join("&"))
        };
        let resp = self
            .http
            .get(full)
            .bearer_auth(self.token())
            .send()
            .await
            .map_err(|_| ModelError::local(format!("Could not reach `{}`.", self.client.host())))?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = body
                .get("error")
                .and_then(Value::as_str)
                .map_or_else(|| format!("[{}]", status.as_u16()), str::to_owned);
            return Err(ModelError(msg));
        }
        Ok(body)
    }

    /// `POST /user/{me}/filter`: the id the server gave the definition.
    async fn create_filter(&self, url: &str, definition: &Value) -> Result<String, ModelError> {
        let resp = self
            .http
            .post(url)
            .bearer_auth(self.token())
            .json(definition)
            .send()
            .await
            .map_err(|_| ModelError::local(format!("Could not reach `{}`.", self.client.host())))?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = body
                .get("error")
                .and_then(Value::as_str)
                .map_or_else(|| format!("[{}]", status.as_u16()), str::to_owned);
            return Err(ModelError(msg));
        }
        body.get("filter_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| ModelError::local("The homeserver did not return a filter id."))
    }

    /// Asks the server for the room's threads, unless this run already did (§3.3): two requests in
    /// parallel with list support, the filtered `/messages` sweep with only thread support, nothing
    /// without. A failure is remembered as text and retried at the next opening.
    pub async fn load(&self, room_id: &str) -> Result<(), ModelError> {
        {
            let mut s = lock(&self.shared);
            if s.loading {
                return Ok(());
            }
            if s.ready.contains(room_id) {
                // The SDK returns at once for a room that has been fetched; only the slot moves.
                s.last_room = Some(room_id.to_owned());
                return Ok(());
            }
            s.loading = true;
            s.error.clear();
        }
        // The server's thread counts of this room, when nobody asked yet (the room list does it for
        // every room it shows).
        if self.counts.enabled() && self.counts.server_threads(room_id).is_none() {
            let _ = self
                .counts
                .refresh(self.client.sdk(), &[room_id.to_owned()])
                .await;
        }
        let r = self.fetch(room_id).await;
        let mut s = lock(&self.shared);
        s.loading = false;
        match r {
            Ok(map) => {
                s.ready.insert(room_id.to_owned());
                s.last_room = Some(room_id.to_owned());
                s.fetched.insert(room_id.to_owned(), map);
                Ok(())
            }
            Err(e) => {
                s.error = e.0.clone();
                Err(e)
            }
        }
    }

    async fn fetch(&self, room_id: &str) -> Result<HashMap<String, Fetched>, ModelError> {
        if !self.features.threads {
            return Ok(HashMap::new());
        }
        let base = self.base();
        let enc = |s: &str| -> String { url_encode(s) };
        let mut out: HashMap<String, Fetched> = HashMap::new();
        if self.features.thread_list {
            let url = format!("{base}/_matrix/client/v1/rooms/{}/threads", enc(room_id));
            let q = |include: &str| {
                vec![
                    ("limit", THREADS_LIMIT.to_string()),
                    ("dir", "b".to_owned()),
                    ("include", include.to_owned()),
                    ("filter", r#"{"lazy_load_members":true}"#.to_owned()),
                ]
            };
            let (qa, qp) = (q("all"), q("participated"));
            let (all, mine) = tokio::join!(self.get_json(&url, &qa), self.get_json(&url, &qp));
            let (all, mine) = (all?, mine?);
            for chunk in [&all, &mine] {
                for e in chunk
                    .get("chunk")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some(id) = e.get("event_id").and_then(Value::as_str) else {
                        continue;
                    };
                    let summary = e.pointer("/unsigned/m.relations/m.thread");
                    let entry = out.entry(id.to_owned()).or_default();
                    entry.root = e.clone();
                    if let Some(s) = summary {
                        entry.count = s.get("count").and_then(Value::as_u64).unwrap_or(0) as u32;
                        entry.latest = s.get("latest_event").cloned();
                        entry.participated |= s
                            .get("current_user_participated")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    }
                }
            }
            // The second request is the participated set: every root in it is ours.
            for e in mine
                .get("chunk")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(id) = e.get("event_id").and_then(Value::as_str)
                    && let Some(f) = out.get_mut(id)
                {
                    f.participated = true;
                }
            }
        } else {
            // No list endpoint: the SDK creates two filters when it enables threads (`All` and `My`,
            // room.js:399, one `POST /user/{me}/filter` each, in parallel) and sweeps /messages once
            // with the `All` one. A filter that cannot be created fails the load, as it does there.
            let me = self.client.user_id();
            let filter_url = format!("{base}/_matrix/client/v3/user/{}/filter", enc(&me));
            let all_def =
                serde_json::json!({"room": {"timeline": {"related_by_rel_types": ["m.thread"]}}});
            let my_def = serde_json::json!({"room": {"timeline": {
                "related_by_rel_types": ["m.thread"],
                "related_by_senders": [me],
            }}});
            let (all_id, _my_id) = tokio::join!(
                self.create_filter(&filter_url, &all_def),
                self.create_filter(&filter_url, &my_def)
            );
            let fid = all_id?;
            let url = format!("{base}/_matrix/client/v3/rooms/{}/messages", enc(room_id));
            let msgs = self
                .get_json(
                    &url,
                    &[
                        ("dir", "b".into()),
                        ("limit", "9007199254740991".into()),
                        ("filter", fid),
                    ],
                )
                .await?;
            for e in msgs
                .get("chunk")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(id) = e.get("event_id").and_then(Value::as_str) {
                    out.entry(id.to_owned()).or_default().root = e.clone();
                }
            }
        }
        Ok(out)
    }

    /// Every thread the room knows (fetched or seen in the loaded events), unread first, then newest.
    pub async fn threads(&self, room: &Room) -> Vec<ThreadInfoVm> {
        let me = self.client.user_id();
        let room_id = room.room_id().to_string();
        let (input, _) = name_input(room, &me).await;
        let names = MemberNames::new(&input.members);
        let loaded = loaded_events(room).await;
        let encrypted = room
            .get_state_event(matrix_sdk::ruma::events::StateEventType::RoomEncryption, "")
            .await
            .ok()
            .flatten()
            .is_some();
        let counts = room_counts(room, &me, &loaded, encrypted, &self.counts).await;
        let evs = loaded.events;
        let fetched = lock(&self.shared)
            .fetched
            .get(&room_id)
            .cloned()
            .unwrap_or_default();
        build_threads(&evs, &fetched_view(&fetched), &names, &me, &counts.threads)
    }
}

/// A fetched thread, reduced to what the merge needs.
struct FetchedView<'a> {
    root: &'a Value,
    count: u32,
    latest: Option<&'a Value>,
    participated: bool,
}

fn fetched_view(f: &HashMap<String, Fetched>) -> HashMap<&str, FetchedView<'_>> {
    f.iter()
        .map(|(k, v)| {
            (
                k.as_str(),
                FetchedView {
                    root: &v.root,
                    count: v.count,
                    latest: v.latest.as_ref(),
                    participated: v.participated,
                },
            )
        })
        .collect()
}

fn percent(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~')
}

/// `encodeURIComponent`-style percent encoding of a path segment.
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        if percent(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn preview_of(event: &Value) -> String {
    let undecryptable = event.get("type").and_then(Value::as_str) == Some("m.room.encrypted");
    events::previewable(event, undecryptable)
        .map(|p| p.text)
        .unwrap_or_else(|| {
            text::preview_text(PreviewSource {
                redacted: false,
                undecryptable: false,
                content: &Value::Null,
            })
        })
}

/// The merge of the loaded events and the server's list (pure, so the rules are testable): count
/// from the server's bundled aggregation when there is one, the newest reply from whichever side is
/// newer, participation from either, unread first.
fn build_threads(
    evs: &[Value],
    fetched: &HashMap<&str, FetchedView<'_>>,
    names: &MemberNames,
    me: &str,
    counts: &HashMap<String, Counts>,
) -> Vec<ThreadInfoVm> {
    let classified = events::classify(evs);
    let by_id: HashMap<&str, &Value> = evs
        .iter()
        .filter_map(|e| Some((e.get("event_id")?.as_str()?, e)))
        .collect();
    let mut roots: Vec<String> = classified
        .iter()
        .filter(|e| e.is_thread_root)
        .map(|e| e.id.clone())
        .collect();
    for k in fetched.keys() {
        if !roots.iter().any(|r| r == k) {
            roots.push((*k).to_owned());
        }
    }
    let mut out: Vec<ThreadInfoVm> = Vec::new();
    for root in roots {
        let root_event: Option<&Value> = by_id
            .get(root.as_str())
            .copied()
            .or_else(|| fetched.get(root.as_str()).map(|f| f.root));
        // The replies the loaded window shows: no root, no reaction, no edit.
        let replies: Vec<(&crate::compat::TimelineEvent, &Value)> = classified
            .iter()
            .zip(evs)
            .filter(|(c, e)| {
                c.thread_root.as_deref() == Some(root.as_str())
                    && c.id != root
                    && !events::is_edit(e)
                    && e.get("type").and_then(Value::as_str) != Some("m.reaction")
            })
            .collect();
        let loaded_count = replies
            .iter()
            .filter(|(c, _)| c.rel_type.as_deref() == Some("m.thread"))
            .count() as u32;
        let last_loaded = replies.last().map(|(_, e)| *e);
        let f = fetched.get(root.as_str());
        let mut last: Option<&Value> = last_loaded;
        if let Some(l) = f.and_then(|f| f.latest)
            && last.is_none_or(|x| {
                x.get("origin_server_ts").and_then(Value::as_u64)
                    < l.get("origin_server_ts").and_then(Value::as_u64)
            })
        {
            last = Some(l);
        }
        let participated = f.is_some_and(|f| f.participated)
            || classified.iter().any(|c| {
                c.thread_root.as_deref() == Some(root.as_str()) && c.sender == me && c.id != root
            });
        let c = counts.get(&root).copied().unwrap_or_default();
        out.push(ThreadInfoVm {
            root_id: root.clone(),
            count: f.map_or(loaded_count, |f| {
                if f.count > 0 { f.count } else { loaded_count }
            }),
            root_preview: root_event.map(preview_of).unwrap_or_default(),
            root_sender_name: root_event
                .and_then(|e| e.get("sender").and_then(Value::as_str))
                .map(|s| names.name_or_id(s))
                .unwrap_or_default(),
            last_ts: last
                .and_then(|e| e.get("origin_server_ts").and_then(Value::as_u64))
                .unwrap_or(0),
            last_sender_name: last
                .and_then(|e| e.get("sender").and_then(Value::as_str))
                .map(|s| names.name_or_id(s))
                .unwrap_or_default(),
            last_preview: last.map(preview_of).unwrap_or_default(),
            participated,
            unread: c.total,
            highlight: c.highlight,
        });
    }
    out.sort_by(|a, b| {
        let (au, bu) = (a.unread > 0, b.unread > 0);
        bu.cmp(&au).then(b.last_ts.cmp(&a.last_ts))
    });
    out
}
