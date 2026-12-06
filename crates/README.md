# Workspace Crates (`crates/`)

This directory holds all Rust workspace crates for **dvoix** starting in **Phase 2 (Rust Workspace Bootstrap)**.

> **Phase 2 Ready Notice:** [ADR-0001](../docs/adr/0001-repository-structure-and-governance.md), [ADR-0002](../docs/adr/0002-desktop-gui-framework-selection.md) (**GPUI**), [ADR-0003](../docs/adr/0003-plugin-architecture-and-runtime.md) (**Hybrid: `wasmtime` + WIT & declarative manifests**), and [SPEC-0001](../docs/specs/0001-core-note-app-and-plugin-platform.md) are approved. Follow [docs/architecture/overview.md](../docs/architecture/overview.md) strictly when bootstrapping the crates below.

## Planned Crate Layout

Per [docs/architecture/overview.md](../docs/architecture/overview.md) and [ADR-0001](../docs/adr/0001-repository-structure-and-governance.md):

- `crates/dvoix-core` — Pure domain models, Markdown/link/index logic, declarative plugin UI schemas, and service/platform trait ports (**zero UI, OS-GUI, or `wasmtime` dependencies**).
- `crates/dvoix-platform` — OS and desktop environment adapters implementing core ports.
- `crates/dvoix-plugin-host` — Hybrid plugin runtime (`wasmtime` + WIT sandbox and declarative `TOML`/`JSON` manifest loaders per [ADR-0003](../docs/adr/0003-plugin-architecture-and-runtime.md)).
- `crates/dvoix-ui` — Pure-Rust GPUI desktop views and presentation state ([ADR-0002](../docs/adr/0002-desktop-gui-framework-selection.md)).
- `crates/dvoix-app` — Thin binary entrypoint and composition root.

## Rules for `crates/`

1. **Strict engineering floor:** Every crate must inherit `[workspace.lints]` and comply with [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md), [rustfmt.toml](../rustfmt.toml), [clippy.toml](../clippy.toml), and [deny.toml](../deny.toml).
2. **Inward dependencies only:** `dvoix-core` never depends on `dvoix-ui`, `dvoix-platform`, `dvoix-plugin-host`, or `dvoix-app`; `dvoix-plugin-host` and `dvoix-ui` never depend on each other.
3. **English-only:** All crate names, identifiers, doc comments, and `// SAFETY:` comments must be in English.
4. **No `.gitkeep` clutter:** This `README.md` keeps `crates/` tracked cleanly in Git.
