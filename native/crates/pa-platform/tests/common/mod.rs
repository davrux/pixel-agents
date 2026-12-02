//! Shared harness: a private `dbus-daemon` and the re-exec trick.
//!
//! A service under test reads `DBUS_SESSION_BUS_ADDRESS` (ksni, notify-rust, the badge, the keyring
//! all do), and setting an environment variable in-process is `unsafe` in edition 2024, which this
//! crate forbids. So an "outer" test starts the daemon and runs the very same test binary again as
//! a child, with the variable set, selecting the "inner" test by name. Inner tests return at once
//! when they are not that child, so a plain `cargo test` runs the outer ones only.
#![allow(dead_code, missing_docs)]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

pub const INNER_ENV: &str = "PA_PLATFORM_DBUS_INNER";

/// A private session bus, killed on drop.
pub struct Bus {
    child: Child,
    pub address: String,
}

impl Bus {
    /// Starts `dbus-daemon --session`; `None` (test skipped, loudly) when the binary is missing.
    pub fn start() -> Option<Bus> {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut line = String::new();
        BufReader::new(child.stdout.take()?)
            .read_line(&mut line)
            .ok()?;
        let address = line.trim().to_owned();
        (!address.is_empty()).then_some(Bus { child, address })
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs `inner_test` of this binary against `bus` and asserts it passed.
pub fn run_inner(bus: &Bus, inner_test: &str) {
    let exe = std::env::current_exe().expect("test exe");
    let out = Command::new(exe)
        .args(["--exact", inner_test, "--nocapture", "--test-threads=1"])
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env(INNER_ENV, inner_test)
        .output()
        .expect("spawn inner");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success(),
        "inner test {inner_test} failed:\n{text}"
    );
    assert!(
        text.contains("1 passed"),
        "inner test {inner_test} did not run:\n{text}"
    );
}

/// True only in the child started by [`run_inner`] for this test.
pub fn am_inner(name: &str) -> bool {
    std::env::var(INNER_ENV).is_ok_and(|v| v == name)
}

pub fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// Polls `f` until it returns `Some` or two seconds pass.
pub fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..80 {
        if let Some(v) = f() {
            return Some(v);
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    None
}
