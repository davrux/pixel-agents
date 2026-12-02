//! The updater against a mock NATIVE feed: a socket that speaks the GitHub release API. The same
//! `self_update` code the real feed runs answers it; nothing here talks to github.com, and the
//! Electron feed is never named.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::*;

struct Mock {
    base: String,
    paths: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.base.trim_start_matches("http://"));
    }
}

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A feed with the Electron-style `latest` release, a newer and an older native release.
fn mock(asset: &'static [u8], digest_ok: bool, versions: &[&str]) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let paths = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (p2, s2, b2) = (paths.clone(), stop.clone(), base.clone());
    let digest = if digest_ok {
        sha256_hex(asset)
    } else {
        "0".repeat(64)
    };
    let versions: Vec<String> = versions.iter().map(|v| (*v).to_owned()).collect();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if s2.load(Ordering::SeqCst) {
                return;
            }
            let Ok(mut c) = conn else { continue };
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = req.split_whitespace().nth(1).unwrap_or("").to_owned();
            p2.lock().unwrap().push(path.clone());
            let (status, ctype, body): (&str, &str, Vec<u8>) = if path.starts_with("/asset/") {
                ("200 OK", "application/octet-stream", asset.to_vec())
            } else if path.contains("/releases") && !path.contains("/releases/latest") {
                let mut items = vec![format!(
                    r#"{{"tag_name":"latest","name":"the Electron release","created_at":"2026-01-01T00:00:00Z","assets":[{{"name":"pixel-agents-9.9.9-x86_64.AppImage","url":"{b2}/asset/electron"}}]}}"#
                )];
                for v in &versions {
                    items.push(format!(
                        r#"{{"tag_name":"native-{v}","name":"native {v}","created_at":"2026-11-0{}T00:00:00Z","assets":[{{"name":"pixel-agents-native-{v}-x86_64.AppImage","url":"{b2}/asset/{v}","digest":"sha256:{digest}","size":{}}}]}}"#,
                        1 + items.len(),
                        asset.len()
                    ));
                }
                (
                    "200 OK",
                    "application/json",
                    format!("[{}]", items.join(",")).into_bytes(),
                )
            } else {
                ("404 Not Found", "text/plain", b"nope".to_vec())
            };
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = c.write_all(head.as_bytes());
            let _ = c.write_all(&body);
        }
    });
    Mock { base, paths, stop }
}

fn feed(m: &Mock) -> Arc<dyn Feed> {
    Arc::new(GithubFeed {
        api_base: Some(m.base.clone()),
        owner: "o".into(),
        repo: "r".into(),
        asset_suffix: "x86_64.AppImage".into(),
    })
}

fn appimage_env(dir: &Path) -> Environment {
    let f = dir.join("pixel-agents-native-0.1.0-x86_64.AppImage");
    std::fs::write(&f, b"old build").unwrap();
    Environment {
        development: false,
        os: HostOs::Linux,
        appimage: Some(f),
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pa-app-upd-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

type Events = Arc<Mutex<Vec<UpdateEvent>>>;

fn updater(env: Environment, f: Option<Arc<dyn Feed>>, version: &str) -> (Updater, Events) {
    let ev: Events = Arc::default();
    let e2 = ev.clone();
    (
        Updater::new(
            env,
            f,
            version,
            Arc::new(move |e| e2.lock().unwrap().push(e)),
        ),
        ev,
    )
}

#[test]
fn shell_26_the_support_matrix_in_the_documented_order() {
    let linux_ai = Environment {
        development: false,
        os: HostOs::Linux,
        appimage: Some("/x.AppImage".into()),
    };
    assert_eq!(unsupported_reason(&linux_ai), None);
    let dev = Environment {
        development: true,
        ..linux_ai.clone()
    };
    assert_eq!(
        unsupported_reason(&dev).as_deref(),
        Some("development start (not packaged)")
    );
    // Development wins over every later reason.
    let dev_mac = Environment {
        development: true,
        os: HostOs::MacOs,
        appimage: None,
    };
    assert_eq!(
        unsupported_reason(&dev_mac).as_deref(),
        Some("development start (not packaged)")
    );
    let mac = Environment {
        development: false,
        os: HostOs::MacOs,
        appimage: None,
    };
    assert_eq!(
        unsupported_reason(&mac).as_deref(),
        Some("macOS refuses updates without a real signature")
    );
    let plain = Environment {
        development: false,
        os: HostOs::Linux,
        appimage: None,
    };
    assert_eq!(
        unsupported_reason(&plain).as_deref(),
        Some("not running as an AppImage")
    );
    let win = Environment {
        development: false,
        os: HostOs::Windows,
        appimage: None,
    };
    assert_eq!(
        unsupported_reason(&win).as_deref(),
        Some("self-update is not available on Windows yet"),
        "packaged Windows has no AppImage to replace, so it must not answer 'available'"
    );
}

#[test]
fn shell_26_the_feed_is_the_native_one_and_never_asks_for_latest() {
    let m = mock(b"new build", true, &["0.2.0", "0.1.5"]);
    let d = tmp("feed");
    let (u, _) = updater(appimage_env(&d), Some(feed(&m)), "0.1.0");
    // Constructing nothing contacts the feed (SHELL-32).
    assert!(m.paths.lock().unwrap().is_empty());
    let c = u.check();
    assert_eq!(
        c,
        CheckStatus::Available {
            version: "0.2.0".into()
        }
    );
    let paths = m.paths.lock().unwrap().clone();
    assert!(!paths.is_empty());
    assert!(
        paths
            .iter()
            .all(|p| p.starts_with("/repos/o/r/releases") && !p.contains("/latest")),
        "only the listing is read, never /releases/latest: {paths:?}"
    );
    // The Electron release (`latest`, 9.9.9) was skipped by the tag prefix, not chosen as newest.
    assert!(!matches!(c, CheckStatus::Available { ref version } if version == "9.9.9"));
}

#[test]
fn shell_27_check_shapes_and_the_german_string() {
    let m = mock(b"x", true, &["0.2.0"]);
    let d = tmp("check");
    let env = appimage_env(&d);
    let (u, _) = updater(env.clone(), Some(feed(&m)), "0.2.0");
    assert_eq!(
        u.check(),
        CheckStatus::None {
            version: "0.2.0".into()
        },
        "equal is up to date"
    );
    let (u, _) = updater(env.clone(), Some(feed(&m)), "0.3.0");
    assert_eq!(
        u.check(),
        CheckStatus::None {
            version: "0.2.0".into()
        },
        "ahead of the feed is none too"
    );
    let (u, _) = updater(
        Environment {
            appimage: None,
            ..env.clone()
        },
        Some(feed(&m)),
        "0.1.0",
    );
    assert_eq!(
        u.check(),
        CheckStatus::Unsupported {
            reason: "not running as an AppImage".into()
        }
    );
    let (u, _) = updater(env.clone(), None, "0.1.0");
    assert_eq!(
        u.check(),
        CheckStatus::Error {
            error: "Updater ist in dieser Umgebung inaktiv".into()
        }
    );
    // An unreachable feed is a value, never a panic or a throw.
    let dead = Arc::new(GithubFeed {
        api_base: Some("http://127.0.0.1:1".into()),
        owner: "o".into(),
        repo: "r".into(),
        asset_suffix: "x86_64.AppImage".into(),
    });
    let (u, ev) = updater(env, Some(dead), "0.1.0");
    assert!(matches!(u.check(), CheckStatus::Error { .. }));
    assert!(
        matches!(ev.lock().unwrap().last(), Some(UpdateEvent::Error { .. })),
        "U4: the error is also pushed"
    );
}

/// A downloaded-and-checked updater for the next three tests.
fn downloaded(tag: &str, body: &'static [u8]) -> (Mock, PathBuf, Updater, Events) {
    let m = mock(body, true, &["0.2.0"]);
    let d = tmp(tag);
    let env = appimage_env(&d);
    let (u, ev) = updater(env, Some(feed(&m)), "0.1.0");
    assert!(matches!(u.check(), CheckStatus::Available { .. }));
    (m, d, u, ev)
}

#[test]
fn shell_28_download_needs_a_check_first() {
    let m = mock(b"x", true, &["0.2.0"]);
    let d = tmp("dl28");
    let (u, _) = updater(appimage_env(&d), Some(feed(&m)), "0.1.0");
    // U3: no check first. The answer is a value, never a throw.
    assert_eq!(
        u.download(),
        DownloadResult {
            ok: false,
            error: Some("Please check update first".into())
        }
    );
    assert!(
        m.paths.lock().unwrap().is_empty(),
        "and nothing was fetched"
    );
    assert!(matches!(u.check(), CheckStatus::Available { .. }));
    assert_eq!(
        u.download(),
        DownloadResult {
            ok: true,
            error: None
        }
    );
    assert!(u.has_downloaded());
}

#[test]
fn shell_30_progress_then_downloaded_are_pushed_to_every_subscriber() {
    let (_m, d, u, ev) = downloaded("dl30", b"the new native build, long enough to be a file");
    let target = appimage_env(&d).appimage.unwrap();
    assert_eq!(
        u.download(),
        DownloadResult {
            ok: true,
            error: None
        }
    );
    let events = ev.lock().unwrap().clone();
    assert!(events.iter().any(
        |e| matches!(e, UpdateEvent::Progress { percent, .. } if (0.0..=100.0).contains(percent))
    ));
    assert_eq!(
        events.last(),
        Some(&UpdateEvent::Downloaded {
            version: "0.2.0".into()
        })
    );
    assert_eq!(
        std::fs::read(&target).unwrap(),
        b"old build",
        "nothing is replaced before install"
    );
}

#[test]
fn shell_29_install_replaces_the_appimage_and_names_the_file_to_start() {
    let (_m, d, u, _) = downloaded("dl29", b"the new native build, long enough to be a file");
    let target = appimage_env(&d).appimage.unwrap();
    // install() with nothing downloaded errors, as quitAndInstall does (U6).
    assert!(u.install().is_err());
    assert!(u.download().ok);
    let started = u.install().unwrap();
    assert_eq!(started, target);
    assert_eq!(
        std::fs::read(&target).unwrap(),
        b"the new native build, long enough to be a file"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o111,
            0o111,
            "executable"
        );
    }
    assert!(!u.has_downloaded());
    assert_eq!(
        std::fs::read_dir(&d).unwrap().count(),
        1,
        "no staging file is left behind"
    );
}

#[test]
fn shell_50_the_artifact_names_are_the_native_feeds_and_not_electrons() {
    // The package script builds exactly the name the updater selects, so a published package is
    // one the installed app will find; and it cannot be mistaken for Electron's
    // `pixel-agents-<version>-x86_64.AppImage` in one release.
    let script = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/package-appimage.sh"),
    )
    .unwrap();
    assert!(
        script.contains(&format!("{ASSET_PREFIX}$version-x86_64.AppImage")),
        "AppImage name"
    );
    assert!(ASSET_PREFIX.starts_with("pixel-agents-native-"));
    assert!(!"pixel-agents-0.1.0-x86_64.AppImage".starts_with(ASSET_PREFIX));
    let mac = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/package-macos.sh"),
    )
    .unwrap();
    assert!(
        mac.contains("pixel-agents-native-$version-$arch.dmg"),
        "dmg name"
    );
    assert!(
        mac.contains("codesign --force --deep -s -"),
        "ad-hoc signed"
    );
    // The usage descriptions the OS needs in order to ask at all are the shell's own strings.
    for (key, text) in pa_shell::MACOS_USAGE_DESCRIPTIONS {
        assert!(
            mac.contains(key) && mac.contains(text),
            "{key} in Info.plist"
        );
    }
    assert!(
        script.contains("org.pixelagents.native.desktop"),
        "the desktop file is named for the app id"
    );
    assert!(TAG_PREFIX.starts_with("native-"));
}

#[test]
fn shell_28_a_checksum_mismatch_fails_and_leaves_nothing() {
    let m = mock(b"tampered", false, &["0.2.0"]);
    let d = tmp("sum");
    let (u, _) = updater(appimage_env(&d), Some(feed(&m)), "0.1.0");
    u.check();
    let r = u.download();
    assert!(
        !r.ok && r.error.as_deref().unwrap().contains("checksum"),
        "{r:?}"
    );
    assert_eq!(
        std::fs::read_dir(&d).unwrap().count(),
        1,
        "the staged file was removed"
    );
    assert!(!u.has_downloaded());
}

#[test]
fn shell_32_nothing_checks_by_itself_and_quit_installs_only_what_is_already_downloaded() {
    let m = mock(b"new", true, &["0.2.0"]);
    let d = tmp("quit");
    let env = appimage_env(&d);
    let target = env.appimage.clone().unwrap();
    let (u, _) = updater(env, Some(feed(&m)), "0.1.0");
    assert_eq!(
        u.on_quit(),
        None,
        "a quit with nothing downloaded does nothing"
    );
    assert!(
        m.paths.lock().unwrap().is_empty(),
        "and never starts a check or a download"
    );
    u.check();
    u.download();
    let before = m.paths.lock().unwrap().len();
    assert_eq!(
        u.on_quit(),
        Some(target.clone()),
        "autoInstallOnAppQuit for a downloaded update"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert_eq!(
        m.paths.lock().unwrap().len(),
        before,
        "installing on quit contacts nobody"
    );
}

#[test]
fn shell_31_the_tray_flow_follows_the_documented_boxes() {
    let show = |a: &[TrayAction]| match a {
        [TrayAction::Show(b)] => b.clone(),
        other => panic!("{other:?}"),
    };
    // unsupported
    let mut f = TrayFlow::new("0.1.0");
    assert_eq!(f.start(), vec![TrayAction::Check]);
    assert!(f.start().is_empty(), "re-entry guard");
    let b = show(&f.on_check(CheckStatus::Unsupported {
        reason: "not running as an AppImage".into(),
    }));
    assert_eq!(
        (b.kind, b.message.as_str(), b.detail.as_str()),
        (
            BoxKind::Info,
            "Self-update is not available here.",
            "not running as an AppImage"
        )
    );
    assert!(!f.in_flight(), "the guard clears");
    // error
    f.start();
    let b = show(&f.on_check(CheckStatus::Error {
        error: "boom".into(),
    }));
    assert_eq!(
        (b.kind, b.message.as_str(), b.detail.as_str()),
        (BoxKind::Warning, "Update check failed.", "boom")
    );
    // none
    f.start();
    let b = show(&f.on_check(CheckStatus::None {
        version: "0.1.0".into(),
    }));
    assert_eq!(b.message, "You are up to date.");
    assert_eq!(b.detail, "Installed: 0.1.0 \u{2014} published: 0.1.0");
    // available, declined
    f.start();
    let b = show(&f.on_check(CheckStatus::Available {
        version: "0.2.0".into(),
    }));
    assert_eq!(b.kind, BoxKind::Question);
    assert_eq!(b.message, "Update to 0.2.0?");
    assert_eq!(
        b.detail,
        "Installed: 0.1.0. The app downloads the update and restarts."
    );
    assert_eq!(b.buttons, ["Update and restart", "Later"]);
    assert_eq!((b.default_id, b.cancel_id), (0, 1));
    assert!(f.on_answer(1).is_empty());
    assert!(!f.in_flight());
    // available, accepted, download fails
    f.start();
    f.on_check(CheckStatus::Available {
        version: "0.2.0".into(),
    });
    assert_eq!(f.on_answer(0), vec![TrayAction::Download]);
    let b = show(&f.on_download(DownloadResult {
        ok: false,
        error: None,
    }));
    assert_eq!(
        (b.kind, b.message.as_str(), b.detail.as_str()),
        (BoxKind::Warning, "Update download failed.", "")
    );
    // available, accepted, download ok -> install
    f.start();
    f.on_check(CheckStatus::Available {
        version: "0.2.0".into(),
    });
    f.on_answer(0);
    assert_eq!(
        f.on_download(DownloadResult {
            ok: true,
            error: None
        }),
        vec![TrayAction::Install]
    );
    f.on_installed();
    assert!(!f.in_flight());
    // a thrown error clears the guard
    f.start();
    f.on_failure();
    assert!(!f.in_flight());
    // answers out of turn do nothing
    assert!(
        f.on_check(CheckStatus::None {
            version: "1".into()
        })
        .is_empty()
    );
    assert!(f.on_answer(0).is_empty());
}

#[test]
fn shell_57_the_three_consumers_hear_the_same_check_in_their_own_words() {
    use pa_ui_boot::UpdateEvent as G;
    use pa_ui_menus::UpdateEvent as S;
    let avail = CheckStatus::Available {
        version: "0.2.0".into(),
    };
    let none = CheckStatus::None {
        version: "0.1.0".into(),
    };
    let unsup = CheckStatus::Unsupported { reason: "r".into() };
    let err = CheckStatus::Error { error: "e".into() };
    // The automatic check records available/none and does NOT record unsupported/error.
    assert_eq!(gate_event(&avail, true), G::Quiet(Some(true)));
    assert_eq!(gate_event(&none, true), G::Quiet(Some(false)));
    assert_eq!(gate_event(&unsup, true), G::Quiet(None));
    assert_eq!(gate_event(&err, true), G::Quiet(None));
    // A click shows why.
    assert_eq!(gate_event(&avail, false), G::CheckAvailable);
    assert_eq!(
        gate_event(&none, false),
        G::CheckNone {
            offered: "0.1.0".into()
        }
    );
    assert_eq!(gate_event(&unsup, false), G::Unsupported("r".into()));
    assert_eq!(gate_event(&err, false), G::CheckError("e".into()));
    // The Settings panel.
    assert_eq!(settings_event(&avail), S::Available("0.2.0".into()));
    assert_eq!(settings_event(&none), S::UpToDate("0.1.0".into()));
    assert_eq!(settings_event(&unsup), S::Unsupported("r".into()));
    assert_eq!(settings_event(&err), S::Error("e".into()));
}

#[test]
fn version_ordering_is_semver_not_text() {
    use std::cmp::Ordering::*;
    assert_eq!(version_cmp("1.10.0", "1.9.0"), Greater);
    assert_eq!(version_cmp("0.2.0", "0.2.0"), Equal);
    assert_eq!(version_cmp("0.1.9", "0.2.0"), Less);
}

#[test]
fn shell_28_a_file_without_a_usable_checksum_is_refused_not_installed() {
    let d = tmp("nodigest");
    let f = d.join("file");
    std::fs::write(&f, b"new build").unwrap();
    let good = format!("sha256:{}", sha256_hex(b"new build"));
    assert!(verify_digest(&f, Some(&good)).is_ok());
    assert!(
        verify_digest(&f, None).is_err(),
        "no digest published: an unverified executable must not replace the running one"
    );
    assert!(
        verify_digest(&f, Some("md5:abcdef")).is_err(),
        "an algorithm this client cannot check is a refusal, not a pass"
    );
    assert!(verify_digest(&f, Some(&format!("sha256:{}", "0".repeat(64)))).is_err());
}
