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
    vol = 0
    for tid, t in b.threads.items():
        before = a.threads.get(tid)
        by_name[t["name"]] = by_name.get(t["name"], 0) + t["ticks"] - (before["ticks"] if before else 0)
        vol += t["vol"] - (before["vol"] if before else 0)
    pct = lambda ticks: round(ticks / TICK / dt * 100.0, 2)  # noqa: E731
    named = {k: pct(v) for k, v in sorted(by_name.items(), key=lambda kv: -kv[1]) if pct(v) >= 0.01}
    counts: dict[str, int] = {}
    for t in b.threads.values():
        counts[t["name"]] = counts.get(t["name"], 0) + 1
    return {
        "thread_counts": dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))),
        "seconds": round(dt, 2),
        "cpu_pct": pct(b.ticks - a.ticks),
        "cpu_by_thread": named,
        "threads": len(b.threads),
        "vol_ctxt_per_s": round(vol / dt),
        # Everything but this tool's own family (the process, its server, the feeder), as a share
        # of ONE core: 150 means one and a half cores busy elsewhere.
        "machine_busy_pct": pct(b.machine_busy - a.machine_busy - (b.family - a.family)),
    }
