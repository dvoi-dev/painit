# Obsidian vs painit: performance comparison

Measured on 2026-12-28 in a headless Debian 13 container (6 vCPU, 16 GB RAM,
Xvfb 1600x1000, software rendering). Obsidian 1.16.2 (official `.deb`) was
compared with painit 0.16.8 (`061c1ea`, release build).

The harness lives in [`bench/obsidian-vs-painit/`](../../bench/obsidian-vs-painit/).

## Vaults

Both apps opened the same generated vaults:

| Vault | Notes | Size | Contents |
| --- | ---: | ---: | --- |
| Small | 2,000 | 8.0 MB | Frontmatter, tags, wikilinks, code blocks, tables |
| Large | 10,000 | 40 MB | Same generator, 5x notes |

Each trial started from a pristine copy of the vault with both apps' user
state (config, caches, index) removed, so every run was a cold start. Three
trials per configuration; the tables report medians.

## Results: 2,000 notes

| Metric | Obsidian | painit | Ratio (Obsidian / painit) |
| --- | ---: | ---: | ---: |
| Cold start to window mapped | 1.07 s | 0.57 s | 1.9x |
| Cold start to vault usable | 2.57 s | 0.63 s | 4.1x |
| Cold start to background work settled | 3.57 s | 0.63 s | 5.7x |
| Idle memory RSS | 720 MB | 194 MB | 3.7x |
| Idle memory PSS | 412 MB | 173 MB | 2.4x |
| Idle CPU | 0.1% | 0.7% | 0.1x |
| Processes | 6 | 1 | 6.0x |
| Search, rare term (median) | 0.3 ms | 52.8 ms | 0.01x |
| Search, common term (median) | 27.3 ms | 53.9 ms | 0.5x |
| Search, phrase (median) | 0.5 ms | 53.0 ms | 0.01x |
| Note open (median) | 18.4 ms | 51.6 ms | 0.4x |
| Install size | 312.7 MB | 95.8 MB (80.2 MB stripped) | 3.3x |

## Results: 10,000 notes

| Metric | Obsidian | painit | Ratio (Obsidian / painit) |
| --- | ---: | ---: | ---: |
| Cold start to window mapped | 1.07 s | 0.57 s | 1.9x |
| Cold start to vault usable | 9.29 s | 0.66 s | 14.0x |
| Cold start to background work settled | 20.36 s | 0.66 s | 30.6x |
| Idle memory RSS | 747 MB | 250 MB | 3.0x |
| Idle memory PSS | 437 MB | 229 MB | 1.9x |
| Idle CPU (after settling) | ~0.0-0.2% | 0.7% | |
| Processes | 6 | 1 | 6.0x |
| Search, rare term (median) | 0.6 ms | 63.8 ms | 0.01x |
| Search, common term (median) | 199.6 ms | 68.1 ms | 2.9x |
| Search, phrase (median) | 1.2 ms | 62.5 ms | 0.02x |
| Note open (median) | 21.7 ms | 100.8 ms | 0.2x |

## What the numbers say

- **Startup and indexing.** painit opens its window in about half the time and
  has the vault searchable in under a second at 10,000 notes. Obsidian's
  window appears quickly too, but metadata and link resolution take 2.6 s at
  2,000 notes and 9.3 s at 10,000. Obsidian also keeps working in the
  background after the vault is usable: CPU stays busy until about 3.6 s at
  2,000 notes and about 20 s at 10,000 notes, with a later spike around 35 s.
  painit is quiet as soon as the vault is usable.
- **Memory.** painit uses roughly 2.4x less PSS at 2,000 notes and 1.9x less
  at 10,000 notes. Obsidian runs six processes (main, renderer, GPU, utility,
  zygotes); painit runs one.
- **Search.** Obsidian's in-app search engine is very fast for selective
  queries (sub-millisecond) and spends most of its time rendering results for
  broad queries (27 ms for 3,508 results at 2,000 notes, 200 ms for 17,771
  results at 10,000). painit's measured numbers are dominated by a 50 ms floor
  in its agent query path, not by search itself: the CLI sends a request over
  the single-instance socket and the UI thread drains that queue every 50 ms.
  The same floor applies to CLI-triggered note opens. If agent latency
  matters, replacing the 50 ms poll with an event-driven wakeup would remove
  both the floor and most of the idle CPU cost.
- **Idle CPU.** painit's 50 ms poll loop costs about 0.7% CPU while idle.
  Obsidian idles at 0.1-0.2% once its background work finishes.
- **Install size.** Obsidian ships an Electron runtime (312.7 MB total, 25.6 MB
  of which is the app payload). painit is a single 95.8 MB binary, 80.2 MB
  stripped.

## Method and caveats

- **Headless and software rendered.** Both apps ran under Xvfb with no GPU.
  painit rendered through Vulkan lavapipe (llvmpipe); Obsidian ran with
  `--disable-gpu` (software compositing). Paint and frame times are therefore
  not representative of a hardware-accelerated desktop.
- **Window mapped** is the first visible window reported by
  `xdotool search --sync --onlyvisible`. It is a proxy for first paint.
- **Vault usable** means painit's first successful `painit search` returning
  the rare marker, and for Obsidian a complete metadata cache with all files,
  all `resolvedLinks`, and `inProgressTaskCount == 0`.
- **Background work settled** means the process tree stayed below 5% CPU for
  two consecutive one-second intervals.
- **Memory** is the sum of RSS and PSS over the app's process tree, read from
  `/proc/<pid>/smaps_rollup`.
- **Search** is not perfectly symmetric. Obsidian was measured inside its
  renderer through the DevTools protocol, from `setQuery` until the search
  queue reports completion (this includes rendering results). painit was
  measured with `painit search <query> --json`, which includes process spawn,
  socket IPC, and the 50 ms UI poll. painit's in-app search pane is not
  externally observable, so the CLI path is the closest measurable proxy.
- **Note open** for Obsidian is `leaf.openFile` until the view reports the
  file (a lower bound, before paint). For painit it is the CLI handover plus
  X11 pixel sampling until the window content changes, which includes the
  50 ms poll and the repaint.
- **Idle CPU at 10,000 notes** for Obsidian was measured after the background
  work settled (about 40 s after launch); the 25-35 s window still contains a
  background spike and averages 5-6%.

## Reproduce

See [`bench/obsidian-vs-painit/README.md`](../../bench/obsidian-vs-painit/README.md).
