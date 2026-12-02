//! The helper's socket plumbing against a real local socket, without a window: a fake host
//! listens, `host::connect` reaches it by name, frames cross in both directions, and hostile
//! input on the wire is survived.

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, ToNsName, prelude::*};
use pa_webhost::ipc::{self, FrameError, HelperMsg, HostMsg, ReadError};
use std::io::Write as _;

fn unique(tag: &str) -> String {
    format!("pixel-webhost-test-{}-{tag}", std::process::id())
}

fn listen(name: &str) -> interprocess::local_socket::Listener {
    ListenerOptions::new()
        .name(name.to_owned().to_ns_name::<GenericNamespaced>().unwrap())
        .create_sync()
        .unwrap()
}

#[test]
fn frames_cross_a_real_socket_in_both_directions() {
    let name = unique("both");
    let listener = listen(&name);
    let n2 = name.clone();
    let helper = std::thread::spawn(move || {
        let mut s = pa_webhost::host::connect(&n2).unwrap();
        ipc::write_frame(
            &mut s,
            &HelperMsg::ContentRequest {
                id: 7,
                path: "games/doom.jsdos".into(),
            },
        )
        .unwrap();
        ipc::write_frame(
            &mut s,
            &HelperMsg::Status {
                text: "● running".into(),
            },
        )
        .unwrap();
        let got: HostMsg = ipc::read_frame(&mut s).unwrap().unwrap();
        got
    });
    let mut host = listener.accept().unwrap();
    let a: HelperMsg = ipc::read_frame(&mut host).unwrap().unwrap();
    assert_eq!(
        a,
        HelperMsg::ContentRequest {
            id: 7,
            path: "games/doom.jsdos".into()
        }
    );
    let b: HelperMsg = ipc::read_frame(&mut host).unwrap().unwrap();
    assert_eq!(
        b,
        HelperMsg::Status {
            text: "● running".into()
        }
    );
    let reply = HostMsg::Content {
        id: 7,
        path: "games/doom.jsdos".into(),
        status: 200,
        body_b64: "UEsDBA==".into(),
        more: false,
    };
    ipc::write_frame(&mut host, &reply).unwrap();
    assert_eq!(helper.join().unwrap(), reply);
}

#[test]
fn hostile_frames_on_a_real_socket_are_skipped_or_end_the_stream_never_panic() {
    let name = unique("hostile");
    let listener = listen(&name);
    let n2 = name.clone();
    let helper = std::thread::spawn(move || {
        let mut s = pa_webhost::host::connect(&n2).unwrap();
        let mut seen = Vec::new();
        loop {
            match ipc::read_frame::<HostMsg, _>(&mut s) {
                Ok(Ok(m)) => seen.push(format!("{m:?}")),
                Ok(Err(FrameError::Malformed(_))) => seen.push("malformed".into()),
                Ok(Err(e)) => panic!("{e:?}"),
                Err(ReadError::TooLong(n)) => {
                    seen.push(format!("toolong {n}"));
                    break;
                }
                Err(ReadError::Closed) => {
                    seen.push("closed".into());
                    break;
                }
                Err(ReadError::Io(e)) => panic!("{e}"),
            }
        }
        seen
    });
    let mut host = listener.accept().unwrap();
    // Not JSON, then a valid frame (the stream stays in step), then a length over the cap.
    host.write_all(&3u32.to_le_bytes()).unwrap();
    host.write_all(b"{x}").unwrap();
    ipc::write_frame(&mut host, &HostMsg::Close).unwrap();
    host.write_all(&u32::MAX.to_le_bytes()).unwrap();
    host.flush().unwrap();
    let seen = helper.join().unwrap();
    assert_eq!(seen[0], "malformed");
    assert_eq!(seen[1], "Close");
    assert!(seen[2].starts_with("toolong"), "{seen:?}");
}

#[test]
fn a_host_that_hangs_up_mid_frame_reads_as_closed() {
    let name = unique("cut");
    let listener = listen(&name);
    let n2 = name.clone();
    let helper = std::thread::spawn(move || {
        let mut s = pa_webhost::host::connect(&n2).unwrap();
        matches!(
            ipc::read_frame::<HostMsg, _>(&mut s),
            Err(ReadError::Closed)
        )
    });
    let mut host = listener.accept().unwrap();
    host.write_all(&[200, 0, 0, 0, b'{']).unwrap();
    drop(host);
    assert!(helper.join().unwrap());
}

#[test]
fn a_path_name_connects_as_a_file_socket() {
    use interprocess::local_socket::{GenericFilePath, ToFsName};
    let dir = std::env::temp_dir().join(format!("pixel-webhost-fs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.sock");
    let listener = ListenerOptions::new()
        .name(
            path.to_string_lossy()
                .into_owned()
                .to_fs_name::<GenericFilePath>()
                .unwrap(),
        )
        .create_sync()
        .unwrap();
    let p2 = path.to_string_lossy().into_owned();
    let t = std::thread::spawn(move || {
        let mut s = pa_webhost::host::connect(&p2).unwrap();
        ipc::write_frame(&mut s, &HelperMsg::Closed).unwrap();
    });
    let mut host = listener.accept().unwrap();
    assert_eq!(
        ipc::read_frame::<HelperMsg, _>(&mut host).unwrap().unwrap(),
        HelperMsg::Closed
    );
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn connecting_to_nothing_is_an_error_not_a_panic() {
    assert!(pa_webhost::host::connect(&unique("nobody-listens")).is_err());
}
