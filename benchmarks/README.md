# Super MD vs Obsidian: how the numbers are measured

> **Published run: 7–8 December 2026.** Super MD for Linux built from commit
> `adf2b986` against Obsidian 1.15.1. Medians of five runs per app and note;
> every run is in [`results/`](results/).

The comparison answers four questions about a note-taking app you keep open all
day: how much memory it holds, how long a large note takes to become readable,
how hard it works while you scroll, and how quiet it is while you read.

## What is compared

| | Super MD | Obsidian |
|---|---|---|
| Build | Linux GTK4 app, commit `adf2b986` (`--version` prints `0.7.0-beta.3+fcd8ab0b`, the last release stamp) | 1.15.1, Arch `obsidian` 1.15.1-1 on system Electron 43.8.9 |
| Profile | empty, isolated `XDG_*` directories | empty, isolated `XDG_*` directories, a fresh vault, updates off |
| Note view | Read mode (set in its settings file before each start) | Reading view (`--obsidian-mode source` measures the editor instead) |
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
| Super MD | commit `adf2b986` (0.7.0 beta) |
| Obsidian | 1.15.1 (Electron 43.8.9) |

Both apps run full-screen on the same 1920×1080 headless output at scale 1.
The laptop was on mains power with the `performance` power profile. Other
desktop apps were open but idle (1-minute load about 0.5–1.0 before each pass).

## Results

Medians of five runs. "Note fully drawn" and "first paint" are measured from
launching the app with the note.

<!-- bench:md -->
#### Small note (0.1 KB)

| Measurement | Super MD | Obsidian | |
|---|---:|---:|---|
| Memory (PSS) | 50 MB | 402 MB | Super MD 8.1× lower |
| Note fully drawn | 0.37 s | 1.07 s | Super MD 2.9× faster |
| First paint | 0.37 s | 0.72 s | Super MD 1.9× faster |
| CPU while scrolling | 2.1 % | 1.7 % | Obsidian 1.2× lower |
| CPU while idle | 0.0 % | 0.6 % | Super MD lower |
| Idle wakeups | 0.4 /s | 21.0 /s | Super MD 52.5× lower |
| Memory (RSS) | 88 MB | 887 MB | Super MD 10.1× lower |

#### Medium note (35 KB)

| Measurement | Super MD | Obsidian | |
|---|---:|---:|---|
| Memory (PSS) | 56 MB | 413 MB | Super MD 7.4× lower |
| Note fully drawn | 0.52 s | 1.30 s | Super MD 2.5× faster |
| First paint | 0.46 s | 0.70 s | Super MD 1.5× faster |
| CPU while scrolling | 7.4 % | 52.3 % | Super MD 7.1× lower |
| CPU while idle | 0.0 % | 0.9 % | Super MD lower |
| Idle wakeups | 0.5 /s | 26.8 /s | Super MD 53.6× lower |
| Memory (RSS) | 98 MB | 923 MB | Super MD 9.4× lower |

#### Large note (241 KB)

| Measurement | Super MD | Obsidian | |
|---|---:|---:|---|
| Memory (PSS) | 73 MB | 462 MB | Super MD 6.3× lower |
| Note fully drawn | 0.65 s | 1.38 s | Super MD 2.1× faster |
| First paint | 0.58 s | 0.80 s | Super MD 1.4× faster |
| CPU while scrolling | 8.7 % | 50.6 % | Super MD 5.8× lower |
| CPU while idle | 0.0 % | 1.2 % | Super MD lower |
| Idle wakeups | 0.5 /s | 25.7 /s | Super MD 51.4× lower |
| Memory (RSS) | 115 MB | 973 MB | Super MD 8.4× lower |
<!-- /bench:md -->

**What this shows.** With the same note open, Super MD uses about a sixth to an
eighth of Obsidian's memory (PSS), draws the note in about half the time, and
uses five to seven times less CPU while scrolling. Idle, it wakes up about once
every two seconds; Obsidian wakes about 25 times a second.

**Where Obsidian wins or ties.** On the small note, Obsidian used slightly less
CPU while scrolling (1.7 % against 2.1 %). That note fits on one screen, so
neither app had anything to scroll and the figure is noise. Everywhere else
Super MD is ahead. Super MD's memory grows faster with note size in relative
terms (50 → 73 MB from the small to the large note, Obsidian 402 → 462 MB),
though less in absolute terms.

**How the published numbers were assembled.** The first pass ran all three
notes on 7 December. A compile job from another process started while that
pass was on the large note, so its medium and large runs were discarded to be safe. Both
notes were rerun on 8 December with every run timestamped and the load average
recorded (`started_at`, `load1_end`). During that rerun the 1-minute load stayed
under 1.0 most of the time and briefly reached 1.9. That gave one slower run for
each app, which the median ignores. The small-note figures come from the first
pass, which finished before the compile started. Both raw files are in
[`results/`](results/), and `summarise.py` builds every table on the website and
in the READMEs from them:

```sh
python3 benchmarks/summarise.py benchmarks/results/2026-12-07-pass1.json \
    --merge benchmarks/results/2026-12-08-pass2-medium-large.json --commit adf2b986
```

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

- **One laptop, one GPU and one compositor.** Absolute numbers will differ on
  your machine; the ratio between the apps is the more useful figure.
- **Scrolling is measured as CPU, not frame rate.** The script checks that the
  note moved but does not count dropped frames.
- **Coarse timing.** Screen capture runs about every 150 ms, so first paint and
  "fully drawn" times are accurate to roughly that interval. "Fully drawn" is
  measured from pixels, so a blinking caret or an animation can delay it. Both
  apps open the note in a read-only view to avoid the caret.
- **Fresh profiles.** Each app starts with an empty profile and a one-note
  folder. A large vault or many plugins will make Obsidian start slower.
- **Features are not compared.** Obsidian can do things Super MD cannot
  (plugins, graph view, sync). This compares the cost of reading and scrolling
  a note.
- **Who wrote it.** The benchmark is written by the Super MD author. The
  script, the notes and every raw run are public so that anyone can check or
  rerun it.
