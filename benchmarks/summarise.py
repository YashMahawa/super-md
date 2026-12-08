#!/usr/bin/env python3
"""Turn a run_bench.py results file into the published numbers.

  python3 benchmarks/summarise.py results.json --commit COMMIT \
      [--site website/data/benchmarks.json] [--html website/index.html]

Prints Markdown tables (one per note, medians) for the READMEs. With --site it
writes the website's data file; with --html it replaces the static table between
<!-- bench:table --> and <!-- /bench:table --> markers, so the page shows the
numbers without JavaScript.
"""
from __future__ import annotations

import argparse
import html
import json
import re
from pathlib import Path

# id, label, unit, decimals, question, explanation
METRICS = [
    ("pss_mb", "Memory (PSS)", "MB", 0, "How much memory does it take?",
     "Proportional set size summed over every process of the app, Electron helpers "
     "included, with the note open and idle."),
    ("ready_ms", "Note fully drawn", "s", 2, "How long until the note is readable?",
     "From launching the app with the note until the last frame that still changed "
     "on screen: the note laid out with its maths and images."),
    ("first_paint_ms", "First paint", "s", 2, "How soon does anything appear?",
     "From launching the app until the first frame that differs from the empty desktop."),
    ("scroll_cpu_pct", "CPU while scrolling", "%", 1, "How hard does it work when you scroll?",
     "CPU time of every app process while the mouse wheel scrolls the note ten notches "
     "a second, as a percentage of one core."),
    ("idle_cpu_pct", "CPU while idle", "%", 1, "How much CPU does it use while you read?",
     "CPU time of every app process over 30 seconds with the note open and nothing happening."),
    ("idle_wakeups_s", "Idle wakeups", "/s", 1, "How quiet is it when you just read?",
     "Context switches per second of every app thread over 30 seconds, nothing happening."),
    ("rss_mb", "Memory (RSS)", "MB", 0, "How much memory does it take, counted the simple way?",
     "Resident set size summed over every app process. Shared libraries count once per process."),
]
APPS = ("supermd", "obsidian")
NAMES = {"supermd": "Super MD", "obsidian": "Obsidian"}


def value(metric: str, raw: float) -> float:
    return raw / 1000 if metric.endswith("_ms") else raw


def fmt(v: float, decimals: int) -> str:
    return f"{v:,.{decimals}f}"


def compare(metric_id: str, s: float, o: float) -> str:
    if s == o:
        return "same"
    lower, higher = (s, o) if s < o else (o, s)
    winner = "Super MD" if s < o else "Obsidian"
    word = "faster" if metric_id.endswith("_ms") else "lower"
    if lower <= 0:
        return f"{winner} {word}"
    ratio = higher / lower
    return f"{winner} {ratio:.1f}× {word}" if ratio >= 1.15 else f"{winner} slightly {word}"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("results")
    ap.add_argument("--commit", required=True)
    ap.add_argument("--site")
    ap.add_argument("--html")
    ap.add_argument("--md", action="append", default=[],
                    help="Markdown file whose <!-- bench:md --> block gets the tables")
    ap.add_argument("--merge", action="append", default=[],
                    help="another results file whose notes replace or add to the first")
    args = ap.parse_args()
    res = json.loads(Path(args.results).read_text())
    for extra in args.merge:  # a later rerun of some notes wins
        more = json.loads(Path(extra).read_text())
        res["results"].update(more["results"])
        res["finished"] = more.get("finished", res.get("finished"))
    order = ["small", "medium", "large"]
    res["results"] = dict(sorted(res["results"].items(),
                                 key=lambda kv: order.index(kv[0]) if kv[0] in order else 99))
    notes = list(res["results"])

    md = []
    for note in notes:
        r = res["results"][note]
        size = {"small": "0.1 KB", "medium": "35 KB", "large": "241 KB"}.get(note, "")
        md.append(f"#### {note.capitalize()} note ({size})\n")
        md.append(f"| Measurement | Super MD | Obsidian | |\n|---|---:|---:|---|")
        for mid, label, unit, dec, *_ in METRICS:
            s = value(mid, r["supermd"]["median"][mid])
            o = value(mid, r["obsidian"]["median"][mid])
            md.append(f"| {label} | {fmt(s, dec)} {unit} | {fmt(o, dec)} {unit} | {compare(mid, s, o)} |")
        md.append("")
    print("\n".join(md))
    for f in args.md:
        text = Path(f).read_text()
        text, n = re.subn(r"<!-- bench:md -->.*?<!-- /bench:md -->",
                          "<!-- bench:md -->\n" + "\n".join(md) + "<!-- /bench:md -->",
                          text, flags=re.S)
        if n != 1:
            raise SystemExit(f"bench:md markers not found in {f}")
        Path(f).write_text(text)

    if args.site:
        data = {
            "status": "results",
            "date": res.get("finished", res.get("started", ""))[:10],
            "commit": args.commit,
            "versions": res["versions"],
            "system": res["system"],
            "settings": res["settings"],
            "runs": res["settings"]["runs"],
            "method": "https://github.com/YashMahawa/super-md/blob/main/benchmarks/README.md",
            "notes": notes,
            "metrics": [
                {"id": mid, "label": label, "unit": unit, "decimals": dec, "question": q,
                 "explain": ex,
                 "values": {n: {a: float(fmt(value(mid, res["results"][n][a]["median"][mid]), dec).replace(",", ""))
                                for a in APPS}
                            for n in notes}}
                for mid, label, unit, dec, q, ex in METRICS
            ],
        }
        Path(args.site).write_text(json.dumps(data, indent=2) + "\n")

    if args.html:
        page = Path(args.html).read_text()
        rows = []
        for mid, label, unit, dec, *_ in METRICS:
            cells = "".join(
                f"<td>{fmt(value(mid, res['results'][n][a]['median'][mid]), dec)} {html.escape(unit)}</td>"
                for n in notes for a in APPS)
            rows.append(f"      <tr><th scope=\"row\">{html.escape(label)}</th>{cells}</tr>")
        head1 = "".join(f'<th scope="colgroup" colspan="2">{html.escape(n.capitalize())} note</th>' for n in notes)
        head2 = "".join(f'<th scope="col">{NAMES[a]}</th>' for _ in notes for a in APPS)
        table = (f"<!-- bench:table -->\n    <thead><tr><td></td>{head1}</tr>"
                 f"<tr><th scope=\"col\">Median</th>{head2}</tr></thead>\n    <tbody>\n"
                 + "\n".join(rows) + "\n    </tbody>\n    <!-- /bench:table -->")
        page, n = re.subn(r"<!-- bench:table -->.*?<!-- /bench:table -->", table, page, flags=re.S)
        if n != 1:
            raise SystemExit("bench:table markers not found in the page")
        Path(args.html).write_text(page)


if __name__ == "__main__":
    main()
