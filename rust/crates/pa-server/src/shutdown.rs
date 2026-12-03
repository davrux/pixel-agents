//! Stopping cleanly: Ctrl+C in a terminal, and SIGTERM from `docker stop` (or systemd).
//!
//! Either signal asks the Bevy loop to finish its current frame, write every connected player's
//! spot (the 5-second checkpoint would otherwise lose up to five seconds of walking) and exit with
//! `AppExit`. A second signal exits at once, so a wedged shutdown can always be broken.
//! Docker gives a container ten seconds between SIGTERM and SIGKILL; saving the spots is a few
//! microseconds per player.

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;

use crate::net::WorldRes;

static REQUESTED: AtomicBool = AtomicBool::new(false);

pub struct ShutdownPlugin;

impl Plugin for ShutdownPlugin {
    fn build(&self, app: &mut App) {
        listen();
        app.add_systems(First, on_request);
    }
}

fn request(signal: &str) {
    if REQUESTED.swap(true, Ordering::SeqCst) {
        eprintln!("[server] second {signal}: exiting now");
        std::process::exit(130);
    }
    eprintln!("[server] {signal}: saving and shutting down (again to force)");
}

/// One small thread with its own runtime: the HTTP runtime is not ours to block on.
fn listen() {
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("signal runtime");
            rt.block_on(async {
                #[cfg(unix)]
                let mut term =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
                loop {
                    #[cfg(unix)]
                    let name = tokio::select! {
                        _ = tokio::signal::ctrl_c() => "SIGINT",
                        _ = term.recv() => "SIGTERM",
                    };
                    #[cfg(not(unix))]
                    let name = {
                        let _ = tokio::signal::ctrl_c().await;
                        "Ctrl+C"
                    };
                    request(name);
                }
            });
        })
        .expect("spawn signal thread");
}

fn on_request(world: Res<WorldRes>, mut exit: MessageWriter<AppExit>, mut done: Local<bool>) {
    if *done || !REQUESTED.load(Ordering::SeqCst) {
        return;
    }
    *done = true;
    let mut w = world.0.lock().unwrap_or_else(|p| p.into_inner());
    let api = w.api.clone();
    let mut saved = 0;
    for zone in w.zones.values_mut() {
        saved += zone.save_all_spots(&api);
    }
    info!("[server] saved {saved} player spot(s); bye");
    exit.write(AppExit::Success);
}
