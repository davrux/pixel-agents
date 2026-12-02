//! The `pixel-webhost` helper (wave 1, A2): runs the vendored js-dos 8.4.0 cabinet and https-only
//! iframe pages in a wry webview, spawned by pa-arcade and killed on close. It owns everything
//! inside the page (overlay, fullscreen, mouse capture, status lifecycle, filesystem overlay and
//! NET.BAT, networked boot, HumbleNet alias polling, EmulatorJS, scancodes).
//!
//! Layout: [`ipc`] is the wire contract (pinned by `ipc-fixtures/`), [`assets`] says what the
//! custom protocol serves and refuses, [`session`] holds every decision (testable without a
//! window), [`host`] is the process around it (socket, window, webview), and `page/` is the
//! JavaScript that runs inside (`core.js` is tested under Node, `boot.js` binds it to the DOM).
//! `PROTOCOL.md` is the contract with `pa-arcade`.

pub mod assets;
pub mod host;
pub mod ipc;
pub mod romcache;
pub mod session;

/// What the helper hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Arcade cabinet.
    Cabinet,
    /// https iframe page.
    Iframe,
}

/// `pixel-webhost --socket <name> --kind cabinet|iframe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// Local socket name to connect back to.
    pub socket: String,
    /// What to host.
    pub kind: Kind,
}

impl Args {
    /// Parses the command line (without the program name).
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Args, String> {
        let mut it = args.into_iter();
        let (mut socket, mut kind) = (None, None);
        while let Some(a) = it.next() {
            match a.as_str() {
                "--socket" => socket = Some(it.next().ok_or("--socket needs a value")?),
                "--kind" => {
                    kind = Some(match it.next().as_deref() {
                        Some("cabinet") => Kind::Cabinet,
                        Some("iframe") => Kind::Iframe,
                        _ => return Err("--kind is cabinet or iframe".into()),
                    })
                }
                other => return Err(format!("unknown argument: {other}")),
            }
        }
        Ok(Args {
            socket: socket.ok_or("--socket is required")?,
            kind: kind.ok_or("--kind is required")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        let a = Args::parse(["--socket", "s1", "--kind", "iframe"].map(String::from)).unwrap();
        assert_eq!(
            a,
            Args {
                socket: "s1".into(),
                kind: Kind::Iframe
            }
        );
        assert!(Args::parse(["--kind", "tv"].map(String::from)).is_err());
        assert!(Args::parse(["--socket", "s"].map(String::from)).is_err());
    }
}
