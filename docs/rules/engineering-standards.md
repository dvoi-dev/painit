# Engineering Standards

The lint levels are set in `[workspace.lints]` in [Cargo.toml](../../Cargo.toml) and in [clippy.toml](../../clippy.toml). Every crate sets `[lints] workspace = true`.

## Rust Rules

1. **No panics in production.** No `.unwrap()`, `.expect()`, `panic!`, `todo!`, or `unimplemented!`. Propagate errors with `?`. Tests are exempt.
2. **Every `unsafe` block has a `// SAFETY:` comment** that names the invariants it relies on. Keep `unsafe` small and behind a safe API.
3. **Every `#[allow(...)]` has a `reason = "..."`** and covers the smallest possible item.
4. **No lock guard across `.await`, and no blocking work in `async fn` or UI render/layout callbacks.** Move blocking I/O and long CPU work off the async and UI threads.
5. **No `dbg!`, `println!`, or `eprintln!` in production.** Use `tracing`.

Prefer `From`, `TryFrom`, or checked arithmetic over lossy `as` casts. Prefer typed errors with `thiserror` in library crates, `anyhow` with context at the top level of `painit-app`, and a clear user-facing message with the full error chain in the log.

## Crate Boundaries

The crates, their responsibilities, and the allowed dependencies are defined in [docs/architecture/overview.md](../architecture/overview.md).

## Tests

- Tests are expected for behavior changes, covering the normal path, edge cases, and errors. Every bug fix gets a regression test.
- Unit tests normally sit next to the code in `#[cfg(test)] mod tests`; cross-crate tests live in [`tests/`](../../tests/README.md) and run without a display server.
- A module with `unsafe` code passes `cargo +nightly miri test` when Miri can run it, or documents why Miri cannot run it and how it is tested instead.

## Checks

Run this after your final edit:

```bash
./scripts/check-repo.sh
```

CI is the source of truth for the Rust checks. When Rust code, `Cargo.toml`, or `Cargo.lock` changed, run the relevant ones locally:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

CI runs the same checks on Ubuntu, plus a RustSec audit and the 5,000-note budget test. Windows and macOS are not covered by CI.

## Dependencies

[deny.toml](../../deny.toml) is the source of truth for allowed licenses, crate sources, and ignored advisories. A shim in `vendor/` is fine for a verified upstream breakage.
