# painit Agent Execution Plans (`.plans/`)

This directory is tracked in Git so you can hand off self-contained implementation plans to AI agents or `/swarm` seamlessly across multiple machines.

---

## Wave 1 — Completed (MVP Foundation)

All five Wave 1 plans are **Completed** and merged on `main` (deleted from `.plans/` to keep only active work here):

| Plan | Milestone | PR | Status |
| --- | --- | --- | --- |
| Plan 01 | Phase 2 Rust Workspace Bootstrap (5 crates + `[workspace.lints]`) | `#3` | **Completed** |
| Plan 02 | `painit-core`: Vault, Markdown/Wikilinks, Search/Backlink Index, Plugin Contracts | `#4` | **Completed** |
| Plan 03 | `painit-platform`: Linux-first XDG paths, Atomic Persistence, `notify` Watcher | `#5` | **Completed** |
| Plan 04 | `painit-plugin-host`: Hybrid Declarative Loaders + `wasmtime`/WIT Sandbox | `#6` | **Completed** |
| Plan 05 | `painit-ui` (GPUI) + `painit-app` Desktop Workspace & `app_e2e_session` | `#7` | **Completed** |

---

## Wave 2 — Execution Order, Release Targets & Parallelism

Per [docs/rules/workflow-and-git.md](../docs/rules/workflow-and-git.md) §7, Wave 2 targets **`v0.1.0`** (Daily-Driver Release), **`v0.2.0`** (Plugin SDK + Graph View), and **`v0.3.0`** (Infinite Canvas):

```text
  [06] Cross-Platform CI & Security ─────────────────────────────┐
  [07] ADR-0004 (Cache) + SPEC-0002 + SPEC-0003                  │
         │                                                       │
         ├──▶ [08] Daily-Driver UX, Cache & Perf ────────────────┼──▶ [12] Phase 4 Packaging & v0.1.0 Release
         │                                                       │
         └──▶ [09] Plugin SDK & 2D Canvas Primitives (v0.2.0) ───┘
                    ├──▶ [10] First-Party Graph View (v0.2.0)
                    └──▶ [11] First-Party Infinite Canvas (v0.3.0)
```

| Plan File | Target Milestone | Branch Name | Depends On | Parallel With |
| --- | --- | --- | --- | --- |
| [06-cross-platform-ci-and-security.md](06-cross-platform-ci-and-security.md) | `v0.1.0` | `ci/cross-platform-and-security` | Current `main` | `07` |
| [07-adr-0004-and-plugin-specs.md](07-adr-0004-and-plugin-specs.md) | `v0.1.0` / `v0.2.0` | `docs/adr-0004-and-plugin-specs` | Current `main` | `06` |
| [08-daily-driver-ux-cache-and-perf.md](08-daily-driver-ux-cache-and-perf.md) | `v0.1.0` | `feat/daily-driver-polish` | `07` (`ADR-0004` Accepted) | `09` |
| [09-plugin-sdk-and-canvas-primitives.md](09-plugin-sdk-and-canvas-primitives.md) | `v0.2.0` | `feat/plugin-sdk-and-canvas-primitives` | `07` (`SPEC-0002` / `0003` Approved) | `08` |
| [10-plugin-graph-view.md](10-plugin-graph-view.md) | `v0.2.0` | `feat/plugin-graph-view` | `09` | `11` |
| [11-plugin-infinite-canvas.md](11-plugin-infinite-canvas.md) | `v0.3.0` | `feat/plugin-infinite-canvas` | `09` | `10` |
| [12-phase4-packaging-and-v0-1-0-release.md](12-phase4-packaging-and-v0-1-0-release.md) | `v0.1.0` | `build/phase4-packaging-and-release` | `06` and `08` | *None (release)* |

---

## Copy-Paste Handoff Prompt for Any Agent

```text
Read AGENTS.md and .plans/<PLAN_FILE> completely before touching any file.
Follow every rule in AGENTS.md, docs/rules/engineering-standards.md,
docs/rules/workflow-and-git.md (including Section 7 Versioning & Release Policy),
and docs/rules/definition-of-done.md.
Create the branch specified in the plan from up-to-date main, edit ONLY the files
owned by that plan, run ./scripts/check-repo.sh plus the full Rust CI checks
(and `cargo deny check` if installed), and report ONLY directly observed results.
If using `/ohmyrust`, you may run read-only `audit.mjs`/`gate.mjs` checks,
but NEVER run `init --apply` and NEVER violate ADR-0002 (GPUI) or ADR-0003 (Hybrid plugins).
Do not merge or push unless explicitly requested.
```
