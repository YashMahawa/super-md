#!/usr/bin/env python3
"""Super MD vs Obsidian: startup, memory and CPU on the same notes.

Runs on a private, headless wlroots desktop (Sway with WLR_BACKENDS=headless),
never on the user's own display. Each app gets an isolated config directory
and its own D-Bus session, so no real vault, settings or open notes are used.

What one run measures (see benchmarks/README.md for the full method):

  window_ms         spawn -> the app's first window is mapped by the compositor
  first_paint_ms    spawn -> first captured frame that differs from the empty
                    workspace
  ready_ms          spawn -> last frame that still changed (>= CHANGE_FRAC of
                    pixels) before the screen stayed still for SETTLE_S;
                    "visually complete" with the note rendered
  idle_cpu_pct      CPU time of all app processes over IDLE_S, idle, note open
  idle_wakeups_s    context switches per second of all app threads over IDLE_S
  rss_mb, pss_mb    summed from /proc/PID/smaps_rollup over every app process
                    (Electron helpers included), after the idle window
  scroll_cpu_pct    CPU time of all app processes while the mouse wheel
                    scrolls the note for SCROLL_S
  rss_after_scroll_mb, pss_after_scroll_mb

Usage, inside a headless Sway (any machine; see benchmarks/README.md):
  SMD_BENCH_HEADLESS_SWAY=1 SWAYSOCK=... WAYLAND_DISPLAY=... \
      python3 benchmarks/run_bench.py --note small=notes/small.md \
      --note large=notes/large.md --runs 5 --out results.json

or through the author's private test desktop:
  caelestia-agent-desktop exec -- python3 benchmarks/run_bench.py ...

A note given as A:B uses A for Super MD and B for Obsidian (for example a
portable .smd and the same note unpacked to Markdown with its assets).
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import shutil
import signal
import statistics
import subprocess
import sys
import time
import uuid
from pathlib import Path

import numpy as np

CHANGE_FRAC = 0.002      # a frame "changed" when >= 0.2 % of pixels differ
PAINT_FRAC = 0.01        # first paint: >= 1 % differ from the empty workspace
SETTLE_S = 3.0           # still this long -> visually complete
LAUNCH_TIMEOUT_S = 40.0
POST_READY_S = float(os.environ.get("BENCH_POST_READY_S", 10))  # settle before idle
IDLE_S = float(os.environ.get("BENCH_IDLE_S", 30))
SCROLL_S = float(os.environ.get("BENCH_SCROLL_S", 10))
SCROLL_HZ = 10           # one wheel notch every 100 ms
CLK_TCK = os.sysconf("SC_CLK_TCK")
PAGE = os.sysconf("SC_PAGE_SIZE")

# Session plumbing started by the private D-Bus session, not by the app
# itself. Both apps get the same helpers; they are reported separately.
HELPER_COMMS = (
    "dbus-daemon", "dbus-run-sessio", "dbus-broker", "at-spi-bus-laun",
    "at-spi2-registr", "xdg-desktop-por", "xdg-document-po", "xdg-permission-",
    "gvfsd", "gvfsd-fuse", "gvfs-udisks2-vo", "dconf-service",
)

DESKTOP = "caelestia-agent-desktop"


# ---------------------------------------------------------------- desktop

def sway(*args: str) -> str:
    return subprocess.run(["swaymsg", "-s", os.environ["SWAYSOCK"], *args],
                          check=True, capture_output=True, text=True).stdout


# With SMD_BENCH_HEADLESS_SWAY=1 the script drives a plain headless Sway through
# swaymsg; otherwise it expects the author's private test desktop.
PLAIN_SWAY = os.environ.get("SMD_BENCH_HEADLESS_SWAY") == "1"
SCROLL_CHECK_BYTES = 20_000


def require_private_desktop() -> None:
    if PLAIN_SWAY:
        if not os.environ.get("SWAYSOCK") or not os.environ.get("WAYLAND_DISPLAY"):
            sys.exit("refusing to run: set SWAYSOCK and WAYLAND_DISPLAY of the headless Sway")
    else:
        sock = os.environ.get("SWAYSOCK") or \
            f"/run/user/{os.getuid()}/caelestia-agent-desktop/sway.sock"
        os.environ["SWAYSOCK"] = sock
        if "caelestia-agent-desktop" not in os.environ.get("WAYLAND_DISPLAY", ""):
            sys.exit("refusing to run: WAYLAND_DISPLAY is not the private desktop "
                     "(run through `caelestia-agent-desktop exec --`, or start a "
                     "headless Sway and set SMD_BENCH_HEADLESS_SWAY=1)")
    outputs = json.loads(sway("-t", "get_outputs"))
    if not outputs or not all(o["name"].startswith("HEADLESS") for o in outputs):
        sys.exit("refusing to run: the compositor has a non-headless output")


def capture() -> np.ndarray:
    raw = subprocess.run(["grim", "-t", "ppm", "-"], check=True,
                         capture_output=True).stdout
    # P6\n<w> <h>\n255\n<data>
    parts = raw.split(b"\n", 3)
    w, h = map(int, parts[1].split())
    img = np.frombuffer(parts[3], dtype=np.uint8, count=w * h * 3)
    return img.reshape(h, w, 3)[::2, ::2].astype(np.int16)


def changed(a: np.ndarray, b: np.ndarray) -> float:
    return float((np.abs(a - b).max(axis=2) > 8).mean())


def windows_for(pids: set[int]) -> list[dict]:
    found = []

    def walk(node):
        if node.get("pid") in pids and node.get("type") in ("con", "floating_con"):
            found.append(node)
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            walk(child)

    walk(json.loads(sway("-t", "get_tree")))
    return found


def pointer_to(x: int, y: int) -> None:
    if PLAIN_SWAY:
        sway("seat", "-", "cursor", "set", str(x), str(y))
    else:
        subprocess.run([DESKTOP, "move", str(x), str(y)], check=True, capture_output=True)


def wheel_notch() -> None:
    if PLAIN_SWAY:
        # Sway turns buttons 4 and 5 into vertical wheel events.
        sway("seat", "-", "cursor", "press", "button5")
        sway("seat", "-", "cursor", "release", "button5")
        return
    import socket
    path = Path(os.environ["SWAYSOCK"]).parent / "agent-input.sock"
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.connect(str(path))
        client.sendall(b'{"commands": ["scroll 0 1", "sync"]}\n')
        if not json.loads(client.makefile("r").readline()).get("ok"):
            raise RuntimeError("private input failed")


def wheel(seconds: float) -> int:
    """Scroll down one wheel notch every 1/SCROLL_HZ s; returns the notches sent."""
    sent = 0
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        wheel_notch()
        sent += 1
        next_at = start + sent / SCROLL_HZ
        time.sleep(max(0.0, next_at - time.monotonic()))
    return sent


# ---------------------------------------------------------------- processes

def tagged_pids(tag: str, root: int | None = None) -> tuple[list[int], list[int]]:
    """(app processes, session helper processes) of one run.

    A process belongs to the run when it descends from the launched process
    (`root`), or when its environment carries the run's tag (catches helpers
    that were reparented, such as a double-forked crash handler). Chromium
    rewrites its process title over the original environment block, so the
    tag alone does not find Electron processes.
    """
    needle = f"SMD_BENCH_TAG={tag}".encode()
    parent: dict[int, int] = {}
    members: set[int] = set()
    for entry in os.scandir("/proc"):
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        try:
            stat = Path(f"/proc/{pid}/stat").read_text()
            parent[pid] = int(stat.rsplit(")", 1)[1].split()[1])
            with open(f"/proc/{pid}/environ", "rb") as fh:
                if needle in fh.read():
                    members.add(pid)
        except (OSError, ValueError):
            continue
    if root is not None:
        changed_set = True
        members.add(root)
        while changed_set:
            changed_set = False
            for pid, ppid in parent.items():
                if ppid in members and pid not in members:
                    members.add(pid)
                    changed_set = True
    app, helpers = [], []
    for pid in members:
        try:
            comm = Path(f"/proc/{pid}/comm").read_text().strip()
        except OSError:
            continue
        (helpers if comm.startswith(HELPER_COMMS) else app).append(pid)
    return app, helpers


def cpu_ticks(pids: list[int]) -> int:
    total = 0
    for pid in pids:
        try:
            fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
            total += int(fields[11]) + int(fields[12])  # utime + stime
        except OSError:
            pass
    return total


def ctx_switches(pids: list[int]) -> dict[tuple[int, int], int]:
    """Context switches per (pid, tid); compare two snapshots thread by thread
    so threads that exit inside the window do not make the total go down."""
    counts = {}
    for pid in pids:
        try:
            tids = os.listdir(f"/proc/{pid}/task")
        except OSError:
            continue
        for tid in tids:
            try:
                total = 0
                for line in Path(f"/proc/{pid}/task/{tid}/status").read_text().splitlines():
                    if line.startswith(("voluntary_ctxt_switches", "nonvoluntary_ctxt_switches")):
                        total += int(line.split()[1])
                counts[(pid, int(tid))] = total
            except OSError:
                pass
    return counts


def switches_between(before: dict, after: dict) -> int:
    return sum(n - before.get(key, 0) for key, n in after.items())


def memory(pids: list[int]) -> tuple[float, float]:
    rss = pss = 0
    for pid in pids:
        try:
            for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
                if line.startswith("Rss:"):
                    rss += int(line.split()[1])
                elif line.startswith("Pss:"):
                    pss += int(line.split()[1])
        except OSError:
            pass
    return rss / 1024, pss / 1024


def proc_names(pids: list[int]) -> list[str]:
    out = []
    for pid in pids:
        try:
            out.append(Path(f"/proc/{pid}/comm").read_text().strip())
        except OSError:
            pass
    return sorted(out)


# ---------------------------------------------------------------- apps

class InvalidRun(RuntimeError):
    """Something outside the run (another client) took over the output."""


def foreign_windows(ws: str, own: set[int]) -> list[str]:
    """Windows on the benchmark workspace that do not belong to the app under test."""
    found = []

    def walk(node, on_ws):
        if node.get("type") == "workspace":
            on_ws = node.get("name") == ws
        if on_ws and node.get("type") in ("con", "floating_con") and node.get("pid") \
                and node["pid"] not in own:
            found.append(f'{node.get("app_id") or node.get("name")} (pid {node["pid"]})')
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            walk(child, on_ws)

    walk(json.loads(sway("-t", "get_tree")), False)
    return found


def require_workspace(ws: str, own: set[int] | None = None) -> None:
    """Invalidate the run if the workspace was switched away or another client's
    window appeared on it (it would draw, take focus or eat the wheel events)."""
    for w in json.loads(sway("-t", "get_workspaces")):
        if w["name"] == ws and w["visible"]:
            break
    else:
        raise InvalidRun(f"workspace {ws} is no longer visible")
    if own is not None:
        strangers = foreign_windows(ws, own)
        if strangers:
            raise InvalidRun("foreign windows on the benchmark workspace: " + ", ".join(strangers))


class App:
    name = ""

    def __init__(self, work: Path, binary: str, mode: str = ""):
        self.work = work
        self.binary = binary
        self.mode = mode

    def env(self, tag: str) -> dict:
        root = self.work / f"{self.name}-home"
        env = dict(os.environ)
        for key, sub in (("XDG_CONFIG_HOME", "config"), ("XDG_CACHE_HOME", "cache"),
                         ("XDG_STATE_HOME", "state"), ("XDG_DATA_HOME", "data")):
            (root / sub).mkdir(parents=True, exist_ok=True)
            env[key] = str(root / sub)
        env["SMD_BENCH_TAG"] = tag
        return env

    def prepare(self, note: Path) -> list[str]:
        raise NotImplementedError

    def version(self) -> str:
        raise NotImplementedError


class SuperMD(App):
    name = "supermd"

    def prepare(self, note: Path) -> list[str]:
        copy = self.work / "supermd-notes" / note.name
        copy.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(note, copy)  # a fresh copy: no state carried over
        assets = note.parent / "assets"
        if assets.is_dir() and not (copy.parent / "assets").exists():
            shutil.copytree(assets, copy.parent / "assets")
        # Open only this note: forget the tabs restored from the previous run
        # (Obsidian's workspace.json is reset the same way).
        config = self.work / f"{self.name}-home" / "config" / "super-md"
        for name in ("native-gtk-session.json", "native-gtk-recent.json"):
            (config / name).unlink(missing_ok=True)
        # Read mode, like Obsidian's Reading view; no session restore.
        config.mkdir(parents=True, exist_ok=True)
        (config / "native-gtk.ini").write_text("[Session]\nStartup=blank\nMode=read\n")
        return [self.binary, str(copy)]

    def version(self) -> str:
        return subprocess.run([self.binary, "--version"], capture_output=True,
                              text=True).stdout.strip()


class Obsidian(App):
    name = "obsidian"

    def vault(self) -> Path:
        return self.work / "obsidian-vault"

    def prepare(self, note: Path) -> list[str]:
        vault = self.vault()
        (vault / ".obsidian").mkdir(parents=True, exist_ok=True)
        target = vault / note.name
        shutil.copyfile(note, target)
        assets = note.parent / "assets"
        if assets.is_dir() and not (vault / "assets").exists():
            shutil.copytree(assets, vault / "assets")
        config = self.work / f"{self.name}-home" / "config" / "obsidian"
        config.mkdir(parents=True, exist_ok=True)
        state = {}
        state_file = config / "obsidian.json"
        if state_file.exists():
            state = json.loads(state_file.read_text())
        state.setdefault("vaults", {})
        state["vaults"] = {"smdbench0000000": {
            "path": str(vault), "ts": int(time.time() * 1000), "open": True}}
        state["updateDisabled"] = True  # no update download during a run
        state_file.write_text(json.dumps(state))
        # Open exactly this note on start: "preview" is Reading view (like
        # Super MD's default Read mode), "source" is Live Preview editing.
        workspace = {
            "main": {"id": "smdmain", "type": "split", "direction": "vertical",
                     "children": [{"id": "smdtabs", "type": "tabs", "children": [{
                         "id": "smdleaf", "type": "leaf", "state": {
                             "type": "markdown",
                             "state": {"file": note.name, "mode": self.mode,
                                       "source": False}}}]}]},
            "active": "smdleaf",
            "lastOpenFiles": [note.name],
        }
        (vault / ".obsidian" / "workspace.json").write_text(json.dumps(workspace))
        return [self.binary]

    def version(self) -> str:
        out = subprocess.run(["pacman", "-Q", "obsidian"], capture_output=True, text=True)
        return out.stdout.strip() or "unknown"


# ---------------------------------------------------------------- one run

def run_once(app: App, note: Path, shots: Path | None) -> dict:
    tag = uuid.uuid4().hex
    started_at = time.strftime("%H:%M:%S")
    cmd = app.prepare(note)
    env = app.env(tag)
    ws = "smd-bench"
    sway("workspace", ws)
    time.sleep(0.5)
    baseline = capture()

    t0 = time.monotonic()
    proc = subprocess.Popen(["dbus-run-session", "--", *cmd], env=env,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            start_new_session=True)
    t_window = t_paint = None
    last_change = None
    prev = baseline
    frames = 0
    try:
        while True:
            now = time.monotonic() - t0
            if now > LAUNCH_TIMEOUT_S:
                subprocess.run(["grim", str(app.work / f"timeout-{app.name}.png")])
                raise RuntimeError(f"{app.name}: not ready within {LAUNCH_TIMEOUT_S}s "
                                   f"(window {t_window}, paint {t_paint}, "
                                   f"last change {last_change})")
            frame = capture()
            ts = time.monotonic() - t0
            frames += 1
            if t_window is None:
                pids, _ = tagged_pids(tag, proc.pid)
                if windows_for(set(pids)):
                    t_window = ts
            if t_paint is None and changed(frame, baseline) >= PAINT_FRAC:
                t_paint = ts
            if changed(frame, prev) >= CHANGE_FRAC:
                last_change = ts
            prev = frame
            require_workspace(ws, set(sum(tagged_pids(tag, proc.pid), [])) if t_window is not None else None)
            if t_window is not None and t_paint is not None and last_change is not None \
                    and ts - last_change >= SETTLE_S:
                break
        if shots:
            subprocess.run(["grim", str(shots)], check=False)

        time.sleep(POST_READY_S)
        pids, _ = tagged_pids(tag, proc.pid)
        c0, s0, w0 = cpu_ticks(pids), ctx_switches(pids), time.monotonic()
        time.sleep(IDLE_S)
        pids, helpers = tagged_pids(tag, proc.pid)
        c1, s1, w1 = cpu_ticks(pids), ctx_switches(pids), time.monotonic()
        require_workspace(ws, set(sum(tagged_pids(tag, proc.pid), [])))
        rss, pss = memory(pids)
        helper_rss, helper_pss = memory(helpers)

        win = windows_for(set(pids))[0]["rect"]
        pointer_to(win["x"] + win["width"] // 2, win["y"] + win["height"] // 2)
        time.sleep(0.5)
        before_scroll = capture()
        c2, w2 = cpu_ticks(pids), time.monotonic()
        notches = wheel(SCROLL_S)
        pids, _ = tagged_pids(tag, proc.pid)
        c3, w3 = cpu_ticks(pids), time.monotonic()
        require_workspace(ws, set(sum(tagged_pids(tag, proc.pid), [])))
        moved = changed(before_scroll, capture())
        # A note that fits on one screen cannot scroll; only longer notes must move.
        if moved < 0.05 and note.stat().st_size > SCROLL_CHECK_BYTES:
            raise InvalidRun(f"the note did not scroll (changed {moved:.3f})")
        rss2, pss2 = memory(pids)
        names = proc_names(pids)
    finally:
        os.killpg(proc.pid, signal.SIGTERM)
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
        for pid in sum(tagged_pids(tag, proc.pid), []):
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass

    return {
        "started_at": started_at,
        "finished_at": time.strftime("%H:%M:%S"),
        "load1_end": os.getloadavg()[0],
        "window_ms": round(t_window * 1000),
        "first_paint_ms": round(t_paint * 1000),
        "ready_ms": round(last_change * 1000),
        "capture_frames": frames,
        "capture_interval_ms": round(ts * 1000 / max(frames, 1)),
        "idle_cpu_pct": round(100 * (c1 - c0) / CLK_TCK / (w1 - w0), 2),
        "idle_wakeups_s": round(switches_between(s0, s1) / (w1 - w0), 1),
        "rss_mb": round(rss, 1),
        "pss_mb": round(pss, 1),
        "scroll_cpu_pct": round(100 * (c3 - c2) / CLK_TCK / (w3 - w2), 1),
        "scroll_notches": notches,
        "scroll_changed_frac": round(moved, 3),
        "rss_after_scroll_mb": round(rss2, 1),
        "pss_after_scroll_mb": round(pss2, 1),
        "session_helpers_rss_mb": round(helper_rss, 1),
        "processes": names,
    }


def run_with_retry(app: App, note: Path, shots: Path | None, tries: int = 3) -> dict:
    for attempt in range(tries):
        try:
            return run_once(app, note, shots)
        except InvalidRun as exc:
            print(f"  invalid run ({exc}); retrying", flush=True)
            time.sleep(5)
    raise RuntimeError(f"{app.name}: {tries} invalid runs in a row")


# ---------------------------------------------------------------- report

def system_info() -> dict:
    def sh(cmd: str) -> str:
        return subprocess.run(cmd, shell=True, capture_output=True, text=True).stdout.strip()

    return {
        "cpu": sh("lscpu | sed -n 's/^Model name: *//p'"),
        "cores": os.cpu_count(),
        "ram_gb": round(os.sysconf("SC_PHYS_PAGES") * PAGE / 2**30, 1),
        "gpu": sh("lspci | grep -iE 'vga|3d controller' | sed 's/^[^:]*: //'"),
        "distro": sh(". /etc/os-release; echo $PRETTY_NAME"),
        "kernel": platform.release(),
        "compositor": "sway (headless wlroots, gles2 renderer, 1920x1080@60, scale 1)",
        "power_profile": sh("powerprofilesctl get 2>/dev/null"),
        "on_ac": sh("cat /sys/class/power_supply/A*/online 2>/dev/null | head -1"),
    }


def summarise(runs: list[dict]) -> dict:
    keys = [k for k, v in runs[0].items() if isinstance(v, (int, float))]
    return {k: statistics.median(r[k] for r in runs) for k in keys}


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--note", action="append", required=True,
                    help="LABEL=PATH or LABEL=SUPERMD_PATH:OBSIDIAN_PATH")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--apps", default="supermd,obsidian")
    ap.add_argument("--supermd", default="/usr/bin/super-md")
    ap.add_argument("--obsidian", default="/usr/bin/obsidian")
    ap.add_argument("--obsidian-mode", default="preview", choices=["preview", "source"],
                    help="preview = Reading view (default), source = Live Preview editing")
    ap.add_argument("--work", default=str(Path.home() / ".local/share/supermd-bench/work"))
    ap.add_argument("--shots", default="", help="folder for one screenshot per app and note")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    require_private_desktop()
    work = Path(args.work)
    work.mkdir(parents=True, exist_ok=True)
    apps = {"supermd": SuperMD(work, args.supermd), "obsidian": Obsidian(work, args.obsidian, args.obsidian_mode)}
    chosen = [apps[a] for a in args.apps.split(",")]
    notes = {}
    for spec in args.note:
        label, paths = spec.split("=", 1)
        a, _, b = paths.partition(":")
        notes[label] = {"supermd": Path(a), "obsidian": Path(b or a)}

    previous_ws = next(w["name"] for w in json.loads(sway("-t", "get_workspaces")) if w["focused"])
    result = {"system": system_info(),
              "versions": {a.name: a.version() for a in chosen},
              "settings": {"runs": args.runs, "obsidian_mode": args.obsidian_mode, "idle_s": IDLE_S, "scroll_s": SCROLL_S,
                           "settle_s": SETTLE_S, "scroll_hz": SCROLL_HZ, "change_frac": CHANGE_FRAC,
                           "paint_frac": PAINT_FRAC},
              "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
              "results": {}}
    try:
        for label, paths in notes.items():
            for app in chosen:  # warm-up: first start of each app and note, discarded
                print(f"warm-up {app.name} {label}", flush=True)
                run_with_retry(app, paths[app.name], None)
            runs = {a.name: [] for a in chosen}
            for i in range(args.runs):
                order = chosen if i % 2 == 0 else list(reversed(chosen))
                for app in order:  # alternate the order to spread system noise
                    shot = None
                    if args.shots and i == 0:
                        Path(args.shots).mkdir(parents=True, exist_ok=True)
                        shot = Path(args.shots) / f"{app.name}-{label}.png"
                    r = run_with_retry(app, paths[app.name], shot)
                    print(f"{label} run {i + 1} {app.name}: "
                          + json.dumps({k: v for k, v in r.items() if k != "processes"}),
                          flush=True)
                    runs[app.name].append(r)
            result["results"][label] = {
                name: {"median": summarise(rs), "runs": rs} for name, rs in runs.items()}
            Path(args.out).write_text(json.dumps(result, indent=2))
    finally:
        sway("workspace", previous_ws)
    result["finished"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    Path(args.out).write_text(json.dumps(result, indent=2))
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
