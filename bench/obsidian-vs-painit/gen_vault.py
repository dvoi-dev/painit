#!/usr/bin/env python3
"""Generate a deterministic Obsidian-compatible benchmark vault."""

import argparse
import os
import random
import shutil

WORDS = (
    "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima "
    "mike november oscar papa quebec romeo sierra tango uniform victor whiskey "
    "xray yankee zulu architecture kernel parser renderer index search graph "
    "canvas plugin vault note markdown editor preview sidebar tab window theme "
    "cache sync backup export import template daily journal project meeting "
    "design review sprint roadmap budget invoice customer support release "
    "deploy server client network storage memory latency throughput benchmark"
).split()

TAGS = [
    "project", "meeting", "idea", "research", "todo", "archive", "draft",
    "reference", "journal", "design", "code", "reading",
]


def make_note(rng, idx, total, folder):
    title = f"Note {idx:05d} {rng.choice(WORDS).title()} {rng.choice(WORDS).title()}"
    tags = rng.sample(TAGS, rng.randint(1, 3))
    lines = ["---"]
    lines.append(f"title: {title}")
    lines.append(f"created: 2026-{(idx % 12) + 1:02d}-{(idx % 27) + 1:02d}")
    lines.append("tags:")
    for tag in tags:
        lines.append(f"  - {tag}")
    lines.append("---")
    lines.append("")
    lines.append(f"# {title}")
    lines.append("")
    # A few paragraphs of prose.
    for _ in range(rng.randint(3, 6)):
        sentence = " ".join(rng.choice(WORDS) for _ in range(rng.randint(8, 16)))
        lines.append(sentence.capitalize() + ".")
        lines.append("")
    # Inline tags.
    lines.append(" ".join(f"#{tag}" for tag in tags))
    lines.append("")
    # Wikilinks to other notes.
    links = rng.sample(range(1, total + 1), min(6, total))
    lines.append("## Related")
    lines.append("")
    for target in links:
        lines.append(f"- [[Note {target:05d}]]")
    lines.append("")
    # Occasional code block and table.
    if idx % 5 == 0:
        lines.append("```rust")
        lines.append("fn main() {")
        lines.append('    println!("hello from note");')
        lines.append("}")
        lines.append("```")
        lines.append("")
    if idx % 7 == 0:
        lines.append("| key | value |")
        lines.append("| --- | --- |")
        lines.append(f"| id | {idx} |")
        lines.append(f"| folder | {folder} |")
        lines.append("")
    # Rare unique token for search tests.
    if idx % 250 == 0:
        lines.append(f"The rare marker zephyrmarker{idx:05d} appears only in this note.")
        lines.append("")
    # A common token in a subset.
    if idx % 3 == 0:
        lines.append("This note discusses the benchmark throughput of the vault.")
        lines.append("")
    return title, "\n".join(lines)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("path")
    parser.add_argument("--notes", type=int, default=2000)
    parser.add_argument("--folders", type=int, default=20)
    parser.add_argument("--seed", type=int, default=42)
    args = parser.parse_args()

    rng = random.Random(args.seed)
    root = args.path
    if os.path.exists(root):
        shutil.rmtree(root)
    os.makedirs(os.path.join(root, ".obsidian"))
    with open(os.path.join(root, ".obsidian", "app.json"), "w") as f:
        f.write('{"alwaysUpdateLinks": true}\n')

    folders = [f"folder-{i:02d}" for i in range(args.folders)]
    for folder in folders:
        os.makedirs(os.path.join(root, folder), exist_ok=True)

    for idx in range(1, args.notes + 1):
        folder = folders[idx % len(folders)]
        title, body = make_note(rng, idx, args.notes, folder)
        path = os.path.join(root, folder, f"Note {idx:05d}.md")
        with open(path, "w") as f:
            f.write(body)
    print(f"generated {args.notes} notes in {root}")


if __name__ == "__main__":
    main()
