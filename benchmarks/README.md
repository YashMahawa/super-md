# Super MD vs Obsidian: how the numbers are measured

> **Status: the final run is pending.** The numbers on the website and in the
> main README are placeholders until the optimised Super MD build is measured.
> This file will then carry the raw results, the exact versions and the date.

The comparison answers four questions about a note-taking app you keep open all
day: how much memory it holds, how long a large note takes to become readable,
how hard it works while you scroll, and how quiet it is while you read.

## What is compared

| | Super MD | Obsidian |
|---|---|---|
| Build | Linux GTK4 app (version recorded per run) | 1.15.1, Arch `obsidian` package, system Electron 43 |
| Profile | empty, isolated `XDG_*` directories | empty, isolated `XDG_*` directories, a fresh vault, updates off |
| Note view | Read mode | Reading view (`--obsidian-mode source` measures the editor instead) |
| Plugins | none exist | none (a fresh vault has no community plugins) |

Both apps open the **same files**. The notes are generated, not personal:

```sh
python3 benchmarks/make_notes.py notes/
```

| Note | Size | Contents |
|---|---|---|
| `small.md` | 0.1 KB | a heading, inline and display maths, a list |
| `medium.md` | 35 KB | 16 display equations, tables, code, SVG figures |
| `large.md` | 241 KB | 120 display equations, 80 tables, about 60 code blocks, 20 SVG diagrams, a Mermaid flowchart |

The generator is deterministic (fixed seed) and prints a SHA-256 for each note,
so you can check you are measuring the same text.

## Method

`run_bench.py` runs every measurement on a **headless Wayland compositor**
(Sway with `WLR_BACKENDS=headless`), never on a real display. That keeps other
windows, notifications and the person at the keyboard out of the numbers. It
refuses to start unless every output is headless.

For each app, note and run:

1. Delete the app's session and recent-files state, so it cannot restore the
   previous run's tabs.
2. Start the app with the note under a fresh `dbus-run-session`, on an empty
   workspace, and capture the screen with `grim` as fast as it allows.
3. Record:
   - **window_ms**: spawn until the compositor maps the app's first window.
   - **first_paint_ms**: spawn until the first frame that differs from the empty
     workspace in at least 1 % of pixels.
   - **ready_ms** ("open a large note"): spawn until the last frame that still
     changed (0.2 % of pixels) before the screen stayed still for 3 s. This is
     "visually complete": the note is laid out and its maths and images are drawn.
4. Wait 10 s, then measure for 30 s with nothing happening:
   - **idle_cpu_pct**: CPU time (user + system) of every app process, as a
     percentage of one core.
   - **idle_wakeups_s**: voluntary plus involuntary context switches per second,
     summed per thread over every app process. Threads that exit mid-window are
     counted up to their exit.
   - **rss_mb** and **pss_mb**: summed from `/proc/PID/smaps_rollup` over every
     app process. For Obsidian that includes the Electron main, renderer, GPU,
     network and utility processes. **PSS** (proportional set size) splits shared
     pages between the processes that share them, so it is the fairer memory
     figure; RSS counts shared libraries in full for each process.
5. Move the pointer over the note and scroll down one wheel notch ten times a
   second for 10 s:
   - **scroll_cpu_pct**: CPU of every app process while scrolling.
   - **rss_after_scroll_mb**, **pss_after_scroll_mb**.
6. Close the app and its session.

**Which processes count.** A process belongs to the app when it descends from
the launched process, or carries the run's environment tag. Chromium rewrites
its own `/proc/PID/environ`, so the process tree is what finds Electron's
helpers. Session plumbing started by `dbus-run-session` (D-Bus, AT-SPI,
`xdg-desktop-portal`, gvfs, dconf) is identical for both apps; it is reported
separately as `helper_*` and left out of both apps' totals.

**Invalid runs are repeated, not kept.** A run is thrown away and repeated (up
to three times) if the workspace stops being visible, a window that does not
belong to the app appears on it, or a note longer than one screen did not move
when scrolled.

**Order and repetitions.** One warm-up run per app is discarded, so both apps
start with a warm disk cache. Then five runs per note, alternating which app
goes first. The tables report the **median**; `results.json` keeps every run.

## Hardware and software of the published run

| | |
|---|---|
| CPU | Intel Core i3-1315U (2 performance + 4 efficient cores, 8 threads) |
| Memory | 16 GB (15.6 GiB usable) |
| Graphics | Intel UHD Graphics (Raptor Lake-P, Xe), Sway's GLES2 renderer |
| System | Arch Linux, kernel 7.4 |
| Super MD | pending: the optimised build |
| Obsidian | 1.15.1 (Electron 43) |

For the published run, other agents and apps are stopped and the laptop runs on
mains power; the power profile and CPU governor will be recorded here with the
results.

## Results

Pending. When the final run is done this section holds the median table for
each note and a link to the raw `results-YYYY-MM-DD.json`.

## Run it yourself

You need: Sway, `grim`, Python 3.11+ with NumPy, `dbus-run-session`, and the two
apps installed. Nothing touches your own Obsidian vault or settings.

```sh
# 1. Generate the notes
python3 benchmarks/make_notes.py notes/

# 2. Start a headless Sway in the background (one virtual 1920x1080 output)
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
sway -c /dev/null -d 2> sway.log &
sleep 2
export SWAYSOCK=$(ls -t "$XDG_RUNTIME_DIR"/sway-ipc.*.sock | head -1)
export WAYLAND_DISPLAY=$(ls -t "$XDG_RUNTIME_DIR" | grep -m1 '^wayland-[0-9]*$')
swaymsg output HEADLESS-1 resolution 1920x1080

# 3. Run (about 25 minutes for three notes, five runs each)
SMD_BENCH_HEADLESS_SWAY=1 python3 benchmarks/run_bench.py \
    --note small=notes/small.md --note medium=notes/medium.md \
    --note large=notes/large.md --runs 5 \
    --supermd /usr/bin/super-md --obsidian /usr/bin/obsidian \
    --out results.json
```

Useful options: `--apps supermd` to measure one app, `--obsidian-mode source`
for Obsidian's editor, `--shots DIR` to save one screenshot per app and note so
you can check what was on screen, and `BENCH_IDLE_S` / `BENCH_SCROLL_S` to
change the windows. In plain-Sway mode the wheel is sent with
`swaymsg seat - cursor press button5`.

### Reading `results.json`

```text
{
  "system":   { CPU, memory, kernel, compositor },
  "versions": { "supermd": "...", "obsidian": "..." },
  "settings": { runs, idle_s, scroll_s, settle_s, scroll_hz, change_frac, paint_frac, obsidian_mode },
  "started", "finished",
  "results": {
    "large": {
      "supermd":  { "median": { ready_ms, pss_mb, ... }, "runs": [ every run, with its process list ] },
      "obsidian": { ... }
    }
  }
}
```

## Known limits

- One laptop, one GPU and one compositor. Absolute numbers will differ on your
  machine; the ratio between the apps is the interesting part.
- "Visually complete" is measured from pixels, so a blinking caret or an
  animation can delay it. Both apps open the note in a read-only view to avoid
  the caret.
- Obsidian can do things Super MD cannot (plugins, a graph view, sync). This
  compares the cost of reading and scrolling a note, not features.
- The benchmark is written by the Super MD author. The script, the notes and
  every raw run are public so that anyone can check or rerun it.
