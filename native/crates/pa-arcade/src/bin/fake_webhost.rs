//! A scripted stand-in for `pixel-webhost`, used only by this crate's tests. It speaks the
//! helper's half of the protocol over the local socket with no window: it answers `Open` with a
//! status and the content requests a cabinet makes, `SaveSnapshotRequest` with a snapshot, and
//! `Close` with the closing snapshot and `Closed`.
//!
//! `FAKE_WEBHOST_LOG` names a file that gets one JSON line per host message received, so a test
//! can see what the host sent and in what order. `FAKE_WEBHOST_MODE`: `normal`, `die` (exit
//! without a word after `Open`), `exit4` (exit with status 4 before connecting, as with no
//! display), `stall` (never answers `Close`), `deaf` (connects and never reads).

#![allow(missing_docs, clippy::print_stderr)]

use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, Stream, ToFsName, ToNsName, prelude::*,
};
use pa_arcade::ipc::{self, HelperMsg, HostMsg, ReadError};
use std::io::Write as _;

fn log(line: &serde_json::Value) {
    if let Some(p) = std::env::var_os("FAKE_WEBHOST_LOG")
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
    {
        let _ = writeln!(f, "{line}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let mode = std::env::var("FAKE_WEBHOST_MODE").unwrap_or_else(|_| "normal".into());
    if mode == "exit4" {
        std::process::exit(4);
    }
    let (Some(name), Some(kind)) = (arg("--socket"), arg("--kind")) else {
        std::process::exit(2);
    };
    // A name with a path separator is a file socket (what the host makes on Unix).
    let connected = if name.contains('/') || name.contains('\\') {
        name.as_str()
            .to_fs_name::<GenericFilePath>()
            .and_then(Stream::connect)
    } else {
        name.as_str()
            .to_ns_name::<GenericNamespaced>()
            .and_then(Stream::connect)
    };
    let Ok(mut s) = connected else {
        std::process::exit(3)
    };
    if mode == "deaf" {
        // Connected but never reads: the host's socket buffer fills.
        std::thread::sleep(std::time::Duration::from_secs(30));
        std::process::exit(0);
    }
    log(&serde_json::json!({"argv": {"kind": kind}}));
    let mut pending = 0;
    loop {
        let msg = match ipc::read_frame::<HostMsg, _>(&mut s) {
            Ok(Ok(m)) => m,
            Ok(Err(_)) => continue,
            Err(ReadError::Closed | ReadError::TooLong(_) | ReadError::Io(_)) => {
                std::process::exit(0)
            }
        };
        match &msg {
            HostMsg::Content {
                id,
                status,
                body_b64,
                more,
                ..
            } => log(&serde_json::json!(
                {"type": "content", "id": id, "status": status, "b64len": body_b64.len(), "more": more}
            )),
            m => log(&serde_json::to_value(m).unwrap_or_default()),
        }
        match msg {
            HostMsg::Launch { .. } => {}
            HostMsg::Open { kind, target, .. } => {
                if mode == "die" {
                    std::process::exit(1);
                }
                if kind == "cabinet" {
                    let v: serde_json::Value = serde_json::from_str(&target).unwrap_or_default();
                    let game_id = v["id"].as_str().unwrap_or("").to_owned();
                    let file = v["file"].as_str().unwrap_or("").to_owned();
                    let _ = ipc::write_frame(
                        &mut s,
                        &HelperMsg::Status {
                            text: "… loading".into(),
                        },
                    );
                    let _ = ipc::write_frame(
                        &mut s,
                        &HelperMsg::ContentRequest {
                            id: 1,
                            path: format!("games/{file}"),
                        },
                    );
                    let _ = ipc::write_frame(
                        &mut s,
                        &HelperMsg::ContentRequest {
                            id: 2,
                            path: format!("saves/{game_id}"),
                        },
                    );
                    pending = 2;
                }
            }
            HostMsg::Content { .. } => {
                pending -= 1;
                if pending == 0 {
                    let _ = ipc::write_frame(
                        &mut s,
                        &HelperMsg::Status {
                            text: "● running".into(),
                        },
                    );
                }
            }
            HostMsg::SaveSnapshotRequest { id } => {
                let _ = ipc::write_frame(
                    &mut s,
                    &HelperMsg::SaveSnapshot {
                        id,
                        data_b64: "UEsDBA==".into(),
                    },
                );
            }
            HostMsg::Close => {
                if mode == "stall" {
                    continue;
                }
                let _ = ipc::write_frame(
                    &mut s,
                    &HelperMsg::SaveSnapshot {
                        id: 0,
                        data_b64: "UEsDBA==".into(),
                    },
                );
                let _ = ipc::write_frame(&mut s, &HelperMsg::Closed);
                std::process::exit(0);
            }
        }
    }
}
