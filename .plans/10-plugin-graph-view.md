# Plan 10 — First-Party Plugin #1: Graph View (`v0.2.0`)

- **Branch:** `feat/plugin-graph-view` (create from `main`)
- **Depends On:** Plan `07` (`SPEC-0002` Approved) and Plan `09` (`painit-plugin-sdk` + 2D Canvas Primitives)
- **Parallel With:** Plan `11` (`feat/plugin-infinite-canvas`)
- **Target Release:** `v0.2.0`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/specs/0001-core-note-app-and-plugin-platform.md](../docs/specs/0001-core-note-app-and-plugin-platform.md)
  - [docs/adr/0003-plugin-architecture-and-runtime.md](../docs/adr/0003-plugin-architecture-and-runtime.md)
  - [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md)
  - `docs/specs/0002-graph-view-plugin.md` (created in Plan `07`)

---

## Goal

Implement **Graph View** (`SPEC-0002`) as **painit**'s first full first-party WebAssembly plugin built with `painit-plugin-sdk`, validating our hybrid plugin architecture and 2D declarative canvas primitives end-to-end.

---

## Owned Files (Scope Boundary)

Create/modify **only**:
- `plugins/graph-view/{Cargo.toml,plugin.toml,src/**}` (first-party Wasm plugin crate)
- Bundling/registration hook in `crates/painit-app` (or `assets/plugins/`) to load built-in first-party plugins cleanly
- `tests/plugin_graph_view.rs`
- `docs/specs/0002-graph-view-plugin.md` (mark `Implemented` once verified)
- [`CHANGELOG.md`](../CHANGELOG.md)

Do **NOT** leak Graph View logic into `painit-core` or `painit-ui`.

---

## Step-by-Step Tasks

1. **Create branch:** `git checkout -b feat/plugin-graph-view` from up-to-date `main`.
2. **Implement Graph View Wasm Component (`plugins/graph-view`):**
   - `plugin.toml` requesting minimal capabilities (`index:query`, `ui:panel`, `commands:register`).
   - Query vault notes, outgoing `[[wikilinks]]`, backlinks, and `#tags` through the WIT host API.
   - Compute deterministic force-directed / cluster layout inside the Wasm sandbox (bounded iterations per step so fuel limits are respected).
   - Support **Global Graph** (entire vault) and **Local Graph** (1–2 hop neighborhood of active note), `#tag`/search/orphan filters, node degree sizing, and click-to-open note navigation.
3. **Wire built-in first-party plugin packaging & commands:**
   - Register Command Palette actions (`Graph: Open Global Graph`, `Graph: Open Local Graph`).
4. **Tests:**
   - Unit tests for graph layout, filtering, and orphan detection.
   - Integration test executing the compiled `.wasm` component inside `painit-plugin-host` and verifying bounded `CanvasScene` output + click navigation intent.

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

Plus manual Linux Wayland/X11 smoke test opening Global & Local Graph on a multi-note vault and clicking nodes to open notes.

## Core graph logic (Wave 2 port)

The graph view's non-UI half now lives in `painit-core::graph`: `.painit/graph.json` settings, global/local node-and-edge building with filters, the Barnes-Hut force layout, and the timelapse schedule. The first-party graph plugin consumes these types and owns only rendering, input, and panel chrome.

### Graph view UI (Wave 2 port)

`painit-ui/src/graph_view` is the GPUI canvas shell over the core graph:
force-simulated nodes and directed edges with degree-sized radii, node
dragging, hover neighborhood highlighting, cursor-anchored pan/zoom, click to
open a note, global/local toggles, a filters/display/forces settings panel, and
debounced `.painit/graph.json` writes that merge into the existing document.
`WorkspaceView` owns the overlay lifecycle and maps `GraphEvent::OpenNote` /
`GraphEvent::Close`; the future first-party plugin can reuse the same core
types without this UI.
