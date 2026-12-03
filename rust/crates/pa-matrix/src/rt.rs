//! The async runtime seam (new in the Rust port, no native/crates counterpart).
//!
//! The native client ran every task on tokio. The browser has no tokio runtime and no timer
//! driver, so everything that spawns, sleeps, times out or reads a clock goes through here:
//!
//! - **native**: tokio itself (`tokio::spawn`, `tokio::time::*`), so paused-time tests keep
//!   working exactly as they did in `native/`;
//! - **wasm32**: matrix-sdk's own executor shim (`wasm_bindgen_futures::spawn_local` with an abort
//!   handle), `gloo-timers` for sleeps and `web-time` for the clock.
//!
//! On wasm nothing is `Send` (matrix-sdk's futures are not), so the spawn functions only require
//! `Send` on native. [`MaybeSend`] and [`BoxFuture`] carry that distinction into signatures.

use std::future::Future;
#[cfg(target_family = "wasm")]
use std::time::Duration;

pub use matrix_sdk::executor::{JoinError, JoinHandle};

/// `Send` on native, nothing on wasm (matrix-sdk's `SendOutsideWasm`).
pub use matrix_sdk::SendOutsideWasm as MaybeSend;
/// `Sync` on native, nothing on wasm.
pub use matrix_sdk::SyncOutsideWasm as MaybeSync;

/// A boxed future that is `Send` on native and not on wasm.
pub type BoxFuture<'a, T> = matrix_sdk::BoxFuture<'a, T>;

/// Spawns a task on the current runtime (tokio on native, the browser's microtask queue on wasm).
#[cfg(not(target_family = "wasm"))]
pub fn spawn<F>(fut: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(fut)
}

/// Spawns a task on the current runtime (tokio on native, the browser's microtask queue on wasm).
#[cfg(target_family = "wasm")]
pub fn spawn<F>(fut: F) -> JoinHandle<F::Output>
where
    F: Future + 'static,
    F::Output: 'static,
{
    matrix_sdk::executor::spawn(fut)
}

/// Runs CPU-bound work off the async threads on native; inline on wasm (one thread).
#[cfg(not(target_family = "wasm"))]
pub async fn blocking<T, F>(f: F) -> Result<T, JoinError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f).await
}

/// Runs CPU-bound work off the async threads on native; inline on wasm (one thread).
#[cfg(target_family = "wasm")]
pub async fn blocking<T, F>(f: F) -> Result<T, JoinError>
where
    F: FnOnce() -> T + 'static,
    T: 'static,
{
    Ok(f())
}

/// Where the session's tasks run: an explicit tokio runtime on native, the page on wasm.
#[derive(Clone, Debug)]
pub struct Spawner {
    #[cfg(not(target_family = "wasm"))]
    handle: tokio::runtime::Handle,
}

impl Spawner {
    /// The runtime of the caller (native: must be called inside a tokio runtime).
    pub fn current() -> Spawner {
        Spawner {
            #[cfg(not(target_family = "wasm"))]
            handle: tokio::runtime::Handle::current(),
        }
    }

    /// An explicit tokio runtime.
    #[cfg(not(target_family = "wasm"))]
    pub fn from_handle(handle: tokio::runtime::Handle) -> Spawner {
        Spawner { handle }
    }

    /// Spawns onto this runtime.
    #[cfg(not(target_family = "wasm"))]
    pub fn spawn<F>(&self, fut: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.handle.spawn(fut)
    }

    /// Spawns onto the page's executor.
    #[cfg(target_family = "wasm")]
    pub fn spawn<F>(&self, fut: F) -> JoinHandle<F::Output>
    where
        F: Future + 'static,
        F::Output: 'static,
    {
        matrix_sdk::executor::spawn(fut)
    }

    /// The tokio handle (native only).
    #[cfg(not(target_family = "wasm"))]
    pub fn handle(&self) -> &tokio::runtime::Handle {
        &self.handle
    }
}

#[cfg(not(target_family = "wasm"))]
pub use tokio::time::{Instant, sleep, sleep_until, timeout};

/// The clock (`web-time` on wasm: `std::time::Instant::now` panics in a browser).
#[cfg(target_family = "wasm")]
pub use web_time::Instant;

/// Sleeps for `d`.
#[cfg(target_family = "wasm")]
pub async fn sleep(d: Duration) {
    gloo_timers::future::sleep(d).await;
}

/// Sleeps until `deadline`.
#[cfg(target_family = "wasm")]
pub async fn sleep_until(deadline: Instant) {
    sleep(deadline.saturating_duration_since(Instant::now())).await;
}

/// The time limit ran out.
#[cfg(target_family = "wasm")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Elapsed;

/// Awaits `fut` for at most `d` (tokio's argument order).
#[cfg(target_family = "wasm")]
pub async fn timeout<F: Future>(d: Duration, fut: F) -> Result<F::Output, Elapsed> {
    use futures_util::future::{Either, select};
    let fut = std::pin::pin!(fut);
    let timer = std::pin::pin!(sleep(d));
    match select(fut, timer).await {
        Either::Left((v, _)) => Ok(v),
        Either::Right(_) => Err(Elapsed),
    }
}

/// Wall-clock milliseconds since the Unix epoch (works in a browser).
pub fn now_ms() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}
