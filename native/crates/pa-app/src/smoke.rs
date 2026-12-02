//! `--smoke`: the headless proof that the whole client works against a real server.
//!
//! No window and no surface: a headless wgpu device and an offscreen target. It joins the room
//! exactly as the window does (same pa-net, pa-wire, pa-scene, pa-assets, same loading phase), runs
//! the real scheduler for `--seconds`, draws the final frame, and writes a PNG of the world with the
//! chrome painted over it through egui (offscreen). The token comes from `PIXEL_SMOKE_TOKEN`.
//!
//! Exit codes (PLAN.md): 0 success; 2 a decode error or decode report; 3 a refused join or a failed
//! authentication; 4 a render failure; 5 the loading phase never finished.

use std::time::{Duration, Instant};

use pa_net::{FixedToken, Http, Origin};

use crate::cli::SmokeArgs;
use crate::driver::{Driver, Waiter};
use crate::engine::Engine;
use crate::events::Mailbox;
use crate::exit;
use crate::gpuworld::GpuWorld;
use crate::say;
use crate::session::{AppEvent, build_runtime};
use crate::tlsconf;
use crate::world::World;

/// The environment variable holding the account's bearer.
pub const TOKEN_VAR: &str = "PIXEL_SMOKE_TOKEN";

/// What a smoke run found out (the integration test reads it).
#[derive(Debug, Clone)]
pub struct SmokeReport {
    /// The exit code.
    pub code: u8,
    /// Frames drawn.
    pub frames: u64,
    /// State patches applied.
    pub patches: u64,
    /// Characters in the final scene.
    pub characters: usize,
    /// Pets in the final scene.
    pub pets: usize,
    /// Fraction of pixels of the live world frame that equal the independently built reference.
    pub reference_match: f64,
    /// Human-readable lines for the log.
    pub notes: Vec<String>,
}

/// What a verdict set means as an exit code, before the picture is looked at: 0 means "carry on to
/// the render check". Pure, so the failure exits are tested without a server that misbehaves.
pub fn classify(v: &crate::engine::Verdicts) -> u8 {
    if let Some(f) = &v.join_failure {
        let _ = f;
        return exit::JOIN;
    }
    if !v.joined {
        return exit::JOIN;
    }
    if !v.decode_reports.is_empty() {
        return exit::DECODE;
    }
    match &v.loaded {
        Some(pa_assets::LoadOutcome::Complete) => exit::OK,
        _ => exit::LOADING,
    }
}

/// A connected headless client: the runtime that owns the sockets, and the loop.
pub struct Client {
    /// Keeps the tokio workers alive.
    pub rt: tokio::runtime::Runtime,
    /// The headless loop.
    pub driver: Driver,
}

/// Builds the headless client for `server` and joins `zone` with `token` (nothing is waited for).
pub fn connect(
    server: &str,
    zone: &str,
    token: &str,
    size: (u32, u32),
    gl: bool,
) -> Result<Client, (u8, String)> {
    let origin = Origin::parse(server).map_err(|e| (exit::USAGE, format!("--server: {e}")))?;
    let rt = build_runtime().map_err(|e| (exit::RENDER, format!("no tokio runtime: {e}")))?;
    let gpu = GpuWorld::headless(size.0, size.1, gl).map_err(|e| (exit::RENDER, e.to_string()))?;
    let tls = tlsconf::ephemeral();
    let http = Http::new(
        origin,
        tls.config,
        std::sync::Arc::new(FixedToken(Some(token.to_owned()))),
    );
    let waiter = Waiter::new();
    let (mailbox, out): (Mailbox<AppEvent>, _) = Mailbox::new(waiter.waker());
    let started = Instant::now();
    let layer = crate::egui_layer::EguiLayer::new(
        &gpu.gpu,
        wgpu::TextureFormat::Rgba8Unorm,
        crate::egui_layer::text_system(false),
    );
    let world = World::new(gpu, layer.text.clone(), zone, size, started);
    let mut engine = Engine::new(world, rt.handle().clone(), out, None, zone);
    engine.set_http(http);
    let mut driver = Driver::new(engine, layer, mailbox, waiter);
    driver.engine.begin_visit(zone, false, None);
    Ok(Client { rt, driver })
}

/// Runs `--smoke` and returns its exit code.
pub fn run(args: &SmokeArgs, gl: bool) -> u8 {
    run_report(args, gl).code
}

/// [`run`] with the findings; the bearer is read from [`TOKEN_VAR`].
pub fn run_report(args: &SmokeArgs, gl: bool) -> SmokeReport {
    match std::env::var(TOKEN_VAR) {
        Ok(token) => run_report_with(args, &token, gl),
        Err(_) => {
            say(&format!("smoke: {TOKEN_VAR} is not set"));
            SmokeReport {
                code: exit::USAGE,
                frames: 0,
                patches: 0,
                characters: 0,
                pets: 0,
                reference_match: 0.0,
                notes: Vec::new(),
            }
        }
    }
}

/// [`run_report`] with the bearer given.
pub fn run_report_with(args: &SmokeArgs, token: &str, gl: bool) -> SmokeReport {
    let mut rep = SmokeReport {
        code: exit::OK,
        frames: 0,
        patches: 0,
        characters: 0,
        pets: 0,
        reference_match: 0.0,
        notes: Vec::new(),
    };
    let mut client = match connect(&args.server, &args.zone, token, args.size, gl) {
        Ok(c) => c,
        Err((code, msg)) => {
            say(&format!("smoke: {msg}"));
            rep.code = code;
            return rep;
        }
    };
    let d = &mut client.driver;
    let end = Instant::now() + Duration::from_secs(args.seconds);
    d.run_until(end, |d| d.engine.verdicts.join_failure.is_some());

    let v = d.engine.verdicts.clone();
    rep.patches = v.patches;
    rep.frames = d.engine.world.counters.frames;
    rep.characters = d.engine.world.scene.view().characters.len();
    rep.pets = d.engine.world.scene.view().pets.len();
    rep.notes.push(format!(
        "joined={} loaded={:?} patches={} messages={} frames={} reports={}",
        v.joined,
        v.loaded,
        v.patches,
        v.messages,
        rep.frames,
        v.decode_reports.len()
    ));
    let code = classify(&v);
    if code != exit::OK {
        if let Some(f) = &v.join_failure {
            say(&format!("smoke: the join failed: {f:?}"));
        } else if !v.joined {
            say("smoke: the room was never joined");
        }
        for r in &v.decode_reports {
            say(&format!("smoke: decode report {}: {}", r.what, r.detail));
        }
        if code == exit::LOADING {
            say(&format!(
                "smoke: the loading phase did not complete: {:?}",
                v.loaded
            ));
        }
        rep.code = code;
        d.engine.end_visit();
        return rep;
    }

    match d.final_picture(&args.png) {
        Ok(m) => {
            rep.reference_match = m;
            rep.notes.push(format!("reference match {m:.5}"));
            if m < REFERENCE_TOLERANCE {
                say(&format!(
                    "smoke: the frame differs from the reference build (match {m:.5})"
                ));
                rep.code = exit::RENDER;
            }
        }
        Err(e) => {
            say(&format!("smoke: {e}"));
            rep.code = exit::RENDER;
        }
    }
    if d.engine.world.gpu.errors() > 0 {
        say(&format!(
            "smoke: wgpu errors: {:?}",
            d.engine.world.gpu.gpu.error_messages()
        ));
        rep.code = exit::RENDER;
    }
    d.engine.end_visit();
    for n in &rep.notes {
        say(&format!("smoke: {n}"));
    }
    rep
}

/// The fraction of pixels that must equal the reference build of the same state. The reference is
/// built by a second, independent draw-list builder and renderer from the same scene snapshot, so
/// only state the builder keeps between builds (skid marks, a television's start clock) can differ.
pub const REFERENCE_TOLERANCE: f64 = 0.995;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Verdicts;
    use pa_net::JoinFailure;
    use pa_wire::DecodeReport;

    fn ok() -> Verdicts {
        Verdicts {
            joined: true,
            loaded: Some(pa_assets::LoadOutcome::Complete),
            ..Verdicts::default()
        }
    }

    #[test]
    fn the_exit_codes_of_the_smoke_contract() {
        assert_eq!(classify(&ok()), exit::OK);
        // A corrupt patch the decoder reported: 2.
        let mut v = ok();
        v.decode_reports.push(DecodeReport {
            what: "patch".into(),
            detail: "bad refId".into(),
        });
        assert_eq!(classify(&v), exit::DECODE);
        // A refused join: 3, whatever the reason; never joined: 3.
        let mut v = ok();
        v.joined = false;
        v.join_failure = Some(JoinFailure::Auth);
        assert_eq!(classify(&v), exit::JOIN);
        assert_eq!(classify(&Verdicts::default()), exit::JOIN);
        // Joined but the loading phase hit its deadline: 5.
        let mut v = ok();
        v.loaded = Some(pa_assets::LoadOutcome::Deadline(vec!["map"]));
        assert_eq!(classify(&v), exit::LOADING);
        v.loaded = None;
        assert_eq!(classify(&v), exit::LOADING);
    }
}
