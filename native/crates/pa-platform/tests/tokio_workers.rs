//! `early_process_setup` must leave zbus's hidden process-wide tokio runtime with ONE worker
//! (without it: one `tokio-rt-worker` thread per core, 16 in the owner's process). A custom
//! harness, because the environment variable has to be set before any thread exists, and the
//! default harness starts threads first. No bus is contacted: `block_on` of an empty future only
//! builds the runtime.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn main() {
    if std::env::var_os("PA_TEST_SKIP_SETUP").is_none() {
        pa_platform::memory::early_process_setup();
    }
    zbus::block_on(async {});
    // Workers start lazily on the first spawn/block_on; give them a moment to appear.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let n = std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.unwrap().path().join("comm")).ok())
        .filter(|c| c.trim() == "tokio-rt-worker")
        .count();
    println!("tokio-rt-worker threads: {n}");
    if std::env::var_os("PA_TEST_SKIP_SETUP").is_some() {
        return;
    }
    assert_eq!(n, 1, "zbus's runtime must have exactly one worker");
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn main() {}
