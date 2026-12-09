# ADR-0003: Plugin Architecture and Runtime Model

- **Status:** Accepted
- **Date:** 2026-12-06
- **Deciders:** `@dvoi-dev`
- **Related Issues / Specs:** [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md); [ADR-0001](0001-repository-structure-and-governance.md); [ADR-0002](0002-desktop-gui-framework-selection.md)

## Context

Per [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md), **painit** is designed from day one as a **plugin-based, pure-Rust Markdown desktop application**. Unlike web-based note apps (such as Obsidian, which executes JavaScript plugins inside an Electron/Chromium DOM), **painit** uses GPUI ([ADR-0002](0002-desktop-gui-framework-selection.md)) and has no JavaScript runtime or WebView.

Because plugin boundaries affect `painit-core` trait ports, `painit-ui` declarative view rendering, cross-OS distribution (Linux, Windows, macOS), and application safety (preventing third-party plugins from panicking or corrupting a user's vault), the plugin extension contract and execution model are finalized here alongside [ADR-0002](0002-desktop-gui-framework-selection.md).

> **Decision Recorded:** **Option D — Hybrid (WebAssembly Component Model via `wasmtime` + WIT for executable plugins, paired with declarative `TOML`/`JSON` manifests for themes/keymaps/snippets)** is **Accepted**, isolated inside a dedicated **`crates/painit-plugin-host`** crate so `crates/painit-core` stays free of `wasmtime`.

## Decision Drivers

1. **Pure-Rust host & no JS/WebView:** Aligns with [ADR-0001](0001-repository-structure-and-governance.md) and keeps memory footprint and startup latency low.
2. **Fault isolation & security:** A misbehaving or panicking plugin must never crash `painit` or access files/network outside user-approved capabilities.
3. **Cross-platform portability & ABI stability:** Plugins installed in a vault (`.painit/plugins/`) or user directory should work cleanly across Linux (Wayland/X11), Windows, and macOS without breaking on every Rust compiler or `painit` patch release.
4. **GUI-framework independence:** Plugins must not link directly against the internal widget types of whichever framework is selected in [ADR-0002](0002-desktop-gui-framework-selection.md); instead, plugins emit host-controlled declarative UI primitives and handle typed UI events.
5. **Ergonomics & future first-party validation:** Must support non-trivial post-MVP extensions (such as first-party Graph View and Canvas plugins) cleanly while keeping `painit-core` testable headless.
6. **Engineering floor & license compliance:** Any runtime dependency must pass [deny.toml](../../deny.toml) and obey [docs/rules/engineering-standards.md](../rules/engineering-standards.md).

## Runtime-Independent Host Extension Contract

Regardless of the execution runtime chosen below, `painit-core` will define a stable host contract built around four pillars:

1. **Manifest (`plugin.toml`):** Declares `id`, `version`, `api_version`, entrypoints, metadata, and requested capabilities.
2. **Capability Permissions:** Explicit opt-in permissions (e.g., `vault:read`, `vault:write`, `index:query`, `commands:register`, `ui:panel`, `markdown:transform`). Ambient filesystem, process spawning, and network access are denied by default.
3. **Typed Domain & Lifecycle Hooks:** Commands (`CommandId`), vault file events, Markdown AST/inline-render hooks, and per-plugin scoped settings.
4. **Declarative Host UI Primitives:** Plugins construct lightweight, serializable view trees (text, lists, buttons, inputs, tables, basic 2D vector/canvas draw commands) rendered safely by `painit-ui`.

## Considered Options

1. **Option A — WebAssembly Component Model (`wasmtime` + WIT)**
2. **Option B — Embedded Scripting (`Rhai` or `mlua`)**
3. **Option C — Native Dynamic Libraries (`cdylib` / `abi_stable`)**
4. **Option D — Hybrid (Wasm Component Model for compiled plugins + Declarative TOML/JSON manifests for themes/keymaps/snippets)**

## Decision

**Accepted: Option D — Hybrid Plugin Architecture**, isolated in **`crates/painit-plugin-host`**:

1. **Tier 1 — Declarative Extensions (`TOML`/`JSON` manifests):** Zero-code customization for themes, color palettes, keymaps, and text snippets—loaded without compiling or running a Wasm VM.
2. **Tier 2 — Sandboxed Executable Plugins (WebAssembly Component Model via `wasmtime` + WIT):** Stateful and computational extensions (Command Palette actions, vault/Markdown hooks, declarative host UI panels, and future first-party plugins such as Graph View and Canvas) compile to `.wasm` components and execute inside capability-gated `wasmtime` sandboxes (`Apache-2.0 WITH LLVM-exception`, permitted by [deny.toml](../../deny.toml)).
3. **Crate Boundary Isolation:** All `wasmtime`, WIT host bindings, and declarative extension loaders live in `crates/painit-plugin-host` (which depends only on `painit-core`). `painit-core` remains 100% free of `wasmtime` and `gpui`, keeping domain tests fast and runtime-agnostic.

### Rationale

- **Best fit for a note-taking ecosystem:** Everyday cosmetic tweaks (themes, keybindings, snippets) stay dead-simple without requiring a compiler, while real extensions gain memory/capability isolation, near-native performance, and single-artifact portability across Linux, Windows, and macOS.
- **Why other options were rejected:**
  - **Option A (Wasm-only):** Forces unnecessary build tooling on users who only want custom themes or keymaps.
  - **Option B (`Rhai` / `mlua`):** `Rhai` is slower for rich extensions (Graph/Canvas) and lacks Rust's ecosystem; `mlua` introduces C/LuaJIT dependencies contrary to pure-Rust goals.
  - **Option C (`cdylib` / `abi_stable`):** Zero sandboxing (a plugin panic crashes the app) and severe cross-OS/compiler ABI fragility.

## Consequences

### Positive
- Enforces clean, runtime-agnostic trait ports and declarative UI schemas in `painit-core`, decoupled from GPUI ([ADR-0002](0002-desktop-gui-framework-selection.md)) and `wasmtime`.
- Isolates heavy Wasm runtime compilation to `painit-plugin-host`, keeping `painit-core` fast to test.
- Unblocks Phase 2 workspace bootstrapping (`crates/painit-plugin-host`).

### Negative / Trade-offs
- Adds `wasmtime` as a dependency in `painit-plugin-host` (higher release binary size and cold compile time for the host crate).
- Requires maintaining two documented extension tiers (declarative manifests vs. WIT-typed `.wasm` components).

### Follow-Up Actions
- [x] Review trade-offs of Options A–D alongside [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md) and [ADR-0002](0002-desktop-gui-framework-selection.md).
- [x] Add `crates/painit-plugin-host` to [docs/architecture/overview.md](../architecture/overview.md) and [crates/README.md](../../crates/README.md).
- [x] Verify transitive license compatibility of `wasmtime` against [deny.toml](../../deny.toml) via `cargo deny check` during Phase 2 bootstrap.
- [ ] Define initial WIT interface files and capability permission schema during Phase 2/3.
