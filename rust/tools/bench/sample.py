"""Reading a process from /proc: what the bench measures, and nothing it starts or stops.

Every function here only reads. CPU is utime+stime in clock ticks, memory comes from
smaps_rollup / smaps, threads from /proc/<pid>/task/*. Thread names contain spaces and parentheses
("Compute Task Pool (0)"), so a stat line is split at its LAST ')'."""
from __future__ import annotations

import os
import re
import time
from pathlib import Path

TICK = os.sysconf("SC_CLK_TCK")
KB = 1024.0
# Online cores: what "% of the whole machine" divides by.
CORES = os.cpu_count() or 1


def _stat_fields(text: str) -> tuple[str, list[str]]:
    a, b = text.index("("), text.rindex(")")
    return text[a + 1 : b], text[b + 2 :].split()


def proc_ticks(pid: int) -> int | None:
    """utime + stime of the whole process (every thread, also the ones that have exited)."""
    try:
        _, f = _stat_fields(Path(f"/proc/{pid}/stat").read_text())
        return int(f[11]) + int(f[12])
    except (OSError, ValueError, IndexError):
        return None


def major_faults(pid: int) -> int | None:
    """Major page faults of the whole process so far (every thread, also the ones that have exited): each one a
    read from disk on the thread that touched the page."""
    try:
        _, f = _stat_fields(Path(f"/proc/{pid}/stat").read_text())
        return int(f[9])
    except (OSError, ValueError, IndexError):
        return None


def major_faults_by_thread(pid: int) -> dict[str, int]:
    """Major page faults of the live threads so far, summed by thread name."""
    out: dict[str, int] = {}
    try:
        tids = os.listdir(f"/proc/{pid}/task")
    except OSError:
        return out
    for tid in tids:
        try:
            name, f = _stat_fields(Path(f"/proc/{pid}/task/{tid}/stat").read_text())
            out[name] = out.get(name, 0) + int(f[9])
        except (OSError, ValueError, IndexError):
            continue
    return dict(sorted(out.items(), key=lambda kv: -kv[1]))


def drop_from_page_cache(path: Path) -> None:
    """posix_fadvise(DONTNEED) on a file: its clean page-cache pages that no process maps are dropped (what
    pa-mem's first two passes do to the executable), so the next reader faults them in from disk."""
    fd = os.open(path, os.O_RDONLY)
    try:
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    finally:
        os.close(fd)


def alive(pid: int) -> bool:
    try:
        _, f = _stat_fields(Path(f"/proc/{pid}/stat").read_text())
        return f[0] != "Z"
    except (OSError, ValueError, IndexError):
        return False


def threads(pid: int) -> dict[int, dict]:
    """tid -> {name, ticks, vol}: cpu ticks and voluntary context switches of each thread."""
    out: dict[int, dict] = {}
    try:
        tids = [int(t) for t in os.listdir(f"/proc/{pid}/task")]
    except OSError:
        return out
    for tid in tids:
        base = f"/proc/{pid}/task/{tid}"
        try:
            name, f = _stat_fields(Path(f"{base}/stat").read_text())
            vol = 0
            for line in Path(f"{base}/status").read_text().splitlines():
                if line.startswith("voluntary_ctxt_switches:"):
                    vol = int(line.split()[1])
                    break
            out[tid] = {"name": name, "ticks": int(f[11]) + int(f[12]), "vol": vol}
        except (OSError, ValueError, IndexError):
            continue
    return out


def memory(pid: int) -> dict[str, float]:
    """MB from smaps_rollup: rss, pss, uss (Private_Clean + Private_Dirty), pss_anon/file/shmem."""
    kv: dict[str, int] = {}
    for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
        m = re.match(r"(\w+):\s+(\d+) kB", line)
        if m:
            kv[m.group(1)] = int(m.group(2))
    mb = lambda k: round(kv.get(k, 0) / KB, 1)  # noqa: E731
    return {
        "rss_mb": mb("Rss"),
        "pss_mb": mb("Pss"),
        "uss_mb": round((kv.get("Private_Clean", 0) + kv.get("Private_Dirty", 0)) / KB, 1),
        "pss_anon_mb": mb("Pss_Anon"),
        "pss_file_mb": mb("Pss_File"),
        "pss_shmem_mb": mb("Pss_Shmem"),
    }


def memory_summary(series: list[dict[str, float]]) -> dict[str, float]:
    """One window's memory from a series of `memory()` readings taken inside it: each figure is the
    MEDIAN of the series (so a periodic page-out that lasts a few seconds does not decide it by where
    the window happens to end), with `<key>_min` / `<key>_max` beside the rss, pss, uss and anon."""
    import statistics

    out: dict[str, float] = {}
    for k in series[0]:
        vals = [m[k] for m in series]
        out[k] = round(statistics.median(vals), 1)
        if k in ("rss_mb", "pss_mb", "uss_mb", "pss_anon_mb"):
            out[k[:-3] + "_min_mb"], out[k[:-3] + "_max_mb"] = min(vals), max(vals)
    out["mem_samples"] = len(series)
    return out


def mappings(pid: int, top: int = 15) -> list[dict]:
    """The `top` largest mappings by PSS (neighbouring mappings of one file are summed)."""
    rows: dict[str, dict] = {}
    cur: str | None = None
    head = re.compile(r"^[0-9a-f]+-[0-9a-f]+ \S+ \S+ \S+ \S+\s*(.*)$")
    for line in Path(f"/proc/{pid}/smaps").read_text().splitlines():
        h = head.match(line)
        if h:
            cur = h.group(1).strip() or "[anon]"
            rows.setdefault(cur, {"name": cur, "pss_kb": 0, "rss_kb": 0})
            continue
        if cur and (line.startswith("Pss:") or line.startswith("Rss:")):
            k, v = line.split(":")
            rows[cur]["pss_kb" if k == "Pss" else "rss_kb"] += int(v.split()[0])
    best = sorted(rows.values(), key=lambda r: -r["pss_kb"])[:top]
    return [{"name": r["name"], "pss_mb": round(r["pss_kb"] / KB, 1), "rss_mb": round(r["rss_kb"] / KB, 1)} for r in best]


def audio_streams(pids: list[int]) -> dict:
    """The PulseAudio / PipeWire connections and streams that belong to `pids` (read-only:
    `pactl list`), with the device each stream is connected to, and the file descriptors of those processes that name a sound
    device directly (ALSA). What the client opened of the sound system, as the sound server sees it."""
    import json
    import subprocess

    def pactl(*args: str):
        try:
            r = subprocess.run(["pactl", "--format=json", *args], capture_output=True, text=True, timeout=10)
            return json.loads(r.stdout) if r.returncode == 0 else None
        except (OSError, ValueError, subprocess.TimeoutExpired):
            return None

    mine = {str(p) for p in pids}
    out: dict = {"clients": [], "sink_inputs": [], "source_outputs": [], "device_fds": []}
    for cl in pactl("list", "clients") or []:
        props = cl.get("properties", {})
        if props.get("application.process.id") in mine:
            out["clients"].append({"app": props.get("application.name", ""), "driver": cl.get("driver", "")})
    sinks = {d["index"]: d["name"] for d in pactl("list", "sinks") or []}
    sources = {d["index"]: d["name"] for d in pactl("list", "sources") or []}
    for key, listing, devices, field in (("sink_inputs", "sink-inputs", sinks, "sink"),
                                         ("source_outputs", "source-outputs", sources, "source")):
        for st in pactl("list", listing) or []:
            props = st.get("properties", {})
            if props.get("application.process.id") in mine:
                out[key].append({
                    "device": devices.get(st.get(field), str(st.get(field))),
                    "media": props.get("media.name", ""),
                    "app": props.get("application.name", ""),
                    "corked": st.get("corked"),
                    "muted": st.get("mute"),
                    "sample_spec": st.get("sample_specification"),
                })
    for pid in pids:
        try:
            for fd in os.listdir(f"/proc/{pid}/fd"):
                try:
                    target = os.readlink(f"/proc/{pid}/fd/{fd}")
                except OSError:
                    continue
                if target.startswith("/dev/snd/") or target.startswith("/dev/video"):
                    out["device_fds"].append(target)
        except OSError:
            continue
    return out


def machine_ticks() -> tuple[int, int]:
    """(busy, total) jiffies of all cpus together; busy excludes idle and iowait."""
    f = [int(x) for x in Path("/proc/stat").read_text().splitlines()[0].split()[1:]]
    idle = f[3] + (f[4] if len(f) > 4 else 0)
    total = sum(f[:8])
    return total - idle, total


class Snapshot:
    """Everything a window needs from its start (or its end)."""

    def __init__(self, pid: int, others: list[int]):
        self.t = time.monotonic()
        self.pid = pid
        self.ticks = proc_ticks(pid)
        self.threads = threads(pid)
        self.family = sum(proc_ticks(p) or 0 for p in others)
        self.machine_busy, _ = machine_ticks()


def window_delta(a: Snapshot, b: Snapshot) -> dict:
    """CPU and wake-up figures of the span between two snapshots."""
    dt = b.t - a.t
    if a.ticks is None or b.ticks is None or dt <= 0:
        return {"error": "process gone"}
    by_name: dict[str, int] = {}
    by_tid_ticks: dict[str, int] = {}
    by_tid_vol: dict[str, int] = {}
    vol = 0
    for tid, t in b.threads.items():
        before = a.threads.get(tid)
        d = t["ticks"] - (before["ticks"] if before else 0)
        dv = t["vol"] - (before["vol"] if before else 0)
        by_name[t["name"]] = by_name.get(t["name"], 0) + d
        by_tid_ticks[f"{t['name']}#{tid}"] = d
        by_tid_vol[f"{t['name']}#{tid}"] = dv
        vol += dv
    pct = lambda ticks: round(ticks / TICK / dt * 100.0, 2)  # noqa: E731
    # The same figure as a share of the WHOLE machine: the gate's unit (2.0 % of every core there is).
    machine = lambda ticks: round(ticks / TICK / dt * 100.0 / CORES, 3)  # noqa: E731
    named = {k: pct(v) for k, v in sorted(by_name.items(), key=lambda kv: -kv[1]) if pct(v) >= 0.01}
    # Per thread id, over the threads alive at the end; `cpu_exited_pct` is what the process total
    # holds beyond them (threads that ended inside the window), so the table always sums to cpu_pct.
    by_tid = {k: pct(v) for k, v in sorted(by_tid_ticks.items(), key=lambda kv: -kv[1]) if pct(v) >= 0.005}
    exited = pct(b.ticks - a.ticks - sum(by_tid_ticks.values()))
    counts: dict[str, int] = {}
    for t in b.threads.values():
        counts[t["name"]] = counts.get(t["name"], 0) + 1
    return {
        "thread_counts": dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))),
        "seconds": round(dt, 2),
        "cpu_pct": pct(b.ticks - a.ticks),
        "cpu_machine_pct": machine(b.ticks - a.ticks),
        "cpu_by_thread": named,
        "cpu_by_tid": by_tid,
        "cpu_exited_pct": exited,
        "vol_ctxt_by_tid_per_s": {k: round(v / dt, 1) for k, v in sorted(by_tid_vol.items(), key=lambda kv: -kv[1]) if v / dt >= 0.1},
        "threads": len(b.threads),
        "vol_ctxt_per_s": round(vol / dt),
        # Everything but this tool's own family (the process, its server, the feeder), as a share
        # of ONE core: 150 means one and a half cores busy elsewhere.
        "machine_busy_pct": pct(b.machine_busy - a.machine_busy - (b.family - a.family)),
    }


# ------------------------------------------------------------------------------------------ memory round
# Where a process's memory is, by mapping: what the memory round (`--timeline`) reads at its marks.


def status(pid: int) -> dict[str, float]:
    """MB from /proc/<pid>/status: rss and its three parts (anon, file, shmem), and the thread count."""
    kv: dict[str, int] = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        m = re.match(r"(VmRSS|RssAnon|RssFile|RssShmem|Threads|VmSwap):\s+(\d+)", line)
        if m:
            kv[m.group(1)] = int(m.group(2))
    return {"rss_mb": round(kv.get("VmRSS", 0) / KB, 1), "anon_mb": round(kv.get("RssAnon", 0) / KB, 1),
            "file_mb": round(kv.get("RssFile", 0) / KB, 1), "shmem_mb": round(kv.get("RssShmem", 0) / KB, 1),
            "swap_mb": round(kv.get("VmSwap", 0) / KB, 1), "threads": kv.get("Threads", 0)}


ARENA = 64 * 1024 * 1024


def smaps_entries(pid: int) -> list[dict]:
    """Every mapping of smaps with its permissions, name and the fields the classes need (kB)."""
    head = re.compile(r"^([0-9a-f]+)-([0-9a-f]+) (\S+) (\S+) \S+ \d+\s*(.*)$")
    out: list[dict] = []
    cur: dict | None = None
    for line in Path(f"/proc/{pid}/smaps").read_text().splitlines():
        h = head.match(line)
        if h:
            cur = {"start": int(h.group(1), 16), "end": int(h.group(2), 16), "perms": h.group(3), "offset": h.group(4),
                   "name": h.group(5).strip(), "rss": 0, "pss": 0, "anon": 0, "file_dirty": 0, "swap": 0}
            out.append(cur)
        elif cur is not None:
            k, _, v = line.partition(":")
            if k == "Rss":
                cur["rss"] = int(v.split()[0])
            elif k == "Pss":
                cur["pss"] = int(v.split()[0])
            elif k == "Anonymous":
                cur["anon"] = int(v.split()[0])
            elif k == "Swap":
                cur["swap"] = int(v.split()[0])
    return out


def classify(pid: int, exe_name: str = "pa-client") -> dict:
    """Mappings sorted into classes, in MB of RSS (and PSS where it differs): the [heap], the glibc arenas (a
    rw-p mapping that starts on a 64 MB boundary together with its ---p tail), thread stacks (a rw-p mapping of up
    to 8.1 MB right after a ---p guard page), other anonymous mappings by size, the executable by section,
    libLLVM, the Vulkan driver, other libraries, memfd / shm / dri (where a GPU driver would show), sqlite files,
    other files. `largest` lists the 12 biggest anonymous mappings that are neither heap, arena nor stack."""
    es = smaps_entries(pid)
    classes: dict[str, dict[str, float]] = {}
    largest: list[dict] = []

    def add(name: str, e: dict) -> None:
        c = classes.setdefault(name, {"rss_mb": 0.0, "pss_mb": 0.0, "anon_mb": 0.0, "maps": 0})
        c["rss_mb"] += e["rss"] / KB
        c["pss_mb"] += e["pss"] / KB
        c["anon_mb"] += e["anon"] / KB
        c["maps"] += 1

    for i, e in enumerate(es):
        n, size = e["name"], e["end"] - e["start"]
        prev = es[i - 1] if i else None
        if n == "[heap]":
            add("heap", e)
        elif n.startswith("[stack"):
            add("main stack", e)
        elif n.startswith("[v") or n == "[uprobes]":
            add("kernel pages", e)
        elif n.startswith("/memfd:") or n.startswith("/dev/shm") or n.startswith("/dev/dri") or n.startswith("/dev/nvidia") or "drm" in n:
            add(f"gpu / memfd / shm ({n.split('/')[-1][:24]})" if n.startswith("/dev/dri") else "memfd / shm", e)
        elif n.startswith("/"):
            base = n.rsplit("/", 1)[-1]
            if "libLLVM" in base:
                add("lib: libLLVM", e)
            elif base.startswith("libvulkan_") or base.startswith("libgallium") or "mesa" in base or base.startswith("libEGL") or base.startswith("libGL"):
                add("lib: GPU driver", e)
            elif exe_name in base:
                add("exe: writable data (relocated, anon)" if e["perms"].startswith("rw") or e["anon"] else
                    ("exe: text (r-xp)" if "x" in e["perms"] else "exe: read-only"), e)
            elif ".sqlite" in base or base.endswith(".db") or "-wal" in base or "-shm" in base:
                add("sqlite files", e)
            elif ".so" in base:
                add("lib: other", e)
            else:
                add("other files", e)
        else:
            # anonymous
            guard_before = prev is not None and prev["perms"] == "---p" and prev["end"] == e["start"]
            nxt = es[i + 1] if i + 1 < len(es) else None
            arena = e["perms"] == "rw-p" and e["start"] % ARENA == 0 and nxt is not None and nxt["perms"] == "---p" and nxt["start"] == e["end"] \
                and size + (nxt["end"] - nxt["start"]) == ARENA
            if e["perms"] == "---p":
                continue
            if arena:
                add("glibc arena (non-main)", e)
            elif guard_before and e["perms"] == "rw-p" and size <= 8 * 1024 * 1024 + 4096:
                add("thread stacks", e)
            elif e["perms"].startswith("rw"):
                b = "<1 MB" if size < 1 << 20 else "1-8 MB" if size < 8 << 20 else ">=8 MB"
                add(f"anon mmap {b}", e)
                if e["rss"] >= 2048:
                    largest.append({"start": hex(e["start"]), "size_mb": round(size / (1 << 20), 1), "rss_mb": round(e["rss"] / KB, 1), "perms": e["perms"]})
            else:
                add("anon other", e)
    largest.sort(key=lambda r: -r["rss_mb"])
    rounded = {k: {kk: (round(vv, 1) if isinstance(vv, float) else vv) for kk, vv in v.items()} for k, v in sorted(classes.items(), key=lambda kv: -kv[1]["rss_mb"])}
    return {"classes": rounded, "largest_anon": largest[:12]}


def thread_names(pid: int) -> dict[str, int]:
    out: dict[str, int] = {}
    for t in threads(pid).values():
        out[t["name"]] = out.get(t["name"], 0) + 1
    return dict(sorted(out.items(), key=lambda kv: (-kv[1], kv[0])))
