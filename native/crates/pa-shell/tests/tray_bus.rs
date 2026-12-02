//! SHELL-07 / SHELL-20 against a real bus: close-to-tray is forced off when the session bus says
//! nothing draws a tray, and is honoured when a StatusNotifier host is there. The bus is a private
//! `dbus-daemon`; the service under test reads `DBUS_SESSION_BUS_ADDRESS`, and setting an
//! environment variable in-process is `unsafe`, so the same test binary is re-run as a child with
//! the variable set (the pa-platform harness trick).
#![cfg(target_os = "linux")]
#![allow(missing_docs)]

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use common::temp_paths;
use pa_platform::tray::{LinuxTray, TrayEvent, TrayItem};
use pa_platform::{Platform, Tray};
use pa_shell::{CloseAction, Config, Shell};

const INNER_ENV: &str = "PA_SHELL_BUS_INNER";

struct Bus {
    child: Child,
    address: String,
}

impl Bus {
    fn start() -> Option<Bus> {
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

fn run_inner(bus: &Bus, name: &str) {
    let exe = std::env::current_exe().unwrap();
    let out = Command::new(exe)
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env(INNER_ENV, name)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "inner test {name} failed:\n{text}");
    assert!(
        text.contains("1 passed"),
        "inner test {name} did not run:\n{text}"
    );
}

fn am_inner(name: &str) -> bool {
    std::env::var(INNER_ENV).is_ok_and(|v| v == name)
}

macro_rules! need_bus {
    () => {
        match Bus::start() {
            Some(b) => b,
            None => {
                eprintln!("SKIPPED: no dbus-daemon on this machine");
                return;
            }
        }
    };
}

#[test]
fn shell_07_no_sni_host_on_the_private_bus_forces_close_to_tray_off() {
    let bus = need_bus!();
    run_inner(&bus, "inner_close_to_tray_without_a_host");
}

#[test]
fn inner_close_to_tray_without_a_host() {
    if !am_inner("inner_close_to_tray_without_a_host") {
        return;
    }
    let paths = temp_paths("bus-nohost");
    Config::set_close_to_tray(&paths, true).unwrap();
    let tray = LinuxTray::new().unwrap();
    assert!(
        !tray.host_available(),
        "the empty bus has no StatusNotifierWatcher"
    );
    let platform = Platform {
        tray: Box::new(tray),
        ..Platform::null()
    };
    let mut shell = Shell::new(&platform, paths.clone());
    assert!(!shell.close_to_tray(), "forced off for this run");
    assert_eq!(shell.on_close_requested(), CloseAction::Quit);
    assert_eq!(
        Config::read(&paths).close_to_tray,
        Some(true),
        "the stored value is left alone"
    );
}

// ---- a host that is there -----------------------------------------------------------------------------------------

struct Watcher;

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(&self, _service: &str) {}
    async fn register_status_notifier_host(&self, _service: &str) {}
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

#[test]
fn shell_07_a_present_host_keeps_close_to_tray_and_the_tray_menu_is_the_shells() {
    let bus = need_bus!();
    run_inner(&bus, "inner_close_to_tray_with_a_host");
}

#[test]
fn inner_close_to_tray_with_a_host() {
    if !am_inner("inner_close_to_tray_with_a_host") {
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let _watcher = rt
        .block_on(
            zbus::connection::Builder::address(addr.as_str())
                .unwrap()
                .name("org.kde.StatusNotifierWatcher")
                .unwrap()
                .serve_at("/StatusNotifierWatcher", Watcher)
                .unwrap()
                .build(),
        )
        .unwrap();
    let paths = temp_paths("bus-host");
    Config::set_close_to_tray(&paths, true).unwrap();
    let mut tray = LinuxTray::new().unwrap();
    assert!(tray.host_available());
    let mut shell = Shell::new(
        &Platform {
            tray: Box::new(LinuxTray::new().unwrap()),
            ..Platform::null()
        },
        paths,
    );
    assert!(shell.close_to_tray());
    assert_eq!(shell.on_close_requested(), CloseAction::Hide);
    // The model the shell builds goes to the real tray and reads back: Quit is the last item.
    let menu: Vec<TrayItem> = shell.current_tray_menu();
    tray.set_menu(menu.clone());
    assert!(matches!(menu.last(), Some(TrayItem::Action { id, .. }) if id == "quit"));
    assert!(
        tray.events()
            .iter()
            .all(|e| matches!(e, TrayEvent::IconClicked | TrayEvent::Activated(_)))
    );
}
