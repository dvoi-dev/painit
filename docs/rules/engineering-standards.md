# Engineering Standards

The lint levels are set in `[workspace.lints]` in [Cargo.toml](../../Cargo.toml) and in [clippy.toml](../../clippy.toml). Every crate sets `[lints] workspace = true`.

## Rust Rules

1. **No panics in production.** No `.unwrap()`, `.expect()`, `panic!`, `todo!`, or `unimplemented!`. Propagate errors with `?`. Tests are exempt.
2. **No `bool` parameters.** Use a descriptive enum, for example `enum CachePolicy { Bypass, UseCache }`.
3. **Every `unsafe` block has a `// SAFETY:` comment** that names the invariants it relies on. Keep `unsafe` small and behind a safe API.
4. **Every `#[allow(...)]` has a `reason = "..."`** and covers the smallest possible item.
5. **No lossy `as` casts.** Use `From`, `TryFrom`, or checked or saturating arithmetic.
6. **No lock guard across `.await`, and no blocking work in `async fn`.** Move blocking I/O and long CPU work off the async and UI threads.
7. **No `dbg!`, `println!`, or `eprintln!` in production.** Use `tracing`.

## Crate Boundaries

The crates, their responsibilities, and the allowed dependencies are defined in [docs/architecture/overview.md](../architecture/overview.md).

## Errors

- Library crates define typed error enums with `thiserror` and do not erase them into `anyhow::Error` or `Box<dyn Error>`.
- `painit-app` uses `anyhow` at the top level and adds context.
- Users see a clear message; the full error chain goes to the log.

## Tests

- Unit tests live next to the code in `#[cfg(test)] mod tests`.
- Cross-crate tests live in [`tests/`](../../tests/README.md) and run without a display server.
- Every bug fix gets a regression test.
- A module with `unsafe` code passes `cargo +nightly miri test`, or documents why Miri cannot run it and how it is tested instead.

## Required Checks

Run these after your final edit:

```bash
./scripts/check-repo.sh
```

When Rust code, `Cargo.toml`, or `Cargo.lock` changed, also run:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

CI runs the same checks on Ubuntu, plus a RustSec audit. Windows and macOS are not covered by CI.

## Dependencies and Security

- [deny.toml](../../deny.toml) is the source of truth for allowed licenses, crate sources, and ignored advisories. Every exception there carries a reason.
- A shim in `vendor/` is allowed only for a verified upstream breakage. Its README names the problem and when to remove the shim.

## Build Hygiene

- Use at most one `RUSTC_WRAPPER`; never stack `sccache`, `kache`, or similar tools.
- Clean `./target` from time to time and never commit build artifacts.
