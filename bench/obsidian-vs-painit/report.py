#!/usr/bin/env python3
"""Format benchmark JSON results as a Markdown report."""

import json
import statistics
import sys


def median(values):
    return statistics.median(values)


def summarize(path):
    with open(path) as f:
        data = json.load(f)
    trials = data["trials"]
    out = {
        "app": data["app"],
        "window_s": median([t["window_s"] for t in trials]),
        "usable_s": median([t["usable_s"] for t in trials]),
        "rss_mb": median([t["rss_mb"] for t in trials]),
        "pss_mb": median([t["pss_mb"] for t in trials]),
        "idle_cpu_pct": median([t["idle_cpu_pct"] for t in trials]),
        "processes": median([t["processes"] for t in trials]),
        "search": data.get("search"),
        "open": data.get("open"),
        "trials": trials,
    }
    return out


def fmt(value, digits=1):
    return f"{value:.{digits}f}"


def main():
    files = sys.argv[1:]
    results = {}
    for path in files:
        summary = summarize(path)
        results[summary["app"]] = summary

    obs = results.get("obsidian")
    pain = results.get("painit")
    if not obs or not pain:
        print("need both obsidian and painit results")
        return 1

    print("| Metric | Obsidian | painit | Ratio (Obsidian / painit) |")
    print("| --- | ---: | ---: | ---: |")
    rows = [
        ("Cold start to window (s)", "window_s", 2),
        ("Cold start to vault usable (s)", "usable_s", 2),
        ("Idle memory RSS (MB)", "rss_mb", 0),
        ("Idle memory PSS (MB)", "pss_mb", 0),
        ("Idle CPU (%)", "idle_cpu_pct", 2),
        ("Processes", "processes", 0),
    ]
    for label, key, digits in rows:
        o = obs[key]
        p = pain[key]
        ratio = o / p if p else float("inf")
        print(f"| {label} | {fmt(o, digits)} | {fmt(p, digits)} | {ratio:.1f}x |")

    for query in ("rare", "common", "phrase"):
        o = obs["search"][query]["median_ms"]
        p = pain["search"][query]["median_ms"]
        ratio = o / p if p else float("inf")
        print(f"| Search `{query}` median (ms) | {fmt(o, 1)} | {fmt(p, 1)} | {ratio:.1f}x |")

    o = obs["open"]["median_ms"]
    p = pain["open"]["median_ms"]
    ratio = o / p if p else float("inf")
    print(f"| Note open median (ms) | {fmt(o, 1)} | {fmt(p, 1)} | {ratio:.1f}x |")
    return 0


if __name__ == "__main__":
    sys.exit(main())
