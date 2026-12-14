"""The bench behind scripts/rust-bench.sh (usage and rules are in that script's header)."""
from __future__ import annotations

import argparse
import atexit
import datetime
import fcntl
import hashlib
import json
import os
import random
import re
import shutil
import signal
import socket
import sqlite3
import statistics
import subprocess
import sys
import time
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sample  # noqa: E402

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
RUST = REPO / "rust"
TARGET = RUST / "target" / "perf"
# The pa-client that runs (--bin PATH replaces it; the server and the fixtures always come from TARGET).
CLIENT_BIN = TARGET / "release" / "pa-client"
MEM_EVERY_S = 2.0
WORK = RUST / "target" / "perf-work"
DEV_DB = REPO / "tmp" / "data" / "pixel.db"
PORTS = range(27200, 27300)
ADMIN_TOKEN = "benchadmin12"
LOGIN, PASSWORD = "bench", "benchpass-12345"
# The one monitor the bench may open its window on: PIXEL_BENCH_MONITOR, a connector name ("DP-9") or a
# part of the monitor's description (its serial). The description is the sturdier one: Hyprland renames
# connectors when a dock reconnects. There is no default, so a machine nobody configured starts nothing.
MONITOR = os.environ.get("PIXEL_BENCH_MONITOR", "")
# The gate: the process under GATE_CPU percent of the WHOLE machine (all cores) and GATE_RSS MB of RSS.
GATE_CPU, GATE_RSS = 2.0, 200.0
CORES = sample.CORES
# The client draws motion at 60 frames a second at most, whatever the monitor (MOTION_HZ in
# rust/crates/pa-world-render/src/pace.rs): an active window that drew more than this fails the gate.
ACTIVE_MAX_FPS = 62.0
# This desktop is rarely quiet: the person at it runs builds and test suites (load average 20-60 on
# 16 cores) and a periodic job burns about three cores for half a minute. A window is therefore
# invalid only when the rest of the machine used more than half of it (8 cores); before each window the
# bench waits up to two minutes for a calmer moment (under 3 cores, `QUIET_PCT`), and every window
# records `machine_busy_pct`, so a reader can see what a number was taken under.
BUSY_LIMIT_PCT = 800.0
QUIET_PCT = 300.0
MATRIX_USER, MATRIX_PASSWORD = "alice", "benchpw"
HIDE_WORKSPACE = "special:benchhide"
# "active": the own avatar walks between two far tiles of uponu, a new target every 3 s (the figure is
# redirected before it arrives, so it never stands), and the window is paced as a focused one: both are
# the client's PIXEL_RS_ACTIVE (probe.rs).
ACTIVE_TARGETS = ((6, 45), (50, 45))
# A window of "active" is valid only when the client chose the motion tier on at least this share
# of its passes: the proof that it paced as a window in use does.
ACTIVE_MOTION_SHARE = 0.9

# ------------------------------------------------------------------------------------------ scenarios


@dataclass
class Run:
    """What a scenario's hooks may use: the isolated world one scenario runs in."""

    scenario: "Scenario"
    dir: Path
    port: int
    agents: int
    size: tuple[int, int]
    server_env: dict[str, str] = field(default_factory=dict)
    client_env: dict[str, str] = field(default_factory=dict)
    agent_token: str = ""
    server: subprocess.Popen | None = None
    client: subprocess.Popen | None = None
    # Ports held by lock files for the life of the run (closed with the run), and what the fixtures
    # said about themselves.
    lock_fds: list[int] = field(default_factory=list)
    fixtures: dict[str, str] = field(default_factory=dict)
    audio: dict = field(default_factory=dict)
    # Extra arguments of the homeserver fixture for the `account` part (`--account-args`).
    account_args: list[str] = field(default_factory=list)
    bus_dir: Path | None = None

    @property
    def db(self) -> Path:
        return self.dir / "data" / "pixel.db"

    @property
    def url(self) -> str:
        return f"http://127.0.0.1:{self.port}"


@dataclass
class Scenario:
    """A scenario is data plus small hooks, in the order a run goes through them:
    `db` edit the world's copy before the server opens it, `before_client` run once the server
    and the account exist (env of the client may still be changed), `after_client` run once the
    client's window is placed. A hook that starts a process registers it with `spawn`."""

    doc: str
    agents: int = 0
    pets: bool = True
    # The client must prove, from itself, that it holds a Mumble session / a syncing Matrix session
    # (stats.rs), or a window of this scenario is invalid.
    mumble: bool = False
    matrix: bool = False
    # The window is moved to a workspace that is not shown, and must be found there.
    hidden: bool = False
    # The window must have run the motion tier (see ACTIVE_MOTION_SHARE).
    active: bool = False
    # What the owner's session has that the daily fixture does not (the memory round, `--with` / `--without`):
    # a secret store, so Matrix runs on the sqlite stores; a real account on the homeserver (hundreds of rooms,
    # members, avatars, pictures, encrypted rooms); the docks open on a room (PIXEL_RS_USE).
    keyring: bool = False
    account: bool = False
    ui: bool = False
    db: list[Callable[[Path], None]] = field(default_factory=list)
    before_client: list[Callable[[Run], None]] = field(default_factory=list)
    after_client: list[Callable[[Run], None]] = field(default_factory=list)


def edit_db(db: Path, sql: str) -> None:
    con = sqlite3.connect(db)
    con.execute(sql)
    con.commit()
    con.close()


def start_agents(run: Run) -> None:
    if run.agents:
        spawn(
            ["node", str(HERE / "feed.mjs"), f"ws://127.0.0.1:{run.port}/feed", run.agent_token, str(run.agents), LOGIN],
            env=clean_env(), log=run.dir / "feed.log",
        )


def start_fixture(run: Run, name: str, binary: str, extra: list[str], wait_for: list[str]) -> int:
    """A fixture server of the bench (`pa-bench-fixtures`) on a port of its own, in a process of its
    own. Its first stdout lines are `listening <addr>` and, for Mumble, `fingerprint <sha256/..>`."""
    port, fd = free_port()
    run.lock_fds.append(fd)
    log = run.dir / f"{name}.log"
    spawn([str(TARGET / "release" / binary), "--port", str(port), *extra], env=clean_env(), log=log)
    end = time.time() + 30
    while time.time() < end:
        text = log.read_text(errors="replace") if log.exists() else ""
        lines = dict(l.split(" ", 1) for l in text.splitlines() if " " in l)
        if f"127.0.0.1:{port}" in lines.get("listening", "") and all(k in lines for k in wait_for):
            run.fixtures.update({f"{name}_{k}": v for k, v in lines.items()})
            return port
        time.sleep(0.1)
    raise SystemExit(f"the {name} fixture did not start (see {log})")


def fixture_mumble(run: Run) -> None:
    """Mumble from the files the client itself reads (mumble.json, comms-prefs.json, trusted-certs.json):
    a Murmur on loopback with four users who say nothing, the microphone off."""
    cfg = run.dir / "config"
    cfg.mkdir(parents=True, exist_ok=True)
    mport = start_fixture(run, "murmur", "bench-murmur", [], ["fingerprint"])
    (cfg / "mumble.json").write_text(json.dumps({
        "host": "127.0.0.1", "port": mport, "username": "bench", "channel": "", "autoConnect": True}))
    (cfg / "comms-prefs.json").write_text(json.dumps({"pa-mb-enabled": "1", "pa-mb-micon": "0"}))
    (cfg / "trusted-certs.json").write_text(json.dumps({"127.0.0.1": [run.fixtures["murmur_fingerprint"]]}))


BUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={sock}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
"""


def fixture_keyring(run: Run) -> None:
    """A secret store the unmodified client accepts, so its Matrix session runs on the sqlite stores of a
    signed-in desktop and not on in-memory ones: a private session bus (a dbus-daemon of the run, with no
    service directory, so nothing can be activated on it) and the fake org.freedesktop.secrets of
    `secrets.py` on it. The client's DBUS_SESSION_BUS_ADDRESS is that bus; the person's is never used."""
    # A unix socket path is at most 107 bytes, and a run's directory below perf-work is nearly that long already.
    import tempfile

    run.bus_dir = Path(tempfile.mkdtemp(prefix="pab-"))
    sock = run.bus_dir / "bus.sock"
    (run.dir / "bus.conf").write_text(BUS_CONFIG.format(sock=sock))
    log = run.dir / "bus.log"
    spawn(["dbus-daemon", "--config-file", str(run.dir / "bus.conf"), "--nofork"], env=clean_env(), log=log)
    end = time.time() + 10
    while not sock.exists() and time.time() < end:
        time.sleep(0.05)
    if not sock.exists():
        raise SystemExit(f"the private session bus did not start (see {log})")
    addr = f"unix:path={sock}"
    slog = run.dir / "secrets.log"
    spawn([sys.executable, str(HERE / "secrets.py"), addr], env=clean_env(), log=slog)
    end = time.time() + 15
    while time.time() < end:
        if "ready" in (slog.read_text(errors="replace") if slog.exists() else ""):
            run.client_env["DBUS_SESSION_BUS_ADDRESS"] = addr
            return
        time.sleep(0.1)
    raise SystemExit(f"the fake secret service did not start (see {slog})")


def fixture_matrix(run: Run) -> None:
    """Matrix signed in by the client's own login command (`PIXEL_RS_MATRIX_LOGIN`, stats.rs): a
    homeserver with forty rooms."""
    args = ["--rooms", "40", "--messages", "250", "--message-every", "20"]
    if run.scenario.account:
        args = ["--profile", "real", *run.account_args]
    hport = start_fixture(run, "homeserver", "bench-homeserver", args, [])
    run.client_env["PIXEL_RS_MATRIX_LOGIN"] = f"http://127.0.0.1:{hport} {MATRIX_USER} {MATRIX_PASSWORD}"


def fixtures(run: Run) -> None:
    """The daily state's two other servers, and the client's way to them."""
    if run.scenario.keyring:
        fixture_keyring(run)
    if run.scenario.mumble:
        fixture_mumble(run)
    if run.scenario.matrix:
        fixture_matrix(run)
    if run.scenario.ui:
        run.client_env["PIXEL_RS_USE"] = str(USE_ROOMS)


def edit_layout(db: Path, change: Callable[[dict], None]) -> None:
    """Rewrite the stored uponu map (the world's copy, before the server opens it)."""
    con = sqlite3.connect(db)
    (data,) = con.execute("select data from layouts where name='uponu'").fetchone()
    d = json.loads(data)
    change(d)
    con.execute("update layouts set data=? where name='uponu'", (json.dumps(d),))
    con.commit()
    con.close()


def no_furniture(db: Path) -> None:
    edit_layout(db, lambda d: d.update(furniture=[]))


def void_map(db: Path) -> None:
    """Twenty-five ground cells around the spawn and nothing else: no furniture, decals, images,
    texts or walls."""
    def change(d: dict) -> None:
        cols = d["cols"]
        keep = {(c, r) for c in range(31, 36) for r in range(38, 43)}
        d["tiles"] = [t if (i % cols, i // cols) in keep else -1 for i, t in enumerate(d["tiles"])]
        for k in ("furniture", "decals", "images", "texts"):
            d[k] = []
        d.pop("walls", None)
    edit_layout(db, change)


def active_use(run: Run) -> None:
    """The window in use: paced as a focused one (the bench never takes the keyboard focus) and the own
    avatar walking all the time, so the motion tier holds."""
    run.client_env["PIXEL_RS_ACTIVE"] = ";".join(f"{c},{r}" for c, r in ACTIVE_TARGETS)


def hide_window(run: Run) -> None:
    """The daily state on a workspace that is not shown: unpinned, then sent to a special workspace
    that nobody toggles."""
    assert run.client is not None
    c = hypr_client(run.client.pid)
    if not c:
        return
    addr = c["address"]
    prev = (hypr_json("activewindow") or {}).get("address")
    hypr("dispatch", f"hl.dsp.window.pin({{ action = 'disable', window = 'address:{addr}' }})")
    hypr("dispatch", f"hl.dsp.window.move({{ workspace = '{HIDE_WORKSPACE}', follow = false, window = 'address:{addr}' }})")
    if prev and prev != addr:
        hypr("dispatch", f"hl.dsp.focus({{ window = 'address:{prev}' }})")
    time.sleep(1.0)
    say(f"  window hidden: {hide_state(run.client.pid)}")


def hide_state(pid: int) -> str:
    c = hypr_client(pid)
    return "no window" if not c else f"workspace {c['workspace']['name']}, hidden={c.get('hidden')}, pinned={c.get('pinned')}"


SCENARIOS: dict[str, Scenario] = {
    "still": Scenario("standing in uponu, the world's pets, no agents"),
    "agents8": Scenario("standing in uponu, the world's pets, 8 agents kept working over /feed", agents=8,
                        after_client=[start_agents]),
    "daily": Scenario("the owner's day: agents8 with Mumble connected (nobody talking, microphone off), Matrix signed in "
                      "and syncing (40 rooms, a message every 20 s), every panel closed, window shown and not focused",
                      agents=8, mumble=True, matrix=True, before_client=[fixtures], after_client=[start_agents]),
    # The sub-scenarios the attribution of the daily state relied on: one ingredient at a time.
    "active": Scenario("the owner USING the client: daily, paced as a focused window (PIXEL_RS_ACTIVE) with the own "
                       "avatar walking all the time, so the window draws at the monitor's refresh rate",
                       agents=8, mumble=True, matrix=True, active=True, before_client=[fixtures, active_use],
                       after_client=[start_agents]),
    "bare": Scenario("no pets, no agents: the world standing still", pets=False),
    "pets": Scenario("the world's pets, no agents (the same world as still, under the name the attribution used)"),
    "ag8": Scenario("8 agents kept working over /feed, no pets", agents=8, pets=False, after_client=[start_agents]),
    "ag8mm": Scenario("8 agents, Mumble connected and Matrix syncing, no pets (daily without the pets)",
                      agents=8, pets=False, mumble=True, matrix=True, before_client=[fixtures],
                      after_client=[start_agents]),
    "floorbare": Scenario("the floor only: no furniture, no pets, no agents", pets=False, db=[no_furniture]),
    "voidmap": Scenario("a void map: 25 ground cells and nothing else, no pets, no agents", pets=False, db=[void_map]),
    "hidden": Scenario("daily, with the window on a workspace that is not shown (informational)",
                       agents=8, mumble=True, matrix=True, hidden=True, before_client=[fixtures],
                       after_client=[start_agents]),
}
GATE_DEFAULT = "daily,active"
# The memory round: the heaviest combination (`real`) is daily plus everything the owner's session has that the
# daily fixture lacks. `--with` adds and `--without` removes one part at a time, on any scenario.
SCENARIOS["real"] = Scenario(
    "the owner's session as far as a bench can have it: daily + a secret store (Matrix on its sqlite stores) + a real "
    "account (hundreds of rooms, members, avatars, pictures, encrypted rooms) + the Matrix and Mumble docks open on a "
    "room, the emoji picker used + paced as a focused window with the avatar walking",
    agents=8, mumble=True, matrix=True, active=True, keyring=True, account=True, ui=True)
# Rooms a person at the docks opens one after another in the `ui` part (PIXEL_RS_USE, 25 s each).
USE_ROOMS = 8
# The memory rounds the gate judges by RSS at every mark (`real` restored on its own stores, as a day starts):
# `--gate` runs GATE_REAL after daily and active, `--walk` runs LONG_WALK (60 rooms opened one after another).
GATE_REAL = {"name": "real", "restart_after": 230.0, "timeline": 10.0, "marks": "1,3,6,10", "env": []}
LONG_WALK = {"name": "real", "restart_after": 200.0, "timeline": 25.0, "marks": "3,7,10,15,20,25",
             "env": ["PIXEL_RS_USE=60"]}
TOGGLES = ("keyring", "account", "ui", "active", "mumble", "matrix", "pets", "agents", "audio")


def toggled(sc: Scenario, add: list[str], drop: list[str]) -> Scenario:
    """`sc` with parts switched on (`--with`) or off (`--without`). Hooks are rebuilt from the flags."""
    import dataclasses

    for t in (*add, *drop):
        if t not in TOGGLES:
            raise SystemExit(f"unknown part {t!r}; known: {', '.join(TOGGLES)}")
    f = {k: getattr(sc, k) for k in ("keyring", "account", "ui", "active", "mumble", "matrix", "pets")}
    f.update({k: True for k in add if k in f})
    f.update({k: False for k in drop if k in f})
    agents = 0 if "agents" in drop else (sc.agents or (8 if "agents" in add else 0))
    before = [fixtures] if (f["keyring"] or f["mumble"] or f["matrix"] or f["ui"]) else []
    if f["active"]:
        before.append(active_use)
    return dataclasses.replace(sc, agents=agents, before_client=before, after_client=[start_agents] if agents else [], **f)


# ------------------------------------------------------------------------------------------ processes

children: dict[int, subprocess.Popen] = {}


def say(msg: str) -> None:
    print(msg, file=sys.stderr, flush=True)


def clean_env() -> dict[str, str]:
    """The tool's own environment minus every PIXEL_ variable: a run never inherits a deployment."""
    return {k: v for k, v in os.environ.items() if not k.startswith("PIXEL_")}


def spawn(argv: list[str], *, env: dict[str, str], log: Path, cwd: Path = REPO) -> subprocess.Popen:
    log.parent.mkdir(parents=True, exist_ok=True)
    p = subprocess.Popen(argv, env=env, cwd=cwd, stdout=open(log, "wb"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
    children[p.pid] = p
    return p


def stop(p: subprocess.Popen, grace: float = 6.0) -> None:
    """SIGTERM, then SIGKILL, on exactly this PID."""
    if p.poll() is None:
        try:
            p.terminate()
            p.wait(timeout=grace)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait(timeout=5)
        except ProcessLookupError:
            pass
    children.pop(p.pid, None)


def stop_all() -> None:
    for p in list(children.values()):
        try:
            stop(p, 3.0)
        except Exception:
            pass


atexit.register(stop_all)


def _die(signum, _frame):  # noqa: ANN001
    stop_all()
    raise SystemExit(128 + signum)


for _s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
    signal.signal(_s, _die)


def tagged_pids(tag: str) -> list[int]:
    """The processes whose environment carries this run's unique PIXEL_RS_STATS path."""
    needle = f"PIXEL_RS_STATS={tag}".encode()
    out = []
    for d in os.listdir("/proc"):
        if d.isdigit() and int(d) != os.getpid():
            try:
                if needle in Path(f"/proc/{d}/environ").read_bytes().split(b"\0"):
                    out.append(int(d))
            except OSError:
                continue
    return out


def kill_tagged(tag: str) -> None:
    """The client starts itself again (its reconnect curtain reloads the app once the server answers
    after a lost link), and that successor is not our child. Its environment carries this run's
    unique PIXEL_RS_STATS path, which is how it is told from every other pa-client: stop exactly
    the processes that carry it, by PID."""
    mine = tagged_pids(tag)
    for sig in (signal.SIGTERM, signal.SIGKILL):
        for pid in mine:
            try:
                os.kill(pid, sig)
            except ProcessLookupError:
                pass
        time.sleep(1.5 if sig == signal.SIGTERM else 0)


# ------------------------------------------------------------------------------------------ desktop


def hypr(*args: str) -> str:
    try:
        return subprocess.run(["hyprctl", *args], capture_output=True, text=True, timeout=5).stdout
    except (OSError, subprocess.TimeoutExpired):
        return ""


def hypr_json(*args: str):
    try:
        return json.loads(hypr(*args, "-j"))
    except json.JSONDecodeError:
        return None


def hypr_client(pid: int) -> dict | None:
    for c in hypr_json("clients") or []:
        if c.get("pid") == pid:
            return c
    return None


def monitor() -> dict | None:
    if not MONITOR:
        return None
    found = [m for m in hypr_json("monitors") or [] if m["name"] == MONITOR or MONITOR in m.get("description", "")]
    return found[0] if len(found) == 1 else None


def refresh_hz() -> float | None:
    m = monitor()
    return round(m["refreshRate"], 2) if m else None


def place_window(pid: int, size: tuple[int, int], secs: float = 90.0) -> tuple[bool, str]:
    """Floating on MONITOR's active workspace at `size`, found by PID. The window takes focus when it
    maps (Hyprland's default), so the window that had it is given it straight back; the pointer is
    never moved (`follow = false`, and the cursor position is compared before and after)."""
    mon = monitor()
    if mon is None:
        return False, f"no monitor {MONITOR!r}"
    before = hypr_json("activewindow") or {}
    cursor = hypr("cursorpos").strip()
    ws = mon["activeWorkspace"]["id"]
    w, h = size
    end = time.time() + secs
    while time.time() < end:
        c = hypr_client(pid)
        if c and c.get("mapped", True):
            addr = c["address"]
            prev = before.get("address")
            if prev and prev != addr:
                hypr("dispatch", f"hl.dsp.focus({{ window = 'address:{prev}' }})")
            for d in (
                f"hl.dsp.window.float({{ action = 'enable', window = 'address:{addr}' }})",
                f"hl.dsp.window.move({{ workspace = '{ws}', follow = false, window = 'address:{addr}' }})",
                # Pinned: the window stays on its monitor whichever workspace the person there switches to.
                f"hl.dsp.window.pin({{ action = 'enable', window = 'address:{addr}' }})",
                f"hl.dsp.window.resize({{ x = {w}, y = {h}, relative = false, window = 'address:{addr}' }})",
                f"hl.dsp.window.move({{ x = {mon['x'] + max(0, (mon['width'] - w) // 2)}, y = {mon['y'] + 28}, relative = false, window = 'address:{addr}' }})",
            ):
                hypr("dispatch", d)
            time.sleep(0.5)
            now = hypr_json("activewindow") or {}
            if prev and now.get("address") == addr:
                hypr("dispatch", f"hl.dsp.focus({{ window = 'address:{prev}' }})")
            c = hypr_client(pid)
            if c and c["size"] == [w, h] and c["floating"] and c["workspace"]["id"] == ws:
                if not c.get("pinned"):
                    say("  window: could not be pinned; it will be hidden when the workspace changes")
                moved = "" if hypr("cursorpos").strip() == cursor else " (the cursor position changed meanwhile: the bench never moves it, the person at the machine may have)"
                return True, f"placed{moved}"
        time.sleep(0.05)
    return False, "the window did not map or could not be placed"


def placed_or_stop(client: subprocess.Popen, size: tuple[int, int]) -> str:
    """`place_window`, and a window that could not be put on MONITOR is closed at once: Hyprland maps a
    new window tiled and focused on the monitor the person is using, so leaving it there for the length
    of a run would take their screen and their keyboard."""
    ok, why = place_window(client.pid, size)
    if not ok:
        stop(client)
        raise SystemExit(f"the client's window: {why}; the client was stopped (the bench only ever uses {MONITOR})")
    return why


def require_monitor() -> None:
    """Before anything is started: no MONITOR (not named, unplugged, or matching more than one) means no run."""
    if monitor() is None:
        names = "; ".join(f"{m['name']} = {m.get('description', '')}" for m in hypr_json("monitors") or [])
        what = f"PIXEL_BENCH_MONITOR={MONITOR!r} matches no single monitor" if MONITOR else "PIXEL_BENCH_MONITOR is not set"
        raise SystemExit(f"{what} (there are: {names}); the bench opens its window on that monitor and nowhere else")


def desktop_problem(pid: int | None, expect_hidden: bool = False) -> str | None:
    """Why a measurement here would be a lie: a locked session, a monitor asleep, a window that is
    not on the screen. None when the window is drawn. With `expect_hidden` (the scenario that wants
    its window away) the question is reversed: the window must be on the workspace nobody shows."""
    sid = os.environ.get("XDG_SESSION_ID", "")
    r = subprocess.run(["loginctl", "show-session", sid, "-p", "LockedHint", "--value"] if sid else ["loginctl", "show-session", "-p", "LockedHint", "--value"],
                       capture_output=True, text=True)
    if r.stdout.strip() == "yes":
        return "the session is locked"
    if not os.environ.get("HYPRLAND_INSTANCE_SIGNATURE"):
        return None
    mons = hypr_json("monitors") or []
    if any(m.get("dpmsStatus") is False for m in mons):
        return "a monitor is off (dpms)"
    if pid is not None:
        c = hypr_client(pid)
        if c is None:
            return "the window is not on any workspace"
        if expect_hidden:
            m = next((m for m in mons if m["id"] == c.get("monitor")), None)
            shown = m is not None and m.get("specialWorkspace", {}).get("name") == c["workspace"]["name"]
            if not c["workspace"]["name"].startswith("special:") or shown:
                return "the window is not hidden"
            return None
        if c.get("hidden") or not c.get("mapped", True):
            return "the window is hidden"
        m = next((m for m in mons if m["id"] == c.get("monitor")), None)
        if m is None or (m["activeWorkspace"]["id"] != c["workspace"]["id"] and not c.get("pinned")):
            return "the window's workspace is not shown on its monitor"
    return None


# ------------------------------------------------------------------------------------------ build


def build() -> None:
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET), PATH=f"{Path.home()}/.cargo/bin:{os.environ['PATH']}")
    say(f"building pa-server, pa-client and the fixtures (release) into {TARGET}")
    r = subprocess.run(["cargo", "build", "--release", "-p", "pa-server", "-p", "pa-client", "-p", "pa-bench-fixtures"], cwd=RUST, env=env)
    if r.returncode:
        raise SystemExit("the build failed")


# ------------------------------------------------------------------------------------------ world


def free_port() -> tuple[int, int]:
    """A port in 27200-27299 nothing listens on, held by a lock file so a second bench cannot take it."""
    (WORK / "ports").mkdir(parents=True, exist_ok=True)
    order = list(PORTS)
    random.shuffle(order)
    for port in order:
        fd = os.open(WORK / "ports" / f"{port}.lock", os.O_CREAT | os.O_RDWR, 0o644)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            os.close(fd)
            continue
        with socket.socket() as s:
            if s.connect_ex(("127.0.0.1", port)) == 0:
                os.close(fd)
                continue
        return port, fd
    raise SystemExit("no free port in 27200-27299")


def wait_health(port: int, p: subprocess.Popen, secs: float = 90.0) -> bool:
    end = time.time() + secs
    while time.time() < end and p.poll() is None:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as r:
                if r.status == 200:
                    return True
        except Exception:
            time.sleep(0.25)
    return False


def copy_world(dst: Path) -> None:
    """A copy of the dev world (ro: the original is never written, never locked for writing)."""
    dst.parent.mkdir(parents=True, exist_ok=True)
    if not DEV_DB.exists():
        raise SystemExit(f"no dev world at {DEV_DB}")
    src = sqlite3.connect(f"file:{DEV_DB}?mode=ro", uri=True)
    out = sqlite3.connect(dst)
    src.backup(out)
    out.close()
    src.close()


def make_account(port: int) -> None:
    """Presenting the admin token creates the account; its agent token is what /feed wants."""
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}/desktop/token",
        data=json.dumps({"username": LOGIN, "password": PASSWORD, "token": ADMIN_TOKEN}).encode(),
        headers={"content-type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=15) as r:
        json.load(r)


def agent_token(db: Path) -> str:
    con = sqlite3.connect(db)
    row = con.execute("SELECT agent_token FROM users WHERE user_id = ?", (LOGIN,)).fetchone()
    con.close()
    if not row:
        raise SystemExit("the bench account has no agent token")
    return row[0]


def read_stats(path: Path) -> dict | None:
    try:
        return json.loads(path.read_text())
    except (OSError, json.JSONDecodeError):
        return None


# ------------------------------------------------------------------------------------------ windows


def machine_busy(pid: int, others: list[int], seconds: float) -> float:
    """What the rest of the machine used over `seconds`, % of one core."""
    a = sample.Snapshot(pid, [pid, *others])
    time.sleep(seconds)
    return sample.window_delta(a, sample.Snapshot(pid, [pid, *others])).get("machine_busy_pct", 0.0)


def wait_quiet(pid: int, others: list[int], limit: float, secs: float = 120.0) -> float | None:
    """Wait for a moment when the rest of the machine is under `limit` (sampled over 5 s), so a
    window does not start inside the desktop's periodic job. Gives up after `secs` and measures
    anyway: the window is then judged on what it saw. Returns the last reading."""
    end = time.time() + secs
    busy = None
    while time.time() < end:
        busy = machine_busy(pid, others, 5.0)
        if busy <= limit:
            return busy
        say(f"  waiting for a quiet machine ({busy / 100:.1f} cores busy elsewhere)")
    return busy


def proof(c: dict | None) -> tuple[str, str]:
    """What the client says about its two connections (stats.rs); absent when it says nothing."""
    c = c or {}
    return c.get("mumble", "absent"), c.get("matrix", "absent")


def measure_window(pid: int, others: list[int], seconds: float, stats: Path | None, busy_limit: float,
                   require: tuple[str, ...] = (), hidden: bool = False, active: bool = False) -> dict:
    """One window: counters and /proc at its start and end, the desktop checked at both ends.
    `require` names the connections ("mumble", "matrix") the client must report at both ends."""
    problems: list[str] = []
    p = desktop_problem(pid if stats else None, hidden)
    if p:
        problems.append(p)
    family = [pid, *others]
    s0, c0 = sample.Snapshot(pid, family), (read_stats(stats) if stats else None)
    # Memory is read every MEM_EVERY_S inside the window and reported as the median: pa-mem's page-out
    # passes take 23-26 MB off the rss for 12-15 s every minute, so one reading at the window's end
    # decided the figure by where the window happened to stop.
    series: list[dict] = []
    end = time.monotonic() + seconds
    while True:
        if sample.alive(pid):
            try:
                series.append(sample.memory(pid))
            except OSError:
                pass
        left = end - time.monotonic()
        if left <= 0:
            break
        time.sleep(min(MEM_EVERY_S, left))
    if not sample.alive(pid) or not series:
        return {"valid": False, "reason": "the process died (see client_log_tail)", "error": "process gone"}
    s1, c1 = sample.Snapshot(pid, family), (read_stats(stats) if stats else None)
    w = sample.window_delta(s0, s1)
    p = desktop_problem(pid if stats else None, hidden)
    if p and p not in problems:
        problems.append(p)
    w.update(sample.memory_summary(series))
    w["rss_start_mb"] = series[0]["rss_mb"]
    w["top_mappings"] = sample.mappings(pid)
    if c0 and c1 and c1["at"] > c0["at"]:
        span = c1["at"] - c0["at"]
        w["frames_per_s"] = round((c1["frames"] - c0["frames"]) / span, 2)
        w["passes_per_s"] = round((c1["passes"] - c0["passes"]) / span, 2)
        w["frames"], w["passes"] = c1["frames"] - c0["frames"], c1["passes"] - c0["passes"]
        if "late_frames" in c1 and "late_frames" in c0:
            w["late_frames"] = c1["late_frames"] - c0["late_frames"]
        if w["frames_per_s"] > 0 and "cpu_pct" in w:
            w["ms_per_frame"] = round(w["cpu_pct"] / 100.0 / w["frames_per_s"] * 1000.0, 2)
        w["tiers"] = {k: v - c0["tiers"].get(k, 0) for k, v in c1["tiers"].items() if v - c0["tiers"].get(k, 0)}
        if w["tiers"]:
            w["motion_share"] = round(w["tiers"].get("motion", 0) / sum(w["tiers"].values()), 3)
    # Proven from the client itself, at both ends of the window.
    (m0, x0), (m1, x1) = proof(c0), proof(c1)
    w["mumble"] = "connected" if m0 == m1 == "connected" else "absent"
    w["matrix"] = "syncing" if x0 == x1 == "syncing" else "absent"
    if c1:
        w["mumble_detail"], w["matrix_detail"] = c1.get("mumble_detail"), c1.get("matrix_detail")
    if "mumble" in require and w["mumble"] != "connected":
        problems.append("mumble is absent")
    if "matrix" in require and w["matrix"] != "syncing":
        problems.append("matrix is not syncing")
    if active and w.get("motion_share", 0.0) < ACTIVE_MOTION_SHARE:
        problems.append(f"the window did not run the motion tier (motion on {w.get('motion_share', 0) * 100:.0f} % of passes, "
                        f"tiers {w.get('tiers')}): it was not paced as a window in use")
    if w.get("machine_busy_pct", 0) > busy_limit:
        problems.append(f"other processes used {w['machine_busy_pct'] / 100:.1f} cores")
    w["valid"] = not problems
    if problems:
        w["reason"] = "; ".join(problems)
    return w


MEDIAN_KEYS = ["cpu_pct", "cpu_machine_pct", "motion_share", "ms_per_frame", "rss_mb", "rss_min_mb", "rss_max_mb", "pss_mb", "uss_mb", "pss_anon_mb", "pss_file_mb", "pss_shmem_mb", "threads",
               "vol_ctxt_per_s", "machine_busy_pct", "frames_per_s", "passes_per_s"]


def medians(windows: list[dict]) -> dict:
    good = [w for w in windows if w.get("valid")]
    use = good or [w for w in windows if "cpu_pct" in w]
    out: dict = {"valid_windows": len(good), "windows": len(windows)}
    out["mumble"] = "connected" if use and all(w.get("mumble") == "connected" for w in use) else "absent"
    out["matrix"] = "syncing" if use and all(w.get("matrix") == "syncing" for w in use) else "absent"
    for k in MEDIAN_KEYS:
        vals = [w[k] for w in use if k in w]
        if vals:
            out[k] = round(statistics.median(vals), 2)
    return out


def run_windows(pid: int, others: list[int], stats: Path | None, a, require: tuple[str, ...] = (), hidden: bool = False,
                active: bool = False) -> list[dict]:
    """`a.windows` valid windows in a row. A window that came out invalid (the machine was busy, the
    session locked) is kept in the result with its reason and measured again, up to `a.retries`
    times in all. Before each window the bench waits for a quiet machine. A client that restarts
    itself (its reconnect curtain reloads the app once the server answers after a lost link) is
    followed to its successor, and the window it interrupted is kept as invalid."""
    out: list[dict] = []
    valid = retries = 0
    while valid < a.windows:
        if a.busy_limit < 1e6:
            wait_quiet(pid, others, min(a.busy_limit, QUIET_PCT))
        say(f"  window {valid + 1}/{a.windows} ({a.window:.0f} s)")
        if sample.alive(pid):
            w = measure_window(pid, others, a.window, stats, a.busy_limit, require, hidden, active)
        else:
            w = {"valid": False, "reason": "the process died (see client_log_tail)", "error": "process gone"}
        out.append(w)
        if "error" in w:
            heir = [p for p in tagged_pids(str(stats)) if p != pid and sample.alive(p)] if stats else []
            if not heir:
                break
            say(f"  the client restarted itself: now pid {heir[0]}")
            pid = heir[0]
            w["reason"] += f"; the client restarted itself, followed to pid {pid}"
            time.sleep(40)
        elif w["valid"]:
            valid += 1
        else:
            say(f"  window invalid: {w['reason']}")
            retries += 1
            if retries > a.retries:
                break
    return out


# ------------------------------------------------------------------------------------------ one scenario


def wait_ready(stats: Path, require: tuple[str, ...], secs: float = 120.0) -> tuple[bool, dict]:
    """Until the client itself says it holds the connections `require` names (stats.rs)."""
    end = time.time() + secs
    c: dict = {}
    while time.time() < end:
        c = read_stats(stats) or {}
        m, x = proof(c)
        if ("mumble" not in require or m == "connected") and ("matrix" not in require or x == "syncing"):
            return True, c
        time.sleep(1.0)
    return False, c


def run_timeline(pid: int, others: list[int], t0: float, a, stats: Path | None) -> dict:
    """The memory round: from the client's start until `a.timeline` minutes, /proc figures every `a.sample_every`
    seconds (rss, its anon / file / shmem parts from status, pss from smaps_rollup, the [heap] mapping, threads,
    cpu share of the interval, and `busy`: what the rest of the machine used over the interval, % of one core,
    the bench's own family excluded) and, at each of `a.marks` minutes, the full classification
    (`sample.classify`), the thread names and what the client says about its connections."""
    marks = sorted(float(m) for m in a.marks.split(",") if m)
    points: list[dict] = []
    snaps: dict[str, dict] = {}
    last = (t0, 0)
    family = lambda: sum(sample.proc_ticks(p) or 0 for p in others)  # noqa: E731
    machine = (time.time(), sample.machine_ticks()[0], family() + (sample.proc_ticks(pid) or 0))
    nxt = 0
    evict = sorted(float(e) for e in a.evict_at.split(",") if e)
    end = t0 + a.timeline * 60 + a.sample_every
    while time.time() < end and sample.alive(pid):
        now = time.time()
        while evict and now - t0 >= evict[0]:
            sample.drop_from_page_cache(CLIENT_BIN)
            say(f"  t={now - t0:.0f} s: the client's executable dropped from the page cache (--evict-at)")
            evict.pop(0)
        try:
            st, mem = sample.status(pid), sample.memory(pid)
            heap = next((e["rss"] for e in sample.smaps_entries(pid) if e["name"] == "[heap]"), 0)
        except OSError:
            break
        ticks = sample.proc_ticks(pid) or 0
        cpu = round((ticks - last[1]) / sample.TICK / max(now - last[0], 1e-6) * 100.0, 1)
        busy_now, family_now = sample.machine_ticks()[0], family() + ticks
        busy = round((busy_now - machine[1] - (family_now - machine[2])) / sample.TICK / max(now - machine[0], 1e-6) * 100.0, 1)
        last, machine = (now, ticks), (now, busy_now, family_now)
        c = read_stats(stats) if stats else None
        pt = {"t": round(now - t0, 1), "rss": st["rss_mb"], "pss": mem["pss_mb"], "anon": st["anon_mb"], "file": st["file_mb"],
              "shmem": st["shmem_mb"], "heap": round(heap / 1024.0, 1), "threads": st["threads"], "cpu_pct": cpu, "busy": busy,
              "majflt": sample.major_faults(pid), "late": (c or {}).get("late_frames"), "max_gap_ms": (c or {}).get("max_gap_ms")}
        points.append(pt)
        while nxt < len(marks) and now - t0 >= marks[nxt] * 60:
            snaps[f"{marks[nxt]:g}"] = {**pt, "classify": sample.classify(pid), "thread_names": sample.thread_names(pid),
                                        "majflt_by_thread": sample.major_faults_by_thread(pid),
                                        "frames": (c or {}).get("frames"), "mumble": proof(c)[0], "matrix": proof(c)[1],
                                        "matrix_detail": (c or {}).get("matrix_detail")}
            say(f"  t={marks[nxt]:g} min: rss {pt['rss']} anon {pt['anon']} file {pt['file']} heap {pt['heap']} pss {pt['pss']} threads {pt['threads']} "
                f"cpu {pt['cpu_pct']} % ({proof(c)[0]}, {proof(c)[1]})")
            nxt += 1
        time.sleep(max(0.0, a.sample_every - (time.time() - now)))
    c = (read_stats(stats) if stats else None) or {}
    first = c.get("first_frame_s")
    return {"points": points, "marks": snaps, "gaps": c.get("gaps", []), "max_gap_ms": c.get("max_gap_ms"),
            "late_frames": c.get("late_frames"), "first_frame_after_spawn_s":
            round(c["epoch_unix"] + first - t0, 2) if first is not None and c.get("epoch_unix") else None}


def log_proof(log: Path) -> list[str]:
    """The lines of the client's own log that speak of Mumble or Matrix (the first ten)."""
    try:
        text = log.read_text(errors="replace")
    except OSError:
        return []
    lines = [re.sub(r"\x1b\[[0-9;]*m", "", l) for l in text.splitlines()]
    return [l for l in lines if re.search(r"mumble|matrix", l, re.I)][:10]


def run_scenario(name: str, a, label: str) -> dict:
    sc = toggled(SCENARIOS[name], a.with_, a.without)
    port, lock_fd = free_port()
    run = Run(sc, WORK / "runs" / f"{label}-{os.getpid()}-{name}", port, a.agents if a.agents is not None and sc.agents else sc.agents, a.size,
              account_args=a.account_args.split() if a.account_args else [])
    run.lock_fds.append(lock_fd)
    require = tuple(n for n, on in (("mumble", sc.mumble), ("matrix", sc.matrix)) if on or a.gate)
    shutil.rmtree(run.dir, ignore_errors=True)
    (run.dir / "data").mkdir(parents=True)
    say(f"[{name}] {sc.doc} (port {port}, {run.dir})")
    try:
        copy_world(run.db)
        if sc.pets:
            # NULL = every pet variant the build offers; the dev world's zones carry '[]' (none).
            edit_db(run.db, "UPDATE zones SET pets = NULL WHERE id = 'uponu'")
        for f in sc.db:
            f(run.db)
        senv = clean_env()
        senv.update(PIXEL_RS_PORT=str(port), PIXEL_RS_HOST="127.0.0.1", PIXEL_STREAM_DATA_DIR=str(run.dir / "data"),
                    PIXEL_REPO_DIR=str(REPO), PIXEL_RS_ZONE="uponu", PIXEL_ADMIN_TOKEN=ADMIN_TOKEN)
        senv.update(run.server_env)
        run.server = spawn([str(TARGET / "release" / "pa-server")], env=senv, log=run.dir / "server.log")
        if not wait_health(port, run.server):
            raise SystemExit(f"the server did not come up (see {run.dir / 'server.log'})")
        make_account(port)
        run.agent_token = agent_token(run.db)
        stats = run.dir / "stats.json"
        cenv = client_env(run, stats)
        if a.no_audio or "audio" in a.without:
            cenv["PIXEL_RS_NO_AUDIO"] = "1"
        if a.no_vsync:
            cenv["PIXEL_RS_NO_VSYNC"] = "1"
        cenv.update(run.client_env)
        for f in sc.before_client:
            f(run)
        cenv.update(run.client_env)
        cenv.update(dict(kv.split("=", 1) for kv in a.env if "=" in kv))
        if a.cold:
            sample.drop_from_page_cache(CLIENT_BIN)
        run.client = spawn([str(CLIENT_BIN)], env=cenv, log=run.dir / "client.log")
        t_client = time.time()
        why = placed_or_stop(run.client, a.size)
        say(f"  window: {why}")
        for f in sc.after_client:
            f(run)
        connected = {}
        if require:
            up, connected = wait_ready(stats, require)
            say(f"  connections: {'up' if up else 'NOT up'} after {time.time() - t_client:.0f} s ({', '.join(proof(connected))})")
            if up:
                time.sleep(20.0)  # past the first sync's and the first roster's work
        if a.restart_after:
            # The owner's day starts from a stored session, not a login: the first run signs in, syncs and is used,
            # and what is measured is the second one, which restores the sqlite stores and syncs from its token.
            say(f"  first run: {a.restart_after:.0f} s, then the client is stopped and started again on the same stores")
            time.sleep(a.restart_after)
            stop(run.client, 20.0)
            time.sleep(2.0)
            stats.unlink(missing_ok=True)
            if a.cold:
                sample.drop_from_page_cache(CLIENT_BIN)
            run.client = spawn([str(CLIENT_BIN)], env=cenv, log=run.dir / "client-restored.log")
            t_client = time.time()
            why = placed_or_stop(run.client, a.size)
            say(f"  window: {why}")
            if require:
                up, connected = wait_ready(stats, require)
                say(f"  connections: {'up' if up else 'NOT up'} after {time.time() - t_client:.0f} s ({', '.join(proof(connected))})")
        if sc.hidden:
            hide_window(run)
        others = [p for p in children if p != run.client.pid]
        if a.timeline:
            tl = run_timeline(run.client.pid, others, t_client, a, stats)
            return {"scenario": name, "doc": sc.doc, "agents": run.agents, "client_pid": run.client.pid, "cores": CORES,
                    "toggles": {"with": a.with_, "without": a.without}, "timeline": tl, "windows": [], "medians": {},
                    "fixtures": run.fixtures, "client_log_proof": log_proof(run.dir / "client.log")}
        left = a.settle - (time.time() - t_client)
        say(f"  settling {max(0.0, left):.0f} s more")
        time.sleep(max(0.0, left))
        if run.client.poll() is not None:
            raise SystemExit(f"the client exited (see {run.dir / 'client.log'})")
        run.audio = sample.audio_streams([run.client.pid])
        ws = run_windows(run.client.pid, others, stats, a, require, sc.hidden, sc.active)
        for w in ws:
            if "error" in w:
                w["client_log_tail"] = (run.dir / "client.log").read_text(errors="replace").splitlines()[-12:]
        return {"scenario": name, "doc": sc.doc, "agents": run.agents, "client_pid": run.client.pid,
                "cores": CORES, "refresh_hz": refresh_hz(), "no_vsync": a.no_vsync,
                "windows": ws, "medians": medians(ws), "fixtures": run.fixtures, "audio": run.audio,
                "client_log_proof": log_proof(run.dir / "client.log")}
    finally:
        stop_all()
        kill_tagged(str(run.dir / "stats.json"))
        for fd in run.lock_fds:
            os.close(fd)
        if run.bus_dir:
            shutil.rmtree(run.bus_dir, ignore_errors=True)
        if not a.keep:
            shutil.rmtree(run.dir, ignore_errors=True)


def client_env(run: Run, stats: Path | None) -> dict[str, str]:
    """The environment every bench client gets: its data below the run's directory, no keyring, no
    session bus of the person at the machine."""
    env = clean_env()
    for sub in ("config", "data-home", "cache"):
        (run.dir / sub).mkdir(exist_ok=True)
    env.update(
        PIXEL_RS_URL=run.url, PIXEL_RS_USER=LOGIN, PIXEL_RS_PASSWORD=PASSWORD,
        PIXEL_RS_CONFIG_DIR=str(run.dir / "config"),
        XDG_CONFIG_HOME=str(run.dir / "config-home"), XDG_DATA_HOME=str(run.dir / "data-home"),
        XDG_CACHE_HOME=str(run.dir / "cache"),
        # Pinned so one logical pixel is one screen pixel whatever this desktop's Xft.dpi says.
        WINIT_X11_SCALE_FACTOR="1",
        # No system keyring, nothing on the owner's session bus.
        DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent",
    )
    if stats:
        env["PIXEL_RS_STATS"] = str(stats)
    return env


# ------------------------------------------------------------------------------------------ pictures

# Where the account stands when the pictures start, and where the scripted walk sends it: both walkable
# tiles of uponu, the first one chosen clear of the animated pieces (the fountain, the flags).
PICTURE_ZONE = "uponu"
PICTURE_SPAWN = (33, 40)
PICTURE_WALK = (33, 36)
PICTURE_TOLERANCE, PICTURE_THRESHOLD_PCT = 2, 0.05
PICTURE_SHOTS = ("a_still", "b_settings", "c_chat", "d_walk")
# Seconds after the client started, not after it connected: furniture animates by the client's clock
# since start (`animate_furniture`), so a picture taken at the same second of that clock shows the same
# frame of the pond, the fountain and the flags, where "so long after connecting" would put the shot
# wherever a slow art fetch left it.
PICTURE_TIMES = {"a_still": 12, "b_settings": 17, "chat": 19, "c_chat": 24, "walk": 26, "d_walk": 38, "quit": 40}


def picture_script(d: Path) -> str:
    t = PICTURE_TIMES
    col, row = PICTURE_WALK
    steps = [
        f"{t['a_still']}:shot {d}/a_still.png",
        f"{t['a_still'] + 2}:open settings", f"{t['b_settings']}:shot {d}/b_settings.png", f"{t['b_settings'] + 1}:close settings",
        f"{t['chat']}:chat hello from the bench", f"{t['chat'] + 1}:open chat", f"{t['c_chat']}:shot {d}/c_chat.png",
        f"{t['c_chat'] + 1}:close chat",
        f"{t['walk']}:walk {col},{row}", f"{t['d_walk']}:shot {d}/d_walk.png", f"{t['quit']}:quit",
    ]
    return ";".join(f"@{x}" for x in steps)


def player_spot(db: Path) -> tuple[int, int] | None:
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        row = con.execute("SELECT col, row FROM player_pos WHERE user_id = ? AND zone = ?", (LOGIN, PICTURE_ZONE)).fetchone()
    except sqlite3.Error:
        row = None
    con.close()
    return (row[0], row[1]) if row else None


def seed_spot(db: Path) -> None:
    """The account resumes where the server last saw it, so a fixed row is a fixed starting tile."""
    con = sqlite3.connect(db, timeout=30)
    con.execute("INSERT OR REPLACE INTO player_pos(user_id, zone, col, row, dir, point_id, sit, afk, updated_at) "
                "VALUES (?, ?, ?, ?, 0, NULL, 0, 0, ?)", (LOGIN, PICTURE_ZONE, *PICTURE_SPAWN, int(time.time() * 1000)))
    con.commit()
    con.close()


def run_pictures(a, out: Path) -> int:
    """The same four pictures every time: (a) the still world, (b) with Settings open, (c) with the
    chat open after a chat line, (d) after a scripted walk. Nothing moves by itself (the world's pets
    are off, no agents), no sound, no Mumble, no Matrix. The walk is checked against the server's
    own record of where the figure stands once the client has left."""
    out = out.resolve()
    if ";" in str(out):
        raise SystemExit("--picture: the directory may not contain ';' (the probe script's separator)")
    out.mkdir(parents=True, exist_ok=True)
    for f in [*out.glob("*.png"), out / "meta.json"]:
        f.unlink(missing_ok=True)
    port, lock_fd = free_port()
    run = Run(Scenario("pictures"), WORK / "runs" / f"pictures-{os.getpid()}", port, 0, a.size)
    run.lock_fds.append(lock_fd)
    shutil.rmtree(run.dir, ignore_errors=True)
    (run.dir / "data").mkdir(parents=True)
    say(f"[pictures] -> {out} (port {port}, {run.dir})")
    meta: dict = {"zone": PICTURE_ZONE, "spawn": PICTURE_SPAWN, "walk_target": PICTURE_WALK, "size": a.size}
    try:
        copy_world(run.db)
        edit_db(run.db, "UPDATE zones SET pets = '[]'")
        senv = clean_env()
        senv.update(PIXEL_RS_PORT=str(port), PIXEL_RS_HOST="127.0.0.1", PIXEL_STREAM_DATA_DIR=str(run.dir / "data"),
                    PIXEL_REPO_DIR=str(REPO), PIXEL_RS_ZONE=PICTURE_ZONE, PIXEL_ADMIN_TOKEN=ADMIN_TOKEN)
        run.server = spawn([str(TARGET / "release" / "pa-server")], env=senv, log=run.dir / "server.log")
        if not wait_health(port, run.server):
            raise SystemExit(f"the server did not come up (see {run.dir / 'server.log'})")
        make_account(port)
        seed_spot(run.db)
        # Settings shows the account's agent token, a random string: the one thing in the four pictures
        # that would differ from run to run for no reason of the client's.
        edit_db(run.db, f"UPDATE users SET agent_token = '{'0123456789abcdef' * 4}' WHERE user_id = '{LOGIN}'")
        cenv = client_env(run, run.dir / "stats.json")
        cenv.update(PIXEL_RS_NO_AUDIO="1", PIXEL_RS_PROBE=picture_script(out))
        run.client = spawn([str(CLIENT_BIN)], env=cenv, log=run.dir / "client.log")
        why = placed_or_stop(run.client, a.size)
        say(f"  window: {why}")
        end = time.time() + PICTURE_TIMES["quit"] + 90
        while run.client.poll() is None and time.time() < end:
            time.sleep(0.5)
        meta["client_exit"] = run.client.poll()
        if run.client.poll() is None:
            say("  the client did not quit in time")
            stop(run.client)
        time.sleep(3.0)  # the server writes the position when the client leaves
        meta["final_tile"] = player_spot(run.db)
        meta["walk_ok"] = meta["final_tile"] == PICTURE_WALK
        problem = desktop_problem(None)
        if problem:
            meta["desktop_problem"] = problem
        meta["shots"] = {}
        for n in PICTURE_SHOTS:
            f = out / f"{n}.png"
            meta["shots"][n] = hashlib.sha256(f.read_bytes()).hexdigest()[:16] if f.exists() else None
        meta["client_log_tail"] = (run.dir / "client.log").read_text(errors="replace").splitlines()[-6:]
    finally:
        stop_all()
        kill_tagged(str(run.dir / "stats.json"))
        for fd in run.lock_fds:
            os.close(fd)
        if not a.keep:
            shutil.rmtree(run.dir, ignore_errors=True)
    (out / "meta.json").write_text(json.dumps(meta, indent=2, default=str))
    missing = [n for n, h in meta["shots"].items() if not h]
    say(f"  pictures: {len(PICTURE_SHOTS) - len(missing)}/{len(PICTURE_SHOTS)} taken; figure ended on {meta['final_tile']} "
        f"(target {PICTURE_WALK}): {'WALKED' if meta['walk_ok'] else 'DID NOT WALK'}")
    return 1 if missing or not meta["walk_ok"] else 0


def compare_pictures(dir_a: Path, dir_b: Path, tolerance: int, threshold: float) -> int:
    """Per picture the share of pixels that differ (by more than `tolerance` in any channel) and the
    bounding box of those pixels. Exit status 1 when any share is above `threshold` (percent), when a
    picture is missing or of another size, or when a walk did not end on its target."""
    from PIL import Image
    import numpy as np

    rows, bad = [], False
    for n in PICTURE_SHOTS:
        fa, fb = dir_a / f"{n}.png", dir_b / f"{n}.png"
        if not fa.exists() or not fb.exists():
            rows.append((n, "-", "-", "missing in " + (str(dir_a) if not fa.exists() else str(dir_b))))
            bad = True
            continue
        ia, ib = np.asarray(Image.open(fa).convert("RGB"), dtype=np.int16), np.asarray(Image.open(fb).convert("RGB"), dtype=np.int16)
        if ia.shape != ib.shape:
            rows.append((n, "-", "-", f"sizes differ {ia.shape[1]}x{ia.shape[0]} vs {ib.shape[1]}x{ib.shape[0]}"))
            bad = True
            continue
        diff = np.abs(ia - ib).max(axis=2) > tolerance
        share = float(diff.mean()) * 100.0
        ys, xs = np.nonzero(diff)
        box = f"x {xs.min()}-{xs.max()}, y {ys.min()}-{ys.max()}" if len(xs) else "-"
        over = share > threshold
        bad |= over
        rows.append((n, f"{share:.4f} %", str(int(diff.sum())), box + ("   OVER" if over else "")))
    print(f"pictures {dir_a} vs {dir_b} (a pixel differs by more than {tolerance} in a channel; limit {threshold} %)")
    print(f"{'picture':<12} {'differing':>10} {'pixels':>8}  bounding box")
    for r in rows:
        print(f"{r[0]:<12} {r[1]:>10} {r[2]:>8}  {r[3]}")
    for d in (dir_a, dir_b):
        try:
            m = json.loads((d / "meta.json").read_text())
        except (OSError, ValueError):
            continue
        if not m.get("walk_ok"):
            print(f"{d}: the figure ended on {m.get('final_tile')}, not on {m.get('walk_target')}")
            bad = True
    return 1 if bad else 0


# ------------------------------------------------------------------------------------------ output


def both(core_pct: float | None) -> str:
    """A CPU figure in both units: % of the whole machine (the gate's) and % of one core."""
    if core_pct is None:
        return "unknown"
    return f"{core_pct / CORES:.2f} % of the machine ({core_pct:.1f} % of one core)"


def verdict(m: dict) -> list[tuple[str, float | None, str, bool]]:
    """The gate's two criteria: the process under GATE_CPU % of the WHOLE machine and under GATE_RSS MB."""
    cpu = m.get("cpu_machine_pct")
    return [("cpu %mach", cpu, f"< {GATE_CPU}", cpu is not None and cpu < GATE_CPU),
            ("rss_mb", m.get("rss_mb"), f"< {GATE_RSS:.0f}", m.get("rss_mb", 1e9) < GATE_RSS)]


def gate_rows(label: str, cpu_machine: float | None, rss: float | None) -> tuple[list[str], bool]:
    ok_cpu = cpu_machine is not None and cpu_machine < GATE_CPU
    ok_rss = rss is not None and rss < GATE_RSS
    c = "unknown" if cpu_machine is None else f"{cpu_machine:.2f}"
    return [f"  {label:<24} cpu    {c:>8} % of the machine ({'-' if cpu_machine is None else f'{cpu_machine * CORES:.1f}'} % of one core)"
            f"  limit < {GATE_CPU}  {'PASS' if ok_cpu else 'FAIL'}",
            f"  {label:<24} rss    {'-' if rss is None else f'{rss:.0f}':>8} MB  limit < {GATE_RSS:.0f}  {'PASS' if ok_rss else 'FAIL'}"], ok_cpu and ok_rss


COLS = [("cpu %mach", "cpu_machine_pct"), ("cpu %core", "cpu_pct"), ("frames/s", "frames_per_s"), ("ms/frame", "ms_per_frame"), ("passes/s", "passes_per_s"), ("late", "late_frames"), ("rss", "rss_mb"),
        ("rss min", "rss_min_mb"), ("rss max", "rss_max_mb"),
        ("pss", "pss_mb"), ("uss", "uss_mb"), ("anon", "pss_anon_mb"), ("file", "pss_file_mb"),
        ("motion", "motion_share"), ("thr", "threads"), ("ctx/s", "vol_ctxt_per_s"), ("busy %", "machine_busy_pct"), ("mumble", "mumble"), ("matrix", "matrix")]


def memory_round(spec: dict, a, label: str) -> dict:
    """One memory round of the gate (GATE_REAL or LONG_WALK) with the command line's other options."""
    import copy

    b = copy.copy(a)
    b.restart_after, b.timeline, b.marks = spec["restart_after"], spec["timeline"], spec["marks"]
    b.env = [*a.env, *spec["env"]]
    r = run_scenario(spec["name"], b, label)
    r["round"], r["marks_wanted"] = label, spec["marks"].split(",")
    return r


def memory_rows(title: str, r: dict, judge_cpu: bool) -> tuple[list[str], dict]:
    """The gate's judgement of a memory round: RSS under GATE_RSS at EVERY mark, the session proven (Mumble
    connected, Matrix syncing) at the last one, and with `judge_cpu` the process under GATE_CPU % of the whole
    machine: the median over the last 3 minutes of the samples taken while the rest of the machine used at most
    BUSY_LIMIT_PCT (a timeline cannot wait for a quiet machine as a window does, so it drops the busy samples
    instead, and it cannot be judged when fewer than half of them are left). Without `judge_cpu` the CPU is
    printed for information."""
    tl = r["timeline"]
    marks = {k: m["rss"] for k, m in tl["marks"].items()}
    pts = tl["points"]
    tail = [p for p in pts if pts and p["t"] >= pts[-1]["t"] - 180]
    quiet = [p for p in tail if p.get("busy", 1e9) <= BUSY_LIMIT_PCT]
    med = statistics.median(p["rss"] for p in tail) if tail else None
    cpu = statistics.median(p["cpu_pct"] for p in quiet) if quiet else None
    cpu_known = bool(tail) and len(quiet) * 2 >= len(tail)
    last = list(tl["marks"].values())[-1] if tl["marks"] else {}
    proven = last.get("mumble") == "connected" and last.get("matrix") == "syncing"
    ok_marks = bool(marks) and all(v < GATE_RSS for v in marks.values())
    ok_cpu = cpu_known and cpu is not None and cpu / CORES < GATE_CPU
    want = len([m for m in r.get("marks_wanted", []) if m])
    rows = [f"  {title:<24} rss    " + ", ".join(f"{k} min {v:.0f}" for k, v in marks.items())
            + f" MB  limit < {GATE_RSS:.0f} at every mark  {'PASS' if ok_marks else 'FAIL'}",
            f"  {'':<24} rss median of the last 3 min {'-' if med is None else f'{med:.0f}'} MB; proof at the last mark: "
            f"mumble {last.get('mumble')}, matrix {last.get('matrix')}" + ("" if proven else "  FAIL")]
    quiet_note = f"{len(quiet)}/{len(tail)} samples of the last 3 min on a quiet machine"
    if judge_cpu:
        rows.append(f"  {'':<24} cpu    " + (both(cpu) if cpu_known else "unknown")
                    + f" (median, {quiet_note})  limit < {GATE_CPU} % of the machine  "
                    + ("PASS" if ok_cpu else "FAIL" if cpu_known else "FAIL (the machine was too busy to judge)"))
    else:
        rows.append(f"  {'':<24} cpu    {both(cpu)} (informational; {quiet_note})")
    if want and len(marks) < want:
        rows.append(f"  {'':<24} only {len(marks)}/{want} marks were reached (the client exited?): FAIL")
    ok = ok_marks and proven and (not want or len(marks) >= want) and (ok_cpu or not judge_cpu)
    return rows, {"rss_at_marks": marks, "rss_median_last_3min": med, "cpu_pct_median_last_3min": cpu,
                  "cpu_machine_pct_median_last_3min": None if cpu is None else round(cpu / CORES, 3),
                  "cpu_judged": judge_cpu, "quiet_samples": len(quiet), "tail_samples": len(tail), "pass": ok}


def table(results: list[dict]) -> str:
    head = ["scenario", "window"] + [c for c, _ in COLS] + ["valid"]
    rows = [head]
    for r in results:
        for i, w in enumerate(r["windows"], 1):
            rows.append([r["scenario"], str(i)] + [str(w.get(k, "-")) for _, k in COLS] + ["yes" if w.get("valid") else "NO: " + w.get("reason", "?")])
        m = r["medians"]
        rows.append([r["scenario"], "median"] + [str(m.get(k, "-")) for _, k in COLS] + [f"{m['valid_windows']}/{m['windows']}"])
    widths = [max(len(row[i]) for row in rows) for i in range(len(head))]
    return "\n".join("  ".join(c.ljust(widths[i]) for i, c in enumerate(row)).rstrip() for row in rows)


def timeline_table(r: dict) -> str:
    """The marks of a memory round: one row per mark, then what each class held at the last of them."""
    tl = r["timeline"]
    rows = [["t min", "rss", "pss", "anon", "heap", "file", "threads", "cpu %core", "mumble", "matrix"]]
    for k, m in tl["marks"].items():
        rows.append([k, m["rss"], m["pss"], m["anon"], m["heap"], m["file"], m["threads"], m["cpu_pct"], m["mumble"], m["matrix"]])
    rows = [[str(c) for c in row] for row in rows]
    w = [max(len(row[i]) for row in rows) for i in range(len(rows[0]))]
    out = [f"[{r['scenario']}] toggles {r.get('toggles')}"] + ["  ".join(c.ljust(w[i]) for i, c in enumerate(row)).rstrip() for row in rows]
    pts = tl["points"]
    out.append(f"  first frame {tl.get('first_frame_after_spawn_s')} s after the start; major faults {pts[-1].get('majflt') if pts else '-'}; "
               f"frames later than 40 ms {tl.get('late_frames')}, longest gap {tl.get('max_gap_ms')} ms, "
               f"{len(tl.get('gaps') or [])} gaps of 50 ms or more logged")
    if tl["marks"]:
        last = list(tl["marks"].items())[-1]
        out.append(f"  classes at {last[0]} min (RSS MB / anon MB / mappings):")
        out += [f"    {v['rss_mb']:7.1f} {v['anon_mb']:7.1f} {v['maps']:5d}  {k}" for k, v in last[1]["classify"]["classes"].items()]
    return "\n".join(out)


def threads_table(r: dict) -> str:
    w = next((w for w in reversed(r["windows"]) if w.get("cpu_by_thread")), None)
    if not w:
        return ""
    lines = [f"[{r['scenario']}] cpu by thread (last window, % of ONE core; the machine has {CORES}):"]
    lines += [f"  {v:6.2f}  {k}" for k, v in list(w["cpu_by_thread"].items())[:12]]
    tids, vols = w.get("cpu_by_tid", {}), w.get("vol_ctxt_by_tid_per_s", {})
    lines.append(f"[{r['scenario']}] cpu and voluntary context switches by thread id (same window; the {len(tids)} threads shown "
                 f"+ {w.get('cpu_exited_pct', 0):.2f} from threads that ended = {w['cpu_pct']:.2f}):")
    lines += [f"  {v:6.2f}  {vols.get(k, 0):7.1f}/s  {k}" for k, v in list(tids.items())[:16]]
    return "\n".join(lines)


# ------------------------------------------------------------------------------------------ main


def parse() -> argparse.Namespace:
    ap = argparse.ArgumentParser(prog="rust-bench.sh", description="CPU and memory of pa-client, in scenarios.")
    ap.add_argument("--scenario", default=None, help="comma list: " + ", ".join(SCENARIOS) + " (default: still,agents8; with --gate: " + GATE_DEFAULT + ")")
    ap.add_argument("--agents", type=int, default=None, help="agents for the scenarios that have agents")
    ap.add_argument("--settle", type=float, default=None, help="seconds before the first window (default 50; 0 with --attach)")
    ap.add_argument("--window", type=float, default=60.0)
    ap.add_argument("--windows", type=int, default=None, help="consecutive windows (default 1; 3 with --gate)")
    ap.add_argument("--retries", type=int, default=3, help="invalid windows measured again, at most this many (3)")
    ap.add_argument("--busy-limit", type=float, default=BUSY_LIMIT_PCT, help=f"a window is invalid when the rest of the machine used more than this, percent of one core ({BUSY_LIMIT_PCT:.0f})")
    ap.add_argument("--size", default="2548x1384")
    ap.add_argument("--label", default=datetime.datetime.now().strftime("%Y%m%d-%H%M%S"))
    ap.add_argument("--attach", type=int, default=None, metavar="PID", help="read-only on a running pa-client")
    ap.add_argument("--gate", action="store_true")
    ap.add_argument("--walk", action="store_true", help="the long memory check: the real scenario restored, 60 rooms opened one "
                    "after another, 25 minutes, RSS judged at every mark (alone or after --gate)")
    ap.add_argument("--bin", type=Path, default=None, metavar="PATH", help="run this pa-client instead of the built one (A/B without a rebuild; the server and fixtures stay the built ones)")
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--no-vsync", action="store_true", help="start the client with PIXEL_RS_NO_VSYNC (frames as fast as it can: cpu per frame without the compositor's cap)")
    ap.add_argument("--no-audio", action="store_true", help="start the client with PIXEL_RS_NO_AUDIO")
    ap.add_argument("--keep", action="store_true", help="keep the scratch world and logs")
    ap.add_argument("--with", dest="with_", default="", type=lambda v: [x for x in v.split(",") if x],
                    help="parts to switch ON in the scenario, comma list of: " + ", ".join(TOGGLES))
    ap.add_argument("--without", default="", type=lambda v: [x for x in v.split(",") if x],
                    help="parts to switch OFF in the scenario, comma list (one at a time is how the memory is attributed)")
    ap.add_argument("--timeline", type=float, default=None, metavar="MIN",
                    help="the memory round: instead of windows, follow the client for MIN minutes from its start and write /proc "
                         "figures every --sample-every seconds and a full smaps classification at --marks")
    ap.add_argument("--restart-after", type=float, default=None, metavar="S",
                    help="run the client S seconds, stop it and start it again on the same stores (needs --with keyring): the second run "
                         "restores its Matrix session as a day-to-day start does, and is what --timeline follows")
    ap.add_argument("--env", action="append", default=[], metavar="KEY=VALUE",
                    help="an extra variable for the client (repeatable): LD_PRELOAD for the sampling allocator profiler, glibc tunables, PIXEL_RS_* switches")
    ap.add_argument("--marks", default="1,3,6,10", help="minutes (from the client's start) of the classified snapshots of --timeline (1,3,6,10)")
    ap.add_argument("--sample-every", type=float, default=5.0, help="seconds between two /proc readings of --timeline (5)")
    ap.add_argument("--cold", action="store_true", help="drop the client's executable from the page cache before every start of it (a cold start)")
    ap.add_argument("--evict-at", default="", metavar="S,S", help="--timeline: drop the client's executable from the page cache at these seconds after the "
                    "client's start, as a second client started from the same file does in its first two upkeep passes")
    ap.add_argument("--account-args", default="", help="extra arguments for the homeserver fixture's real account (see bench-homeserver --help)")
    ap.add_argument("--build-only", action="store_true")
    ap.add_argument("--picture", type=Path, default=None, metavar="DIR", help="take the four regression pictures into DIR (and nothing else)")
    ap.add_argument("--picture-compare", type=Path, nargs=2, default=None, metavar=("A", "B"), help="compare two picture directories; exit 1 above the threshold")
    ap.add_argument("--picture-tolerance", type=int, default=PICTURE_TOLERANCE, help=f"a pixel differs when a channel differs by more than this ({PICTURE_TOLERANCE})")
    ap.add_argument("--picture-threshold", type=float, default=PICTURE_THRESHOLD_PCT, help=f"percent of differing pixels that fails the comparison ({PICTURE_THRESHOLD_PCT})")
    a = ap.parse_args()
    try:
        a.size = tuple(int(x) for x in a.size.split("x"))  # type: ignore[assignment]
        assert len(a.size) == 2
    except (ValueError, AssertionError):
        ap.error("--size is WxH")
    if a.windows is None:
        a.windows = 3 if a.gate else 1
    if a.settle is None:
        a.settle = 0.0 if a.attach else 50.0
    return a


def attached_stats(pid: int) -> Path | None:
    """The stats file a running process writes (PIXEL_RS_STATS in its own environment, readable by its
    owner), when it has one and the file is there."""
    try:
        for kv in Path(f"/proc/{pid}/environ").read_bytes().split(b"\0"):
            if kv.startswith(b"PIXEL_RS_STATS="):
                p = Path(kv.split(b"=", 1)[1].decode())
                return p if p.exists() else None
    except OSError:
        pass
    return None


def main() -> int:
    global CLIENT_BIN
    a = parse()
    if a.bin:
        CLIENT_BIN = a.bin.resolve()
        if not os.access(CLIENT_BIN, os.X_OK):
            raise SystemExit(f"--bin {a.bin}: not an executable file")
    if a.picture_compare:
        return compare_pictures(*a.picture_compare, a.picture_tolerance, a.picture_threshold)
    # --walk alone is the walk alone: the default scenarios are not run before it.
    names = (a.scenario.split(",") if a.scenario else (GATE_DEFAULT.split(",") if a.gate else [] if a.walk else ["still", "agents8"]))
    if a.picture:
        if not a.no_build:
            build()
        require_monitor()
        return run_pictures(a, a.picture)
    results: list[dict] = []
    if a.attach:
        if not sample.alive(a.attach):
            raise SystemExit(f"no process {a.attach}")
        say(f"attached to {a.attach} (read-only): {a.windows} window(s) of {a.window:.0f} s")
        stats = attached_stats(a.attach)
        say(f"  the process writes its stats to {stats}" if stats else "  the process writes no stats file: frames/s unknown")
        ws = run_windows(a.attach, [], stats, a)
        results.append({"scenario": f"attach:{a.attach}", "doc": "a running pa-client", "cores": CORES, "windows": ws,
                        "medians": medians(ws)})
    else:
        for n in names:
            if n not in SCENARIOS:
                raise SystemExit(f"unknown scenario {n!r}; known: {', '.join(SCENARIOS)}")
        if not a.no_build:
            build()
        if a.build_only:
            return 0
        require_monitor()
        for n in names:
            results.append(run_scenario(n, a, a.label))
        if a.gate and not a.scenario:
            results.append(memory_round(GATE_REAL, a, f"{a.label}-real"))
        if a.walk:
            results.append(memory_round(LONG_WALK, a, f"{a.label}-walk"))
    for r in results:
        if r.get("timeline"):
            print(timeline_table(r))
    print(table([r for r in results if not r.get("timeline")]) if any(not r.get("timeline") for r in results) else "")
    for r in results:
        t = threads_table(r)
        if t:
            print("\n" + t)
    code = 0
    gate: dict = {}
    if a.gate:
        print(f"\ngate: the process under {GATE_CPU} % of the WHOLE machine ({CORES} cores: {GATE_CPU * CORES:.0f} % of one core) "
              f"and under {GATE_RSS:.0f} MB RSS, medians of the valid windows:")
        by = {r["scenario"]: r for r in results if not r.get("timeline")}
        for r in results:
            if r.get("timeline"):
                continue
            m = r["medians"]
            if r["scenario"].startswith("attach:"):
                rows, ok = gate_rows("measured", m.get("cpu_machine_pct"), m.get("rss_mb"))
                print("\n".join(rows))
                fps = m.get("frames_per_s")
                print(f"  {'':<24} frames/s {'unknown' if fps is None else fps}; tiers {m.get('motion_share', 'unknown')} on motion")
                code |= 0 if ok else 1
                if m.get("valid_windows", 0) < a.windows:
                    print(f"  only {m.get('valid_windows', 0)}/{a.windows} windows were valid: FAIL")
                    code = 1
                continue
            label = {"daily": "daily (measured)", "active": f"active (measured, monitor {r.get('refresh_hz')} Hz)"}.get(r["scenario"], r["scenario"])
            rows, ok = gate_rows(label, m.get("cpu_machine_pct"), m.get("rss_mb"))
            print("\n".join(rows))
            code |= 0 if ok else 1
            print(f"  {'':<24} proof   mumble {m['mumble']}, matrix {m['matrix']}"
                  + (f", motion tier on {m.get('motion_share', 0) * 100:.0f} % of passes, {m.get('frames_per_s')} frames/s, "
                     f"{sum(w.get('late_frames', 0) for w in r['windows'] if w.get('valid'))} frames later than 40 ms" if r["scenario"] == "active" else ""))
            if m["mumble"] != "connected" or m["matrix"] != "syncing":
                print(f"  {r['scenario']:<10} the daily state is not proven (Mumble connected and Matrix syncing, from the client): FAIL")
                code = 1
            if m["valid_windows"] < a.windows:
                print(f"  {r['scenario']:<10} only {m['valid_windows']}/{a.windows} windows were valid: FAIL")
                code = 1
        if "active" in by:
            fast = [w["frames_per_s"] for w in by["active"]["windows"] if w.get("valid") and w.get("frames_per_s", 0) > ACTIVE_MAX_FPS]
            gate["active_max_fps"] = ACTIVE_MAX_FPS
            gate["active_windows_over_cap"] = fast
            print(f"  {'active frame cap':<24} frames/s at most {ACTIVE_MAX_FPS:.0f} in every valid window: "
                  + (f"FAIL ({', '.join(str(f) for f in fast)})" if fast else "PASS"))
            code |= 1 if fast else 0
    rounds = [r for r in results if r.get("round")]
    if rounds:
        print(f"\nmemory rounds: RSS under {GATE_RSS:.0f} MB at every mark; the real session also under {GATE_CPU} % of the machine:")
        gate["memory"] = {}
        for r in rounds:
            real = r["round"].endswith("-real")
            title = "real (8 rooms, restored)" if real else "walk (60 rooms, restored)"
            rows, judged = memory_rows(title, r, judge_cpu=real)
            print("\n".join(rows))
            gate["memory"][r["round"]] = judged
            code |= 0 if judged["pass"] else 1
    if a.gate or rounds:
        gate["pass"] = code == 0
    out = WORK / "bench" / f"{a.label}.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps({"label": a.label, "args": {k: v for k, v in vars(a).items()}, "cores": CORES, "gate": gate, "results": results}, indent=2, default=str))
    say(f"written: {out}")
    return code


if __name__ == "__main__":
    raise SystemExit(main())
