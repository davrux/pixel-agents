//! Shared helpers of the integration tests: fixture loading and a `MatrixMockServer` rig that records
//! every request the model makes.
#![allow(dead_code, missing_docs)]

use std::path::PathBuf;
use std::sync::Arc;

use matrix_sdk::ruma::{OwnedRoomId, room_id};
use matrix_sdk::test_utils::mocks::MatrixMockServer;
use pa_matrix_session::{MatrixClient, SdkNames};
use serde_json::{Value, json};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, ResponseTemplate};

pub fn fixture(name: &str) -> Value {
    let p: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "fixtures",
        "matrix",
        name,
    ]
    .iter()
    .collect();
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A string of the fixture, with the lone-surrogate convention of the generator undone: the native
/// side cuts before a split pair (DEV-MXM-02), so the stray U+FFFD half is dropped.
pub fn expect_str(obj: &Value, key: &str) -> String {
    let s = obj[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} is not a string in {obj}"))
        .to_owned();
    if obj
        .get(format!("{key}$lone"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        s.replace('\u{fffd}', "")
    } else {
        s
    }
}

/// One request the homeserver saw.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Value,
    pub raw_len: usize,
    pub raw: Vec<u8>,
    pub auth: Option<String>,
    pub content_type: Option<String>,
}

pub struct Rig {
    pub server: MatrixMockServer,
    pub client: MatrixClient,
    pub room_id: OwnedRoomId,
}

impl Rig {
    /// A mock homeserver, a logged-in client and one joined room.
    pub async fn new() -> Rig {
        let server = MatrixMockServer::new().await;
        let sdk = server.client_builder().build().await;
        let room_id = room_id!("!room:localhost").to_owned();
        server.mock_room_state_encryption().plain().mount().await;
        server.sync_joined_room(&sdk, room_id.clone()).await;
        let client =
            MatrixClient::from_parts(sdk, "tester", &server.server().uri(), Arc::new(SdkNames));
        Rig {
            server,
            client,
            room_id,
        }
    }

    /// A rig whose homeserver serves the recorded `/sync` body and the answers the TypeScript
    /// harness gave to actions (`fixtures/matrix`), with the client configured as the session
    /// configures it (threads enabled).
    pub async fn from_sync(sync: &Value, user: &str) -> Rig {
        Self::from_sync_with(sync, user, None).await
    }

    /// [`from_sync`](Self::from_sync) with a fixed answer for the media upload (a refusal).
    pub async fn from_sync_with(sync: &Value, user: &str, upload: Option<(u16, Value)>) -> Rig {
        use matrix_sdk::ThreadingSupport;
        use matrix_sdk::config::SyncSettings;
        let server = MatrixMockServer::new().await;
        let sdk = server
            .client_builder()
            .logged_in_with_token(
                "syt_fixture".to_owned(),
                user.parse().unwrap(),
                "FIXTUREDEV".into(),
            )
            .on_builder(|b| {
                b.with_threading_support(ThreadingSupport::Enabled {
                    with_subscriptions: false,
                })
            })
            .build()
            .await;
        let rig = Rig {
            server,
            client: MatrixClient::from_parts(sdk.clone(), "tester", "", Arc::new(SdkNames)),
            room_id: room_id!("!placeholder:localhost").to_owned(),
        };
        let r = |m: &str, re: &str, status: u16, body: Value| {
            Mock::given(method(m))
                .and(path_regex(re))
                .respond_with(ResponseTemplate::new(status).set_body_json(body))
        };
        if let Some((status, body)) = upload {
            r("POST", r"/media/v3/upload$", status, body)
                .mount(rig.server.server())
                .await;
        }
        r("GET", r"/_matrix/client/v3/sync$", 200, sync.clone())
            .mount(rig.server.server())
            .await;
        r(
            "PUT",
            r"/rooms/[^/]+/send/",
            200,
            json!({"event_id": "$srv1"}),
        )
        .mount(rig.server.server())
        .await;
        r(
            "PUT",
            r"/rooms/[^/]+/redact/",
            200,
            json!({"event_id": "$srv2"}),
        )
        .mount(rig.server.server())
        .await;
        r("PUT", r"/typing/", 200, json!({}))
            .mount(rig.server.server())
            .await;
        r("POST", r"/(receipt/|read_markers)", 200, json!({}))
            .mount(rig.server.server())
            .await;
        r(
            "POST",
            r"/media/v3/upload$",
            200,
            json!({"content_uri": "mxc://hs.test/uploaded"}),
        )
        .mount(rig.server.server())
        .await;
        r(
            "GET",
            r"/rooms/[^/]+/messages$",
            200,
            json!({"chunk": [], "start": "p1"}),
        )
        .mount(rig.server.server())
        .await;
        r("GET", r"/rooms/[^/]+/relations/", 200, json!({"chunk": []}))
            .mount(rig.server.server())
            .await;
        r(
            "GET",
            r"/rooms/[^/]+/event/",
            404,
            json!({"errcode": "M_NOT_FOUND", "error": "Event not found."}),
        )
        .mount(rig.server.server())
        .await;
        r(
            "GET",
            r"/rooms/[^/]+/state/m.room.encryption/",
            404,
            json!({"errcode": "M_NOT_FOUND", "error": "no"}),
        )
        .mount(rig.server.server())
        .await;
        let mut sdk2 = sdk.clone();
        let _ = &mut sdk2;
        sdk.sync_once(SyncSettings::default()).await.expect("sync");
        // The client must name the mock server as its homeserver for first-party requests.
        let client = MatrixClient::from_parts(
            sdk,
            "tester",
            &rig.server.server().uri(),
            Arc::new(SdkNames),
        );
        Rig { client, ..rig }
    }

    /// Answers `method` + path regex with a JSON body.
    pub async fn route(&self, m: &str, re: &str, status: u16, body: Value) {
        Mock::given(method(m))
            .and(path_regex(re))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(self.server.server())
            .await;
    }

    /// Everything seen so far, in order.
    pub async fn seen(&self) -> Vec<Seen> {
        self.server
            .server()
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| Seen {
                method: r.method.to_string(),
                path: percent_decode(r.url.path()),
                query: r.url.query().unwrap_or("").to_owned(),
                raw_len: r.body.len(),
                raw: r.body.clone(),
                body: serde_json::from_slice(&r.body).unwrap_or(Value::Null),
                auth: r
                    .headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned),
                content_type: r
                    .headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned),
            })
            .collect()
    }

    /// The requests whose path matches `re` (a plain substring test).
    pub async fn seen_matching(&self, needle: &str) -> Vec<Seen> {
        self.seen()
            .await
            .into_iter()
            .filter(|s| s.path.contains(needle))
            .collect()
    }
}

/// Percent-decodes a URL path or query component (the TypeScript harness records decoded paths).
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- the panel harness shared by the UI tests ---------------------------------------------------

use pa_matrix_model::vm::{Membership, RoomRowVm};
use pa_matrix_timeline::fmt::FixedOffset;
use pa_matrix_ui::{Intent, MatrixPanel, NoPanelHost, PanelEnv};

pub const NOW: i64 = 1_700_000_100_000;

pub struct App {
    pub panel: MatrixPanel,
    pub intents: Vec<Intent>,
    pub visible: bool,
    pub modal: bool,
}

pub fn harness(width: f32, panel: MatrixPanel) -> egui_kittest::Harness<'static, App> {
    pa_kit::testing::harness_state(
        egui::vec2(width, 1700.0),
        App {
            panel,
            intents: Vec::new(),
            visible: true,
            modal: false,
        },
        |ui, app: &mut App| {
            let clock = FixedOffset(0);
            let env = PanelEnv {
                now_ms: NOW,
                clock: &clock,
                window_visible: app.visible,
                modal_open: app.modal,
                host: &NoPanelHost,
                dock: None,
            };
            let got = app.panel.show(ui, &env);
            app.intents.extend(got);
        },
    )
}

pub fn signed_in_panel(rows: Vec<RoomRowVm>) -> MatrixPanel {
    let mut p = MatrixPanel::new();
    let _ = p.set_signed_in(true);
    p.strip.status = pa_matrix_session::ConnStatus::Connected;
    p.strip.own_mxid = "@me:hs.test".into();
    p.strip.crypto = pa_matrix_session::CryptoState::Ready;
    let _ = p.set_rooms(rows);
    p
}

fn row_from(v: &Value) -> RoomRowVm {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_owned();
    let invite = v["membership"] == "invite";
    RoomRowVm {
        room_id: s("roomId"),
        membership: if invite {
            Membership::Invite
        } else {
            Membership::Join
        },
        name: s("name"),
        is_dm: v["isDirect"].as_bool().unwrap_or(false),
        is_invite: invite,
        encrypted: v["encrypted"].as_bool().unwrap_or(false),
        joined_count: v["joinedCount"].as_u64().unwrap_or(0) as u32,
        invited_count: v["invitedCount"].as_u64().unwrap_or(0) as u32,
        unread: v["unread"].as_u64().unwrap_or(0) as u32,
        highlight: v["highlight"].as_u64().unwrap_or(0) as u32,
        preview: s("preview"),
        last_ts: v["lastTs"].as_u64().unwrap_or(0),
        inviter_id: s("inviterId"),
        inviter_name: s("inviterName"),
        invite_is_direct: v["inviteIsDirect"].as_bool().unwrap_or(false),
        avatar_mxc: v["avatarMxc"].as_str().map(str::to_owned),
    }
}

pub fn ts_rows() -> Vec<RoomRowVm> {
    let f = fixture("rooms.json");
    f["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .map(row_from)
        .collect()
}
