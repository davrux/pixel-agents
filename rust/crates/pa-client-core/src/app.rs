//! What the app as a whole does, for any part of the client to ask: reload, sign out, change
//! server — plus what the desktop remembers between runs (the server, the bearer, the last zone)
//! and the browser's `pa-last-zone`.
//!
//! A part never navigates or exits by itself; it writes an [`AppControl`] and this module does it
//! the right way for the platform:
//!
//! | | browser | desktop |
//! |---|---|---|
//! | [`AppControl::Reload`] | reload the page | start this executable again, exit |
//! | [`AppControl::SignOut`] | `/logout` (clears the cookie, lands on `/login`) | `POST /desktop/signout`, forget the bearer, restart into the sign-in screen |
//! | [`AppControl::ChangeServer`] | — (the page belongs to its server) | as sign-out, and forget the server too |
//! | [`AppControl::SessionExpired`] | `/login` | forget the bearer, restart into the sign-in screen |
//!
//! Every one of them first raises [`is_leaving`], so the connection's end that follows is not
//! mistaken for a lost connection (no reconnect curtain over a deliberate exit).

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;

use crate::server_io::ServerAccess;

/// Where a newer desktop build is downloaded: the rolling `rs-latest` prerelease that
/// `.github/workflows/rust-desktop.yml` publishes on every master push. There is no self-updater
/// (decided with the owner): a protocol mismatch says so and links here, through egui's
/// `open_url` like every other link. `PIXEL_RS_RELEASE_URL` at build time points a fork elsewhere.
pub const RELEASE_PAGE: &str = match option_env!("PIXEL_RS_RELEASE_URL") {
    Some(u) => u,
    None => "https://github.com/davrux/pixel-agents/releases/tag/rs-latest",
};

/// This build's version: what the package was stamped with (`PIXEL_RS_VERSION`, set by
/// `scripts/rust-package.sh`), else the crate's.
pub const BUILD_VERSION: &str = match option_env!("PIXEL_RS_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Where the app is: the desktop's sign-in screen, or the world. The browser starts in the world
/// (its sign-in is the server's `/login` page).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppPhase {
    SignIn,
    #[default]
    World,
}

/// Ask the app to do something only the app can do.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppControl {
    Reload,
    SignOut,
    ChangeServer,
    SessionExpired,
}

static LEAVING: AtomicBool = AtomicBool::new(false);

/// True once the app decided to leave (reload, sign-out): the end of the connection is expected.
pub fn is_leaving() -> bool {
    LEAVING.load(Ordering::Relaxed)
}

/// Mark the coming disconnect as intended (zone travel that drops a connection, an exit).
pub fn set_leaving() {
    LEAVING.store(true, Ordering::Relaxed);
}

pub(crate) struct AppControlPlugin;

impl Plugin for AppControlPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<AppControl>().add_systems(Last, perform);
    }
}

fn perform(mut rx: MessageReader<AppControl>, access: Option<Res<ServerAccess>>) {
    // One action per frame is all that can happen: every one of them ends this app.
    let Some(c) = rx.read().last().copied() else { return };
    info!("app: {c:?}");
    match c {
        AppControl::Reload => reload(),
        AppControl::SignOut | AppControl::ChangeServer => {
            set_leaving();
            #[cfg(target_arch = "wasm32")]
            navigate("/logout");
            #[cfg(not(target_arch = "wasm32"))]
            {
                if let Some(a) = access.as_deref() {
                    desktop_signout(a);
                }
                let mut s = saved::load();
                s.token = None;
                if c == AppControl::ChangeServer {
                    s.server = None;
                    s.zone = None;
                }
                saved::store(&s);
                restart(true);
            }
        }
        AppControl::SessionExpired => {
            set_leaving();
            #[cfg(target_arch = "wasm32")]
            navigate("/login");
            #[cfg(not(target_arch = "wasm32"))]
            {
                let mut s = saved::load();
                s.token = None;
                saved::store(&s);
                restart(true);
            }
        }
    }
    let _ = access;
}

/// Start the app over: the browser reloads the page (the cookie carries the sign-in); the desktop
/// starts itself again with the same arguments and environment and exits (its sign-in is the
/// remembered bearer). The Phaser client's `reloadApp()`.
pub fn reload() {
    set_leaving();
    #[cfg(target_arch = "wasm32")]
    if let Some(w) = web_sys::window() {
        let _ = w.location().reload();
    }
    #[cfg(not(target_arch = "wasm32"))]
    restart(false);
}

#[cfg(target_arch = "wasm32")]
fn navigate(path: &str) {
    if let Some(w) = web_sys::window() {
        let _ = w.location().set_href(path);
    }
}

/// Revoke this device's bearer on the server. Best effort and short: the bearer is forgotten here
/// whatever the server answers.
#[cfg(not(target_arch = "wasm32"))]
fn desktop_signout(a: &ServerAccess) {
    let Some(b) = &a.bearer else { return };
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(3)))
        .build()
        .new_agent();
    let r = agent
        .post(&format!("{}/desktop/signout", a.base))
        .header("Authorization", &format!("Bearer {b}"))
        .send_empty();
    if let Err(e) = r {
        warn!("sign-out: {e}");
    }
}

/// Re-exec this binary. `signed_out` drops the development sign-in variables, so the new process
/// shows the sign-in screen instead of signing straight back in, and the bench's hooks
/// (`pa-client/src/stats.rs`, `probe.rs`), which would otherwise sign Matrix back in, keep a
/// signed-out window focused and walking, or open rooms in it.
#[cfg(not(target_arch = "wasm32"))]
fn restart(signed_out: bool) -> ! {
    match restart_target() {
        Ok(exe) => {
            let mut cmd = std::process::Command::new(exe);
            cmd.args(std::env::args_os().skip(1));
            if signed_out {
                for k in [
                    "PIXEL_RS_TOKEN",
                    "PIXEL_RS_USER",
                    "PIXEL_RS_PASSWORD",
                    "PIXEL_RS_TOTP",
                    "PIXEL_RS_MATRIX_LOGIN",
                    "PIXEL_RS_STATS",
                    "PIXEL_RS_ACTIVE",
                    "PIXEL_RS_USE",
                ] {
                    cmd.env_remove(k);
                }
            }
            if let Err(e) = cmd.spawn() {
                error!("restart: {e}");
            }
        }
        Err(e) => error!("restart: {e}"),
    }
    std::process::exit(0);
}

/// What to start again. Inside an AppImage `current_exe` is a file in the image's FUSE mount,
/// which the AppImage runtime unmounts the moment this process exits — the new process would lose
/// its own executable under it. `$APPIMAGE` (set by the runtime) is the image itself.
#[cfg(not(target_arch = "wasm32"))]
fn restart_target() -> std::io::Result<std::path::PathBuf> {
    if let Some(img) = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from)
        && img.is_file()
    {
        return Ok(img);
    }
    std::env::current_exe()
}

/// `localStorage['pa-last-zone']` in the browser.
pub const LAST_ZONE_KEY: &str = "pa-last-zone";

/// Remember the zone we are in: the next start lands there.
pub fn remember_zone(zone: &str) {
    if zone.is_empty() || zone.len() > 64 {
        return;
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = s.set_item(LAST_ZONE_KEY, zone);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut s = saved::load();
        if s.zone.as_deref() != Some(zone) {
            s.zone = Some(zone.to_owned());
            saved::store(&s);
        }
    }
}

/// The zone remembered by [`remember_zone`], if any.
pub fn last_zone() -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    let z = web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(LAST_ZONE_KEY).ok().flatten());
    #[cfg(not(target_arch = "wasm32"))]
    let z = saved::load().zone;
    z.filter(|z| !z.is_empty() && z.len() <= 64)
}

/// What the desktop remembers: a small JSON file in the OS config directory, readable by its owner
/// only (0600). The bearer is a capability, so the file is never world-readable; a system keyring
/// would be better and needs D-Bus development headers this build does not assume.
#[cfg(not(target_arch = "wasm32"))]
pub mod saved {
    use std::path::PathBuf;

    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
    pub struct Saved {
        pub server: Option<String>,
        pub token: Option<String>,
        pub zone: Option<String>,
    }

    /// `$PIXEL_RS_CONFIG_DIR`, else the platform's config directory, + `pixel-agents-rs`.
    pub fn dir() -> Option<PathBuf> {
        if let Some(d) = std::env::var_os("PIXEL_RS_CONFIG_DIR") {
            return Some(PathBuf::from(d));
        }
        let base = if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        };
        base.map(|b| b.join("pixel-agents-rs"))
    }

    fn file() -> Option<PathBuf> {
        dir().map(|d| d.join("session.json"))
    }

    pub fn load() -> Saved {
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Write atomically (a temp file renamed over), created 0600 before any byte is written.
    pub fn store(s: &Saved) {
        let Some(f) = file() else { return };
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = f.with_extension("json.tmp");
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let ok = o.open(&tmp).and_then(|mut fh| {
            use std::io::Write;
            fh.write_all(&serde_json::to_vec_pretty(s).unwrap_or_default())
        });
        if let Err(e) = ok.and_then(|_| std::fs::rename(&tmp, &f)) {
            bevy::log::warn!("could not remember the sign-in in {}: {e}", f.display());
        }
    }
}

/// The browser remembers nothing here: its server is the page's origin and its credential the
/// session cookie.
#[cfg(target_arch = "wasm32")]
pub mod saved {
    #[derive(Default, Clone, Debug, PartialEq)]
    pub struct Saved {
        pub server: Option<String>,
        pub token: Option<String>,
        pub zone: Option<String>,
    }
    pub fn load() -> Saved {
        Saved::default()
    }
    pub fn store(_: &Saved) {}
}

/// What the desktop remembers (see [`saved`]); empty in the browser.
pub fn saved_session() -> saved::Saved {
    saved::load()
}

/// Remember `s` (the desktop's session file; nothing in the browser).
pub fn save_session(s: &saved::Saved) {
    saved::store(s)
}
