# Workspace Crates (`crates/`)

This directory will hold all Rust workspace crates for **dvoix** once **Phase 2 (Rust Workspace Bootstrap)** begins.

> **Phase 0 Notice:** No `Cargo.toml` or Rust source code exists here yet. Do not initialize workspace crates or choose a GUI dependency until [ADR-0002](../docs/adr/0002-desktop-gui-framework-selection.md) is **Accepted** and Phase 1 specs are approved.

## Planned Crate Layout

Per [docs/architecture/overview.md](../docs/architecture/overview.md) and [ADR-0001](../docs/adr/0001-repository-structure-and-governance.md):

- `crates/dvoix-core` — Pure domain models, business rules, and service/platform trait ports (**zero UI or OS-GUI dependencies**).
- `crates/dvoix-platform` — OS and desktop environment adapters implementing core ports.
- `crates/dvoix-ui` — Pure-Rust desktop GUI views and presentation state (framework selected via ADR-0002).
- `crates/dvoix-app` — Thin binary entrypoint and composition root.

## Rules for `crates/`

1. **Strict engineering floor:** Every crate must inherit `[workspace.lints]` and comply with [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md), [rustfmt.toml](../rustfmt.toml), [clippy.toml](../clippy.toml), and [deny.toml](../deny.toml).
2. **Inward dependencies only:** `dvoix-core` never depends on `dvoix-ui`, `dvoix-platform`, or `dvoix-app`.
3. **English-only:** All crate names, identifiers, doc comments, and `// SAFETY:` comments must be in English.
4. **No `.gitkeep` clutter:** This `README.md` keeps `crates/` tracked cleanly in Git.
