//! The time clock (SHELL-36 .. SHELL-45, UI-87): the TimeTracking service, its panel, and the one
//! thing that leaves the machine from it, the one-word `workStatus`.
//!
//! The service runs on the tokio runtime and publishes every snapshot into a stream; a forwarding
//! task turns each into an [`Answer::Clock`] on the main thread's mailbox, where the panel stores
//! it and the executor reports its status to the room through [`Presence`](crate::hooks::Presence)
//! (which also re-sends it after every join, WIRE-31). Nothing here holds a credential the server
//! could see: the address and user live in the app's own data, the password in the keychain.

use std::sync::Arc;

use pa_platform::{AppPaths, SecretStore};
use pa_shell::timetracking::panel::ClockPanel;
use pa_shell::timetracking::service::{Deps, TimeTracking, TtHandle};
use pa_shell::timetracking::{JiffZone, ReqwestTransport, SystemClock};
use tokio::runtime::Handle;

use crate::events::Outbox;
use crate::hooks::{Answer, ClockAnswer};
use crate::session::AppEvent;

/// The service, the panel and whether the panel is showing.
pub struct TimeClock {
    /// The service handle.
    pub handle: TtHandle,
    /// The panel's state.
    pub panel: ClockPanel,
    /// The panel is open (opened by walking up to a time clock).
    pub open: bool,
}

impl TimeClock {
    /// Starts the service (its poller runs exactly while an account is configured) and the task
    /// that carries its snapshots to the main thread.
    pub fn start(
        rt: &Handle,
        paths: &AppPaths,
        secrets: Arc<dyn SecretStore>,
        out: &Outbox<AppEvent>,
    ) -> TimeClock {
        let deps = Deps {
            paths: paths.clone(),
            secrets,
            clock: Arc::new(SystemClock),
            zone: Arc::new(JiffZone::system()),
            transport: Arc::new(ReqwestTransport::new()),
        };
        let (handle, mut stream) = TimeTracking::start(rt, deps);
        let forward = out.clone();
        rt.spawn(async move {
            while let Some(s) = stream.recv().await {
                forward.post(AppEvent::Answer(Answer::Clock(ClockAnswer::Snapshot(
                    Some(s),
                ))));
            }
        });
        // `getStatus()` once at construction (`TimeTrackingUI`): an unconfigured clock publishes the
        // empty snapshot, which is what tells the room `''` (wire.md 4.2 row 28).
        let (h, o) = (handle.clone(), out.clone());
        rt.spawn(async move {
            let s = h.get_status().await;
            o.post(AppEvent::Answer(Answer::Clock(ClockAnswer::Snapshot(
                Some(s),
            ))));
        });
        TimeClock {
            handle,
            panel: ClockPanel::new(),
            open: false,
        }
    }
}
