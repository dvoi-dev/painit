# Plan 11 — First-Party Plugin #2: Infinite Canvas (`v0.3.0`)

- **Branch:** `feat/plugin-infinite-canvas` (create from `main`)
- **Depends On:** Plan `07` (`SPEC-0003` Approved) and Plan `09` (`painit-plugin-sdk` + 2D Canvas Primitives)
- **Parallel With:** Plan `10` (`feat/plugin-graph-view`)
- **Target Release:** `v0.3.0`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/adr/0003-plugin-architecture-and-runtime.md](../docs/adr/0003-plugin-architecture-and-runtime.md)
  - [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md)
  - `docs/specs/0003-infinite-canvas-plugin.md` (created in Plan `07`)

---

## Goal

Implement **Infinite Canvas** (`SPEC-0003`) as **painit**'s second major first-party WebAssembly plugin, enabling visual spatial boards stored as plain `.canvas` JSON files inside the user's vault.

---

## Owned Files (Scope Boundary)

Create/modify **only**:
- `plugins/infinite-canvas/{Cargo.toml,plugin.toml,src/**}`
- `tests/plugin_infinite_canvas.rs`
- `docs/specs/0003-infinite-canvas-plugin.md` (mark `Implemented` once verified)
- [`CHANGELOG.md`](../CHANGELOG.md)

---

## Step-by-Step Tasks

1. **Create branch:** `git checkout -b feat/plugin-infinite-canvas` from up-to-date `main`.
2. **Define `.canvas` JSON model & atomic vault persistence:**
   - Schema for nodes (`note` card referencing vault `NotePath`, `text` card, `group` frame), edges (from/to node + optional label + color), and viewport state.
   - Save `.canvas` updates safely via capability-gated `vault:write` host APIs.
3. **Implement Infinite Canvas Wasm Component (`plugins/infinite-canvas`):**
   - Render cards and edges via `CanvasScene` primitives from `painit-plugin-sdk`.
   - Support create/delete/move/resize cards, connect edges, double-click note card to open `.md` note in editor, pan/zoom, and bounded undo/redo.
4. **Tests:**
   - Unit tests for `.canvas` JSON round-trip, malformed JSON handling, and node/edge mutations.
   - Integration test running the compiled `.wasm` component in `painit-plugin-host` verifying capability checks and canvas persistence.

---

## Verification Commands (Run After Final Edit)

```bash
./scripts/check-repo.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```
