# Architecture Overview

> **Status: Accepted Blueprint — Phase 3 UI Implemented.**
> [ADR-0001](../adr/0001-repository-structure-and-governance.md), [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) (**GPUI**), [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md) (**Hybrid: `wasmtime` + WIT & declarative manifests**), and [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md) are approved. The Phase 2 workspace is bootstrapped, and the Phase 3 GPUI workspace and composition root are implemented with manual Linux smoke verification pending.

## Architectural Goals

1. **Pure Rust end-to-end:** Application logic, UI, and desktop integration are implemented in Rust without embedded webviews or non-Rust runtime bridges (see [ADR-0001](../adr/0001-repository-structure-and-governance.md)).
2. **Strict separation of concerns:** Core domain logic must be testable headless without a windowing server, GPU context, or GUI framework.
3. **Explicit dependency direction:** Dependencies flow strictly inward toward `dvoix-core`. Cyclic dependencies between workspace crates are forbidden.
4. **Replaceable UI & platform adapters:** GUI framework selection ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) is isolated to `dvoix-ui` and `dvoix-app` so domain invariants never leak into widget code.

## Workspace Crates

All workspace crates live under [`crates/`](../../crates/README.md):

| Crate | Path | Responsibility | Allowed Internal Dependencies |
| --- | --- | --- | --- |
| `dvoix-core` | `crates/dvoix-core` | Vault & note domain models, Markdown/frontmatter/`[[wikilink]]`/`#tag` parser, incremental search & backlink index, workspace pane/tab state, plugin host trait ports & capability policy | *None* (zero UI, OS-GUI, or `wasmtime` dependencies) |
| `dvoix-platform` | `crates/dvoix-platform` | OS-specific desktop integration (XDG/Windows/macOS standard paths, filesystem watcher, atomic persistence adapters, clipboard/file dialogs where non-GUI) | `dvoix-core` |
| `dvoix-plugin-host` | `crates/dvoix-plugin-host` | Hybrid plugin runtime: declarative `TOML`/`JSON` theme/keymap/snippet loaders plus sandboxed WebAssembly Component Model (`wasmtime` + WIT) host enforcing `dvoix-core` capabilities ([ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)) | `dvoix-core` |
| `dvoix-ui` | `crates/dvoix-ui` | Pure-Rust GPUI views (editor, live preview, explorer, split panes, command palette, backlinks), declarative plugin UI primitive renderer, styling/theming ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) | `dvoix-core` |
| `dvoix-app` | `crates/dvoix-app` | Thin binary crate (`main`), startup configuration, tracing/logging setup, concrete platform + `dvoix-plugin-host` + GPUI composition root | `dvoix-core`, `dvoix-platform`, `dvoix-plugin-host`, `dvoix-ui` |

### Dependency Direction Diagram

```text
                +-------------------+
                |     dvoix-app     |  (binary entrypoint & composition root)
                +----+----+----+----+
                    /     |     \
                   v      v      v
    +--------------+ +---------+ +----------------+
    |   dvoix-ui   | | dvoix-  | | dvoix-platform |
    |    (GPUI)    | | plugin- | +-------+--------+
    +------+-------+ |  host   |         |
           |         +----+----+         |
           |              |              |
           +------------->|<-------------+
                          v
                +-------------------+
                |    dvoix-core     |  (pure domain; zero UI/OS-GUI/VM deps)
                +-------------------+
```

## Layer Boundaries & Rules

### 1. `dvoix-core` Must Remain UI-Free & Runtime-Agnostic
- `dvoix-core` must **never** depend on `gpui`, `wasmtime`, or any windowing, rendering, graphics, or OS-GUI crate.
- Domain commands, events, and errors are expressed as strongly typed Rust structs and enums (using `thiserror` for typed library errors, per [engineering-standards.md](../rules/engineering-standards.md)).
- All core behavior must be verifiable via standard `cargo test` in headless CI environments.

### 2. `dvoix-platform` Isolates OS Specifics
- Platform-specific conditional compilation (`#[cfg(target_os = "...")]`) belongs in `dvoix-platform` (and thin window/bundle hooks in `dvoix-app` if mandated by GPUI), never scattered across `dvoix-core`, `dvoix-plugin-host`, or `dvoix-ui`.
- Any `unsafe` code required for OS FFI must be minimal, encapsulated behind safe abstractions, and accompanied by a mandatory `// SAFETY:` comment explaining every invariant.

### 3. `dvoix-plugin-host` Isolates the Hybrid Plugin Runtime
- `dvoix-plugin-host` owns `wasmtime`, WIT host bindings, Wasm sandbox lifecycle, and declarative `TOML`/`JSON` theme/keymap/snippet loaders per [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md).
- It must never depend on `dvoix-ui` or `gpui`; plugin UI panels are returned as `dvoix-core` declarative primitives.

### 4. `dvoix-ui` Owns Presentation Only (GPUI)
- `dvoix-ui` builds on **GPUI** ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)), renders state exposed by `dvoix-core` (including declarative plugin UI primitives), and translates user interactions into domain commands/intents.
- Privileged services (filesystem writes, watchers, plugin execution) are reached through the `UiBackend` trait implemented by `dvoix-app`; `dvoix-ui` never links `dvoix-platform`, `dvoix-plugin-host`, or `wasmtime`.
- Long-running I/O or business computations must not execute directly inside UI render/layout callbacks; keep the UI thread responsive.
- Assets such as icons and fonts are loaded from [`assets/`](../../assets/README.md).

### 5. `dvoix-app` Is the Composition Root
- `dvoix-app` instantiates concrete platform and plugin-host implementations, initializes the GPUI runtime, wires channels/handles, and maps top-level failures cleanly to user-facing diagnostics or exit codes without `panic!` or `.unwrap()`.

## Cross-Cutting Standards

- **Lint & safety floor:** Governed by [docs/rules/engineering-standards.md](../rules/engineering-standards.md), enforced via `[workspace.lints]` and `clippy.toml`.
- **Cross-crate testing:** End-to-end and cross-crate integration suites live in [`tests/`](../../tests/README.md).
- **Roadmap alignment:** See [docs/roadmap.md](../roadmap.md) for the transition from Phase 2 (Workspace Bootstrap, complete) to Phase 3 (Desktop MVP, in progress).
