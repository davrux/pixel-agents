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

/// A relocated copy-on-write page that has been SWAPPED OUT must survive a release.
///
/// This is the crash of 2026-12-15: after hours of idling, the relocated RELRO pages of libraries
/// touched once at start-up (libva-drm, libva, libgbm, ...) were in zram. `Anonymous` and
/// `Private_Dirty` count resident pages only, so those mappings read as clean, `MADV_DONTNEED`
/// dropped the swap entries, and the pages came back as the unrelocated file. The next `dlopen`
/// read libva-drm's `DT_STRTAB` as the file offset 0x5c8 and faulted inside the loader.
///
/// Reproduced here without a loader: a private file mapping, one page written (copy-on-write,
/// as relocation does), made read-only (as RELRO is), pushed to swap with `MADV_PAGEOUT`. Skips
/// when the page does not reach swap (no swap configured, or a kernel without `MADV_PAGEOUT`).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
#[allow(unsafe_code)]
fn a_swapped_out_copy_on_write_page_survives_a_release() {
    use std::io::Write;

    const PAGE: usize = 4096;
    const LEN: usize = 4 * PAGE;
    let path = std::env::temp_dir().join(format!("pa-mem-relro-{}", std::process::id()));
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(&[0xAA; LEN]))
        .expect("temp file");
    let file = std::fs::File::open(&path).expect("open temp file");
    let _ = std::fs::remove_file(&path); // the mapping keeps the inode; smaps shows "(deleted)"

    use std::os::fd::AsRawFd;
    // SAFETY: a fresh private mapping of a file we own; nothing else refers to it.
    let base = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            LEN,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(base, libc::MAP_FAILED);
    // SAFETY: base..base+LEN is the mapping made above, writable until the mprotect.
    unsafe {
        std::ptr::write_bytes(base.cast::<u8>(), 0x55, PAGE);
        assert_eq!(libc::mprotect(base, LEN, libc::PROT_READ), 0);
        libc::madvise(base, LEN, libc::MADV_PAGEOUT);
    }

    let start = format!("{:x}-", base as usize);
    let smaps = std::fs::read_to_string("/proc/self/smaps").expect("smaps");
    let block: String = smaps
        .lines()
        .skip_while(|l| !l.starts_with(&start))
        .take_while(|l| {
            l.starts_with(&start) || !l.split_whitespace().next().unwrap_or("").contains('-')
        })
        .collect::<Vec<_>>()
        .join("\n");
    let swapped = block
        .lines()
        .find_map(|l| l.strip_prefix("Swap:"))
        .and_then(|r| r.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0);
    if swapped == 0 {
        eprintln!("skipped: the written page did not reach swap\n{block}");
        // SAFETY: unmapping the mapping made above.
        unsafe { libc::munmap(base, LEN) };
        return;
    }

    release_file_pages();

    // SAFETY: the mapping is still readable; reading faults the page back in.
    let first = unsafe { *base.cast::<u8>() };
    // SAFETY: unmapping the mapping made above.
    unsafe { libc::munmap(base, LEN) };
    assert_eq!(
        first, 0x55,
        "the written page was discarded and reverted to the file's contents"
    );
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
