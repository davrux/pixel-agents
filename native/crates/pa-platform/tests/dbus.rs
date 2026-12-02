//! Linux services against fake D-Bus services on a private `dbus-daemon` (zbus): the tray (menu
//! structure equals F-11, a click reveals), the StatusNotifierWatcher probe, notifications (F-10
//! truncation, replace-by-tag, click routing), the launcher badge, and the Electron-keyring import
//! through a fake Secret Service. Nothing here touches the real session bus.
#![cfg(target_os = "linux")]

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{Bus, am_inner, rt, run_inner, wait_for};
use pa_platform::tray::{
    TrayHost, VoiceState, ids, probe_tray_host, probe_tray_host_at, standard_menu,
};
use pa_platform::{Notifier, Tray, TrayEvent, TrayItem};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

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

// ---------------------------------------------------------------- fake StatusNotifierWatcher

#[derive(Default)]
struct Registered(Mutex<Vec<(String, String)>>);

struct Watcher {
    host: bool,
    seen: Arc<Registered>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        self.seen
            .0
            .lock()
            .unwrap()
            .push((service.to_owned(), sender));
    }
    async fn register_status_notifier_host(&self, _service: &str) {}
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        self.host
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

async fn serve_watcher(addr: &str, host: bool) -> (zbus::Connection, Arc<Registered>) {
    let seen = Arc::new(Registered::default());
    let conn = zbus::connection::Builder::address(addr)
        .unwrap()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .serve_at(
            "/StatusNotifierWatcher",
            Watcher {
                host,
                seen: seen.clone(),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    (conn, seen)
}

// ---------------------------------------------------------------- SHELL-20: the probe

#[test]
fn shell_20_probe_answers_present_absent_and_unknown() {
    let r = rt();
    // No watcher at all: absent.
    let empty = need_bus!();
    assert_eq!(probe_tray_host_at(&empty.address), TrayHost::Absent);
    // A watcher with a host: present.
    let with_host = need_bus!();
    let _w1 = r.block_on(serve_watcher(&with_host.address, true));
    assert_eq!(probe_tray_host_at(&with_host.address), TrayHost::Present);
    // A watcher that reports no host (gnome-shell without the extension, a stray watcher): absent.
    let no_host = need_bus!();
    let _w2 = r.block_on(serve_watcher(&no_host.address, false));
    assert_eq!(probe_tray_host_at(&no_host.address), TrayHost::Absent);
    // A bus that cannot be reached is not evidence of absence.
    let unknown = probe_tray_host_at("unix:path=/nonexistent/pa-platform-bus");
    assert_eq!(unknown, TrayHost::Unknown);
    assert!(!unknown.forces_close_to_tray_off());
}

#[test]
fn shell_20_no_watcher_means_no_host_and_no_registration() {
    let bus = need_bus!();
    run_inner(&bus, "inner_tray_without_watcher");
}

#[test]
fn inner_tray_without_watcher() {
    if !am_inner("inner_tray_without_watcher") {
        return;
    }
    assert_eq!(probe_tray_host(), TrayHost::Absent);
    let mut t = pa_platform::tray::LinuxTray::new().unwrap();
    assert!(
        !t.host_available(),
        "an absent host forces close-to-tray off"
    );
    assert!(!t.registered());
    // Everything is safe to call with no item.
    t.set_menu(standard_menu(0, VoiceState::default(), false));
    t.set_unread(3);
    assert!(t.events().is_empty());
}

// ---------------------------------------------------------------- SHELL-17/18/19: the tray item

#[test]
fn shell_18_tray_menu_equals_f11_and_a_click_reveals() {
    let bus = need_bus!();
    run_inner(&bus, "inner_tray_with_watcher");
}

#[derive(Debug, Clone, zbus::zvariant::Type, serde::Deserialize, Value, OwnedValue)]
struct Layout {
    id: i32,
    props: HashMap<String, OwnedValue>,
    kids: Vec<OwnedValue>,
}

fn str_prop(l: &Layout, k: &str) -> Option<String> {
    l.props
        .get(k)
        .and_then(|v| <String>::try_from(v.try_clone().ok()?).ok())
}
fn bool_prop(l: &Layout, k: &str) -> Option<bool> {
    l.props
        .get(k)
        .and_then(|v| bool::try_from(v.try_clone().ok()?).ok())
}
fn i32_prop(l: &Layout, k: &str) -> Option<i32> {
    l.props
        .get(k)
        .and_then(|v| i32::try_from(v.try_clone().ok()?).ok())
}

/// The recorded form of a dbusmenu node, comparable with `standard_menu`'s.
fn menu_json(l: &Layout) -> serde_json::Value {
    if str_prop(l, "type").as_deref() == Some("separator") {
        return serde_json::json!({"type": "separator"});
    }
    let label = str_prop(l, "label").unwrap_or_default();
    let enabled = bool_prop(l, "enabled").unwrap_or(true);
    if str_prop(l, "toggle-type").as_deref() == Some("checkmark") {
        serde_json::json!({"label": label, "enabled": enabled, "type": "checkbox", "checked": i32_prop(l, "toggle-state") == Some(1)})
    } else {
        serde_json::json!({"label": label, "enabled": enabled})
    }
}

async fn get_layout(c: &zbus::Connection, dest: &str, menu_path: &str) -> Vec<Layout> {
    let msg = c
        .call_method(
            Some(dest),
            menu_path,
            Some("com.canonical.dbusmenu"),
            "GetLayout",
            &(0i32, -1i32, Vec::<&str>::new()),
        )
        .await
        .unwrap();
    let (_rev, root): (u32, Layout) = msg.body().deserialize().unwrap();
    root.kids
        .into_iter()
        .map(|k| Layout::try_from(k).unwrap())
        .collect()
}

#[test]
fn inner_tray_with_watcher() {
    if !am_inner("inner_tray_with_watcher") {
        return;
    }
    let r = rt();
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let (_wc, seen) = r.block_on(serve_watcher(&addr, true));
    assert_eq!(probe_tray_host(), TrayHost::Present);
    let mut t = pa_platform::tray::LinuxTray::new().unwrap();
    assert!(t.host_available());
    assert!(t.registered(), "the item registered with the watcher");

    let voice = VoiceState {
        connected: true,
        mic_on: false,
        deafened: true,
    };
    let want = standard_menu(2, voice, true);
    t.set_menu(want.clone());
    t.set_unread(2);

    let (service, sender) =
        wait_for(|| seen.0.lock().unwrap().first().cloned()).expect("item registered");
    let dest = if service.starts_with("org.") || service.starts_with(':') {
        service
    } else {
        sender
    };
    let client = r.block_on(async {
        zbus::connection::Builder::address(addr.as_str())
            .unwrap()
            .build()
            .await
            .unwrap()
    });

    // The menu, as a host reads it over dbusmenu, equals F-11.
    let menu_path = r.block_on(async {
        let m = client
            .call_method(
                Some(dest.as_str()),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", "Menu"),
            )
            .await
            .unwrap();
        let v: OwnedValue = m.body().deserialize().unwrap();
        OwnedObjectPath::try_from(v).unwrap().to_string()
    });
    let kids = wait_for(|| {
        let k = r.block_on(get_layout(&client, &dest, &menu_path));
        (k.len() == want.len()).then_some(k)
    })
    .expect("menu arrived");
    let got: serde_json::Value = kids.iter().map(menu_json).collect();
    let expect: serde_json::Value = want
        .iter()
        .map(|i| match i {
            TrayItem::Separator => serde_json::json!({"type": "separator"}),
            TrayItem::Action { label, enabled, .. } => serde_json::json!({"label": label, "enabled": enabled}),
            TrayItem::Check { label, checked, .. } => serde_json::json!({"label": label, "enabled": true, "type": "checkbox", "checked": checked}),
        })
        .collect();
    assert_eq!(got, expect);

    // Tooltip and icon follow the unread count (SHELL-21).
    let tip = r.block_on(async {
        let m = client
            .call_method(
                Some(dest.as_str()),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", "ToolTip"),
            )
            .await
            .unwrap();
        let v: OwnedValue = m.body().deserialize().unwrap();
        let (_icon, _pix, title, _desc): (String, Vec<(i32, i32, Vec<u8>)>, String, String) =
            v.try_into().unwrap();
        title
    });
    assert_eq!(tip, "Pixel Agents \u{2014} 2 new messages");
    let pix = r.block_on(async {
        let m = client
            .call_method(
                Some(dest.as_str()),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", "IconPixmap"),
            )
            .await
            .unwrap();
        let v: OwnedValue = m.body().deserialize().unwrap();
        let p: Vec<(i32, i32, Vec<u8>)> = v.try_into().unwrap();
        p
    });
    assert_eq!(pix.len(), 2);
    assert_eq!((pix[0].0, pix[0].1, pix[0].2.len()), (32, 32, 32 * 32 * 4));

    // A click on the icon reveals (SHELL-19).
    r.block_on(async {
        client
            .call_method(
                Some(dest.as_str()),
                "/StatusNotifierItem",
                Some("org.kde.StatusNotifierItem"),
                "Activate",
                &(0i32, 0i32),
            )
            .await
            .unwrap()
    });
    let ev = wait_for(|| Some(t.events()).filter(|e| !e.is_empty())).expect("click event");
    assert_eq!(ev, [TrayEvent::IconClicked]);

    // A menu click reports its id and flips nothing.
    let show_id = {
        let labelled: Vec<(i32, String)> = kids
            .iter()
            .map(|k| (k.id, str_prop(k, "label").unwrap_or_default()))
            .collect();
        labelled
            .iter()
            .find(|(_, l)| l == "Show Pixel Agents")
            .unwrap()
            .0
    };
    r.block_on(async {
        client
            .call_method(
                Some(dest.as_str()),
                menu_path.as_str(),
                Some("com.canonical.dbusmenu"),
                "Event",
                &(show_id, "clicked", Value::from(0i32), 0u32),
            )
            .await
            .unwrap()
    });
    let ev = wait_for(|| Some(t.events()).filter(|e| !e.is_empty())).expect("menu event");
    assert_eq!(ev, [TrayEvent::Activated(ids::SHOW.to_owned())]);
    let mute_id = kids
        .iter()
        .find(|k| str_prop(k, "label").as_deref() == Some("Mute microphone"))
        .unwrap()
        .id;
    r.block_on(async {
        client
            .call_method(
                Some(dest.as_str()),
                menu_path.as_str(),
                Some("com.canonical.dbusmenu"),
                "Event",
                &(mute_id, "clicked", Value::from(0i32), 0u32),
            )
            .await
            .unwrap()
    });
    let ev = wait_for(|| Some(t.events()).filter(|e| !e.is_empty())).expect("check event");
    assert_eq!(ev, [TrayEvent::Activated(ids::MUTE.to_owned())]);
    let again = r.block_on(get_layout(&client, &dest, &menu_path));
    let after: serde_json::Value = again.iter().map(menu_json).collect();
    assert_eq!(after, expect, "the item did not tick itself");

    // The owner rebuilds with the new state and the host sees it.
    let voice2 = VoiceState {
        connected: true,
        mic_on: true,
        deafened: true,
    };
    let want2 = standard_menu(0, voice2, false);
    t.set_menu(want2.clone());
    let kids2 = wait_for(|| {
        let k = r.block_on(get_layout(&client, &dest, &menu_path));
        (k.len() == want2.len()
            && bool_prop(&k[0], "enabled") == Some(false)
            && str_prop(&k[0], "label").as_deref() == Some("No new messages"))
        .then_some(k)
    });
    assert!(kids2.is_some(), "the rebuilt menu arrived");
}

// ---------------------------------------------------------------- SHELL-23/24: notifications

#[derive(Default, Debug, Clone)]
struct Notified {
    app_name: String,
    replaces_id: u32,
    summary: String,
    body: String,
    actions: Vec<String>,
    suppress_sound: Option<bool>,
}

struct FakeNotifications {
    log: Arc<Mutex<Vec<Notified>>>,
    next: Mutex<u32>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeNotifications {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        _icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        _timeout: i32,
    ) -> u32 {
        let suppress = hints
            .get("suppress-sound")
            .and_then(|v| bool::try_from(v.try_clone().ok()?).ok());
        self.log.lock().unwrap().push(Notified {
            app_name: app_name.into(),
            replaces_id,
            summary: summary.into(),
            body: body.into(),
            actions,
            suppress_sound: suppress,
        });
        if replaces_id != 0 {
            return replaces_id;
        }
        let mut n = self.next.lock().unwrap();
        *n += 1;
        *n + 40
    }
    fn get_capabilities(&self) -> Vec<String> {
        vec!["actions".into(), "body".into()]
    }
    fn get_server_information(&self) -> (String, String, String, String) {
        ("pa-fake".into(), "pa".into(), "1".into(), "1.2".into())
    }
    fn close_notification(&self, _id: u32) {}
}

#[test]
fn shell_23_notifications_are_clamped_replaced_and_clicks_routed() {
    let bus = need_bus!();
    run_inner(&bus, "inner_notifications");
}

#[test]
fn inner_notifications() {
    if !am_inner("inner_notifications") {
        return;
    }
    let r = rt();
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let conn = r.block_on(async {
        zbus::connection::Builder::address(addr.as_str())
            .unwrap()
            .name("org.freedesktop.Notifications")
            .unwrap()
            .serve_at(
                "/org/freedesktop/Notifications",
                FakeNotifications {
                    log: log.clone(),
                    next: Mutex::new(0),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap()
    });
    let n = pa_platform::DesktopNotifier::new();

    // SHELL-23: caps at 120/500 UTF-16 units, both empty means nothing is shown.
    n.notify(
        &"T".repeat(200),
        &format!("{}\nsecond line", "B".repeat(600)),
        None,
    )
    .unwrap();
    n.notify("", "", None).unwrap();
    let first = wait_for(|| log.lock().unwrap().first().cloned()).expect("shown");
    assert_eq!(first.app_name, "Pixel Agents");
    assert_eq!(first.summary.chars().count(), 120);
    assert_eq!(first.body.chars().count(), 500);
    assert_eq!(
        first.actions,
        ["default", "default"],
        "the click route is the default action"
    );
    assert_eq!(
        first.suppress_sound,
        Some(false),
        "silent is false today: the platform sound plays"
    );
    assert_eq!(
        log.lock().unwrap().len(),
        1,
        "an empty notification is not shown"
    );

    // Newlines pass through; silent suppresses the sound; the same tag replaces the shown one.
    n.notify_ext(
        "Mumble \u{b7} Lobby",
        "Ann joined\nBob left",
        Some("voice"),
        true,
    )
    .unwrap();
    let second = wait_for(|| log.lock().unwrap().get(1).cloned()).unwrap();
    assert_eq!(second.body, "Ann joined\nBob left");
    assert_eq!(second.suppress_sound, Some(true));
    assert_eq!(second.replaces_id, 0);
    n.notify_ext("Mumble", "Cy joined", Some("voice"), false)
        .unwrap();
    let third = wait_for(|| log.lock().unwrap().get(2).cloned()).unwrap();
    assert_eq!(
        third.replaces_id,
        41 + 1,
        "replaced the notification the tag was given"
    );

    // SHELL-24: a click on the notification is reported once.
    assert!(!n.take_clicked());
    // The waiter threads open their own bus connections and register their match rules
    // asynchronously, so a signal emitted at once can precede them. A real notification daemon
    // emits a click at human speed; the fake re-emits until it lands.
    let clicked = wait_for(|| {
        r.block_on(async {
            conn.emit_signal(
                None::<&str>,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "ActionInvoked",
                &(42u32, "default"),
            )
            .await
            .unwrap()
        });
        std::thread::sleep(std::time::Duration::from_millis(25));
        n.take_clicked().then_some(())
    });
    assert!(clicked.is_some(), "click reached the notifier");
    // Both waiters of the replaced id hear the same signal; drain the second report, then the
    // flag must stay consumed.
    std::thread::sleep(std::time::Duration::from_millis(150));
    n.take_clicked();
    assert!(!n.take_clicked(), "consumed");
}

// ---------------------------------------------------------------- Badge (launcher entry)

#[test]
fn shell_21_launcher_badge_signal() {
    let bus = need_bus!();
    run_inner(&bus, "inner_badge");
}

#[test]
fn inner_badge() {
    if !am_inner("inner_badge") {
        return;
    }
    use futures_util::StreamExt;
    use pa_platform::Badge;
    let r = rt();
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<(String, i64, bool)>();
    let listener = r.block_on(async {
        let c = zbus::connection::Builder::address(addr.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("com.canonical.Unity.LauncherEntry")
            .unwrap()
            .build();
        let mut stream = zbus::MessageStream::for_match_rule(rule, &c, None)
            .await
            .unwrap();
        tokio::spawn(async move {
            while let Some(Ok(m)) = stream.next().await {
                if let Ok((uri, props)) = m
                    .body()
                    .deserialize::<(String, HashMap<String, OwnedValue>)>()
                {
                    let count = props
                        .get("count")
                        .and_then(|v| i64::try_from(v.try_clone().ok()?).ok())
                        .unwrap_or(-1);
                    let vis = props
                        .get("count-visible")
                        .and_then(|v| bool::try_from(v.try_clone().ok()?).ok())
                        .unwrap_or(false);
                    let _ = tx.send((uri, count, vis));
                }
            }
        });
        c
    });
    let mut b = pa_platform::DesktopBadge::new();
    b.set_count(3);
    let got = rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("signal");
    assert_eq!(
        got,
        (
            "application://org.pixelagents.native.desktop".to_owned(),
            3,
            true
        )
    );
    b.set_count(0);
    let got = rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("signal");
    assert_eq!((got.1, got.2), (0, false));
    drop(listener);
}

// ---------------------------------------------------------------- Secret Service (Electron keyring password)

struct FakeSecretService {
    /// application attribute -> (unlocked, item path)
    items: HashMap<String, (bool, String)>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl FakeSecretService {
    fn open_session(
        &self,
        algorithm: &str,
        _input: Value<'_>,
    ) -> zbus::fdo::Result<(OwnedValue, OwnedObjectPath)> {
        if algorithm != "plain" {
            return Err(zbus::fdo::Error::NotSupported("plain only".into()));
        }
        Ok((
            Value::from("").try_into().unwrap(),
            ObjectPath::try_from("/org/freedesktop/secrets/session/s1")
                .unwrap()
                .into(),
        ))
    }
    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let mut unlocked = Vec::new();
        let mut locked = Vec::new();
        if let Some((open, path)) = attributes
            .get("application")
            .and_then(|a| self.items.get(a))
        {
            let p: OwnedObjectPath = ObjectPath::try_from(path.as_str()).unwrap().into();
            if *open {
                unlocked.push(p)
            } else {
                locked.push(p)
            }
        }
        (unlocked, locked)
    }
}

struct FakeItem(Vec<u8>);

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl FakeItem {
    fn get_secret(&self, session: OwnedObjectPath) -> (OwnedObjectPath, Vec<u8>, Vec<u8>, String) {
        (session, Vec::new(), self.0.clone(), "text/plain".into())
    }
}

#[test]
fn shell_13_electron_keyring_password_comes_from_the_secret_service() {
    let bus = need_bus!();
    run_inner(&bus, "inner_secret_service");
}

#[test]
fn inner_secret_service() {
    if !am_inner("inner_secret_service") {
        return;
    }
    use base64::Engine;
    use pa_platform::import::{ElectronProfile, SystemKeys, secret_service_password};
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/platform");
    let vectors: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixtures.join("os-crypt.json")).unwrap()).unwrap();
    let v11 = vectors["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["prefix"] == "v11" && v["plain"] == "a")
        .unwrap()
        .clone();
    let blob = base64::engine::general_purpose::STANDARD
        .decode(v11["blob"].as_str().unwrap())
        .unwrap();
    let password = v11["password"].as_str().unwrap().as_bytes().to_vec();

    let r = rt();
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let items = HashMap::from([
        (
            "Pixel Agents".to_owned(),
            (true, "/org/freedesktop/secrets/item/1".to_owned()),
        ),
        (
            "pixel-agents".to_owned(),
            (false, "/org/freedesktop/secrets/item/2".to_owned()),
        ),
    ]);
    let _svc = r.block_on(async {
        zbus::connection::Builder::address(addr.as_str())
            .unwrap()
            .name("org.freedesktop.secrets")
            .unwrap()
            .serve_at("/org/freedesktop/secrets", FakeSecretService { items })
            .unwrap()
            .serve_at(
                "/org/freedesktop/secrets/item/1",
                FakeItem(password.clone()),
            )
            .unwrap()
            .serve_at(
                "/org/freedesktop/secrets/item/2",
                FakeItem(b"locked-never-read".to_vec()),
            )
            .unwrap()
            .build()
            .await
            .unwrap()
    });
    let c = zbus::blocking::Connection::session().unwrap();
    assert_eq!(
        secret_service_password(&c, &["Pixel Agents"]).as_deref(),
        Some(password.as_slice())
    );
    assert_eq!(secret_service_password(&c, &["nobody"]), None);
    assert_eq!(
        secret_service_password(&c, &["pixel-agents"]),
        None,
        "a locked item is skipped, never prompted for"
    );

    // End to end: a v11 token in an Electron-shaped directory, key from the (fake) keyring.
    let dir = std::env::temp_dir().join(format!("pa-platform-v11-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pixel-token.bin"), &blob).unwrap();
    let report = ElectronProfile::read_with(&dir, &SystemKeys);
    assert_eq!(report.token.as_deref(), Some("a"));
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------- Secret store with no bus

#[test]
fn shell_14_secret_store_without_a_bus_is_unavailable_and_refuses_to_store() {
    // A bus address nobody listens on: the case "no keyring service is running".
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args([
            "--exact",
            "inner_no_keyring",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/pa-platform-bus",
        )
        .env(common::INNER_ENV, "inner_no_keyring")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
fn inner_no_keyring() {
    if !am_inner("inner_no_keyring") {
        return;
    }
    use pa_platform::SecretStore;
    use pa_platform::secrets::token;
    let s = pa_platform::KeyringSecretStore::with_service("org.pixelagents.native.test");
    assert!(!s.available());
    assert!(s.get("bearer-token").is_err());
    assert!(
        token::write(&s, "tok").is_err(),
        "no keyring: the sign-in cannot complete (HTTP-12)"
    );
    assert_eq!(token::read(&s), None, "unreadable means absent (SHELL-13)");
    assert!(!pa_platform::Platform::native().secrets.available());
}

// ---------------------------------------------------------------- Secret store called from a runtime
//
// The Linux keyring backend blocks on a runtime of its own for every D-Bus call, and tokio panics
// when that happens on a thread that already drives one. The first windowed start died there: a
// secret read on the I/O runtime panicked while the backend held its process-wide mutex, the mutex
// was poisoned, and every later secret call on every thread (the main one included) panicked too.
// `KeyringSecretStore` therefore runs each call on a thread of its own, and these two tests are
// what holds it to that. Without it the first one panics at its first line inside the runtime.

/// Every `SecretStore` call from a multi-thread worker, from a spawned task, from a current-thread
/// runtime, and once more from no runtime at all (which is where a poisoned backend would show).
fn drive_from_runtimes(check: impl Fn(&pa_platform::KeyringSecretStore) + Send + Sync + 'static) {
    let s = pa_platform::KeyringSecretStore::with_service("org.pixelagents.native.test");
    let check = Arc::new(check);
    let multi = rt();
    multi.block_on(async { check(&s) });
    let (s2, c2) = (s.clone(), Arc::clone(&check));
    multi
        .block_on(async { tokio::spawn(async move { c2(&s2) }).await })
        .expect("the secret call panicked on a runtime worker");
    drop(multi);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async { check(&s) });
    check(&s);
}

#[test]
fn shell_13_secret_store_without_a_bus_is_callable_from_inside_a_runtime() {
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args([
            "--exact",
            "inner_no_keyring_from_a_runtime",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/pa-platform-bus",
        )
        .env(common::INNER_ENV, "inner_no_keyring_from_a_runtime")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
fn inner_no_keyring_from_a_runtime() {
    if !am_inner("inner_no_keyring_from_a_runtime") {
        return;
    }
    use pa_platform::SecretStore;
    drive_from_runtimes(|s| {
        assert!(!s.available());
        assert!(s.get("bearer-token").is_err());
        assert!(s.set("bearer-token", "tok").is_err());
    });
}

/// A real `gnome-keyring-daemon` on the private bus, with a home, a runtime directory and a control
/// directory of its own, unlocked with a throwaway password. It can neither find nor replace the
/// daemon of the session this test runs in, and it has no display to put a prompt on.
struct RealKeyring {
    child: std::process::Child,
    dir: std::path::PathBuf,
}

impl RealKeyring {
    /// `None` (test skipped, loudly) when the daemon is not installed.
    fn start(bus: &Bus) -> Option<RealKeyring> {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("pa-platform-keyring-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["home", "run", "data", "control"] {
            std::fs::create_dir_all(dir.join(d)).ok()?;
        }
        {
            use std::os::unix::fs::PermissionsExt;
            // XDG_RUNTIME_DIR must be private to its owner, or the daemon refuses it.
            std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700))
                .ok()?;
        }
        let mut child = std::process::Command::new("gnome-keyring-daemon")
            .args(["--foreground", "--unlock", "--components=secrets"])
            .arg("--control-directory")
            .arg(dir.join("control"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", dir.join("home"))
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        // The unlock password, then end of input.
        child.stdin.take()?.write_all(b"pa-platform-test").ok()?;
        Some(RealKeyring { child, dir })
    }
}

impl Drop for RealKeyring {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn shell_13_a_secret_round_trips_from_inside_a_runtime_against_a_real_keyring() {
    let bus = need_bus!();
    let Some(_keyring) = RealKeyring::start(&bus) else {
        eprintln!("SKIPPED: no gnome-keyring-daemon on this machine");
        return;
    };
    run_inner(&bus, "inner_keyring_round_trip_from_a_runtime");
}

#[test]
fn inner_keyring_round_trip_from_a_runtime() {
    if !am_inner("inner_keyring_round_trip_from_a_runtime") {
        return;
    }
    use pa_platform::SecretStore;
    // The daemon claims its bus name a moment after it starts.
    let probe = pa_platform::KeyringSecretStore::with_service("org.pixelagents.native.test");
    assert!(
        (0..5).any(|_| wait_for(|| probe.available().then_some(())).is_some()),
        "the private keyring never came up"
    );
    drive_from_runtimes(|s| {
        assert!(s.available());
        s.delete("round-trip").unwrap();
        assert_eq!(s.get("round-trip").unwrap(), None);
        s.set("round-trip", "s3cret").unwrap();
        assert_eq!(s.get("round-trip").unwrap().as_deref(), Some("s3cret"));
        s.delete("round-trip").unwrap();
        assert_eq!(s.get("round-trip").unwrap(), None);
    });
}

// The same hazard for notifications: notify-rust's blocking `show()` blocks on zbus's own tokio
// runtime, and the Matrix session raises its notifications from tasks on the I/O runtime.

#[test]
fn shell_23_a_notification_can_be_raised_from_inside_a_runtime() {
    let bus = need_bus!();
    run_inner(&bus, "inner_notification_from_a_runtime");
}

#[test]
fn inner_notification_from_a_runtime() {
    if !am_inner("inner_notification_from_a_runtime") {
        return;
    }
    let r = rt();
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let _conn = r.block_on(async {
        zbus::connection::Builder::address(addr.as_str())
            .unwrap()
            .name("org.freedesktop.Notifications")
            .unwrap()
            .serve_at(
                "/org/freedesktop/Notifications",
                FakeNotifications {
                    log: log.clone(),
                    next: Mutex::new(0),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap()
    });
    let n = Arc::new(pa_platform::DesktopNotifier::new());
    r.block_on(async { n.notify("from block_on", "body", None) })
        .unwrap();
    let n2 = Arc::clone(&n);
    r.block_on(async { tokio::spawn(async move { n2.notify("from a task", "body", None) }).await })
        .expect("the notification panicked on a runtime worker")
        .unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async { n.notify("from a current-thread runtime", "body", None) })
        .unwrap();
    let shown = wait_for(|| {
        let l = log.lock().unwrap();
        (l.len() == 3).then(|| l.iter().map(|e| e.summary.clone()).collect::<Vec<_>>())
    })
    .expect("three notifications reached the server");
    assert_eq!(
        shown,
        [
            "from block_on",
            "from a task",
            "from a current-thread runtime"
        ]
    );
}
