//! Process-level memory hygiene (package A of the resource round): glibc arena and mmap
//! thresholds, trimming the heap, and handing clean file-backed pages of the executable back to
//! the kernel.
//!
//! Why it exists: the native client's executable is ~100 MB of mapped code and read-only data;
//! start-up touches pages all over it and they then stay in the resident set (measured in the
//! probe: whole-process RSS 189.7 -> 79.2 MB after dropping them, regrowing to a plateau of
//! 8-11 MB of executable pages, CPU unchanged). Dropped pages come back as minor faults from the
//! page cache, no disk IO.
//!
//! Every function compiles everywhere; the bodies exist for Linux with glibc only.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// `PR_SET_THP_DISABLE` measured in the connected probe (still world, SETTLE=50): anonymous PSS
/// 55.2 MB with it against 56.1 MB without, i.e. under the 2 MB it had to earn, and the probe
/// holds only about 2 MB of huge pages (the owner's process has 61 MB, which the probe cannot
/// show). Left off; flip the constant to try it on a real session.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const DISABLE_THP: bool = false;

/// Call first thing in `main`, before any thread exists (it sets an environment variable and
/// glibc tunables that only apply to arenas created afterwards).
///
/// * `M_ARENA_MAX = 2`: glibc makes up to 8 x cores arenas (11 in the owner's process, about
///   68 MB). One measured 52.4 MB against 53.2 MB anonymous in the probe for two, but serialises
///   the io runtime, the decoders and the main thread on one lock; two keeps that contention
///   away at practically the same saving.
/// * `M_MMAP_THRESHOLD = 256 KiB`: setting it switches off glibc's dynamic threshold, which
///   climbs to 32 MB after the first big free and then puts the 7 MB PNG decode buffers into
///   arenas that never give them back (measured: one arena held 12.98 MB with 0.36 MB in use).
/// * `M_TRIM_THRESHOLD = 1 MiB`: the top of a heap is returned once 1 MiB is free.
/// * `TOKIO_WORKER_THREADS=1` unless set: zbus (feature `tokio`) runs `zbus::block_on` on a
///   process-wide `Builder::new_multi_thread()` with no worker count, i.e. one idle worker per
///   core (16 threads named `tokio-rt-worker` in the owner's process). Tokio reads the variable
///   only for runtimes that do not call `worker_threads`, and every runtime of ours does.
pub fn early_process_setup() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    linux::early_process_setup();
}

/// Returns free heap memory of every arena to the system (`malloc_trim(0)`).
pub fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    linux::trim_heap();
}

/// What `release_file_pages` did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Released {
    /// Mappings `madvise` accepted.
    pub mappings: usize,
    /// Their size in bytes (an upper bound of what was resident).
    pub bytes: u64,
}

/// Drops the clean, private, file-backed pages of this process (`MADV_DONTNEED`); they are read
/// again from the page cache on the next touch. Only mappings that cannot lose data are chosen,
/// see [`select_clean_file_mappings`].
pub fn release_file_pages() -> Released {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    return linux::release_file_pages();
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    Released::default()
}

/// The mappings of `/proc/self/smaps` text that are safe to drop: a file path, permissions exactly
/// `r-xp` or `r--p`, and `Anonymous`, `Private_Dirty` and `Swap` all 0 kB (a missing field counts
/// as not zero).
///
/// The three zero conditions are the crash guard. A RELRO mapping (`.data.rel.ro`, `.got`, the
/// relocated `.dynamic`) is `r--p` after relocation but holds relocated copy-on-write pages;
/// `MADV_DONTNEED` reverts them to the unrelocated file contents and the process dies. While
/// those pages are resident they count as `Anonymous`/`Private_Dirty`; once they are swapped out
/// they count as neither, only as `Swap`, and `MADV_DONTNEED` would drop the swap entry. That gap
/// was a real crash (2026-12-15): after five idle hours libva-drm's relocated `.dynamic` was in
/// zram, was dropped, and the next `dlopen` faulted inside the loader reading its SONAME through
/// the unrelocated `DT_STRTAB`. Never weaken any of the three.
pub fn select_clean_file_mappings(smaps: &str) -> Vec<(usize, usize)> {
    struct Cur {
        range: (usize, usize),
        ok_header: bool,
        anon: Option<u64>,
        dirty: Option<u64>,
        swap: Option<u64>,
    }
    fn finish(c: Option<Cur>, out: &mut Vec<(usize, usize)>) {
        if let Some(c) = c
            && c.ok_header
            && c.anon == Some(0)
            && c.dirty == Some(0)
            && c.swap == Some(0)
        {
            out.push(c.range);
        }
    }
    let mut out = Vec::new();
    let mut cur: Option<Cur> = None;
    for line in smaps.lines() {
        let first = line.split_whitespace().next().unwrap_or("");
        // A header looks like `start-end perms offset dev inode [path]`; field lines start with
        // `Name:`.
        if first.contains('-') && !first.ends_with(':') {
            finish(cur.take(), &mut out);
            let mut it = line.split_whitespace();
            let range = it.next().and_then(|r| {
                let (a, b) = r.split_once('-')?;
                let a = usize::from_str_radix(a, 16).ok()?;
                let b = usize::from_str_radix(b, 16).ok()?;
                (b > a).then_some((a, b - a))
            });
            let perms = it.next().unwrap_or("");
            let path = it.nth(3).unwrap_or("");
            cur = range.map(|range| Cur {
                range,
                ok_header: path.starts_with('/') && (perms == "r-xp" || perms == "r--p"),
                anon: None,
                dirty: None,
                swap: None,
            });
        } else if let Some(c) = cur.as_mut() {
            let kb = |rest: &str| {
                rest.split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
            };
            if let Some(rest) = line.strip_prefix("Anonymous:") {
                c.anon = kb(rest);
            } else if let Some(rest) = line.strip_prefix("Private_Dirty:") {
                c.dirty = kb(rest);
            } else if let Some(rest) = line.strip_prefix("Swap:") {
                c.swap = kb(rest);
            }
        }
    }
    finish(cur, &mut out);
    out
}

#[derive(Default)]
struct UpkeepState {
    requested: bool,
    stop: bool,
}

/// Handle of the `pa-mem` thread. Cloning shares the thread; it stops when the last clone drops.
#[derive(Clone)]
pub struct UpkeepHandle {
    shared: Arc<(Mutex<UpkeepState>, Condvar)>,
    _guard: Arc<StopOnDrop>,
}

struct StopOnDrop(Arc<(Mutex<UpkeepState>, Condvar)>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let (m, cv) = &*self.0;
        if let Ok(mut s) = m.lock() {
            s.stop = true;
        }
        cv.notify_all();
    }
}

impl UpkeepHandle {
    /// Asks for a pass soon (1 s debounce): call when a burst of allocation has ended, such as
    /// the end of a loading phase.
    pub fn request(&self) {
        let (m, cv) = &*self.shared;
        if let Ok(mut s) = m.lock() {
            s.requested = true;
        }
        cv.notify_all();
    }
}

/// Passes at 20 s and 45 s after start, then every 60 s, and 1 s after a `request`. One wake per
/// minute is the whole steady-state cost.
pub fn spawn_upkeep() -> UpkeepHandle {
    let shared = Arc::new((Mutex::new(UpkeepState::default()), Condvar::new()));
    let worker = shared.clone();
    let spawned = std::thread::Builder::new()
        .name("pa-mem".into())
        .stack_size(256 * 1024)
        .spawn(move || upkeep_loop(&worker));
    if let Err(e) = spawned {
        tracing::debug!("pa-mem not started: {e}");
    }
    UpkeepHandle {
        _guard: Arc::new(StopOnDrop(shared.clone())),
        shared,
    }
}

fn upkeep_loop(shared: &(Mutex<UpkeepState>, Condvar)) {
    let (m, cv) = shared;
    let start = Instant::now();
    let mut next = start + Duration::from_secs(20);
    let mut passes = 0u32;
    loop {
        let Ok(mut s) = m.lock() else { return };
        loop {
            if s.stop {
                return;
            }
            let now = Instant::now();
            if s.requested {
                // Debounce: more requests within the second fold into this pass.
                s.requested = false;
                drop(s);
                std::thread::sleep(Duration::from_secs(1));
                break;
            }
            if now >= next {
                break;
            }
            s = match cv.wait_timeout(s, next - now) {
                Ok((g, _)) => g,
                Err(_) => return,
            };
        }
        let before = Instant::now();
        trim_heap();
        let r = release_file_pages();
        tracing::debug!(
            "pa-mem pass: released {} mappings, {} bytes in {:?}",
            r.mappings,
            r.bytes,
            before.elapsed()
        );
        passes += 1;
        let after = Instant::now();
        next = if passes == 1 {
            start + Duration::from_secs(45)
        } else {
            after + Duration::from_secs(60)
        };
        if next < after {
            next = after + Duration::from_secs(60);
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code)]
mod linux {
    use super::{DISABLE_THP, Released, select_clean_file_mappings};

    pub(super) fn early_process_setup() {
        // SAFETY: mallopt only sets allocator tunables and takes plain integers.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, 2);
            libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
            libc::mallopt(libc::M_TRIM_THRESHOLD, 1024 * 1024);
        }
        if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
            // SAFETY: documented as called first thing in main, before any thread exists, so no
            // other thread can read the environment concurrently.
            unsafe { std::env::set_var("TOKIO_WORKER_THREADS", "1") };
        }
        if DISABLE_THP {
            // SAFETY: prctl with PR_SET_THP_DISABLE takes plain integers and affects only this
            // process's future huge-page decisions.
            unsafe { libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0) };
        }
    }

    pub(super) fn trim_heap() {
        // SAFETY: malloc_trim only returns free memory to the system; it takes the arena locks.
        unsafe { libc::malloc_trim(0) };
    }

    pub(super) fn release_file_pages() -> Released {
        let Ok(text) = std::fs::read_to_string("/proc/self/smaps") else {
            return Released::default();
        };
        let mut r = Released::default();
        for (start, len) in select_clean_file_mappings(&text) {
            // SAFETY: the mapping is private, file-backed, read-only and has no anonymous, dirty
            // or swapped-out page (checked by select_clean_file_mappings), so MADV_DONTNEED
            // discards only pages the kernel can re-read from the file with identical contents.
            let rc = unsafe { libc::madvise(start as *mut libc::c_void, len, libc::MADV_DONTNEED) };
            if rc == 0 {
                r.mappings += 1;
                r.bytes += len as u64;
            } else {
                tracing::debug!("madvise {start:#x}+{len} failed");
            }
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMAPS: &str = "\
55d000000000-55d000100000 r-xp 00001000 fd:01 100 /usr/bin/app
Size:               1024 kB
Rss:                 800 kB
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
VmFlags: rd ex mr mw me dw
55d000200000-55d000300000 r--p 00200000 fd:01 100 /usr/bin/app
Size:               1024 kB
Anonymous:            16 kB
Private_Dirty:        16 kB
Swap:                  0 kB
55d000400000-55d000500000 r--p 00300000 fd:01 100 /usr/bin/app
Anonymous:             0 kB
Private_Dirty:         4 kB
Swap:                  0 kB
55d000600000-55d000700000 rw-p 00400000 fd:01 100 /usr/bin/app
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
7f0000000000-7f0000010000 r--s 00000000 fd:01 200 /usr/share/x.cache
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
7ffc00000000-7ffc00004000 r--p 00000000 00:00 0 [vvar]
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
7ffc00004000-7ffc00006000 r-xp 00000000 00:00 0 [vdso]
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
55d001000000-55d001100000 rw-p 00000000 00:00 0 [heap]
Anonymous:          1000 kB
Private_Dirty:      1000 kB
Swap:                  0 kB
7f1000000000-7f1000100000 rw-p 00000000 00:00 0
Anonymous:           100 kB
Private_Dirty:       100 kB
Swap:                  0 kB
7f2000000000-7f2000100000 r--p 00000000 00:00 0
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
7f3000000000-7f3000002000 r-xp 00000000 fd:01 300 /usr/lib/libc.so.6 (deleted)
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  0 kB
7f4000000000-7f4000001000 r--p 00003000 fd:01 400 /usr/lib/libva-drm.so.2
Anonymous:             0 kB
Private_Dirty:         0 kB
Swap:                  4 kB
7f5000000000-7f5000001000 r--p 00000000 fd:01 500 /usr/lib/libnoswapline.so
Anonymous:             0 kB
Private_Dirty:         0 kB
";

    #[test]
    fn selects_only_clean_file_mappings() {
        assert_eq!(
            select_clean_file_mappings(SMAPS),
            vec![(0x55d000000000, 0x100000), (0x7f3000000000, 0x2000)]
        );
    }

    #[test]
    fn empty_text_selects_nothing() {
        assert!(select_clean_file_mappings("").is_empty());
    }

    #[test]
    fn trim_heap_runs() {
        let v: Vec<Vec<u8>> = (0..64).map(|_| vec![1u8; 64 * 1024]).collect();
        drop(v);
        trim_heap();
    }
}
