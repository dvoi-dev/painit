# Plan 07 — ADR-0004 (Persistent Index Cache) & Plugin Specs (`SPEC-0002`, `SPEC-0003`)

- **Branch:** `docs/adr-0004-and-plugin-specs` (create from `main`)
- **Depends On:** Current `main` (Wave 1 complete)
- **Parallel With:** Plan `06` (`ci/cross-platform-and-security`)
- **Blocks:** Plans `08`, `09`, `10`, and `11`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/adr/README.md](../docs/adr/README.md) & [docs/adr/0000-template.md](../docs/adr/0000-template.md)
  - [docs/specs/README.md](../docs/specs/README.md) & [docs/specs/0000-template.md](../docs/specs/0000-template.md)
  - [docs/specs/0001-core-note-app-and-plugin-platform.md](../docs/specs/0001-core-note-app-and-plugin-platform.md)
  - [docs/architecture/overview.md](../docs/architecture/overview.md)
  - [deny.toml](../deny.toml)

---

## Goal

Satisfy our **ADR-First & Spec-First** rule before Wave 2 feature coding begins:
1. Draft `ADR-0004` evaluating persistent local index cache options under `.painit/cache/` (`Proposed` until user selects the winner).
2. Author `SPEC-0002` (First-Party Graph View Plugin, target `v0.2.0`) and `SPEC-0003` (First-Party Infinite Canvas Plugin, target `v0.3.0`).

---

## Owned Files (Scope Boundary)

Create/modify **only**:
- `docs/adr/0004-persistent-local-index-cache.md` (new, `Status: Proposed`)
- [`docs/adr/README.md`](../docs/adr/README.md) (register `0004`)
- `docs/specs/0002-graph-view-plugin.md` (new, `Status: Draft`)
- `docs/specs/0003-infinite-canvas-plugin.md` (new, `Status: Draft`)
- [`docs/specs/README.md`](../docs/specs/README.md) (register `0002` and `0003`)
- [`CHANGELOG.md`](../CHANGELOG.md)

Do **NOT** create or modify any Rust code or `Cargo.toml` in this plan.

---

## Step-by-Step Tasks

1. **Create branch:** `git checkout -b docs/adr-0004-and-plugin-specs` from up-to-date `main`.
2. **Draft `docs/adr/0004-persistent-local-index-cache.md` (`Status: Proposed`):**
   - **Invariant:** Plaintext `.md` files remain the single source of truth; `.painit/cache/` MUST be 100% disposable and rebuildable from disk at any time without data loss.
   - **Compare 3 pure-Rust / `deny.toml`-compatible options objectively:**
     - **Option A — Binary Snapshot + Incremental Digest Cache (`bincode`/`postcard` or `redb`):** Fast cold load, minimal dependencies, pairs cleanly with existing in-memory `VaultIndex` and SHA-256 digests in `painit-core`.
     - **Option B — `tantivy` Full-Text Search Index + Snapshot:** Best full-text BM25/fuzzy query performance on 10,000+ notes, larger binary/dependency footprint.
     - **Option C — Embedded `SQLite` (FTS5):** Mature full-text + relational backlinks, introduces C FFI (`libsqlite3-sys` bundled C compilation) vs. pure-Rust goals.
   - Include a clear **Recommendation** while leaving `Status: Proposed` so the user can approve the choice before Plan `08` implements it.
3. **Draft `docs/specs/0002-graph-view-plugin.md` (`Status: Draft`, target `v0.2.0`):**
   - First-party Wasm plugin built on `painit-plugin-host` + 2D Canvas UI primitives (Plan `09`).
   - Capabilities requested (`index:query`, `ui:panel`, `commands:register`), global vs. local note neighborhood graph, force-directed layout, `#tag`/orphan/folder filters, zoom/pan, and click-to-open note in active pane.
4. **Draft `docs/specs/0003-infinite-canvas-plugin.md` (`Status: Draft`, target `v0.3.0`):**
   - First-party Wasm plugin persisting `.canvas` JSON files inside the user's vault.
   - Note cards (linked to `.md` notes), freeform text cards, labeled edges/arrows, pan/zoom viewport, undo/redo, and keyboard shortcuts.
5. **Update indexes & changelog:**
   - Register `0004` in [`docs/adr/README.md`](../docs/adr/README.md) and `0002` + `0003` in [`docs/specs/README.md`](../docs/specs/README.md).
   - Update [`CHANGELOG.md`](../CHANGELOG.md).

---

## Verification Commands (Run After Final Edit)

```bash
./scripts/check-repo.sh
```

Ensure `0 failure(s), 0 warning(s)`, all relative links resolve, and all files use LF line endings. Stop after opening the PR / presenting the summary so the user can pick the `ADR-0004` option and approve `SPEC-0002` / `SPEC-0003`.
