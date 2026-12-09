# Workspace Integration Tests (`tests/`)

This directory holds workspace-level end-to-end and cross-crate integration tests once **Phase 2 (Rust Workspace Bootstrap)** begins.

## Scope & Placement Rules

- **Unit tests:** Live alongside the module under test (`#[cfg(test)] mod tests`) inside each crate under [`crates/`](../crates/README.md).
- **Crate-local integration tests:** Live inside that specific crate's `tests/` directory (`crates/<crate>/tests/`).
- **Workspace / cross-crate tests (`tests/`):** Live here when verifying end-to-end flows spanning `painit-core`, `painit-platform`, `painit-ui`, and `painit-app` (or CLI/binary smoke tests).

## Testing Standards

1. **Lints in tests:** Per [clippy.toml](../clippy.toml) and [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md), `.unwrap()`, `.expect()`, and test printing are permitted inside test code (`allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-print-in-tests = true`), while production code remains strictly panic-free.
2. **Headless CI compatibility:** Tests runnable in standard CI must not assume an interactive display server unless explicitly gated or run under a virtual framebuffer/headless harness.
3. **Honest verification:** Never skip assertions, weaken checks, or report unrun tests as passing ([docs/rules/definition-of-done.md](../docs/rules/definition-of-done.md), [AGENTS.md](../AGENTS.md)).
4. **No `.gitkeep` clutter:** This `README.md` keeps `tests/` tracked cleanly in Git during Phase 0.
