# Architecture Overview

> **Status: Accepted Blueprint — Phase 3 UI Implemented.**
> [ADR-0001](../adr/0001-repository-structure-and-governance.md), [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) (**GPUI**), [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md) (**Hybrid: `wasmtime` + WIT & declarative manifests**), and [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md) are approved. The Phase 2 workspace is bootstrapped, and the Phase 3 GPUI workspace and composition root are implemented with manual Linux smoke verification pending.

## Architectural Goals

1. **Pure Rust end-to-end:** Application logic, UI, and desktop integration are implemented in Rust without embedded webviews or non-Rust runtime bridges (see [ADR-0001](../adr/0001-repository-structure-and-governance.md)).
2. **Strict separation of concerns:** Core domain logic must be testable headless without a windowing server, GPU context, or GUI framework.
3. **Explicit dependency direction:** Dependencies flow strictly inward toward `painit-core`. Cyclic dependencies between workspace crates are forbidden.
4. **Replaceable UI & platform adapters:** GUI framework selection ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) is isolated to `painit-ui` and `painit-app` so domain invariants never leak into widget code.

## Workspace Crates

All workspace crates live under [`crates/`](../../crates/README.md):

| Crate | Path | Responsibility | Allowed Internal Dependencies |
| --- | --- | --- | --- |
| `painit-core` | `crates/painit-core` | Vault & note domain models, Markdown/frontmatter/`[[wikilink]]`/`#tag` parser, incremental search & backlink index, workspace pane/tab state, plugin host trait ports & capability policy | *None* (zero UI, OS-GUI, or `wasmtime` dependencies) |
| `painit-platform` | `crates/painit-platform` | OS-specific desktop integration (XDG/Windows/macOS standard paths, filesystem watcher, atomic persistence adapters, clipboard/file dialogs where non-GUI) | `painit-core` |
| `painit-plugin-host` | `crates/painit-plugin-host` | Hybrid plugin runtime: declarative `TOML`/`JSON` theme/keymap/snippet loaders plus sandboxed WebAssembly Component Model (`wasmtime` + WIT) host enforcing `painit-core` capabilities ([ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)) | `painit-core` |
| `painit-rich` | `crates/painit-rich` | Rich-content engines behind `math`, `mermaid` and `pdf` features: TeX typeset to a display list, Mermaid fences to a scene, and PDF pages to bitmaps ([ADR-0005](../adr/0005-rich-content-rendering-dependencies.md)) | *None* (no `gpui`, no `painit-core`) |
| `painit-ui` | `crates/painit-ui` | Pure-Rust GPUI views (editor, live preview, explorer, split panes, command palette, backlinks), declarative plugin UI primitive renderer, styling/theming, and painting of `painit-rich` display lists ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) | `painit-core`, `painit-rich` |
| `painit-app` | `crates/painit-app` | Thin binary crate (`main`), startup configuration, tracing/logging setup, concrete platform + `painit-plugin-host` + GPUI composition root | `painit-core`, `painit-platform`, `painit-plugin-host`, `painit-ui` |

### Dependency Direction Diagram

```text
                 +---------------------+
                 |      painit-app     |  (binary entrypoint & composition root)
                 +----+-----+-----+----+
                     /      |      \
                    v       v       v
    +----------------+ +-----------------+ +------------------+
    |   painit-ui    | |  painit-plugin  | | painit-platform  |
    |     (GPUI)     | |      -host      | +--------+---------+
    +-------+--------+ +--------+--------+          |
            |                   |                   |
            +------------------>|<------------------+
                                v
                    +----------------------+
                    |      painit-core     |  (pure domain; zero UI/OS-GUI/VM deps)
                    +----------------------+
```

## Layer Boundaries & Rules

### 1. `painit-core` Must Remain UI-Free & Runtime-Agnostic
- `painit-core` must **never** depend on `gpui`, `wasmtime`, or any windowing, rendering, graphics, or OS-GUI crate.
- Domain commands, events, and errors are expressed as strongly typed Rust structs and enums (using `thiserror` for typed library errors, per [engineering-standards.md](../rules/engineering-standards.md)).
- All core behavior must be verifiable via standard `cargo test` in headless CI environments.

### 2. `painit-platform` Isolates OS Specifics
- Platform-specific conditional compilation (`#[cfg(target_os = "...")]`) belongs in `painit-platform` (and thin window/bundle hooks in `painit-app` if mandated by GPUI), never scattered across `painit-core`, `painit-plugin-host`, or `painit-ui`.
- Any `unsafe` code required for OS FFI must be minimal, encapsulated behind safe abstractions, and accompanied by a mandatory `// SAFETY:` comment explaining every invariant.

### 3. `painit-plugin-host` Isolates the Hybrid Plugin Runtime
- `painit-plugin-host` owns `wasmtime`, WIT host bindings, Wasm sandbox lifecycle, and declarative `TOML`/`JSON` theme/keymap/snippet loaders per [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md).
- It must never depend on `painit-ui` or `gpui`; plugin UI panels are returned as `painit-core` declarative primitives.

### 4. `painit-rich` Owns Rich-Content Engines (No GPUI)
- `painit-rich` owns the TeX, Mermaid and PDF engines behind the `math`, `mermaid` and `pdf` features per [ADR-0005](../adr/0005-rich-content-rendering-dependencies.md). It must never depend on `gpui`, `painit-ui` or `painit-core`: its output is data (glyph runs, rules, paths, raster pages), not toolkit state.
- Parsing and rasterization are bounded or run off the UI thread. The engines share a `RichError` for degradation, and a failed block renders as its source or an error card, never a panic.

### 5. `painit-ui` Owns Presentation Only (GPUI)
- `painit-ui` builds on **GPUI** ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)), renders state exposed by `painit-core` (including declarative plugin UI primitives), and translates user interactions into domain commands/intents. `gpui` and `gpui_platform` are pinned to the same revision of Zed's `zed-industries/gpui` Git repository and are allowed as an explicit Git source in [deny.toml](../../deny.toml).
- Privileged services (filesystem writes, watchers, plugin execution) are reached through the `UiBackend` trait implemented by `painit-app`; `painit-ui` never links `painit-platform`, `painit-plugin-host`, or `wasmtime`.
- Long-running I/O or business computations must not execute directly inside UI render/layout callbacks; keep the UI thread responsive.
- Assets such as icons and fonts are loaded from [`assets/`](../../assets/README.md).

### 6. `painit-app` Is the Composition Root
- `painit-app` instantiates concrete platform and plugin-host implementations, initializes the GPUI runtime, wires channels/handles, and maps top-level failures cleanly to user-facing diagnostics or exit codes without `panic!` or `.unwrap()`.

## Cross-Cutting Standards

- **Lint & safety floor:** Governed by [docs/rules/engineering-standards.md](../rules/engineering-standards.md), enforced via `[workspace.lints]` and `clippy.toml`.
- **Cross-crate testing:** End-to-end and cross-crate integration suites live in [`tests/`](../../tests/README.md).
- **Roadmap alignment:** See [docs/roadmap.md](../roadmap.md) for the transition from Phase 2 (Workspace Bootstrap, complete) to Phase 3 (Desktop MVP, in progress).
