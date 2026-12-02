//! `--perf-probe`: the headless half of the resource oracle (ARCHITECTURE section 8).
//!
//! It runs the real loop ([`Driver`]) against a real server with an offscreen target of the
//! requested size, waits for the join, the loading phase and a settling period, and then measures a
//! window of `PIXEL_PROBE_SECONDS`: CPU of the whole process from `/proc/self/stat` deltas (not of
//! one thread: the GPU driver's threads and tokio's count too), PSS from `/proc/self/smaps_rollup`,
//! and the loop's own counters (frames drawn, wakes, events, egui runs). The result is one JSON
//! object on stdout; `native/scripts/resource-check.sh` turns it into a verdict.
//!
//! Configuration is by environment, because the command line of the binary is a fixed contract:
//!
//! | variable | meaning | default |
//! |---|---|---|
//! | `PIXEL_PROBE_SERVER` | origin of an ISOLATED server | required |
//! | `PIXEL_SMOKE_TOKEN` | bearer of an account on it | required |
//! | `PIXEL_PROBE_ZONE` | zone | `uponu` |
//! | `PIXEL_PROBE_SIZE` | `WxH` | `2560x1440` |
//! | `PIXEL_PROBE_SECONDS` | length of the measured window | `60` |
//! | `PIXEL_PROBE_SETTLE` | seconds between the end of loading and the window | `10` |
//! | `PIXEL_PROBE_HIDDEN` | `1` measures a hidden window (no draws, events at 4 Hz) | off |
//! | `PIXEL_PROBE_SCENARIO` | a label echoed in the output | `unnamed` |
//! | `PIXEL_PROBE_DRAG` | `dx,dy` screen px: drag the camera that far before the window (detaches the follow camera), to look at a part of a big map where nothing animates | none |
//! | `PIXEL_PROBE_PETS` | comma-separated pet slots (`dog_0,cat_0`) sent as `setZonePets` for the zone (the account must be its admin: an isolated server's admin-token account is) | none |
//! | `PIXEL_PROBE_MUMBLE` | `host:port` of a fixture Mumble server (`examples/mock_murmur.rs`, its own process): the audio engine on NULL devices, the Mumble service connected to it | none |
//! | `PIXEL_PROBE_MUMBLE_MIC` | `1` switches the Mumble microphone on once connected (the virtual capture stream opens) | off |
//! | `PIXEL_PROBE_MATRIX` | origin of a fixture homeserver (`examples/mock_homeserver.rs`, its own process): a session is signed in and everything the application starts after sign-in runs, one room open | none |
//! | `PIXEL_PROBE_CONNECT_SECONDS` | how long Mumble and Matrix may take to come up before the probe gives up | `60` |
//! | `PIXEL_PROBE_SCRATCH` | scratch directory for the Matrix store and the Mumble settings; removed at the end | `native/target/probe-data/<pid>` |
//!
//! With `PIXEL_PROBE_MUMBLE` or `PIXEL_PROBE_MATRIX` set, the settle period starts once both are
//! up, and the JSON gains `mumble` and `matrix` objects (what connected, how many events they put
//! on the main thread's mailbox in the window). Whatever is connected, the JSON always carries
//! `threads` (the count), `threads_by_name` (count, CPU and wake-ups per thread name over the
//! window), and PSS split into `pss_anon_kib`, `pss_file_kib` and `pss_shmem_kib`.
//!
//! A debug build is not what the budget is about: the script builds `--release`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pa_net::{FixedToken, Http, Origin};

mod connected;

use crate::driver::{Driver, Waiter};
use crate::engine::Engine;
use crate::events::Mailbox;
use crate::exit;
use crate::gpuworld::GpuWorld;
use crate::say;
use crate::session::{AppEvent, build_runtime};
use crate::tlsconf;
use crate::world::World;

/// Linux's `USER_HZ`: the unit of `utime` and `stime` in `/proc/<pid>/stat`. It is 100 on every
/// Linux ABI that matters; the kernel does not let user space change it.
const CLOCK_TICKS_PER_SECOND: f64 = 100.0;

/// Process CPU time in seconds (user + system, all threads), or `None` where `/proc` is absent.
pub fn process_cpu_seconds() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The command name is parenthesised and may contain spaces: fields count from the last `)`.
    let after = &text[text.rfind(')')? + 1..];
    let f: Vec<&str> = after.split_whitespace().collect();
    // After the name: state is field 3, so utime (14) and stime (15) are at 11 and 12 here.
    let utime: f64 = f.get(11)?.parse().ok()?;
    let stime: f64 = f.get(12)?.parse().ok()?;
    Some((utime + stime) / CLOCK_TICKS_PER_SECOND)
}

/// Proportional set size in KiB from `/proc/self/smaps_rollup`.
pub fn pss_kib() -> Option<u64> {
    Memory::read().map(|m| m.pss)
}

/// One reading of `/proc/self/smaps_rollup`, in KiB. The parts come from ONE read: separate reads
/// see a process that has moved on in between, and the parts would not add up to the whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Memory {
    /// Proportional set size.
    pss: u64,
    /// The anonymous part: heap, thread stacks, driver memory.
    anon: u64,
    /// The file-backed part: the executable and the libraries, as far as they were touched.
    file: u64,
    /// Shared memory.
    shmem: u64,
    /// Resident set size.
    rss: u64,
}

impl Memory {
    fn read() -> Option<Memory> {
        Some(Memory::parse(
            &std::fs::read_to_string("/proc/self/smaps_rollup").ok()?,
        ))
    }

    /// A line the kernel does not report (`Pss_Anon:` is from Linux 4.x on) reads as 0.
    fn parse(text: &str) -> Memory {
        let get = |field: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(field))
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        Memory {
            pss: get("Pss:"),
            anon: get("Pss_Anon:"),
            file: get("Pss_File:"),
            shmem: get("Pss_Shmem:"),
            rss: get("Rss:"),
        }
    }
}

/// What one thread has used: CPU ticks (`utime` + `stime`) and voluntary context switches, which
/// is how many times it went to sleep and was woken (a wake-up, as the kernel counts it).
#[derive(Clone, Copy, Default)]
struct ThreadUse {
    ticks: u64,
    wakes: u64,
}

/// Every thread of this process by id, with its name and what it has used so far.
fn thread_census() -> std::collections::HashMap<u32, (String, ThreadUse)> {
    let mut out = std::collections::HashMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return out;
    };
    for e in dir.flatten() {
        let Some(tid) = e.file_name().to_str().and_then(|t| t.parse::<u32>().ok()) else {
            continue;
        };
        let base = e.path();
        let (Ok(stat), Ok(status)) = (
            std::fs::read_to_string(base.join("stat")),
            std::fs::read_to_string(base.join("status")),
        ) else {
            continue; // the thread ended between the listing and the read
        };
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let f: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        let ticks = f.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0)
            + f.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let wakes = status
            .lines()
            .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        out.insert(
            tid,
            (stat[open + 1..close].to_owned(), ThreadUse { ticks, wakes }),
        );
    }
    out
}

/// Per thread NAME over a window: how many threads carry it now, their CPU in percent of one core
/// and their wake-ups per second. Threads that started inside the window count from zero.
fn threads_by_name(
    before: &std::collections::HashMap<u32, (String, ThreadUse)>,
    after: &std::collections::HashMap<u32, (String, ThreadUse)>,
    seconds: f64,
) -> serde_json::Value {
    let mut by: std::collections::BTreeMap<String, (u32, f64, f64)> = Default::default();
    for (tid, (name, now)) in after {
        let was = before.get(tid).map(|(_, u)| *u).unwrap_or_default();
        let e = by.entry(name.clone()).or_default();
        e.0 += 1;
        e.1 +=
            now.ticks.saturating_sub(was.ticks) as f64 / CLOCK_TICKS_PER_SECOND / seconds * 100.0;
        e.2 += now.wakes.saturating_sub(was.wakes) as f64 / seconds;
    }
    let round = |v: f64| (v * 100.0).round() / 100.0;
    by.into_iter()
        .map(|(name, (n, cpu, wakes))| {
            (
                name,
                serde_json::json!({"n": n, "cpu_percent": round(cpu), "wakes_per_s": round(wakes)}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Runs the probe; prints the JSON; returns the exit code.
pub fn run(gl: bool) -> u8 {
    let (Some(server), Some(token)) = (env("PIXEL_PROBE_SERVER"), env("PIXEL_SMOKE_TOKEN")) else {
        say("perf-probe: PIXEL_PROBE_SERVER and PIXEL_SMOKE_TOKEN are required");
        return exit::USAGE;
    };
    let zone = env("PIXEL_PROBE_ZONE").unwrap_or_else(|| "uponu".into());
    let size = env("PIXEL_PROBE_SIZE")
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((2560u32, 1440u32));
    let seconds: u64 = env("PIXEL_PROBE_SECONDS")
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let settle: u64 = env("PIXEL_PROBE_SETTLE")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let hidden = env("PIXEL_PROBE_HIDDEN").as_deref() == Some("1");
    let scenario = env("PIXEL_PROBE_SCENARIO").unwrap_or_else(|| "unnamed".into());

    let Ok(origin) = Origin::parse(&server) else {
        say("perf-probe: PIXEL_PROBE_SERVER is not an origin");
        return exit::USAGE;
    };
    let Ok(rt) = build_runtime() else {
        say("perf-probe: no tokio runtime");
        return exit::RENDER;
    };
    let gpu = match GpuWorld::headless(size.0, size.1, gl) {
        Ok(g) => g,
        Err(e) => {
            say(&format!("perf-probe: {e}"));
            return exit::RENDER;
        }
    };
    let adapter = format!(
        "{:?} / {}",
        gpu.gpu.adapter_info.backend, gpu.gpu.adapter_info.name
    );
    let tls = tlsconf::ephemeral();
    let http = Http::new(
        origin,
        tls.config,
        std::sync::Arc::new(FixedToken(Some(token))),
    );
    let waiter = Waiter::new();
    let (mailbox, out): (Mailbox<AppEvent>, _) = Mailbox::new(waiter.waker());
    // What Mumble and Matrix post goes to the same mailbox the world's events use, so that each
    // of their events wakes the loop as it does in the application.
    let (connect_out, connect_http) = (out.clone(), http.clone());
    let started = Instant::now();
    let layer = crate::egui_layer::EguiLayer::new(
        &gpu.gpu,
        wgpu::TextureFormat::Rgba8Unorm,
        crate::egui_layer::text_system(false),
    );
    let world = World::new(gpu, layer.text.clone(), &zone, size, started);
    let mut engine = Engine::new(world, rt.handle().clone(), out, None, &zone);
    engine.set_http(http);
    // The probe measures what the application does, including the memory upkeep.
    engine.upkeep = Some(pa_platform::memory::spawn_upkeep());
    engine.world.upkeep = engine.upkeep.clone();
    let mut d = Driver::new(engine, layer, mailbox, waiter);
    d.engine.begin_visit(&zone, false, None);

    let pets: Vec<String> = env("PIXEL_PROBE_PETS")
        .map(|p| p.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    // Join and load (bounded), then settle.
    d.run_until(started + Duration::from_secs(60), |d| {
        d.engine.verdicts.loaded.is_some() || d.engine.verdicts.join_failure.is_some()
    });
    if d.engine.verdicts.loaded.is_none() {
        say("perf-probe: the world did not load");
        return if d.engine.verdicts.join_failure.is_some() {
            exit::JOIN
        } else {
            exit::LOADING
        };
    }
    // Mumble and Matrix, after the join as in the application (Matrix starts when the account is
    // known). The settle period below starts once both are up, so what is measured is the
    // connected steady state and not the sign-in.
    let connect = connected::ConnectedCfg {
        mumble: env("PIXEL_PROBE_MUMBLE"),
        mic: env("PIXEL_PROBE_MUMBLE_MIC").as_deref() == Some("1"),
        matrix: env("PIXEL_PROBE_MATRIX"),
        scratch: env("PIXEL_PROBE_SCRATCH").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/probe-data")
                    .join(std::process::id().to_string())
            },
            std::path::PathBuf::from,
        ),
    };
    let connection = connect
        .any()
        .then(|| connected::start(connect, rt.handle(), &connect_out, &connect_http));
    if let Some(c) = &connection {
        let wait: u64 = env("PIXEL_PROBE_CONNECT_SECONDS")
            .and_then(|s| s.parse().ok())
            .unwrap_or(60);
        d.run_until(Instant::now() + Duration::from_secs(wait), |_| c.ready());
        if !c.ready() {
            say(&format!(
                "perf-probe: Mumble or Matrix did not come up in {wait} s: {:?}",
                c.problems()
            ));
            if let Some(c) = connection {
                c.finish();
            }
            return exit::LOADING;
        }
    }
    if !pets.is_empty() {
        d.engine.send(pa_wire::ClientMsg::SetZonePets {
            id: zone.clone(),
            pets: Some(pets),
        });
    }
    if let Some((dx, dy)) = env("PIXEL_PROBE_DRAG").and_then(|s| {
        let (a, b) = s.split_once(',')?;
        Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
    }) {
        use pa_motion::idle::WakeSource as W;
        use pa_scene::InputEvent as E;
        let (cx, cy) = (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
        let now = Instant::now();
        let w = &mut d.engine.world;
        let _ = w.on_input(
            E::PointerDown {
                x: cx,
                y: cy,
                button: 0,
            },
            W::PointerDown,
            now,
        );
        let _ = w.on_input(
            E::PointerMove {
                x: cx + dx / 2.0,
                y: cy + dy / 2.0,
            },
            W::CanvasPointerMove,
            now,
        );
        let _ = w.on_input(
            E::PointerMove {
                x: cx + dx,
                y: cy + dy,
            },
            W::CanvasPointerMove,
            now,
        );
        let _ = w.on_input(
            E::PointerUp {
                x: cx + dx,
                y: cy + dy,
                button: 0,
                click_count: 0,
            },
            W::PointerDown,
            now,
        );
    }
    let settled = Instant::now() + Duration::from_secs(settle);
    d.run_until(settled, |_| false);

    // One step of the loop before counting, so that the first wake of the window (which re-anchors
    // the virtual clock after the settle) is not mistaken for something the world asked for.
    d.step(Instant::now());
    // The measured window.
    d.set_hidden(hidden);
    let (frames0, wakes0, events0, runs0, builds0) = (
        d.engine.world.counters.frames,
        d.stats.wakes,
        d.stats.events,
        d.layer.runs(),
        d.engine.world.counters.builds,
    );
    let draw_cpu0 = d.engine.world.counters.draw_cpu_ms;
    let load = |c: &AtomicU64| c.load(Ordering::Relaxed);
    let posted0 = connection.as_ref().map(|c| {
        (
            load(&c.stats.mumble_events),
            load(&c.stats.matrix_events),
            load(&c.stats.audio_events),
            load(&c.stats.mumble_talking_events),
            load(&c.stats.matrix_timeline_batches),
        )
    });
    let census0 = thread_census();
    let cpu0 = process_cpu_seconds();
    let t0 = Instant::now();
    d.run_until(t0 + Duration::from_secs(seconds), |_| false);
    let elapsed = t0.elapsed().as_secs_f64();
    let cpu1 = process_cpu_seconds();
    let census1 = thread_census();
    let cpu_percent = cpu0.zip(cpu1).map(|(a, b)| (b - a) / elapsed * 100.0);
    let memory = Memory::read();
    let view = d.engine.world.scene.view();
    let json = serde_json::json!({
        "scenario": scenario,
        "adapter": adapter,
        "size": format!("{}x{}", size.0, size.1),
        "hidden": hidden,
        "seconds": elapsed,
        "cpu_percent_of_one_core": cpu_percent,
        "pss_kib": memory.map(|m| m.pss),
        "pss_anon_kib": memory.map(|m| m.anon),
        "pss_file_kib": memory.map(|m| m.file),
        "pss_shmem_kib": memory.map(|m| m.shmem),
        "rss_kib": memory.map(|m| m.rss),
        "threads": census1.len(),
        "threads_by_name": threads_by_name(&census0, &census1, elapsed),
        "mumble": connection.as_ref().zip(posted0).filter(|(c, _)| c.cfg_mumble()).map(|(c, p)| {
            let s = &c.stats;
            serde_json::json!({
                "connected": s.mumble_connected.load(Ordering::Relaxed),
                "channels": load(&s.mumble_channels),
                "users": load(&s.mumble_users),
                "events_in_window": load(&s.mumble_events) - p.0,
                "talking_events_in_window": load(&s.mumble_talking_events) - p.3,
                "audio_events_in_window": load(&s.audio_events) - p.2,
            })
        }),
        "matrix": connection.as_ref().zip(posted0).filter(|(c, _)| c.cfg_matrix()).map(|(c, p)| {
            let s = &c.stats;
            serde_json::json!({
                "signed_in": s.matrix_signed_in.load(Ordering::Relaxed),
                "rooms": load(&s.matrix_rooms),
                "room_open": s.matrix_room_open.load(Ordering::Relaxed),
                "timeline_rows_at_open": load(&s.matrix_timeline_rows),
                "events_in_window": load(&s.matrix_events) - p.1,
                "timeline_batches_in_window": load(&s.matrix_timeline_batches) - p.4,
            })
        }),
        "connect_problems": connection.as_ref().map(connected::Connected::problems),
        "frames": d.engine.world.counters.frames - frames0,
        "builds": d.engine.world.counters.builds - builds0,
        "decoded_again": d.engine.world.art.decoded_again(),
        "released_bytes": d.engine.world.counters.released_bytes,
        "hard_draws": d.engine.world.counters.hard_draws,
        "gated": d.engine.world.counters.gated,
        "idle_wakes": d.engine.world.counters.idle_wakes,
        "wakes": d.stats.wakes - wakes0,
        "events": d.stats.events - events0,
        "egui_runs": d.layer.runs() - runs0,
        "draw_cpu_ms": d.engine.world.counters.draw_cpu_ms - draw_cpu0,
        "characters": view.characters.len(),
        "pets": view.pets.len(),
        "typing_agents": view.characters.values().filter(|c| c.pose.as_str() == "typing").count(),
        "idle_state": d.engine.world.lp.idle.state().as_str(),
        "busy_reason": format!("{:?}", view.busy_reason),
        "next_change": format!("{:?}", d.engine.world.last_next()),
        "debug_build": cfg!(debug_assertions),
    });
    #[allow(clippy::print_stdout)]
    {
        println!("{json}");
    }
    d.engine.end_visit();
    if let Some(c) = connection {
        c.finish();
    }
    exit::OK
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn t(name: &str, ticks: u64, wakes: u64) -> (String, ThreadUse) {
        (name.to_owned(), ThreadUse { ticks, wakes })
    }

    #[test]
    fn threads_are_summed_by_name_over_the_window() {
        let before: HashMap<u32, _> = [(1, t("w", 0, 0)), (2, t("w", 100, 20))].into();
        let after: HashMap<u32, _> = [
            (1, t("w", 100, 20)),
            (2, t("w", 150, 30)),
            // Started inside the window: it counts from zero.
            (3, t("late", 10, 5)),
        ]
        .into();
        let j = threads_by_name(&before, &after, 10.0);
        // 150 ticks = 1.5 s of CPU over 10 s = 15 % of one core; 30 wake-ups over 10 s.
        assert_eq!(j["w"]["n"], 2);
        assert_eq!(j["w"]["cpu_percent"], 15.0);
        assert_eq!(j["w"]["wakes_per_s"], 3.0);
        assert_eq!(j["late"]["n"], 1);
        assert_eq!(j["late"]["cpu_percent"], 1.0);
        assert_eq!(j["late"]["wakes_per_s"], 0.5);
    }

    #[test]
    fn the_rollup_is_read_as_one_piece() {
        let text = "Rss:   300 kB\nPss:   200 kB\nPss_Anon:   120 kB\nPss_File:    75 kB\nPss_Shmem:     5 kB\n";
        let m = Memory::parse(text);
        assert_eq!(
            (m.pss, m.anon, m.file, m.shmem, m.rss),
            (200, 120, 75, 5, 300)
        );
        assert_eq!(m.anon + m.file + m.shmem, m.pss);
        // A kernel without the split reports the total only.
        assert_eq!(Memory::parse("Pss: 9 kB\n").anon, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_census_names_this_process_and_the_rollup_reads() {
        assert!(
            !thread_census().is_empty(),
            "this process has at least one thread"
        );
        let m = Memory::read().expect("smaps_rollup");
        assert!(m.pss > 0 && m.rss >= m.pss);
    }
}
