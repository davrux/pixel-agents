//! Releasing clean file pages must not break the process: code and read-only data of several
//! crates keep working afterwards (the RELRO mapping is the one that would kill it).

use pa_platform::memory::{release_file_pages, trim_heap};

static BIG: [u8; 1 << 20] = [7u8; 1 << 20];

fn use_crates() -> usize {
    let v: serde_json::Value = serde_json::from_str(r#"{"a":[1,2,3],"b":"x"}"#).unwrap();
    let u = url::Url::parse("https://example.com/a?b=c").unwrap();
    let id = pa_platform::paths::AppPaths::resolve().is_ok();
    v["a"].as_array().unwrap().len()
        + u.path().len()
        + usize::from(id)
        + BIG.iter().map(|b| *b as usize).sum::<usize>()
}

#[test]
fn release_then_keep_running() {
    let before = use_crates();
    for _ in 0..3 {
        let r = release_file_pages();
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        assert!(r.mappings > 0 && r.bytes > 0);
        let _ = r;
        assert_eq!(use_crates(), before);
        let s = format!("{:?}", std::collections::HashMap::from([(1, "a")]));
        assert!(!s.is_empty());
    }
}

#[test]
fn trim_then_keep_running() {
    let v = vec![1u8; 8 << 20];
    drop(v);
    trim_heap();
    assert_eq!(use_crates(), use_crates());
}

#[test]
fn upkeep_thread_starts_and_stops() {
    let h = pa_platform::memory::spawn_upkeep();
    h.request();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(use_crates() > 0);
    drop(h);
}
