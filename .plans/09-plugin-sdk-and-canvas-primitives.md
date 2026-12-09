# Plan 09 — Plugin SDK & Declarative 2D Canvas Primitives (`v0.2.0`)

- **Branch:** `feat/plugin-sdk-and-canvas-primitives` (create from `main`)
- **Depends On:** Plan `07` (`SPEC-0002` and `SPEC-0003` approved)
- **Parallel With:** Plan `08` (`feat/daily-driver-polish`) — coordinate cleanly if both touch `painit-ui`
- **Blocks:** Plans `10` (`Graph View`) and `11` (`Infinite Canvas`)
- **Target Release:** `v0.2.0`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/adr/0003-plugin-architecture-and-runtime.md](../docs/adr/0003-plugin-architecture-and-runtime.md)
  - [docs/rules/workflow-and-git.md](../docs/rules/workflow-and-git.md) (§7 decoupled plugin `api_version`)
  - [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md)
  - [crates/painit-plugin-host/wit/painit-plugin.wit](../crates/painit-plugin-host/wit/painit-plugin.wit)

---

## Goal

Give plugin authors a smooth Rust->Wasm authoring experience (`painit-plugin-sdk`) and extend the framework-agnostic declarative UI schema, WIT contract, and GPUI renderer with **2D scene/canvas primitives** needed by first-party Graph View (`SPEC-0002`) and Infinite Canvas (`SPEC-0003`) plugins.

---

## Owned Files (Scope Boundary)

Create/modify **only**:
- `crates/painit-core/src/plugin_contract.rs` (add bounded 2D scene/canvas `DeclarativeUiNode` variants and typed pointer/viewport events)
- [`crates/painit-plugin-host/wit/painit-plugin.wit`](../crates/painit-plugin-host/wit/painit-plugin.wit) & `crates/painit-plugin-host/src/**` (bump `api_version` cleanly per versioning policy if needed; wire scene/pointer events)
- `crates/painit-ui/src/declarative.rs` (render 2D canvas primitives—nodes, edges, rects, circles, labels, pan/zoom—in GPUI with hit-testing and zero panics)
- `crates/painit-plugin-sdk/{Cargo.toml,src/**}` (ergonomic guest-side Rust SDK wrapping WIT bindings)
- `docs/plugins/authoring.md` & `docs/plugins/README.md` (or `docs/README.md` link)
- `tests/plugin_host_*.rs` & `CHANGELOG.md`

---

## Step-by-Step Tasks

1. **Create branch:** `git checkout -b feat/plugin-sdk-and-canvas-primitives` from up-to-date `main`.
2. **Design & validate declarative 2D scene primitives (`painit-core`):**
   - Add bounded `CanvasScene` / `CanvasPrimitive` types (rectangles, rounded cards, circles, lines/edges, text labels, color tokens, z-order, clickable node IDs, viewport pan/zoom state).
   - Add typed pointer/viewport events (`NodeClick`, `NodeDrag`, `CanvasPanZoom`, `KeyPress`) and enforce strict element count bounds to protect host UI memory/FPS.
3. **Update WIT contract & `painit-plugin-host`:**
   - Extend [`crates/painit-plugin-host/wit/painit-plugin.wit`](../crates/painit-plugin-host/wit/painit-plugin.wit) cleanly and verify existing `.wat` test fixtures keep passing (or bump contract `api_version` cleanly and update fixture).
4. **Implement GPUI 2D declarative canvas renderer (`painit-ui/src/declarative.rs`):**
   - Render `CanvasScene` primitives hardware-accelerated inside GPUI with pan/zoom mouse & keyboard controls and hit-testing dispatching typed events back to the plugin host without blocking the UI thread.
5. **Create `crates/painit-plugin-sdk` + Authoring Guide:**
   - Provide clean guest-side helpers (`#[no_mangle]` / `wit-bindgen` component wrapper, typed command/panel builders, capability documentation) and write `docs/plugins/authoring.md` explaining how to build `wasm32-wasip2` plugins and Tier-1 themes/keymaps.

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

Verify `cargo tree -p painit-core` still has zero `gpui`/`wasmtime` dependencies and `cargo tree -p painit-plugin-host` has zero `gpui` dependencies.
