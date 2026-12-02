//! `pixel-agents-native` as a library (wave 8): everything that only exists once every part is
//! wired. The binary in `main.rs` is a thin shell over [`run`]; the modules are public so the
//! integration tests can drive the same code the binary runs (a test of the scheduler glue that
//! talked to a copy of it would prove nothing).
//!
//! | module | what | IDs |
//! |---|---|---|
//! | [`cli`], [`exit`] | the command line and the `--smoke` exit-code contract | - |
//! | [`events`] | the mailbox from tokio to the main thread, coalesced wakes | - |
//! | [`gpuworld`] | the GPU, the atlas pages, the world renderer | - |
//! | [`world`] | scene + assets + draw list + clocks of one zone visit, and the deadline it sleeps until | - |
//! | [`engine`] | the visit: generations, session events to scene calls, the verdicts of a run | WIRE-31 |
//! | [`sched`] | redraw backpressure (D10) and the 4 Hz coalescing of a hidden window | - |
//! | [`egui_layer`] | egui on the world's device: run versus replay (D8) | - |
//! | [`guard`] | a panic in a frame skips the frame (UI-79) | UI-79 |
//! | [`session`] | tokio, the room session, the loading phase | - |
//! | [`hooks`] | what the chrome tells the other subsystems (UI-77) and the presence re-sent after every join | UI-77, UI-87, WIRE-31 |
//! | [`exec`] | the executor of every intent: boot, chrome, updater consumers, shell | - |
//! | [`updater`] | self-update against the native feed, the tray flow | SHELL-26 .. SHELL-32, SHELL-50, SHELL-57 |
//! | [`tlsconf`] | the one TLS configuration and its trust list | SHELL-60 |
//! | [`import`] | the one-time, read-only import of the Electron profile | SHELL-02 |
//! | [`panels`], [`timeclock`] | the time clock and the admin overlay this binary hosts | UI-77, UI-87 |
//! | [`resources`] | client-bundle resources stay local | HTTP-38 |
//! | [`driver`], [`smoke`], [`probe`] | the headless loop, `--smoke`, `--perf-probe` | - |
//! | [`voice`] | Mumble: the service, the right dock, the Audio popover, preferences, hotkeys, the trust question | MUMBLE-* |
//! | [`call_host`] | calls: `pa-call`'s controller and windows over `pa-conference`'s engine; the scene's duplicate flow filtered | CONFERENCE-* |
//! | [`editor_host`] | the character, pet and avatar editors, the generator, the Assets popover, the art saves | EDITORS-* |
//! | [`matrix_host`] | Matrix: the session, the room models and the left dock | MATRIX-* |
//! | [`window`] | the winit application (never run: OPEN.md OPEN-APP-1) | - |
//!
//! Deviations from the TypeScript are `DEV-APP-n` rows in `native/docs/OPEN.md`.

pub mod arcade_host;
pub mod bundled_fonts;
pub mod call_host;
#[cfg(feature = "conference")]
pub mod call_store;
pub mod cli;
pub mod dock;
pub mod driver;
pub mod editor_host;
pub mod egui_layer;
pub mod engine;
pub mod events;
pub mod exec;
pub mod exit;
pub mod gpuworld;
pub mod guard;
pub mod hooks;
pub mod import;
#[cfg(feature = "matrix")]
mod matrix_encryption;
pub mod matrix_host;
#[cfg(feature = "matrix")]
pub mod matrix_media;
#[cfg(feature = "matrix")]
pub mod matrix_pictures;
#[cfg(feature = "matrix")]
pub mod matrix_threads;
pub mod panels;
pub mod perf;
pub mod probe;
pub mod resources;
pub mod sched;
pub mod session;
pub mod smoke;
pub mod timeclock;
pub mod tlsconf;
pub mod updater;
pub mod voice;
pub mod window;
pub mod world;

pub use cli::{Mode, SmokeArgs, parse_args};

/// One line to stderr: the smoke and probe modes report on it, and a log line would be filtered.
#[allow(clippy::print_stderr)]
pub(crate) fn say(msg: &str) {
    eprintln!("pixel-agents-native: {msg}");
}

/// Runs a mode and returns the process exit code.
pub fn run(mode: Mode) -> u8 {
    // Before any thread exists: allocator tunables and the worker count of zbus's hidden runtime.
    pa_platform::memory::early_process_setup();
    init_logging();
    match mode {
        Mode::Windowed { gl, perf } => window::run(gl, perf),
        Mode::Smoke(args, gl) => smoke::run(&args, gl),
        Mode::PerfProbe { gl } => probe::run(gl),
    }
}

/// Logging to stderr, filtered by `RUST_LOG` (default: warnings). Called once.
fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}
