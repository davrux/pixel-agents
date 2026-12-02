//! Asset messages and the waits of the loading phase (`client/src/net/bridge.ts`, the arrival
//! promises of `OfficeScene`): WIRE-19, WIRE-21, EDITORS-52, RENDER-44.
//!
//! [`SharedWaits`] is what the loader waits on and the message path writes: three channels
//! (catalog, layout, characters) and a wake-up. [`AssetBridge`] is the message path: give it every
//! [`ServerMsg`]; it ignores what is not about art, and for what is it starts the fetches, applies
//! the results to the [`ArtStore`], resolves the waits and says what changed.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pa_shared::layout::{Catalog, OfficeLayout, accept_layout};
use pa_wire::ServerMsg;
use tokio::sync::Notify;

use crate::loader::load_sheets_for;
use crate::store::{ArtEvent, ArtNet, ArtStore, load_sheet};

/// Channels the loading phase waits for.
#[derive(Debug, Clone, Default)]
pub struct Waits {
    /// The first accepted version-3 layout. A layout of another version never resolves this
    /// (the phase then ends at its deadline).
    pub layout: Option<OfficeLayout>,
    /// The catalog. `Some` as soon as `furnitureAssetsLoaded` has ARRIVED, even when it built
    /// nothing (an empty catalog is an empty [`Catalog`]), as the TS resolves on arrival.
    pub catalog: Option<Catalog>,
    /// A `characterSpritesLoaded` has been APPLIED: every sheet it names has been fetched (or
    /// failed). Not pet or avatar sheets: they are not awaited.
    pub characters: bool,
}

struct WaitsInner {
    state: Mutex<Waits>,
    changed: Notify,
}

/// The waits as shared between the message dispatcher (writer) and the loader (reader).
#[derive(Clone)]
pub struct SharedWaits(Arc<WaitsInner>);

impl Default for SharedWaits {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SharedWaits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedWaits")
            .field("missing", &self.missing())
            .finish()
    }
}

impl SharedWaits {
    /// Nothing has arrived.
    pub fn new() -> Self {
        Self(Arc::new(WaitsInner {
            state: Mutex::new(Waits::default()),
            changed: Notify::new(),
        }))
    }

    /// Changes the state and wakes whoever waits.
    pub fn update(&self, f: impl FnOnce(&mut Waits)) {
        {
            let mut g = self
                .0
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            f(&mut g);
        }
        self.0.changed.notify_waiters();
    }

    /// Reads the state without cloning it (a layout is hundreds of kilobytes).
    pub fn with<R>(&self, f: impl FnOnce(&Waits) -> R) -> R {
        f(&self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// The channels that have not arrived, by name, in the loading overlay's order.
    pub fn missing(&self) -> Vec<&'static str> {
        self.with(|w| {
            let mut m = Vec::new();
            if w.catalog.is_none() {
                m.push("catalog");
            }
            if w.layout.is_none() {
                m.push("map");
            }
            if !w.characters {
                m.push("characters");
            }
            m
        })
    }

    /// Whether all three have arrived.
    pub fn ready(&self) -> bool {
        self.missing().is_empty()
    }

    /// Waits until all three channels have arrived or `deadline` has passed; true when they have.
    /// The deadline bounds only these waits, never an HTTP fetch.
    pub async fn wait_ready(&self, deadline: Duration) -> bool {
        self.wait_ready_reporting(deadline, |_| {}).await
    }

    /// [`wait_ready`](Self::wait_ready), telling `arrived` the name of each channel (`catalog`,
    /// `map`, `characters`) the first time it is seen to have arrived, in arrival order: what the
    /// loading overlay's steps follow. A channel that arrived before the wait began is reported
    /// first, in the overlay's order.
    pub async fn wait_ready_reporting(
        &self,
        deadline: Duration,
        mut arrived: impl FnMut(&'static str),
    ) -> bool {
        let end = tokio::time::Instant::now() + deadline;
        let mut reported: Vec<&'static str> = Vec::new();
        loop {
            let notified = self.0.changed.notified();
            tokio::pin!(notified);
            // Registered before the check, so an update between the check and the await is not lost.
            notified.as_mut().enable();
            let missing = self.missing();
            for name in ["catalog", "map", "characters"] {
                if !missing.contains(&name) && !reported.contains(&name) {
                    reported.push(name);
                    arrived(name);
                }
            }
            if missing.is_empty() {
                return true;
            }
            tokio::select! {
                () = &mut notified => {}
                () = tokio::time::sleep_until(end) => return self.ready(),
            }
        }
    }
}

/// The asset message path.
#[derive(Clone)]
pub struct AssetBridge {
    store: ArtStore,
    waits: SharedWaits,
    net: ArtNet,
}

impl AssetBridge {
    /// A bridge over `store` and `waits`; attaches `net` to the store (replacing any earlier one).
    pub fn new(store: ArtStore, waits: SharedWaits, net: ArtNet) -> Self {
        store.attach(net.clone());
        Self { store, waits, net }
    }

    /// The store.
    pub fn store(&self) -> &ArtStore {
        &self.store
    }

    /// The waits.
    pub fn waits(&self) -> &SharedWaits {
        &self.waits
    }

    fn spawn(&self, fut: impl Future<Output = ()> + Send + 'static) {
        self.net.handle.spawn(fut);
    }

    /// Applies one server message. Returns at once; fetches run in the background.
    ///
    /// * `characterSpritesLoaded`, `petSpritesLoaded`, `playerAvatar`: each named sheet is fetched
    ///   (in parallel, once; a failure is logged and the entry stays without art, not retried
    ///   until a message announces it again) and registered as it lands. `characterSpritesLoaded`
    ///   then resolves the characters wait;
    /// * `playerAvatarGone`: the sheet is forgotten;
    /// * `furnitureAssetsLoaded`: the id → image table is replaced; resolves the catalog wait; after
    ///   the loading phase says [`ArtEvent::CatalogReloaded`] (the baked atlas is NOT fetched again);
    /// * `layoutLoaded`: a version-3 layout resolves the map wait; after the loading phase the
    ///   tilesets it names that are not registered are fetched as one batch and
    ///   [`ArtEvent::TilesetsAdded`] follows when any was.
    pub fn on_message(&self, msg: &ServerMsg) {
        match msg {
            ServerMsg::CharacterSpritesLoaded(_) => self.fetch_sheets(msg, true),
            ServerMsg::PetSpritesLoaded(_) | ServerMsg::PlayerAvatar(_) => {
                self.fetch_sheets(msg, false);
            }
            ServerMsg::PlayerAvatarGone(_) => {
                self.store.on_asset_msg(msg);
                self.store.emit(ArtEvent::SheetsChanged);
            }
            ServerMsg::FurnitureAssetsLoaded(v) => {
                self.store.on_asset_msg(msg);
                self.waits.update(|w| match Catalog::from_message(v) {
                    Ok(c) => w.catalog = Some(c),
                    Err(e) => {
                        tracing::warn!(target: "pa_assets", "furnitureAssetsLoaded built no catalog: {e}");
                        if w.catalog.is_none() {
                            w.catalog = Some(Catalog::default());
                        }
                    }
                });
                if self.store.loading_done() {
                    self.store.emit(ArtEvent::CatalogReloaded);
                }
            }
            ServerMsg::LayoutLoaded(v) => {
                let raw = v.get("layout").filter(|l| !l.is_null());
                let Some(layout) = raw.and_then(accept_layout) else {
                    if let Some(raw) = raw {
                        tracing::error!(
                            target: "pa_assets",
                            "ignoring a layout of version {} - this client draws version 3",
                            raw.get("version").map_or_else(|| "?".to_owned(), ToString::to_string)
                        );
                    }
                    return;
                };
                if self.store.loading_done() {
                    let (store, net, layout) =
                        (self.store.clone(), self.net.clone(), layout.clone());
                    self.spawn(async move {
                        if load_sheets_for(&net.http, &store, &layout, &net.cfg).await {
                            store.emit(ArtEvent::TilesetsAdded);
                        }
                    });
                }
                self.waits.update(|w| w.layout = Some(layout));
            }
            _ => {}
        }
    }

    fn fetch_sheets(&self, msg: &ServerMsg, resolves_characters: bool) {
        let fetches = self.store.on_asset_msg(msg);
        if fetches.is_empty() && !resolves_characters {
            return;
        }
        let (store, net, waits) = (self.store.clone(), self.net.clone(), self.waits.clone());
        self.spawn(async move {
            futures_util::future::join_all(fetches.iter().map(|f| load_sheet(&store, &net, f)))
                .await;
            if resolves_characters {
                waits.update(|w| w.characters = true);
            }
            store.emit(ArtEvent::SheetsChanged);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_waits_resolve_when_all_three_have_arrived() {
        let w = SharedWaits::new();
        assert_eq!(w.missing(), ["catalog", "map", "characters"]);
        let w2 = w.clone();
        let t = tokio::spawn(async move { w2.wait_ready(Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        w.update(|x| x.characters = true);
        w.update(|x| x.catalog = Some(Catalog::default()));
        assert!(!t.is_finished());
        w.update(|x| x.layout = Some(pa_shared::layout::default_layout()));
        assert!(t.await.unwrap());
        assert!(w.ready());
    }

    #[tokio::test]
    async fn the_deadline_ends_the_wait_and_names_what_is_missing() {
        let w = SharedWaits::new();
        w.update(|x| x.characters = true);
        let t0 = std::time::Instant::now();
        assert!(!w.wait_ready(Duration::from_millis(80)).await);
        assert!(t0.elapsed() >= Duration::from_millis(70));
        assert_eq!(w.missing(), ["catalog", "map"]);
    }

    #[tokio::test]
    async fn an_update_before_the_wait_is_not_lost() {
        let w = SharedWaits::new();
        w.update(|x| {
            x.characters = true;
            x.catalog = Some(Catalog::default());
            x.layout = Some(pa_shared::layout::default_layout());
        });
        assert!(w.wait_ready(Duration::from_millis(1)).await);
    }
}
