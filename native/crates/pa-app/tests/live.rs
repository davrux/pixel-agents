//! The whole headless client against an isolated MOCK=8 server on port 2739 (this package's port):
//! the smoke contract, the picture against its independent reference, presence surviving a session
//! restart (WIRE-31), the hidden window (D10), and a still view that draws nothing.
//!
//! One test, because the server is one process and the phases share it. The server is started and
//! stopped by `native/scripts/test-server.sh`, which stops exactly the PID that owns the port.
//! `PA_SKIP_LIVE=1` skips it where there is no node; a missing GPU adapter FAILS loudly.
#![allow(missing_docs, clippy::print_stderr)]

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use pa_app::cli::SmokeArgs;
use pa_app::smoke::{self, connect};

const PORT: u16 = 2739;

fn native_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn script(args: &[&str]) -> String {
    let out = Command::new(native_dir().join("scripts/test-server.sh"))
        .args(args)
        .output()
        .expect("run test-server.sh");
    assert!(
        out.status.success(),
        "test-server.sh {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct Server;
impl Server {
    fn start(mock: &str) -> Server {
        script(&["start", &PORT.to_string(), mock]);
        Server
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new(native_dir().join("scripts/test-server.sh"))
            .args(["stop", &PORT.to_string()])
            .output();
    }
}

fn origin() -> String {
    format!("http://127.0.0.1:{PORT}")
}

fn token(user: &str) -> String {
    script(&["token", &PORT.to_string(), user])
}

fn args(png: &str, seconds: u64, size: (u32, u32)) -> SmokeArgs {
    SmokeArgs {
        server: origin(),
        zone: "uponu".into(),
        seconds,
        png: std::env::temp_dir().join(png),
        size,
    }
}

fn png_size(p: &std::path::Path) -> (u32, u32) {
    let dec = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(p).expect("a PNG was written"),
    ));
    let r = dec.read_info().expect("a valid PNG");
    (r.info().width, r.info().height)
}

#[test]
fn live_headless_client() {
    if std::env::var_os("PA_SKIP_LIVE").is_some() {
        return;
    }
    let _server = Server::start("8");

    // ---- smoke: join, load, patches, the picture, exit 0 -----------------------------------------
    let tok = token("applive");
    let a = args("pa-app-live-smoke.png", 8, (1400, 813));
    let rep = smoke::run_report_with(&a, &tok, false);
    eprintln!("smoke: {rep:?}");
    assert_eq!(rep.code, pa_app::exit::OK, "{:?}", rep.notes);
    assert!(rep.patches > 0, "state patches were applied");
    assert!(rep.characters >= 1, "the viewer's own avatar, at least");
    assert!(rep.frames > 0);
    assert!(
        rep.reference_match >= smoke::REFERENCE_TOLERANCE,
        "match {}",
        rep.reference_match
    );
    assert_eq!(png_size(&a.png), (1400, 813));

    // ---- a refused join exits 3 -----------------------------------------------------------------
    let rep = smoke::run_report_with(
        &args("pa-app-live-refused.png", 8, (400, 300)),
        "not-a-bearer",
        false,
    );
    assert_eq!(rep.code, pa_app::exit::JOIN, "{:?}", rep.notes);

    // ---- WIRE-31 / UI-87: presence follows the viewer into the next room ---------------------------
    let mut c = connect(&origin(), "uponu", &tok, (640, 480), false).expect("a client");
    let d = &mut c.driver;
    d.run_until(Instant::now() + Duration::from_secs(30), |d| {
        d.engine.verdicts.loaded.is_some()
    });
    assert!(
        d.engine.verdicts.joined && d.engine.verdicts.loaded.is_some(),
        "joined and loaded"
    );
    let sent = d
        .engine
        .presence
        .work_status(&mut d.engine.world.scene, "working");
    d.execute(sent);
    // The restart a zone change or a re-sign-in performs: a NEW scene that has been told nothing.
    d.engine.begin_visit("uponu", false, None);
    d.run_until(Instant::now() + Duration::from_secs(30), |d| {
        d.engine.verdicts.loaded.is_some()
    });
    assert!(d.engine.verdicts.joined);
    let me_has_status = |d: &pa_app::driver::Driver| {
        let v = d.engine.world.scene.view();
        v.my_player_id
            .and_then(|id| v.characters.get(id))
            .is_some_and(|c| c.work_status == "working")
    };
    d.run_until(Instant::now() + Duration::from_secs(15), me_has_status);
    assert!(
        me_has_status(d),
        "the status was re-sent to the new room after the restart (WIRE-31)"
    );

    // ---- D10: a hidden window applies patches and draws nothing ------------------------------------
    d.set_hidden(true);
    let (frames, patches) = (d.engine.world.counters.frames, d.engine.verdicts.patches);
    d.run_until(Instant::now() + Duration::from_secs(4), |_| false);
    assert_eq!(
        d.engine.world.counters.frames, frames,
        "no frame while hidden"
    );
    assert!(
        d.engine.verdicts.patches > patches,
        "patches are still applied while hidden"
    );
    d.set_hidden(false);
    let after = d.engine.world.counters.frames;
    d.run_until(Instant::now() + Duration::from_secs(2), |_| false);
    assert!(
        d.engine.world.counters.frames > after,
        "visible again: frames resume"
    );
    d.engine.end_visit();
}
