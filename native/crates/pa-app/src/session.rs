//! tokio and the room: the runtime (two workers, D33), the events that cross to the main thread,
//! and the start of one zone visit (the room session and the loading phase), which is also what a
//! session restart runs again (it replaces `reloadApp()`).
//!
//! The main thread never blocks on any of this. Everything arrives through one
//! [`Outbox<AppEvent>`](crate::events::Outbox); every event carries the generation of the visit
//! that produced it, so what a cancelled visit still manages to post is dropped instead of being
//! applied to its successor's world.

use std::path::PathBuf;
use std::sync::Arc;

use pa_assets::{
    ArtCache, ArtEvent, ArtNet, FETCH_TIMEOUT, FetchConfig, LoadOutcome, LoadStep, Loader,
    LoaderConfig,
};
use pa_net::{
    Http, JoinOptions, RoomSession, SessionConfig, SessionEvent, SessionHandle, StateMirror,
};
use tokio::runtime::{Builder, Handle, Runtime};

use crate::events::Outbox;

/// What reaches the main thread from the workers.
#[derive(Debug)]
pub enum AppEvent {
    /// A room session event of visit `era`.
    Session {
        /// The visit.
        era: u64,
        /// The event.
        ev: SessionEvent,
    },
    /// The loading overlay's next step.
    Loading {
        /// The visit.
        era: u64,
        /// The step.
        step: LoadStep,
    },
    /// The loading phase ended.
    LoadingDone {
        /// The visit.
        era: u64,
        /// How.
        outcome: LoadOutcome,
    },
    /// Something about the art changed.
    Art(ArtEvent),
    /// An answer from the updater.
    Update(crate::updater::UpdateOutcome),
    /// A subsystem or chrome call that was answered off the main thread (sign-in, a probe, an
    /// upload): the boot driver and the intent executor interpret it.
    Answer(crate::hooks::Answer),
}

/// The tokio runtime of the application: two workers, nothing else (D33). Audio, Matrix and the
/// webview helper bring their own threads.
pub fn build_runtime() -> std::io::Result<Runtime> {
    Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("pa-io")
        .enable_all()
        .build()
}

/// One zone visit's network side: the session and the loading task.
pub struct Visit {
    /// Generation number; events of any other are stale.
    pub era: u64,
    /// The room session.
    pub handle: SessionHandle,
    /// The decoded state.
    pub mirror: StateMirror,
    loader: tokio::task::JoinHandle<()>,
    pump: tokio::task::JoinHandle<()>,
}

impl Visit {
    /// Tears the visit down: a consented close, and the tasks stop. Waiting for the socket to be
    /// gone is the caller's (`handle.closed()`), because a zone change matchmakes only after it.
    pub fn end(&self) {
        self.handle.close();
        self.loader.abort();
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        self.loader.abort();
        self.pump.abort();
    }
}

/// The disk cache of one account's art on one server (HTTP-44), under the data directory.
pub fn art_cache(base: &std::path::Path, origin: &str, account: &str) -> Option<Arc<ArtCache>> {
    ArtCache::open(&base.join("art-cache"), origin, account).map(Arc::new)
}

/// The network the art store fetches through.
pub fn art_net(
    http: &Http,
    rt: &Handle,
    cache: Option<Arc<ArtCache>>,
    out: &Outbox<AppEvent>,
) -> ArtNet {
    let out = out.clone();
    ArtNet {
        http: http.clone(),
        handle: rt.clone(),
        cfg: FetchConfig {
            timeout: FETCH_TIMEOUT,
            cache,
        },
        notify: Arc::new(move |ev| out.post(AppEvent::Art(ev))),
    }
}

/// Starts a visit: the session task, the loading phase, and a pump that forwards session events to
/// the main thread. `waits` and `store` belong to the visit's world.
#[allow(clippy::too_many_arguments)]
pub fn start_visit(
    rt: &Handle,
    http: &Http,
    era: u64,
    zone: &str,
    arrive: bool,
    password: Option<String>,
    net: &ArtNet,
    store: &pa_assets::ArtStore,
    waits: &pa_assets::SharedWaits,
    out: &Outbox<AppEvent>,
) -> Visit {
    let _enter = rt.enter();
    let (handle, mut rx) = RoomSession::connect_with(
        http,
        JoinOptions {
            zone: zone.to_owned(),
            arrive,
            password,
        },
        SessionConfig::default(),
    );
    let mirror = handle.mirror();
    let pump = {
        let out = out.clone();
        rt.spawn(async move {
            while let Some(ev) = rx.recv().await {
                out.post(AppEvent::Session { era, ev });
            }
        })
    };
    let loader = {
        let (http, store, waits, out, fetch) = (
            http.clone(),
            store.clone(),
            waits.clone(),
            out.clone(),
            net.cfg.clone(),
        );
        rt.spawn(async move {
            let progress = {
                let out = out.clone();
                Arc::new(move |step: LoadStep| out.post(AppEvent::Loading { era, step }))
            };
            let cfg = LoaderConfig {
                fetch,
                progress: Some(progress),
                ..LoaderConfig::default()
            };
            let outcome = Loader::run_with(&http, &store, waits, cfg).await;
            out.post(AppEvent::LoadingDone { era, outcome });
        })
    };
    Visit {
        era,
        handle,
        mirror,
        loader,
        pump,
    }
}

/// The directory that holds this client's state: `pixel-agents-native`, never Electron's.
pub fn data_dir() -> PathBuf {
    pa_platform::AppPaths::resolve()
        .map(|p| p.data_dir)
        .unwrap_or_else(|_| std::env::temp_dir().join(pa_platform::identity::DATA_DIR_NAME))
}
