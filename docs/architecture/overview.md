# Architecture Overview

The crates, what they are responsible for, and what they may depend on. The decisions behind this are in the [ADRs](../adr/README.md).

## Architectural Goals

1. **Pure Rust end-to-end:** Application logic, UI, and desktop integration are implemented in Rust without embedded webviews or non-Rust runtime bridges (see [ADR-0001](../adr/0001-repository-structure-and-governance.md)).
2. **Strict separation of concerns:** Core domain logic must be testable headless without a windowing server, GPU context, or GUI framework.
3. **Explicit dependency direction:** Dependencies flow strictly inward toward `painit-core`. Cyclic dependencies between workspace crates are forbidden.
4. **Replaceable UI & platform adapters:** GUI framework selection ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) is isolated to `painit-ui` and `painit-app` so domain invariants never leak into widget code.

## Workspace Crates

All workspace crates live under [`crates/`](../../crates/README.md):

| Crate | Path | Responsibility | Allowed Internal Dependencies |
| --- | --- | --- | --- |
| `painit-core` | `crates/painit-core` | Vault & note domain models, Markdown/frontmatter/`[[wikilink]]`/`#tag` parser, incremental search & backlink index, versioned index cache codec & reconciliation ([ADR-0007](../adr/0007-persistent-index-cache.md)), workspace pane/tab state, plugin host trait ports & capability policy | *None* (zero UI, OS-GUI, or `wasmtime` dependencies) |
| `painit-highlight` | `crates/painit-highlight` | Prism-compatible syntax highlighting for fenced code blocks: tokenizer, ported language grammars, and span output | *None* (no `gpui`, no `painit-core`) |
| `painit-platform` | `crates/painit-platform` | OS-specific desktop integration (XDG/Windows/macOS standard paths, filesystem watcher, atomic persistence adapters, per-vault persistent index cache store in OS cache dir, recent-vault recall, age encryption and key storage ([ADR-0008](../adr/0008-client-side-note-encryption.md)), clipboard/file dialogs where non-GUI) | `painit-core` |
| `painit-plugin-host` | `crates/painit-plugin-host` | Hybrid plugin runtime: declarative `TOML`/`JSON` theme/keymap/snippet loaders plus sandboxed WebAssembly Component Model (`wasmtime` + WIT) host enforcing `painit-core` capabilities ([ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)) | `painit-core` |
| `painit-rich` | `crates/painit-rich` | Rich-content engines behind `math`, `mermaid` and `pdf` features: TeX typeset to a display list, Mermaid fences to a scene, and PDF pages to bitmaps ([ADR-0005](../adr/0005-rich-content-rendering-dependencies.md)) | *None* (no `gpui`, no `painit-core`) |
| `painit-ui` | `crates/painit-ui` | Pure-Rust GPUI views (editor, live preview, explorer, split panes, command palette, backlinks), declarative plugin UI primitive renderer, styling/theming, and painting of `painit-rich` display lists ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) | `painit-core`, `painit-highlight`, `painit-rich` |
| `painit-app` | `crates/painit-app` | Thin binary crate (`main`), startup configuration, tracing/logging setup, concrete platform + `painit-plugin-host` + GPUI composition root | `painit-core`, `painit-platform`, `painit-plugin-host`, `painit-ui` |

### Dependency Direction

```text
painit-app ──▶ painit-ui ──────────▶ painit-rich
    │              ├───────────────▶ painit-highlight
    │              └───────────────▶ painit-core
    ├────────▶ painit-platform ────▶ painit-core
    ├────────▶ painit-plugin-host ─▶ painit-core
    └──────────────────────────────▶ painit-core
```

`painit-core`, `painit-highlight`, and `painit-rich` depend on no other workspace crate. Graph View, Canvas, and Bases are native views in `painit-ui`, not plugins.

## Layer Boundaries & Rules

### 1. `painit-core` Must Remain UI-Free & Runtime-Agnostic
- `painit-core` must **never** depend on `gpui`, `wasmtime`, or any windowing, rendering, graphics, or OS-GUI crate.
- Domain commands, events, and errors are expressed as strongly typed Rust structs and enums (using `thiserror` for typed library errors, per [engineering-standards.md](../rules/engineering-standards.md)).
- All core behavior must be verifiable via standard `cargo test` in headless CI environments.

### 2. `painit-platform` Isolates OS Specifics
- Platform-specific conditional compilation (`#[cfg(target_os = "...")]`) belongs in `painit-platform` (and thin window/bundle hooks in `painit-app` if mandated by GPUI), never scattered across `painit-core`, `painit-plugin-host`, or `painit-ui`. The only exceptions are:
  - `painit-ui`: GPUI window and menu hooks that the toolkit exposes per platform, such as native always-on-top calls and macOS key bindings;
  - `painit-core`: platform modifier labels (`Mod` and `Meta` names and keystrokes) in the command catalog;
  - test-only conditional compilation, such as platform-specific assertions inside `#[cfg(test)]` code.
- Any `unsafe` code required for OS FFI must be minimal, encapsulated behind safe abstractions, and accompanied by a mandatory `// SAFETY:` comment explaining every invariant.

### 3. `painit-plugin-host` Isolates the Hybrid Plugin Runtime
- `painit-plugin-host` owns `wasmtime`, WIT host bindings, Wasm sandbox lifecycle, and declarative `TOML`/`JSON` theme/keymap/snippet loaders per [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md).
- It must never depend on `painit-ui` or `gpui`; plugin UI panels are returned as `painit-core` declarative primitives.

### 4. `painit-highlight` Owns Syntax Highlighting (No GPUI)
- `painit-highlight` owns the Prism-compatible tokenizer and ported language grammars. It must never depend on `gpui`, `painit-ui`, or `painit-core`: its output is spans, not toolkit state.
- A language with no ported grammar yields no spans, so the block renders plain rather than failing.

### 5. `painit-rich` Owns Rich-Content Engines (No GPUI)
- `painit-rich` owns the TeX, Mermaid and PDF engines behind the `math`, `mermaid` and `pdf` features per [ADR-0005](../adr/0005-rich-content-rendering-dependencies.md). It must never depend on `gpui`, `painit-ui` or `painit-core`: its output is data (glyph runs, rules, paths, raster pages), not toolkit state.
- Parsing and rasterization are bounded or run off the UI thread. The engines share a `RichError` for degradation, and a failed block renders as its source or an error card, never a panic.

### 6. `painit-ui` Owns Presentation Only (GPUI)
- `painit-ui` builds on **GPUI** ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)), renders state exposed by `painit-core` (including declarative plugin UI primitives), and translates user interactions into domain commands/intents. `gpui` and `gpui_platform` are pinned to the same revision of Zed's `zed-industries/gpui` Git repository and are allowed as an explicit Git source in [deny.toml](../../deny.toml).
- Privileged services (filesystem writes, watchers, plugin execution) are reached through the `UiBackend` trait implemented by `painit-app`; `painit-ui` never links `painit-platform`, `painit-plugin-host`, or `wasmtime`.
- Long-running I/O or business computations must not execute directly inside UI render/layout callbacks; keep the UI thread responsive.
- Assets such as icons and fonts are loaded from [`assets/`](../../assets/README.md).

### 7. `painit-app` Is the Composition Root
- `painit-app` instantiates concrete platform and plugin-host implementations, initializes the GPUI runtime, wires channels/handles, and maps top-level failures cleanly to user-facing diagnostics or exit codes without `panic!` or `.unwrap()`.
