//! SHELL-03 across processes: a second `SingleInstance::acquire` forwards reveal.

mod common;

use std::process::Command;

use pa_platform::{AppPaths, SingleInstance};

fn scratch(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("pa-platform-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn shell_03_second_acquire_in_this_process_is_secondary_and_forwards_reveal() {
    let dir = scratch("same");
    let paths = AppPaths::at(&dir);
    let SingleInstance::Primary(guard) = SingleInstance::acquire(&paths).unwrap() else {
        panic!("first must be primary")
    };
    assert!(guard.forwarding(), "the reveal socket is bound");
    assert!(!guard.take_reveal_request());
    assert!(matches!(
        SingleInstance::acquire(&paths).unwrap(),
        SingleInstance::Secondary
    ));
    let got = common::wait_for(|| guard.take_reveal_request().then_some(()));
    assert!(got.is_some(), "the primary heard the reveal");
    assert!(!guard.take_reveal_request(), "a request is consumed once");
    // Each further launch asks again.
    assert!(matches!(
        SingleInstance::acquire(&paths).unwrap(),
        SingleInstance::Secondary
    ));
    assert!(common::wait_for(|| guard.take_reveal_request().then_some(())).is_some());
    drop(guard);
    // The lock is gone with the guard: the next launch is primary again.
    assert!(matches!(
        SingleInstance::acquire(&paths).unwrap(),
        SingleInstance::Primary(_)
    ));
    let _ = std::fs::remove_dir_all(dir);
}

const CHILD: &str = "shell_03_child_acquires_and_reports";

/// The child half: acquires against the directory in the environment and exits 0 on `Secondary`.
#[test]
fn shell_03_child_acquires_and_reports() {
    let Ok(dir) = std::env::var("PA_INSTANCE_DIR") else {
        return;
    };
    match SingleInstance::acquire(&AppPaths::at(std::path::Path::new(&dir))).unwrap() {
        SingleInstance::Secondary => println!("CHILD-SECONDARY"),
        SingleInstance::Primary(_) => println!("CHILD-PRIMARY"),
    }
}

#[test]
fn shell_03_a_second_process_forwards_reveal_and_exits() {
    let dir = scratch("proc");
    let paths = AppPaths::at(&dir);
    let SingleInstance::Primary(guard) = SingleInstance::acquire(&paths).unwrap() else {
        panic!("primary")
    };
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD, "--nocapture", "--test-threads=1"])
        .env("PA_INSTANCE_DIR", &dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("CHILD-SECONDARY"), "{text}");
    assert!(
        common::wait_for(|| guard.take_reveal_request().then_some(())).is_some(),
        "reveal arrived from the other process"
    );
    drop(guard);
    // And the other way round: with the lock free, a child becomes primary and exits, releasing it.
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD, "--nocapture", "--test-threads=1"])
        .env("PA_INSTANCE_DIR", &dir)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("CHILD-PRIMARY"));
    assert!(
        matches!(
            SingleInstance::acquire(&paths).unwrap(),
            SingleInstance::Primary(_)
        ),
        "a dead process leaves no stale lock"
    );
    let _ = std::fs::remove_dir_all(dir);
}
