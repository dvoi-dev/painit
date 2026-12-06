# Architecture Overview

> **Status: Draft / Pre-Bootstrap (Phase 0).**
> No `Cargo.toml` or Rust source files exist yet. This document defines the planned workspace architecture and dependency rules to guide Phase 1 specifications and ADRs. Implementation begins in Phase 2 after [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) and initial specs in [docs/specs/](../specs/README.md) are accepted.

## Architectural Goals

1. **Pure Rust end-to-end:** Application logic, UI, and desktop integration are implemented in Rust without embedded webviews or non-Rust runtime bridges (see [ADR-0001](../adr/0001-repository-structure-and-governance.md)).
2. **Strict separation of concerns:** Core domain logic must be testable headless without a windowing server, GPU context, or GUI framework.
3. **Explicit dependency direction:** Dependencies flow strictly inward toward `dvoix-core`. Cyclic dependencies between workspace crates are forbidden.
4. **Replaceable UI & platform adapters:** GUI framework selection ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) is isolated to `dvoix-ui` and `dvoix-app` so domain invariants never leak into widget code.

## Planned Workspace Crates

All workspace crates will live under [`crates/`](../../crates/README.md) once Phase 2 begins:

| Crate | Path (Planned) | Responsibility | Allowed Internal Dependencies |
| --- | --- | --- | --- |
| `dvoix-core` | `crates/dvoix-core` | Domain models, application state transitions, business rules, validation, domain errors, and platform/service port traits | *None* (zero UI or OS-GUI dependencies) |
| `dvoix-platform` | `crates/dvoix-platform` | OS-specific desktop integration (standard directories, clipboard/notifications/tray/file dialogs where non-GUI, OS adapters) | `dvoix-core` |
| `dvoix-ui` | `crates/dvoix-ui` | Pure-Rust GUI views, styling/theming, input handling, and presentation-model mapping using the framework selected in ADR-0002 | `dvoix-core` |
| `dvoix-app` | `crates/dvoix-app` | Thin binary crate (`main`), startup configuration, tracing/logging setup, dependency injection / composition root | `dvoix-core`, `dvoix-platform`, `dvoix-ui` |

### Dependency Direction Diagram

```text
          +-------------------+
          |     dvoix-app     |  (binary entrypoint & composition root)
          +---------+---------+
           /        |        \
          v         v         v
+--------------+  +---+  +----------------+
|   dvoix-ui   |  |   |  | dvoix-platform |
+------+-------+  |   |  +-------+--------+
       |          |   |          |
       +--------->|   |<---------+
                  v   v
          +-------------------+
          |    dvoix-core     |  (pure domain; zero UI/OS-GUI deps)
          +-------------------+
```

## Layer Boundaries & Rules

### 1. `dvoix-core` Must Remain UI-Free
- `dvoix-core` must **never** depend on any windowing, rendering, graphics, or GUI framework crate (e.g., `winit`, `wgpu`, `iced`, `egui`, `slint`, `gtk`, etc.).
- Domain commands, events, and errors are expressed as strongly typed Rust structs and enums (using `thiserror` for typed library errors, per [engineering-standards.md](../rules/engineering-standards.md)).
- All core behavior must be verifiable via standard `cargo test` in headless CI environments.

### 2. `dvoix-platform` Isolates OS Specifics
- Platform-specific conditional compilation (`#[cfg(target_os = "...")]`) belongs in `dvoix-platform` (and thin window/bundle hooks in `dvoix-app` if mandated by the chosen GUI framework), never scattered across `dvoix-core` or `dvoix-ui`.
- Any `unsafe` code required for OS FFI must be minimal, encapsulated behind safe abstractions, and accompanied by a mandatory `// SAFETY:` comment explaining every invariant.

### 3. `dvoix-ui` Owns Presentation Only
- `dvoix-ui` renders state exposed by `dvoix-core` and translates user interactions into domain commands/intents.
- Long-running I/O or business computations must not execute directly inside UI render/layout callbacks; keep the UI thread responsive.
- Assets such as icons and fonts are loaded from [`assets/`](../../assets/README.md).

### 4. `dvoix-app` Is the Composition Root
- `dvoix-app` instantiates concrete platform implementations, initializes the UI runtime, wires channels/handles, and maps top-level failures cleanly to user-facing diagnostics or exit codes without `panic!` or `.unwrap()`.

## Cross-Cutting Standards

- **Lint & safety floor:** Governed by [docs/rules/engineering-standards.md](../rules/engineering-standards.md), enforced via `[workspace.lints]` and `clippy.toml` in Phase 2.
- **Cross-crate testing:** End-to-end and cross-crate integration suites live in [`tests/`](../../tests/README.md).
- **Roadmap alignment:** See [docs/roadmap.md](../roadmap.md) for the transition from Phase 0 (Pre-Bootstrap) to Phase 2 (Workspace Bootstrap).
