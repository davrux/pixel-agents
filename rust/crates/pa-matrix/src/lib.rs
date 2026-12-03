//! Matrix chat for the pixel-agents Bevy client, native and in the browser (WASM).
//!
//! This crate is the engine-agnostic port of the native client's Matrix crates
//! (`native/crates/pa-matrix-session`, `pa-matrix-model` and the egui-free half of
//! `pa-matrix-timeline`): matrix-sdk 0.20 with E2EE, the session lifecycle (discovery, password
//! login, persistence, soft and hard logout, the store lock), recovery, key backup, key files,
//! notifications, the room list with matrix-js-sdk's names, order and unread counts, the timeline
//! view model (echo, replies, edits, reactions, uploads, receipts, typing), threads, a bounded
//! media cache, and the message-text helpers (sanitised HTML, markdown, mentions, emoji). No egui,
//! no Colyseus, no pa-kit: what the host draws is plain data.
//!
//! # Driving it from Bevy
//!
//! [`MatrixService`] owns everything on an async task and speaks two channels. A Bevy plugin
//! keeps the two halves as resources, sends [`MatrixCommand`]s from UI systems and drains
//! [`MatrixEvent`]s once per frame:
//!
//! ```ignore
//! use pa_matrix::{MatrixCommand, MatrixConfig, MatrixEvent, MatrixEvents, MatrixService};
//!
//! #[derive(Resource)] struct Matrix(MatrixService);
//! #[derive(Resource)] struct MatrixInbox(MatrixEvents);
//!
//! fn setup(mut commands: Commands) {
//!     // Native: the records, the sqlite stores and the locks live in one directory; secrets in a
//!     // `SecretStore` the client implements over the OS keyring.
//!     let paths = pa_matrix::session::StorePaths { dir: data_dir.join("matrix") };
//!     let mut config = MatrixConfig::new(account_id, paths);
//!     config.services.secrets = Arc::new(MyKeyring);
//!     // `None`: the service builds its own two-thread tokio runtime.
//!     let (svc, events) = MatrixService::spawn(config, None).expect("runtime");
//!     // Browser: `MatrixService::spawn(MatrixConfig::new(account_id, StorePaths::default()))`.
//!     commands.insert_resource(Matrix(svc));
//!     commands.insert_resource(MatrixInbox(events));
//! }
//!
//! fn pump(mut inbox: ResMut<MatrixInbox>, mut chat: ResMut<ChatState>) {
//!     while let Some(ev) = inbox.0.try_recv() {
//!         match ev {
//!             MatrixEvent::Rooms(rows) => chat.rooms = rows,
//!             MatrixEvent::Timeline { key, diffs } => {
//!                 let rows = chat.timelines.entry(key).or_default();
//!                 for d in &diffs { d.apply(rows); }
//!             }
//!             MatrixEvent::Session(sig) => chat.on_signal(sig),
//!             _ => {}
//!         }
//!     }
//! }
//!
//! // UI: matrix.0.send(MatrixCommand::Open(RoomKey::room(room_id)));
//! ```
//!
//! Every command is answered by events (see each [`MatrixCommand`] variant); a failure is
//! [`MatrixEvent::Failed`] with the display-ready wording of the native client. The session's own
//! lifecycle (signed out, ready, the connection strip, crypto state, a secret request) arrives as
//! [`MatrixEvent::Session`]. Media (pictures, avatars) arrive decoded as RGBA for a Bevy `Image`.
//! Both halves are `Send + Sync` on every target, so they are ordinary Bevy resources in the
//! browser too (the session itself stays on the page's executor). For a clean exit send
//! [`MatrixCommand::Shutdown`] and wait for [`MatrixEvent::Stopped`] (sync stopped, store lock
//! released) before dropping the service. The lower layers ([`session::MatrixSession`],
//! [`model::RoomVm`], …) stay public for a host that prefers to await them itself.
//!
//! # Storage is the host's decision
//!
//! - **Secrets** (access token, the store key) go only to a [`platform::SecretStore`]: the OS
//!   keyring on desktop. Without one ([`platform::NullSecretStore`]) nothing persists and the keys
//!   live in memory for the run. [`platform::MemorySecretStore`] keeps them for the run.
//! - **Small records** (session metadata, namespace generation, wipe list, preferences) go to a
//!   [`platform::KvStore`]: files under the Matrix directory on native ([`platform::FsKv`], the
//!   layout of `native/`, so an existing directory reads unchanged); `localStorage` in a browser
//!   by default (`LocalStorageKv`), or any store the host passes in `StorePaths::kv`.
//! - **matrix-sdk's stores**: encrypted sqlite under the Matrix directory on native,
//!   encrypted IndexedDB in a browser.
//! - **Notifications** go to a [`platform::Notifier`]; the attention request is a closure.
//!
//! # Targets
//!
//! - native: tokio (a runtime the host passes, or one the service owns).
//! - `wasm32-unknown-unknown`: everything runs on the page's executor
//!   (`wasm_bindgen_futures::spawn_local`), timers are `gloo-timers`, HTTP is `fetch`. Not
//!   available in the browser yet: exporting and importing key files (matrix-sdk 0.20 does both
//!   through a file path), and the cross-window store lock (matrix-sdk's own cross-process lock of
//!   the IndexedDB crypto store is what guards it there). See [`rt`] for the runtime seam.
//!
//! # Build requirements
//!
//! Native links matrix-sdk's bundled sqlite (through rusqlite 0.41, which therefore has to be the
//! workspace's rusqlite as well: only one crate may link sqlite3) and aws-lc-rs (cmake and a C
//! compiler). No system libraries beyond that.

#![recursion_limit = "256"]
// The browser is single-threaded and matrix-sdk's types are not `Send` there; an `Arc` is still the
// shape the shared code needs.
#![cfg_attr(target_family = "wasm", allow(clippy::arc_with_non_send_sync))]

pub mod js;
pub mod media;
pub mod model;
pub mod platform;
pub mod rt;
pub mod service;
pub mod session;
pub mod text;

pub use matrix_sdk as sdk;
pub use service::{
    MatrixCommand, MatrixConfig, MatrixEvent, MatrixEvents, MatrixService, Media, Message, RoomKey, RoomVia,
};
