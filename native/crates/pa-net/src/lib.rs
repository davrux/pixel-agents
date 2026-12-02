//! The network core on tokio (wave 3).
//!
//! - [`tls`]: ONE rustls `ClientConfig` on aws-lc-rs with the TOFU verifier (platform verifier
//!   first, then a stored `sha256/<base64>` leaf fingerprint for the host, else a typed
//!   [`tls::TrustPrompt`]); handed to reqwest, yawc, Mumble and LiveKit's transports (D15-D17);
//! - [`Http`]: the reqwest factory with the bearer; [`auth`] and [`routes`]: typed route clients
//!   with the exact result interpretation of http.md;
//! - [`RoomSession`]: matchmake, WebSocket (yawc, permessage-deflate), JOIN_ROOM ack, close-code
//!   classification, kick, reconnect, health poll, the 10-message send buffer, the 12 MiB frame
//!   limit. The join path has 30 s timeouts (DEV-22).
//!
//! Every deviation from the TypeScript client is a `DEV-NET-n` row in `native/docs/OPEN.md`.

mod error;
mod http;
mod livekit;
mod origin;
mod proxy;
mod session;
mod util;

pub mod auth;
pub mod routes;
pub mod tls;

pub use error::NetError;
pub use http::{
    CONNECT_TIMEOUT, FixedToken, Http, HttpResponse, MAX_BODY_BYTES, READ_TIMEOUT, SharedToken,
    TokenSource, reqwest_client,
};
pub use livekit::{OnUntrusted, Transports, livekit_transports, livekit_transports_with};
pub use origin::{INVALID_ORIGIN_MESSAGE, Origin, join_origin};
pub use pa_wire::ClientMsg;
pub use proxy::{Proxy, no_proxy_matches};
pub use session::{
    CloseClass, CloseReason, HealthSchedule, JoinFailure, JoinOptions, KICK_CLOSE_CODE,
    MAX_WS_PAYLOAD_BYTES, ReconnectPolicy, RoomSession, SessionConfig, SessionEvent, SessionHandle,
    StateMirror, classify_close, classify_join_error, is_auth, is_forbidden, is_zone_locked,
};
pub use util::encode_uri_component;

/// Event stream type used across the workspace for async subsystems.
pub type EventRx<T> = tokio::sync::mpsc::UnboundedReceiver<T>;
