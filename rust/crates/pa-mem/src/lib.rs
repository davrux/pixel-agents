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

/// Drops the clean, private, file-backed pages of this process; they are read again from the page
/// cache on the next touch. Only mappings that cannot lose data are chosen, see
/// [`select_clean_file_mappings`].
///
/// Two kinds of advice. The executable and every library this call pins in memory
/// (`dlopen(RTLD_NOLOAD | RTLD_NODELETE)`, so it can never be unmapped and its range never reused)
/// get `MADV_DONTNEED`, and only when the mapping's `/proc/self/maps` header is still exactly what
/// was selected. `MADV_PAGEOUT` skips a page another process also maps, which is all of libLLVM
/// (55 MB, referenced by nobody here after start-up) and most libraries; `MADV_DONTNEED` just
/// removes it from this process's page table. Anything that cannot be pinned (a data file such as
/// the locale archive, a replaced file) stays on `MADV_PAGEOUT`, which cannot discard data.
pub fn release_file_pages() -> Released {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    return linux::release_file_pages();
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    Released::default()
}

/// One line of `/proc/self/maps` or an smaps header: `start-end perms offset dev inode [path]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Header {
    pub start: usize,
    pub end: usize,
    pub perms: String,
    pub offset: u64,
    pub dev: String,
    pub inode: u64,
}

/// A mapping chosen by [`select_clean_file_mappings`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMapping {
    pub header: Header,
    /// The file, without a ` (deleted)` suffix.
    pub path: String,
    /// The file was unlinked or replaced since it was mapped: the path no longer names it.
    pub deleted: bool,
}

impl FileMapping {
    pub fn len(&self) -> usize {
        self.header.end - self.header.start
    }
}

/// Splits a maps/smaps header line; `None` for a field line (`Name:  value`) or garbage.
fn parse_header(line: &str) -> Option<(Header, &str)> {
    let mut rest = line;
    let mut next = || {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (tok, tail) = rest.split_at(end);
        rest = tail;
        tok
    };
    let range = next();
    if range.ends_with(':') {
        return None;
    }
    let (a, b) = range.split_once('-')?;
    let start = usize::from_str_radix(a, 16).ok()?;
    let end = usize::from_str_radix(b, 16).ok()?;
    let perms = next();
    let offset = u64::from_str_radix(next(), 16).ok()?;
    let dev = next();
    let inode = next().parse::<u64>().ok()?;
    (end > start).then(|| {
        (
            Header {
                start,
                end,
                perms: perms.to_owned(),
                offset,
                dev: dev.to_owned(),
                inode,
            },
            rest.trim(),
        )
    })
}

/// Every header of a `/proc/self/maps` text.
pub fn parse_headers(maps: &str) -> Vec<Header> {
    maps.lines().filter_map(|l| parse_header(l).map(|(h, _)| h)).collect()
}

/// The distinct file paths a `/proc/self/maps` text maps, in file order. Only the Linux pass
/// pins libraries, so only it asks.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn mapped_paths(maps: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in maps.lines() {
        if let Some((_, path)) = parse_header(line)
            && path.starts_with('/')
        {
            let path = path.strip_suffix(" (deleted)").unwrap_or(path);
            if !out.iter().any(|p| p == path) {
                out.push(path.to_owned());
            }
        }
    }
    out
}

/// The mappings of `/proc/self/smaps` text that are safe to drop: a file path, permissions exactly
/// `r-xp` or `r--p`, and `Anonymous` and `Private_Dirty` both 0 kB.
///
/// The two zero conditions are the crash guard. The executable's RELRO mapping (`.data.rel.ro`,
/// `.got`) is `r--p` after relocation but holds relocated copy-on-write pages; `MADV_DONTNEED`
/// reverts them to the unrelocated file contents and the process dies. Those pages are counted
/// as `Anonymous`/`Private_Dirty`, which is exactly what excludes them. Never weaken either.
pub fn select_clean_file_mappings(smaps: &str) -> Vec<FileMapping> {
    struct Cur {
        map: FileMapping,
        anon: Option<u64>,
        dirty: Option<u64>,
    }
    fn finish(c: Option<Cur>, out: &mut Vec<FileMapping>) {
        if let Some(c) = c
            && c.anon == Some(0)
            && c.dirty == Some(0)
        {
            out.push(c.map);
        }
    }
    let mut out = Vec::new();
    let mut cur: Option<Cur> = None;
    for line in smaps.lines() {
        if let Some((header, path)) = parse_header(line) {
            finish(cur.take(), &mut out);
            let (path, deleted) = match path.strip_suffix(" (deleted)") {
                Some(p) => (p, true),
                None => (path, false),
            };
            let ok = path.starts_with('/') && (header.perms == "r-xp" || header.perms == "r--p");
            cur = ok.then(|| Cur {
                map: FileMapping {
                    header,
                    path: path.to_owned(),
                    deleted,
                },
                anon: None,
                dirty: None,
            });
        } else if let Some(c) = cur.as_mut() {
            let kb = |rest: &str| rest.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
            if let Some(rest) = line.strip_prefix("Anonymous:") {
                c.anon = kb(rest);
            } else if let Some(rest) = line.strip_prefix("Private_Dirty:") {
                c.dirty = kb(rest);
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
    use super::{DISABLE_THP, Header, Released, parse_headers, select_clean_file_mappings};
    use std::collections::HashSet;
    use std::ffi::CString;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};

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

    /// Paths already pinned by a `dlopen`, so each is opened once per process. Never shrinks
    /// (a pinned library is never unloaded); bounded by the libraries the process maps.
    fn pinned() -> &'static Mutex<HashSet<String>> {
        static PINNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
        PINNED.get_or_init(Mutex::default)
    }

    /// Pins `path` in memory if it is a loaded shared object: `RTLD_NOLOAD` loads nothing (a null
    /// result means "not a loaded object", e.g. a data file), and the handle is deliberately never
    /// closed, which holds a reference for the life of the process on top of `RTLD_NODELETE`.
    ///
    /// Only a regular file that starts with the ELF magic is tried: for a path with a slash glibc
    /// opens and reads the file before it looks at the loaded list, and a mapped device node such
    /// as `/dev/dri/renderD128` blocks that read forever (measured: the whole client stopped
    /// drawing after the first pass).
    pub(super) fn pin_library(path: &str) -> bool {
        use std::io::Read;
        let mut magic = [0u8; 4];
        let is_elf = std::fs::metadata(path).is_ok_and(|m| m.is_file())
            && std::fs::File::open(path)
                .and_then(|mut f| f.read_exact(&mut magic))
                .is_ok()
            && magic == *b"\x7fELF";
        let Ok(c) = CString::new(path) else {
            return false;
        };
        if !is_elf {
            return false;
        }
        // SAFETY: dlopen with RTLD_NOLOAD never maps or runs anything; it only looks the file up
        // among the objects already loaded and bumps its reference count. The string is NUL
        // terminated and outlives the call.
        let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD | libc::RTLD_NODELETE) };
        !handle.is_null()
    }

    /// The paths of `maps` that can never be unmapped from now on: the executable itself and
    /// every library that was pinned (now or in an earlier pass).
    fn pin_all(maps: &str) -> HashSet<String> {
        let exe = std::fs::read_link("/proc/self/exe")
            .ok()
            .and_then(|p| p.into_os_string().into_string().ok());
        let mut set = pinned().lock().unwrap_or_else(|e| e.into_inner());
        let mut out = HashSet::new();
        for path in super::mapped_paths(maps) {
            if exe.as_deref() == Some(path.as_str()) || set.contains(&path) {
                out.insert(path);
            } else if pin_library(&path) {
                set.insert(path.clone());
                out.insert(path);
            }
        }
        out
    }

    /// Page-aligned `[start, end)` ranges of the `PT_LOAD` segments the loader mapped for the
    /// executable and for every pinned library. Those cannot be unmapped for the life of the
    /// process; another mapping of the same file (a backtrace symbolizer's, say) can, so a path is
    /// no evidence about a range and this list is.
    pub(super) fn loader_ranges(pinned: &HashSet<String>) -> Vec<(usize, usize)> {
        struct Ctx<'a> {
            pinned: &'a HashSet<String>,
            page: usize,
            out: Vec<(usize, usize)>,
        }
        unsafe extern "C" fn each(info: *mut libc::dl_phdr_info, _size: libc::size_t, data: *mut libc::c_void) -> libc::c_int {
            // SAFETY: dl_iterate_phdr hands a valid info for the duration of the call, and `data`
            // is the `Ctx` passed below.
            let (info, ctx) = unsafe { (&*info, &mut *(data as *mut Ctx)) };
            let name = if info.dlpi_name.is_null() {
                String::new()
            } else {
                // SAFETY: the loader's name is a NUL-terminated string.
                unsafe { std::ffi::CStr::from_ptr(info.dlpi_name) }.to_string_lossy().into_owned()
            };
            // The main program has an empty name; a library counts when it was pinned, under the
            // name it was loaded by or the canonical path /proc/self/maps shows.
            let keep = name.is_empty()
                || ctx.pinned.contains(&name)
                || std::fs::canonicalize(&name)
                    .ok()
                    .and_then(|p| p.into_os_string().into_string().ok())
                    .is_some_and(|p| ctx.pinned.contains(&p));
            if keep && !info.dlpi_phdr.is_null() {
                for i in 0..usize::from(info.dlpi_phnum) {
                    // SAFETY: dlpi_phdr points at dlpi_phnum program headers.
                    let ph = unsafe { &*info.dlpi_phdr.add(i) };
                    if ph.p_type == libc::PT_LOAD {
                        let start = (info.dlpi_addr as usize).wrapping_add(ph.p_vaddr as usize) & !(ctx.page - 1);
                        let end = (info.dlpi_addr as usize)
                            .wrapping_add(ph.p_vaddr as usize)
                            .wrapping_add(ph.p_memsz as usize)
                            .div_ceil(ctx.page)
                            * ctx.page;
                        ctx.out.push((start, end));
                    }
                }
            }
            0
        }
        // SAFETY: sysconf takes a plain integer.
        let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096).max(4096);
        let mut ctx = Ctx { pinned, page, out: Vec::new() };
        // SAFETY: the callback only reads what it is given and writes into `ctx`, which outlives
        // the call.
        unsafe { libc::dl_iterate_phdr(Some(each), &mut ctx as *mut Ctx as *mut libc::c_void) };
        ctx.out
    }

    /// Whether `[start, end)` lies entirely inside one of `ranges`.
    pub(super) fn in_ranges(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
        ranges.iter().any(|&(a, b)| a <= start && end <= b)
    }

    pub(super) fn release_file_pages() -> Released {
        use std::os::unix::fs::MetadataExt;
        let read = |p: &str| std::fs::read_to_string(p).ok();
        // Pin first, select second: a library that is pinned before smaps is read cannot be
        // unloaded (and its range reused by something else) between the two reads.
        let Some(maps) = read("/proc/self/maps") else {
            return Released::default();
        };
        let pinned = pin_all(&maps);
        let ranges = loader_ranges(&pinned);
        let Some(smaps) = read("/proc/self/smaps") else {
            return Released::default();
        };
        let selected = select_clean_file_mappings(&smaps);
        // Re-read right before the calls: a range whose header changed in the meantime is not
        // the one that was selected and gets no DONTNEED.
        let live: HashSet<Header> = read("/proc/self/maps")
            .map(|m| parse_headers(&m).into_iter().collect())
            .unwrap_or_default();
        let pass = PASSES.fetch_add(1, Ordering::Relaxed);
        let exe = std::fs::read_link("/proc/self/exe")
            .ok()
            .and_then(|p| p.into_os_string().into_string().ok());
        let mut exe_discarded = None;
        let mut r = Released::default();
        for m in selected {
            let same_file = std::fs::metadata(&m.path).is_ok_and(|md| md.ino() == m.header.inode);
            let loader_owned = in_ranges(&ranges, m.header.start, m.header.end);
            let discard = !m.deleted && same_file && loader_owned && live.contains(&m.header);
            if discard && exe.as_deref() == Some(m.path.as_str()) {
                // SAFETY: MADV_RANDOM only changes how later faults of this range read ahead; it
                // never changes contents. The range is the executable's own segment (see below).
                unsafe { libc::madvise(m.header.start as *mut libc::c_void, m.len(), libc::MADV_RANDOM) };
                exe_discarded = Some(m.path.clone());
            }
            let advice = if discard {
                libc::MADV_DONTNEED
            } else {
                libc::MADV_PAGEOUT
            };
            // SAFETY: with MADV_DONTNEED the range lies inside a PT_LOAD segment of the
            // executable or of a library pinned above (referenced for the life of the process and
            // NODELETE), so it cannot be unmapped and reused; its header was re-read from
            // /proc/self/maps just now and is unchanged; and it had no anonymous and no privately dirty page when selected. The
            // relro and .data mappings, whose copy-on-write pages DONTNEED would revert to the
            // unrelocated file contents, always have anonymous pages and are never chosen. What
            // is left is clean private file data, which DONTNEED only drops from this process's
            // page table; the next touch reads it from the page cache. Everything else gets
            // MADV_PAGEOUT, which never discards data, so a range that changed since smaps was
            // read loses nothing.
            let rc = unsafe { libc::madvise(m.header.start as *mut libc::c_void, m.len(), advice) };
            if rc == 0 {
                r.mappings += 1;
                r.bytes += m.len() as u64;
            } else {
                tracing::debug!("madvise {:#x}+{} failed", m.header.start, m.len());
            }
        }
        if pass < SMALL_FOLIO_PASSES
            && let Some(path) = exe_discarded
            && let Ok(f) = std::fs::File::open(&path)
        {
            use std::os::fd::AsRawFd;
            // SAFETY: posix_fadvise takes a descriptor we hold open and plain integers; DONTNEED
            // drops only clean page-cache pages no process maps, which are read again on demand.
            unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        }
        r
    }

    /// Passes run so far.
    static PASSES: AtomicU32 = AtomicU32::new(0);

    /// The first passes also take the executable out of the page cache, once its pages are no
    /// longer mapped here, so that what comes back comes back in single pages. Why: the kernel
    /// reads an executable into the page cache in large folios (128 KB to 2 MB, from read-ahead at
    /// start-up), and a fault maps the whole folio around the touched address; the pages resident
    /// in the real scenario came in runs of 32-80 pages, and a Matrix sync (serde and matrix-sdk
    /// code spread over the whole 155 MB text) mapped 27 MB of it each time. With `MADV_RANDOM`
    /// on the segments a fault reads only its own page, and fault-around then maps only pages
    /// already in the cache, i.e. pages this process really ran. Two passes (20 s and 45 s after
    /// start) catch the folios that were mapped again during the first; after that the cache
    /// holds the small pages and evicting them again would only turn each pass into disk reads.
    /// Only the executable: a library's page cache is shared with other processes.
    const SMALL_FOLIO_PASSES: u32 = 2;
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
VmFlags: rd ex mr mw me dw
55d000200000-55d000300000 r--p 00200000 fd:01 100 /usr/bin/app
Size:               1024 kB
Anonymous:            16 kB
Private_Dirty:        16 kB
55d000400000-55d000500000 r--p 00300000 fd:01 100 /usr/bin/app
Anonymous:             0 kB
Private_Dirty:         4 kB
55d000600000-55d000700000 rw-p 00400000 fd:01 100 /usr/bin/app
Anonymous:             0 kB
Private_Dirty:         0 kB
7f0000000000-7f0000010000 r--s 00000000 fd:01 200 /usr/share/x.cache
Anonymous:             0 kB
Private_Dirty:         0 kB
7ffc00000000-7ffc00004000 r--p 00000000 00:00 0 [vvar]
Anonymous:             0 kB
Private_Dirty:         0 kB
7ffc00004000-7ffc00006000 r-xp 00000000 00:00 0 [vdso]
Anonymous:             0 kB
Private_Dirty:         0 kB
55d001000000-55d001100000 rw-p 00000000 00:00 0 [heap]
Anonymous:          1000 kB
Private_Dirty:      1000 kB
7f1000000000-7f1000100000 rw-p 00000000 00:00 0
Anonymous:           100 kB
Private_Dirty:       100 kB
7f2000000000-7f2000100000 r--p 00000000 00:00 0
Anonymous:             0 kB
Private_Dirty:         0 kB
7f3000000000-7f3000002000 r-xp 00000000 fd:01 300 /usr/lib/libc.so.6 (deleted)
Anonymous:             0 kB
Private_Dirty:         0 kB
";

    #[test]
    fn selects_only_clean_file_mappings() {
        let got: Vec<_> = select_clean_file_mappings(SMAPS)
            .into_iter()
            .map(|m| (m.header.start, m.len(), m.path, m.deleted))
            .collect();
        assert_eq!(
            got,
            vec![
                (0x55d000000000, 0x100000, "/usr/bin/app".to_owned(), false),
                (0x7f3000000000, 0x2000, "/usr/lib/libc.so.6".to_owned(), true),
            ]
        );
    }

    #[test]
    fn relro_and_dirty_mappings_stay_out() {
        let paths: Vec<_> = select_clean_file_mappings(SMAPS)
            .into_iter()
            .map(|m| m.header.offset)
            .collect();
        // 0x200000 is the relro mapping (Anonymous 16 kB), 0x300000 has a dirty page.
        assert_eq!(paths, vec![0x1000, 0]);
    }

    #[test]
    fn header_keeps_every_identity_field() {
        let (h, path) = parse_header("7f00-7f10 r-xp 00001000 fd:01 100   /usr/lib/my lib.so").unwrap();
        assert_eq!((h.start, h.end, h.offset, h.inode), (0x7f00, 0x7f10, 0x1000, 100));
        assert_eq!(
            (h.perms.as_str(), h.dev.as_str(), path),
            ("r-xp", "fd:01", "/usr/lib/my lib.so")
        );
        assert!(parse_header("Size:               1024 kB").is_none());
        assert!(parse_header("VmFlags: rd ex mr").is_none());
        let a = parse_headers("1000-2000 r-xp 00000000 fd:01 5 /a\n2000-3000 r--p 00000000 fd:01 5 /a\n");
        let b = parse_headers("1000-2000 r-xp 00000000 fd:01 5 /a\n2000-3000 r--p 00001000 fd:01 5 /a\n");
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], b[0]);
        assert_ne!(a[1], b[1]);
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn mapped_paths_are_distinct_and_strip_deleted() {
        let maps = "1000-2000 r-xp 0 fd:01 5 /a\n2000-3000 r--p 0 fd:01 5 /a\n3000-4000 r--p 0 fd:01 6 /b (deleted)\n4000-5000 rw-p 0 00:00 0 [heap]\n";
        assert_eq!(mapped_paths(maps), vec!["/a", "/b"]);
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_loaded_library_pins_and_a_data_file_does_not() {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let libc_path = mapped_paths(&maps)
            .into_iter()
            .find(|p| p.contains("/libc.so") || p.contains("/libc-"))
            .expect("libc is mapped");
        assert!(linux::pin_library(&libc_path));
        assert!(linux::pin_library(&libc_path), "pinning twice is fine");
        // A device node is never opened: reading one can block forever.
        assert!(!linux::pin_library("/dev/null"));
        assert!(!linux::pin_library("/etc/hostname"));
        assert!(!linux::pin_library("/nonexistent/lib.so"));
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_pass_leaves_the_process_working() {
        let before = release_file_pages();
        assert!(before.mappings > 0);
        // Code and read-only data of this very test binary and of libc were just discarded and
        // fault back in from the page cache.
        let v: Vec<String> = (0..1000).map(|i| format!("{i:>8}")).collect();
        assert_eq!(v.len(), 1000);
        assert!(release_file_pages().mappings > 0);
        assert!(std::fs::read_to_string("/proc/self/maps").is_ok());
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn only_the_loaders_own_segments_get_dontneed() {
        use std::os::fd::AsRawFd;
        let ranges = linux::loader_ranges(&std::collections::HashSet::new());
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let exe = std::fs::read_link("/proc/self/exe").unwrap();
        let exe = exe.to_str().unwrap();
        let own: Vec<_> = parse_headers(&maps)
            .into_iter()
            .zip(maps.lines())
            .filter(|(_, l)| l.ends_with(exe))
            .map(|(h, _)| h)
            .collect();
        assert!(!own.is_empty());
        assert!(own.iter().all(|h| linux::in_ranges(&ranges, h.start, h.end)));
        // A second private read-only mapping of the same file passes every path and inode check,
        // and is not the loader's: it can be unmapped and its range reused.
        let f = std::fs::File::open(exe).unwrap();
        // SAFETY: maps one page of a file we hold open, read-only and private; unmapped below.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
        assert_ne!(p, libc::MAP_FAILED);
        let start = p as usize;
        assert!(!linux::in_ranges(&ranges, start, start + 4096));
        // SAFETY: the mapping created above.
        unsafe { libc::munmap(p, 4096) };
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
