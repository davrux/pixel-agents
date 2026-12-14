#!/usr/bin/env python3
"""rust-ui-compare: the original client and the Rust client over ONE world, photographed shot by shot
and compared. Run it through scripts/rust-ui-compare.sh (usage in that file's header); this is its
engine.

Layout of what it writes, under rust/target/ui-compare/:

  electron/<shot>.png           the original: the element a shot names (a popover, the bar) or the window
  electron/<shot>.boxes.txt     the rectangle, type size and colours of every element of that surface
  electron/<shot>.window.png    the whole 1600x900 window at the same moment
  electron/<shot>.rect.json     where the element sits in the window
  rust/<shot>.png               the Rust client's window cropped to the same surface
  rust/<shot>.window.png        the whole Rust window
  rust/<shot>.dump.json         everything egui drew in that frame: texts, rectangles, images, areas
  rust/<shot>.rect.json         the rectangle the crop used and how it was found
  side/<shot>[.window].png      original left, Rust right
  diff/<shot>[.window].png      where they differ
  report.json                   the numbers, per shot
  data/  logs/                  the seeded world, the servers' and the client's logs
"""

from __future__ import annotations

import argparse
import atexit
import fnmatch
import json
import os
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import compare as cmp  # noqa: E402

REPO = HERE.parents[2]
RUST = REPO / "rust"
NATIVE = REPO / "native"
OUT = RUST / "target" / "ui-compare"
DATA = OUT / "data"
LOGS = OUT / "logs"
ADMIN_TOKEN = "uicompare12"
LOGIN, PASSWORD = "shots", "nativepass-12345"
VIEWPORT = (1600, 900)
# Where the Rust window goes: the one monitor PIXEL_BENCH_MONITOR names (the variable of scripts/rust-bench.sh:
# a connector name, or a part of the monitor's description such as its serial, because Hyprland renames
# connectors when a monitor is plugged in again), floating, nowhere near the screens the user works on.
# There is no default: unset, or matching no single monitor, the Rust half starts nothing.
MONITOR = os.environ.get("PIXEL_BENCH_MONITOR", "")


def monitor() -> dict | None:
    """The monitor MONITOR names, if exactly one does."""
    if not MONITOR:
        return None
    try:
        found = [m for m in json.loads(hypr("monitors", "-j")) if m["name"] == MONITOR or MONITOR in m.get("description", "")]
    except (OSError, ValueError):
        return None
    return found[0] if len(found) == 1 else None
WINDOW_AT = (5600, 270)

# When the extra pictures of a dynamic shot are taken, in seconds after the shot (the reference takes the same).
DYN_AT = [0, 0.31, 0.77, 1.3, 1.9, 2.6]

# What the last reference run said about each shot (set in main), so a shot whose reference failed says so.
REF_STATUS: dict[str, str] = {}

children: dict[int, subprocess.Popen] = {}


def say(msg: str) -> None:
    print(msg, flush=True)


# ----------------------------------------------------------------------------------------- processes


def spawn(argv: list[str], *, env: dict[str, str], cwd: Path, log: Path) -> subprocess.Popen:
    """Starts a child we will stop by its PID. Its output goes to `log`."""
    LOGS.mkdir(parents=True, exist_ok=True)
    f = open(log, "wb")
    p = subprocess.Popen(argv, env=env, cwd=cwd, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
    children[p.pid] = p
    return p


def stop(p: subprocess.Popen, grace: float = 6.0) -> None:
    """SIGTERM, then SIGKILL after `grace` seconds, on exactly this PID and nothing else."""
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


def wait_health(port: int, p: subprocess.Popen, secs: float = 60.0) -> bool:
    end = time.time() + secs
    while time.time() < end:
        if p.poll() is not None:
            return False
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as r:
                if r.status == 200:
                    return True
        except Exception:
            time.sleep(0.25)
    return False


def listening(pid: int) -> list[int]:
    """The TCP ports a PID listens on, to say what a server we started opened."""
    out = subprocess.run(["ss", "-ltnpH"], capture_output=True, text=True).stdout
    ports = []
    for line in out.splitlines():
        if f"pid={pid}," in line:
            m = re.search(r":(\d+)\s+\S+\s+users", line)
            if m:
                ports.append(int(m.group(1)))
    return sorted(set(ports))


# ----------------------------------------------------------------------------------------- the world


def node_env(port: int, data: Path) -> dict[str, str]:
    env = dict(os.environ)
    for k in list(env):
        if k.startswith("PIXEL_"):
            del env[k]
    env.update(
        PIXEL_STREAM_PORT=str(port),
        PIXEL_STREAM_HOST="127.0.0.1",
        PIXEL_STREAM_DATA_DIR=str(data),
        PIXEL_ADMIN_TOKEN=ADMIN_TOKEN,
        MOCK="0",  # no agents: nobody sits at a desk, nobody types
    )
    return env


LIVEKIT = OUT / "tools" / "livekit" / "livekit-server"


def start_livekit(port: int) -> subprocess.Popen:
    """A local LiveKit (dev keys devkey/secret) for the call shots: 127.0.0.1 only, signalling on `port`,
    RTC over TCP on port+1 and over UDP on port+2, all inside 27480-27489 (the caller picks the port)."""
    if not LIVEKIT.exists():
        raise SystemExit(f"{LIVEKIT} is missing (the orchestrator downloads it)")
    p = spawn(
        [str(LIVEKIT), "--dev", "--bind", "127.0.0.1", "--port", str(port), "--rtc.tcp_port", str(port + 1),
         "--udp-port", str(port + 2), "--node-ip", "127.0.0.1"],
        env=dict(os.environ), cwd=OUT, log=LOGS / "livekit.log",
    )
    end = time.time() + 30
    while time.time() < end:
        if p.poll() is not None:
            raise SystemExit(f"livekit-server exited; see {LOGS / 'livekit.log'}")
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/", timeout=1):
                break
        except Exception:
            time.sleep(0.25)
    else:
        raise SystemExit(f"livekit-server did not answer on {port}")
    say(f"livekit up on {port} (pid {p.pid}, listening {listening(p.pid)})")
    return p


def start_node(port: int, data: Path, name: str, livekit_port: int | None = None) -> subprocess.Popen:
    env = node_env(port, data)
    if livekit_port:
        env.update(LIVEKIT_URL=f"ws://127.0.0.1:{livekit_port}", LIVEKIT_API_KEY="devkey", LIVEKIT_API_SECRET="secret")
    p = spawn(
        ["node", "--import", "tsx", "src/index.ts"],
        env=env,
        cwd=REPO / "server",
        log=LOGS / f"{name}.log",
    )
    if not wait_health(port, p):
        raise SystemExit(f"the Node server did not come up on {port}; see {LOGS / (name + '.log')}")
    m = re.search(r"\[server\] pixel-agents (\S+)", (LOGS / f"{name}.log").read_text(errors="replace"))
    if m:
        (DATA / "version.txt").write_text(m.group(1))
    say(f"node server up on {port} (pid {p.pid}, listening {listening(p.pid)})")
    return p


def bearer(port: int) -> str:
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}/desktop/token",
        data=json.dumps({"username": LOGIN, "password": PASSWORD, "token": ADMIN_TOKEN}).encode(),
        headers={"content-type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.load(r)["token"]


def fresh_copy(src: Path, dst_dir: Path) -> None:
    shutil.rmtree(dst_dir, ignore_errors=True)
    dst_dir.mkdir(parents=True)
    shutil.copy(src, dst_dir / "pixel.db")


def electron_run(port: int, names: list[str], out_dir: Path, aux: Path) -> dict[str, str]:
    """Runs the reference half (native/tools/ui-compare/electron.mts, unchanged pictures) for `names`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    aux.mkdir(parents=True, exist_ok=True)
    tok = bearer(port)
    env = dict(os.environ, PA_SHOT_EXTRA="1", PA_SHOT_AUX_DIR=str(aux), PA_SHOT_NODE_DATA=str(DATA / "node"), PA_SHOT_REPEATABLE="1")
    argv = ["node", "--import", "tsx", str(NATIVE / "tools/ui-compare/electron.mts"), str(port), tok, str(out_dir), *names]
    say(f"reference: {len(names)} shot(s)")
    log = LOGS / "electron.log"
    with open(log, "wb") as f:
        r = subprocess.run(argv, cwd=REPO / "server", env=env, stdout=f, stderr=subprocess.STDOUT, timeout=3600)
    status: dict[str, str] = {}
    for line in log.read_text(errors="replace").splitlines():
        m = re.match(r"(ok|FAIL)\s+([^\s:]+):?\s*(.*)$", line)
        if m:
            status[m.group(2)] = "ok" if m.group(1) == "ok" else (m.group(3) or "failed")
    say(f"reference done: {sum(v == 'ok' for v in status.values())} ok, {sum(v != 'ok' for v in status.values())} failed (exit {r.returncode})")
    return status


def reference_names() -> list[str]:
    r = subprocess.run(
        ["node", "--import", "tsx", str(HERE / "list-shots.mts")], cwd=REPO / "server", capture_output=True, text=True
    )
    return [l.strip() for l in r.stdout.splitlines() if l.strip()]


def placements(db: Path) -> dict[str, list[tuple]]:
    """Per zone, where each furniture placement sits: (id, col, row), in the map's own order."""
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        return {
            name: [(f.get("id"), f.get("col"), f.get("row")) for f in json.loads(data).get("furniture", [])]
            for name, data in con.execute("SELECT name, data FROM layouts")
        }
    finally:
        con.close()


def misplaced(db: Path) -> dict[str, int]:
    """Per zone, how many furniture placements do NOT sit where the zone's map file puts them.

    Tiled anchors a tile object at its bottom-left, so its top-left cell is (x, y - height) / tile.
    An importer that does not know a piece's height takes one tile instead, and every taller piece
    lands that much too low: laptops float above their desks, couches stand beside their rugs. That
    world looks plausible in a comparison (both clients show the same wrong map), which is how a
    stale one stayed in use from 2026-12-04 to 2026-12-07. A map's rotated objects are not predicted
    by this formula and are allowed for."""
    out: dict[str, int] = {}
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        rows = list(con.execute("SELECT name, data FROM layouts"))
    finally:
        con.close()
    for name, data in rows:
        tmj = REPO / "assets/tiled/zones" / f"{name}.tmj"
        if not tmj.exists():
            continue
        m = json.loads(tmj.read_text())
        tile = m.get("tilewidth", 16)
        want: dict[tuple[int, int], int] = {}
        turned = 0

        def walk(layers: list) -> None:
            nonlocal turned
            for l in layers:
                if l.get("type") == "group":
                    walk(l.get("layers", []))
                elif l.get("type") == "objectgroup":
                    for o in l.get("objects", []):
                        if "gid" not in o:
                            continue
                        if o.get("rotation"):
                            turned += 1
                            continue
                        k = (round(o["x"] / tile), round((o["y"] - o["height"]) / tile))
                        want[k] = want.get(k, 0) + 1

        walk(m.get("layers", []))
        off = 0
        for f in json.loads(data).get("furniture", []):
            k = (f.get("col"), f.get("row"))
            if want.get(k, 0) > 0:
                want[k] -= 1
            else:
                off += 1
        out[name] = max(0, off - turned)
    return out


def ensure_base(port: int, reseed: bool) -> Path:
    """The seeded world both sides start from: a fresh Node server's database after the account
    joined each compared zone once (that creates the avatar and where it stands), with the pets
    switched off. One copy per client start, so no run inherits another's walking."""
    base = DATA / "base" / "pixel.db"
    if base.exists() and not reseed:
        off = {z: n for z, n in misplaced(base).items() if n}
        if not off:
            return base
        say(f"the seeded world is stale: furniture off the map's positions {off}; rebuilding it")
        # The reference pictures on disk show that stale world too: they are only right again
        # after a run that retakes the reference side (a full run, or --reference).
        (OUT / "STALE-REFERENCES").write_text(
            "The seeded world was rebuilt because its furniture was misplaced. Reference pictures taken\n"
            "before this file's date show the old world; a full run (no --rust) retakes them and removes\n"
            "this file.\n"
        )
    say("seeding the world (fresh Node server, MOCK=0, the account joins uponu, raceway and monza)")
    seed = DATA / "seed"
    shutil.rmtree(seed, ignore_errors=True)
    seed.mkdir(parents=True)
    p = start_node(port, seed, "node-seed")
    try:
        electron_run(port, ["world-uponu", "world-raceway", "world-monza"], OUT / "seed-shots", OUT / "seed-aux")
        # The maps a fresh Node server seeds at boot are imported BEFORE its furniture catalog
        # exists (the catalog is built with the first room), so the importer knows no piece's
        # height and every one taller than a tile lands that much too low: desks slide out from
        # under their laptops, rugs from under their couches. Both clients then agree on a wrong
        # world. A push after a room exists imports with the catalog, which is the map a real
        # deployment shows and the one the Rust importer produces.
        before = placements(seed / "pixel.db")
        r = subprocess.run(
            [str(REPO / "scripts/push-zones.sh"), f"--server=http://127.0.0.1:{port}", f"--token={ADMIN_TOKEN}"],
            cwd=REPO, capture_output=True, text=True, timeout=300,
        )
        (LOGS / "seed-push.log").write_text(r.stdout + r.stderr)
        if r.returncode:
            raise SystemExit(f"pushing the maps to the seeding server failed; see {LOGS / 'seed-push.log'}")
        after = placements(seed / "pixel.db")
        moved = sum(1 for z in after for a, b in zip(before.get(z, []), after[z]) if a != b)
        say(f"maps pushed with the catalog loaded: {moved} placement(s) moved from where the boot seed put them")
    finally:
        stop(p)
    time.sleep(0.5)
    con = sqlite3.connect(seed / "pixel.db")
    con.execute("UPDATE zones SET pets = '[]'")  # an empty selection is "no pets" (zoneStore.ts)
    con.commit()
    con.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    base.parent.mkdir(parents=True, exist_ok=True)
    if base.exists():
        base.unlink()
    con.execute(f"VACUUM INTO '{base}'")
    con.close()
    off = {z: n for z, n in misplaced(base).items() if n}
    if off:
        raise SystemExit(
            f"the seeded world is wrong: furniture off the map's positions {off} (see misplaced() in "
            f"{Path(__file__).name}); not comparing anything against it"
        )
    say(f"seed written: {base} (every placement where its map puts it)")
    return base


# ---------------------------------------------------------------------------------------- Rust side


def hypr(*args: str) -> str:
    return subprocess.run(["hyprctl", *args], capture_output=True, text=True).stdout


def hypr_client(pid: int) -> dict | None:
    try:
        for c in json.loads(hypr("clients", "-j")):
            if c.get("pid") == pid:
                return c
    except json.JSONDecodeError:
        pass
    return None


def place_window(pid: int, secs: float = 60.0) -> bool:
    """Floating, on that monitor's active workspace, exactly the reference viewport. Hyprland 0.57 (Lua
    dispatchers); the window is found by PID, never by class or title."""
    mon = monitor()
    if mon is None:
        say(f"no single monitor for PIXEL_BENCH_MONITOR={MONITOR!r}: the Rust window cannot be placed away from the user's screens")
        return False
    ws = mon["activeWorkspace"]["id"]
    end = time.time() + secs
    while time.time() < end:
        c = hypr_client(pid)
        if c and c.get("mapped", True):
            addr = c["address"]
            w, h = VIEWPORT
            for d in (
                f"hl.dsp.window.float({{ action = 'enable', window = 'address:{addr}' }})",
                f"hl.dsp.window.move({{ workspace = '{ws}', follow = false, window = 'address:{addr}' }})",
                f"hl.dsp.window.resize({{ x = {w}, y = {h}, relative = false, window = 'address:{addr}' }})",
                f"hl.dsp.window.move({{ x = {mon['x'] + WINDOW_AT[0] - 5120}, y = {mon['y'] + WINDOW_AT[1]}, relative = false, window = 'address:{addr}' }})",
            ):
                hypr("dispatch", d)
            time.sleep(0.4)
            c = hypr_client(pid)
            if c and c["size"] == [w, h] and c["floating"] and c["workspace"]["id"] == ws:
                return True
        time.sleep(0.03)
    return False


class Recipes:
    def __init__(self, path: Path):
        d = json.loads(path.read_text())
        self.gap: float = d.get("gap", 0.45)
        self.settle: float = d.get("settle", 0.8)
        self.first: float = d.get("first", 4.0)
        self.reset: list[str] = d.get("reset", ["key Escape", "closeall"])
        self.sessions: dict[str, dict] = d.get("sessions", {})
        self.shots: dict[str, dict] = {k: v for k, v in d["shots"].items() if not k.startswith("_")}

    def session(self, name: str) -> dict:
        return self.sessions.get(name, {})


def build_script(rec: Recipes, shots: list[str], rdir: Path, at_start: bool = False) -> tuple[str, float]:
    """`at_start`: a session that never reaches the world (the boot screens), whose steps count from
    the start of the client (`@<s>`) because "connected" never happens."""
    steps: list[tuple[float, str]] = []
    t = rec.first
    for name in shots:
        r = rec.shots[name]
        steps.append((t, f"mark {name}"))
        for s in r.get("steps", []):
            if s.startswith("wait "):
                t += float(s.split()[1])
                continue
            steps.append((t, s))
            t += rec.gap
        t += r.get("settle", rec.settle)
        steps.append((t, f"dump {rdir / (name + '.dump.json')}"))
        steps.append((t, f"shot {rdir / (name + '.window.png')}"))
        if r.get("dynamic"):
            for i, off in enumerate(DYN_AT):
                if off:
                    steps.append((t + off, f"shot {rdir / (name + f'.dyn{i + 1}.png')}"))
            t += DYN_AT[-1] + 0.2
        t += 0.4
        for s in r.get("reset", rec.reset):
            steps.append((t, s))
            t += rec.gap
        t += 0.3
    steps.append((t + 0.8, "quit"))
    pre = "@" if at_start else ""
    return ";".join(f"{pre}{a:.2f}:{b}" for a, b in steps), t + 0.8


def admin_fixture(db: Path, unset: bool = False) -> None:
    """The rows the original's admin shots fake in the page (ADMIN_STUB in native/tools/ui-compare/
    shots/admin.mts), written into the Rust side's own copy of the world: the other accounts, two
    more zones and two meeting rooms. The base world stays as it is, so no other shot changes."""
    NOW = 1_700_000_000_000
    con = sqlite3.connect(db)
    for uid, name, pw, role, dis in [
        ("kate", "Kate", "x", "user", 0), ("bob", "Bob", "x", "user", 1), ("ida", "Ida", None, "user", 0),
    ]:
        con.execute(
            "INSERT OR REPLACE INTO users (user_id, username, pw_hash, pw_algo, is_admin, agent_token, created_at, role, disabled)"
            " VALUES (?,?,?,?,0,?,?,?,?)",
            (uid, name, pw, "scrypt" if pw else None, "tok-" + uid, NOW, role, dis),
        )
    con.execute("UPDATE users SET username='shots' WHERE user_id='shots'")
    con.execute("UPDATE zones SET owner_id='shots' WHERE id='uponu'")
    con.execute("DELETE FROM zones WHERE id IN ('monza','raceway')")  # the original's stub lists three zones
    con.execute("INSERT OR REPLACE INTO zones (id,label,created_at,pets,pw_hash,owner_id,is_private) VALUES ('vault','Vault',1,'[]','x',NULL,1)")
    con.execute("INSERT OR REPLACE INTO zones (id,label,created_at,pets,pw_hash,owner_id,is_private) VALUES ('lobby','Lobby',2,'[]','x','kate',0)")
    con.execute("INSERT OR REPLACE INTO zone_acl VALUES ('uponu','shots')")
    con.execute("INSERT OR REPLACE INTO zone_acl VALUES ('uponu','ida')")
    con.execute("INSERT OR REPLACE INTO zone_admins VALUES ('uponu','kate')")
    # The stub answers the same lists for every zone; the private one is what the shots open.
    for uid in ("shots", "ida"):
        con.execute("INSERT OR REPLACE INTO zone_acl VALUES ('vault',?)", (uid,))
    con.execute("INSERT OR REPLACE INTO zone_admins VALUES ('vault','kate')")
    con.execute("INSERT OR REPLACE INTO zone_admins VALUES ('lobby','kate')")
    con.execute("INSERT OR REPLACE INTO zone_admins VALUES ('uponu','kate')")
    # The stub answers the same two arcade cabinets for every zone ('12,8' Retro corner on the default
    # games, '20,3' unnamed with Doom only). A real server reads them off the zone's saved layout, so
    # the zones get a layout row holding just those two placements (nothing joins these zones) and the
    # second cabinet its override. uponu keeps its real map.
    lay = json.dumps({"furniture": [
        {"col": 12, "row": 8, "name": "Retro corner", "action": {"kind": "arcade"}},
        {"col": 20, "row": 3, "action": {"kind": "arcade"}},
    ]})
    for z in ("vault", "lobby"):
        con.execute("INSERT OR REPLACE INTO layouts (name,data,updated_at) VALUES (?,?,?)", (z, lay, NOW))
        con.execute("INSERT OR REPLACE INTO arcade_cabinet_games VALUES (?,?,?)", (z, "20,3", json.dumps(["doom"])))
    for uid in ("shots", "ida"):
        con.execute("INSERT OR REPLACE INTO zone_acl VALUES ('lobby',?)", (uid,))
    # uponu keeps its real map, but its one arcade cabinet becomes the stub's first ('12,8', named)
    # and a second one ('20,3', Doom only) is added: the stub lists the same two under every zone.
    row = con.execute("SELECT data FROM layouts WHERE name='uponu'").fetchone()
    if row:
        ul = json.loads(row[0])
        fur = [f for f in ul.get("furniture", []) if (f.get("action") or {}).get("kind") != "arcade"]
        fur += [
            {"uid": "adm_cab_1", "id": "ARCADE", "col": 12, "row": 8, "zOffset": 99, "name": "Retro corner", "action": {"kind": "arcade"}},
            {"uid": "adm_cab_2", "id": "ARCADE", "col": 20, "row": 3, "zOffset": 99, "action": {"kind": "arcade"}},
        ]
        ul["furniture"] = fur
        con.execute("UPDATE layouts SET data=? WHERE name='uponu'", (json.dumps(ul),))
        con.execute("INSERT OR REPLACE INTO arcade_cabinet_games VALUES (?,?,?)", ("uponu", "20,3", json.dumps(["doom"])))
    # NOT done: the stub's members answer names Kate as owner of EVERY zone, while its zone list says
    # Vault has none. Giving the real Vault row an owner makes the zone list's auto-sized Owner column
    # narrower ('(none)' is the widest cell) and moves every cell right of it by up to 9 px in six
    # shots, to fix one owner row in one: so the zone list stays truthful and that row is residual.
    quotes = "# Morning\nGood morning, everyone.\nHas anybody seen my stapler?\n\n# Later\nThe coffee machine is plotting something.\nHas anybody seen my stapler?\n"
    con.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('talkingQuotes', ?)", (json.dumps(quotes),))
    # Kate has two-factor sign-in on (the stub's `totp: true`).
    con.execute("INSERT OR REPLACE INTO user_totp (user_id, secret, enabled, last_step, recovery, created_at) VALUES ('kate','JBSWY3DPEHPK3PXP',1,-1,'[]',?)", (NOW,))
    # The default games of the arcade tab: Doom and Commander Keen ticked, Wolfenstein not.
    con.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('arcadeDefaultGames', ?)", (json.dumps(["doom", "keen"]),))
    # The panel's override of the sign-in connection (the stub's `override` values).
    con.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('oidcConnection', ?)",
                (json.dumps({"issuer": "https://id.example.com", "clientId": "123@pixels"}),))
    if unset:  # the sign-in tab of a world with no provider anywhere
        con.execute("DELETE FROM settings WHERE key='oidcConnection'")
    con.commit()
    con.close()


ADMIN_ARCADE = [
    {"id": "doom", "title": "Doom", "emulator": "jsdos", "file": "doom.jsdos"},
    {"id": "keen", "title": "Commander Keen", "emulator": "jsdos", "file": "keen.jsdos"},
    {"id": "wolf", "title": "Wolfenstein 3D", "emulator": "jsdos", "file": "wolf.jsdos"},
]
# The sign-in environment the Rust server is started with in the admin sessions: a complete
# provider, so that its answer is something a real server gives (the stub's environment has no
# client id and no redirect URI and still calls itself configured, which no server does).
ADMIN_OIDC_ENV = {
    "PIXEL_OIDC_ISSUER": "https://login.example.org",
    "PIXEL_OIDC_CLIENT_ID": "env-client",
    "PIXEL_OIDC_REDIRECT_URI": "https://pixels.example.org/auth/oauth/callback",
    "PIXEL_OIDC_CLIENT_SECRET": "not-a-real-secret",
    "PIXEL_OIDC_SCOPES": "openid profile",
}


def admin_arcade_dir() -> Path:
    d = DATA / "arcade-content"
    d.mkdir(parents=True, exist_ok=True)
    (d / "catalog.json").write_text(json.dumps(ADMIN_ARCADE))
    return d


def admin_rooms(db: Path, live: bool = False) -> None:
    """The two meeting rooms of the stub. Written once the server runs: it prunes expired rooms at
    boot, and the second (the stub's 'expired' one) is in the past. The first reads 'active' in the
    stub whatever its dates say; the real server derives it from the clock, so its expiry is the
    stub's own date 76 years on (same day and time, so only the year digits differ)."""
    NOW = 1_700_000_000_000
    con = sqlite3.connect(db, timeout=10)
    con.execute("INSERT OR REPLACE INTO meeting_rooms VALUES ('standup-1','kate','Standup',?,?,'x')", (NOW, 4_102_444_800_000 if live else 4_098_464_000_000))
    con.execute("INSERT OR REPLACE INTO meeting_rooms VALUES ('old-one','bob','',?,?,NULL)", (NOW - 172_800_000, NOW - 86_400_000))
    con.commit()
    con.close()


def run_rust_session(rec: Recipes, sname: str, shots: list[str], base: Path, port: int, binaries: dict[str, Path]) -> dict[str, str]:
    """One server on a fresh copy of the world, one client start, many shots. Returns a reason per
    shot that failed (nothing for the ones that produced a window picture)."""
    rdir = OUT / "rust"
    rdir.mkdir(parents=True, exist_ok=True)
    for n in shots:
        for f in rdir.glob(f"{n}.*"):
            f.unlink()
    sess = rec.session(sname)
    data = DATA / "rust"
    fresh_copy(base, data)
    admin = str(sess.get("fixture", "")).startswith("admin")
    if admin:
        admin_fixture(data / "pixel.db", unset=sess.get("fixture") == "admin-unset")
    version = (DATA / "version.txt").read_text() if (DATA / "version.txt").exists() else ""
    senv = dict(os.environ)
    for k in list(senv):
        if k.startswith("PIXEL_"):
            del senv[k]
    senv.update(
        PIXEL_RS_PORT=str(port),
        PIXEL_RS_HOST="127.0.0.1",
        PIXEL_STREAM_DATA_DIR=str(data),
        PIXEL_REPO_DIR=str(REPO),
        PIXEL_RS_ZONE=sess.get("zone", "uponu"),
    )
    if version:
        senv["PIXEL_VERSION"] = version
    if admin:
        senv["ARCADE_CONTENT_DIR"] = str(admin_arcade_dir())
        if sess.get("fixture") != "admin-unset":
            senv.update(ADMIN_OIDC_ENV)
    srv = spawn([str(binaries["server"])], env=senv, cwd=REPO, log=LOGS / "rust-server.log")
    reasons: dict[str, str] = {}
    try:
        if not wait_health(port, srv):
            return {n: f"the Rust server did not come up (see {LOGS / 'rust-server.log'})" for n in shots}
        if admin:
            admin_rooms(data / "pixel.db", live=sess.get("fixture") == "admin-live")
        script, total = build_script(rec, shots, rdir, bool(sess.get("start")))
        cfg = DATA / "rs-config"
        shutil.rmtree(cfg, ignore_errors=True)
        cenv = dict(os.environ)
        for k in list(cenv):
            if k.startswith("PIXEL_"):
                del cenv[k]
        cenv.update(
            PIXEL_RS_URL=f"http://127.0.0.1:{port}",
            PIXEL_RS_USER=LOGIN,
            PIXEL_RS_PASSWORD=PASSWORD,
            PIXEL_RS_CONFIG_DIR=str(cfg),
            XDG_CONFIG_HOME=str(DATA / "xdg"),
            PIXEL_RS_NO_AUDIO="1",
            # The reference is device scale 1. XWayland would hand the window this desktop's
            # Xft.dpi scale (1.0833 here), which makes every size in it 8 % off for no reason of
            # the client's: pin it, so one logical pixel is one picture pixel on both sides.
            WINIT_X11_SCALE_FACTOR="1",
            PIXEL_RS_PROBE=script,
            # The system keyring and anything else on the session bus stay out of it.
            DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent",
        )
        cenv.update(sess.get("env", {}))
        # `unset`: variables a session starts WITHOUT (the boot screens: no URL / no sign-in shortcut).
        for k in sess.get("unset", []):
            cenv.pop(k, None)
        clog = LOGS / f"rust-client-{sname}.log"
        cli = spawn([str(binaries["client"])], env=cenv, cwd=REPO, log=clog)
        placed = place_window(cli.pid)
        if not placed:
            reasons["*"] = "the window could not be placed on the PIXEL_BENCH_MONITOR monitor at 1600x900"
        end = time.time() + total + 40
        while cli.poll() is None and time.time() < end:
            time.sleep(0.3)
        if cli.poll() is None:
            say(f"  client still running after {total + 40:.0f} s: stopping it (pid {cli.pid})")
            stop(cli)
            reasons["*"] = reasons.get("*", "") + "client did not quit in time"
        time.sleep(0.6)
        log = clog.read_text(errors="replace")
        # PROBE_FAIL lines belong to the shot whose PROBE_MARK came last.
        cur = None
        for line in log.splitlines():
            line = re.sub(r"\x1b\[[0-9;]*m", "", line)
            if line.startswith("PROBE_MARK "):
                cur = line.split(" ", 1)[1].strip()
            elif line.startswith("PROBE_FAIL") and cur:
                reasons[cur] = (reasons.get(cur, "") + " " + line).strip()
        for n in shots:
            png = rdir / f"{n}.window.png"
            if not png.exists():
                reasons.setdefault(n, "no picture was taken (" + ("client exit " + str(cli.returncode)) + ")")
        if "*" in reasons:
            for n in shots:
                reasons[n] = (reasons.get(n, "") + " " + reasons["*"]).strip()
            del reasons["*"]
        return reasons
    finally:
        stop(srv)


# ---------------------------------------------------------------------------------------- comparing


def own_rect(dump: dict, spec: dict) -> tuple[list[float] | None, str]:
    """The Rust surface's rectangle from what egui drew: the smallest area holding every named text."""
    texts = spec.get("texts", [])
    found = []
    for want in texts:
        # A label is its words: the Rust client prefixes the icon glyph to the same string ("🔊 Audio").
        words = [t for t in dump["texts"] if t["text"].strip() == want]
        hits = words or [t for t in dump["texts"] if want in t["text"]]
        if not hits:
            return None, f"text {want!r} not drawn"
        found.append(hits[-1]["rect"])
    if not found:
        return None, "no texts to look for"

    def inside(a: list[float], r: list[float]) -> bool:
        return a[0] <= r[0] + 1 and a[1] <= r[1] + 1 and a[0] + a[2] >= r[0] + r[2] - 1 and a[1] + a[3] >= r[1] + r[3] - 1

    areas = [a["rect"] for a in dump["areas"] if all(inside(a["rect"], f) for f in found)]
    if areas:
        return min(areas, key=lambda a: a[2] * a[3]), "area"
    x0 = min(f[0] for f in found)
    y0 = min(f[1] for f in found)
    x1 = max(f[0] + f[2] for f in found)
    y1 = max(f[1] + f[3] for f in found)
    return [x0, y0, x1 - x0, y1 - y0], "texts"


def process_shot(name: str, rec: Recipes, threshold: int) -> dict:
    ref_dir, rust_dir = OUT / "electron", OUT / "rust"
    entry: dict = {"status": "compared", "notes": []}
    if REF_STATUS.get(name, "ok") != "ok":
        entry["reference_failed"] = REF_STATUS[name]
    ref_png, ref_win = ref_dir / f"{name}.png", ref_dir / f"{name}.window.png"
    rust_win = rust_dir / f"{name}.window.png"
    recipe = rec.shots.get(name)
    if not ref_png.exists():
        entry["status"] = "missing-reference"
    if recipe is None:
        entry["status"] = "missing-recipe"
        return entry
    if not rust_win.exists():
        entry["status"] = "rust-failed"
        return entry
    if not ref_png.exists():
        return entry
    rect_ref = json.loads((ref_dir / f"{name}.rect.json").read_text()) if (ref_dir / f"{name}.rect.json").exists() else None
    wr = cmp.load(rust_win)
    if (wr.shape[1], wr.shape[0]) != VIEWPORT:
        entry["notes"].append(f"rust window picture is {wr.shape[1]}x{wr.shape[0]}, not {VIEWPORT[0]}x{VIEWPORT[1]}")
    dump = json.loads((rust_dir / f"{name}.dump.json").read_text()) if (rust_dir / f"{name}.dump.json").exists() else None
    # Which rectangle of the Rust window is the surface the reference photographed?
    spec = recipe.get("crop", {})
    how, rect = "window", None
    whole_window = rect_ref is None or rect_ref.get("selector") is None
    if whole_window:
        how, rect = "window", None
    elif "rect" in spec:
        how, rect = "rect", spec["rect"]
    elif "texts" in spec and dump:
        rect, how = own_rect(dump, spec)
        # egui snaps a window to whole pixels where the browser lays it out at fractions: a surface
        # that is within a pixel of the reference's in position and size IS the reference's, and
        # cropping both outwards must give them the same rows. Without this a box 0.4 px to one
        # side comes out one column short.
        if rect is not None and how == "area" and rect_ref and all(
            abs(a - rect_ref[k]) < 1.0 for a, k in zip(rect, "xywh")
        ):
            entry["notes"].append("area within 1 px of the reference: cropped like it")
            rect = [rect_ref[k] for k in "xywh"]
        if rect is None:
            entry["notes"].append(f"surface not found in the Rust window ({how}); cropped like the reference instead")
            how = "ref"
    if rect is None and not whole_window:
        rect = [rect_ref["x"], rect_ref["y"], rect_ref["w"], rect_ref["h"]]
        how = how if how == "ref" else "ref"
    rust_surface = wr if rect is None else cmp.crop(wr, rect)
    if rust_surface.size == 0:
        entry["status"] = "rust-failed"
        entry["notes"].append("the surface rectangle lies outside the window")
        return entry
    cmp.save(rust_surface, rust_dir / f"{name}.png")
    (rust_dir / f"{name}.rect.json").write_text(json.dumps({"rect": rect, "how": how}) + "\n")
    ref_surface = cmp.load(ref_png)
    # What animates is masked: pixels that changed between two pictures of the same side.
    mask_w = None
    if recipe.get("dynamic"):
        aux = OUT / "aux" / "electron"
        m = []
        ref_dyn = [aux / f"{name}.dyn{i + 1}.png" for i in range(len(DYN_AT))]
        # The first Rust picture is the shot's own window picture.
        rust_dyn = [rust_win] + [rust_dir / f"{name}.dyn{i + 1}.png" for i in range(1, len(DYN_AT))]
        if all(p.exists() for p in ref_dyn):
            m.append(cmp.dynamic_mask(ref_dyn, threshold))
        if all(p.exists() for p in rust_dyn):
            m.append(cmp.dynamic_mask(rust_dyn, threshold))
        if m:
            h = max(x.shape[0] for x in m)
            w = max(x.shape[1] for x in m)
            mask_w = np_zeros(h, w)
            for x in m:
                mask_w[: x.shape[0], : x.shape[1]] |= x
            cmp.save(mask_w[..., None].repeat(3, axis=2) * 255, OUT / "diff" / f"{name}.mask.png")
        else:
            entry["notes"].append("dynamic shot without its aux pictures: nothing masked")
        if m and not all(p.exists() for p in ref_dyn):
            entry["notes"].append("dynamic shot without the reference's aux pictures: only what moves in the Rust window is masked")
    surf_mask = None if rect is not None else mask_w
    if rect is None and ref_win.exists():
        # The surface IS the window: the reference's stale black rectangle is in it too.
        art_s = capture_artefact_mask(ref_surface)
        if art_s is not None:
            surf_mask = art_s if surf_mask is None else np_or(surf_mask, art_s)
            entry["notes"].append("surface: the reference's stale-compositor black rectangle (474x65 at y 756) is masked")
    if recipe.get("mask_rects"):
        # Rectangles [x, y, w, h] of the SURFACE left out on purpose: data the two servers cannot
        # share (a QR code minted per enrolment), named in the recipe, counted in masked_share.
        # (added to whatever is masked already: an animation, the reference's stale rectangle)
        if surf_mask is None:
            surf_mask = np_zeros(ref_surface.shape[0], ref_surface.shape[1])
        for mx, my, mw, mh in recipe["mask_rects"]:
            surf_mask[int(my): int(my + mh), int(mx): int(mx + mw)] = True
        entry["notes"].append(f"surface: {len(recipe['mask_rects'])} rectangle(s) masked (recipe mask_rects)")
    port_rect = server_port_rect(ref_dir / f"{name}.boxes.txt") if recipe.get("mask_port") else None
    if port_rect is not None:
        # The two servers run side by side (:27400 and :27401): the sign-in screens print the address,
        # so the digits of the port are the one place where the pictures cannot agree. Only that
        # rectangle is left out (in the surface and, below, in the window picture).
        mx, my, mw, mh = port_rect
        if surf_mask is None:
            surf_mask = np_zeros(ref_surface.shape[0], ref_surface.shape[1])
        surf_mask[int(my): int(my + mh) + 1, int(mx): int(mx + mw) + 1] = True
        entry["notes"].append("surface: the digits of the server port (:27400 against :27401) are masked (recipe mask_port)")
    surf = cmp.compare_files(ref_png, rust_dir / f"{name}.png", OUT / "side" / f"{name}.png", OUT / "diff" / f"{name}.png", threshold,
                             surf_mask)
    entry.update(surf)
    entry["rect_ref"] = None if rect_ref is None else [round(rect_ref[k], 1) for k in "xywh"]
    entry["rect_rust"] = None if rect is None else [round(v, 1) for v in rect]
    entry["crop"] = how
    if rect is not None and rect_ref is not None and how == "area":
        entry["offset"] = [round(rect[0] - rect_ref["x"], 1), round(rect[1] - rect_ref["y"], 1)]
    if ref_win.exists():
        wmask = mask_w
        art = capture_artefact_mask(cmp.load(ref_win))
        if art is not None:
            wmask = art if mask_w is None else (np_or(mask_w, art))
            entry["notes"].append("window: the reference's stale-compositor black rectangle (474x65 at y 756) is masked")
        if port_rect is not None and rect_ref is not None:
            pm = np_zeros(900, 1600)
            pm[int(rect_ref["y"] + port_rect[1]): int(rect_ref["y"] + port_rect[1] + port_rect[3]) + 1,
               int(rect_ref["x"] + port_rect[0]): int(rect_ref["x"] + port_rect[0] + port_rect[2]) + 1] = True
            wmask = pm if wmask is None else np_or(wmask, pm)
        if recipe.get("mask_window_rects"):
            # Rectangles [x, y, w, h] of the WINDOW picture that cannot agree by nature (live video
            # against a placeholder), named in the recipe and counted in the window's masked_share.
            rm = np_zeros(900, 1600)
            for mx, my, mw, mh in recipe["mask_window_rects"]:
                rm[int(my): int(my + mh), int(mx): int(mx + mw)] = True
            wmask = rm if wmask is None else np_or(wmask, rm)
            entry["notes"].append(f"window: {len(recipe['mask_window_rects'])} rectangle(s) masked (recipe mask_window_rects)")
        win = cmp.compare_files(ref_win, rust_win, OUT / "side" / f"{name}.window.png", OUT / "diff" / f"{name}.window.png", threshold, wmask)
        entry["window"] = {k: win[k] for k in ("diff_share", "mean_dist", "bbox", "masked_share", "missing_share")}
    return entry


def server_port_rect(boxes: Path):
    """[x, y, w, h] (relative to the surface) of the port digits in the reference's `code` box that
    shows the server address, from boxes.txt: the box is a monospace run, so the last five characters
    (the digits after the final colon) are the last 5/len of its width."""
    if not boxes.exists():
        return None
    for line in boxes.read_text().splitlines():
        m = re.match(r'\s*code\s+\[([\d.]+),([\d.]+) ([\d.]+)x([\d.]+)\].*"(https?://[^"]*:(\d+))"', line)
        if m:
            x, y, w, h = (float(m.group(i)) for i in range(1, 5))
            addr, port = m.group(5), m.group(6)
            cw = w / len(addr)
            return [x + w - cw * len(port), y, cw * len(port), h]
    return None


def np_or(a, b):
    h, w = max(a.shape[0], b.shape[0]), max(a.shape[1], b.shape[1])
    out = np_zeros(h, w)
    out[: a.shape[0], : a.shape[1]] |= a
    out[: b.shape[0], : b.shape[1]] |= b
    return out


def capture_artefact_mask(win):
    """Headless Electron leaves a pure-black 474x65 rectangle at y 756..820 in about 25 of the reference
    window pictures (a stale compositor tile: no element of the original is there, and elementsFromPoint
    answers only the canvas). Find it by being exactly (0,0,0) over rows 756..820 for >= 400 columns and
    return a mask of it, so it does not inflate every window diff of those shots."""
    band = win[756:821, :, :3]
    if band.shape[0] < 65:
        return None
    black = (band == 0).all(axis=2).all(axis=0)
    if int(black.sum()) < 400:
        return None
    m = np_zeros(win.shape[0], win.shape[1])
    m[756:821, black] = True
    return m


def np_zeros(h: int, w: int):
    import numpy as np

    return np.zeros((h, w), bool)


# -------------------------------------------------------------------------------------------- main


def main() -> int:
    ap = argparse.ArgumentParser(prog="rust-ui-compare", add_help=False)
    ap.add_argument("shots", nargs="*")
    ap.add_argument("--reference", action="store_true")
    ap.add_argument("--rust", action="store_true")
    ap.add_argument("--compare", action="store_true")
    ap.add_argument("--reseed", action="store_true")
    ap.add_argument("--build", action="store_true")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--port", type=int, default=27400)
    ap.add_argument("--threshold", type=int, default=cmp.DEFAULT_THRESHOLD)
    ap.add_argument("--recipes", default=str(HERE / "recipes.json"))
    a = ap.parse_args()
    for d in ("electron", "rust", "side", "diff", "aux/electron", "logs", "data"):
        (OUT / d).mkdir(parents=True, exist_ok=True)
    rec = Recipes(Path(a.recipes))
    universe = list(dict.fromkeys(
        reference_names()
        + sorted({p.name.split(".")[0] for p in (OUT / "electron").glob("*.png") if p.name.endswith(".png") and ".window." not in p.name and ".FAILED." not in p.name})
        + list(rec.shots)
    ))
    names = universe if not a.shots else [n for n in universe if any(fnmatch.fnmatch(n, pat) for pat in a.shots)]
    unknown = [p for p in a.shots if not any(fnmatch.fnmatch(n, p) for n in universe)]
    if unknown:
        say(f"no such shot: {' '.join(unknown)}")
        if not names:
            return 2
    report_path = OUT / "report.json"
    report: dict = json.loads(report_path.read_text()) if report_path.exists() else {}
    report.setdefault("shots", {})
    # Entries for shots that no longer exist anywhere (no shot file, no recipe, no picture) are stale.
    report["shots"] = {k: v for k, v in report["shots"].items() if k in universe}
    st_path = OUT / "status.json"
    status: dict = json.loads(st_path.read_text()) if st_path.exists() else {"reference": {}, "rust": {}}

    status["reference"] = {k: v for k, v in status.get("reference", {}).items() if k in universe}
    status["rust"] = {k: v for k, v in status.get("rust", {}).items() if k in universe}

    if a.list:
        for n in universe:
            r = rec.shots.get(n)
            e = report["shots"].get(n, {})
            say(f"{n:34} reference={'yes' if (OUT / 'electron' / (n + '.png')).exists() else ' no'} recipe={'yes' if r else ' no'} "
                f"{e.get('status', '-'):17} {('diff ' + format(e['diff_share'], '.3f')) if 'diff_share' in e else ''}")
        return 0

    only_ref, only_rust, only_cmp = a.reference, a.rust, a.compare
    do_ref = not (only_rust or only_cmp)
    do_rust = not (only_ref or only_cmp)

    if do_rust and monitor() is None:
        say(f"no single monitor for PIXEL_BENCH_MONITOR={MONITOR!r}: set it to the monitor the Rust window may open on "
            "(a connector name or a part of its description, see `hyprctl monitors`); nothing was started")
        return 1
    if a.build and do_rust:
        say("cargo build -p pa-client -p pa-server (debug)")
        env = dict(os.environ, PATH=f"{Path.home() / '.cargo/bin'}:{os.environ['PATH']}")
        if subprocess.run(["cargo", "build", "-p", "pa-client", "-p", "pa-server"], cwd=RUST, env=env).returncode:
            return 1
    binaries = {"client": RUST / "target/debug/pa-client", "server": RUST / "target/debug/pa-server"}
    if do_rust:
        for k, b in binaries.items():
            if not b.exists():
                say(f"{b} is missing: build it first (cd rust && cargo build -p pa-client -p pa-server) or pass --build")
                return 1
    # The two ports of this run: the Node server's and the Rust server's.
    node_port, rust_port = a.port, a.port + 1

    if do_ref or do_rust:
        base = ensure_base(node_port + 2, a.reseed)

    if do_ref:
        for n in names:
            for f in (OUT / "electron").glob(f"{n}.*"):
                if f.name.count(".") >= 1 and f.name.split(".")[0] == n:
                    f.unlink()
            for f in (OUT / "aux" / "electron").glob(f"{n}.*"):
                f.unlink()
        fresh_copy(base, DATA / "node")
        want_calls = any(n.startswith("call-") for n in names)
        lk = start_livekit(27480) if want_calls else None
        try:
            p = start_node(node_port, DATA / "node", "node", 27480 if want_calls else None)
        except BaseException:
            if lk:
                stop(lk)
            raise
        # The call shots write a meeting room straight into `native/target/test-data/<port>/pixel.db`
        # (native/scripts/test-server.sh's layout): a symlink from there to this run's data directory,
        # made for the run and removed after it, keeps those shots working without moving the data.
        link = NATIVE / "target" / "test-data" / str(node_port)
        made_link = False
        if not link.exists() and not link.is_symlink():
            link.parent.mkdir(parents=True, exist_ok=True)
            link.symlink_to(DATA / "node")
            made_link = True
        try:
            known = set(reference_names())
            want = [n for n in names if n in known]
            status["reference"].update(electron_run(node_port, want, OUT / "electron", OUT / "aux" / "electron"))
            if not a.shots:
                (OUT / "STALE-REFERENCES").unlink(missing_ok=True)  # every reference is of this world again
        finally:
            stop(p)
            if lk:
                stop(lk)
            if made_link and link.is_symlink():
                link.unlink()

    if do_rust:
        todo = [n for n in names if n in rec.shots]
        by_session: dict[str, list[str]] = {}
        for n in todo:
            by_session.setdefault(rec.shots[n].get("session", "default"), []).append(n)
        say(f"rust: {len(todo)} shot(s) in {len(by_session)} client start(s)")
        for s, ns in by_session.items():
            say(f"  session {s}: {', '.join(ns)}")
            fails = run_rust_session(rec, s, ns, base, rust_port, binaries)
            for n in ns:
                status["rust"][n] = fails.get(n, "ok")
            for n, why in fails.items():
                say(f"    FAIL {n}: {why[:160]}")

    st_path.write_text(json.dumps(status, indent=1, sort_keys=True))
    REF_STATUS.update(status["reference"])
    say("comparing")
    for n in names:
        e = process_shot(n, rec, a.threshold)
        if e["status"] == "rust-failed" and status["rust"].get(n, "ok") != "ok":
            e["reason"] = status["rust"][n]
        if e["status"] == "missing-reference" and status["reference"].get(n, "ok") != "ok":
            e["reason"] = status["reference"][n]
        report["shots"][n] = e
        tag = e["status"] if e["status"] != "compared" else f"diff {e['diff_share']:.3f} dist {e['mean_dist']:.1f}" + ("" if e["size_match"] else " SIZE")
        say(f"  {n:34} {tag}")
    report["threshold"] = a.threshold
    report["viewport"] = list(VIEWPORT)
    report["generated"] = time.strftime("%Y-%m-%d %H:%M:%S")
    report_path.write_text(json.dumps(report, indent=1, sort_keys=True))
    say(f"report: {report_path}\npictures: {OUT / 'side'}  {OUT / 'diff'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
