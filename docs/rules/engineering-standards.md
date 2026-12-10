# Engineering Standards

This document defines the mandatory Rust and repository engineering standards for `painit`.

These standards govern toolchain configuration ([rustfmt.toml](../../rustfmt.toml), [clippy.toml](../../clippy.toml), [deny.toml](../../deny.toml)), architectural boundaries, and every line of Rust code across the active workspace.

---

## 1. Non-Negotiable Rust Engineering Floor

All Rust crates in `painit` enforce the following nine rules:

1. **Zero production panics (`.unwrap()`, `.expect()`, `panic!`):**
   - Production code MUST NOT panic on recoverable errors or unexpected inputs. Propagate errors with `?` and typed error definitions (`thiserror` in libraries; `anyhow` or structured top-level errors at the application boundary).
   - Unit and integration tests are explicitly exempted via [clippy.toml](../../clippy.toml):
     `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-print-in-tests = true`.
2. **Zero boolean function parameters:**
   - Configured in [clippy.toml](../../clippy.toml) with `max-fn-params-bools = 0` and enforced via `fn_params_excessive_bools = "deny"` (and `struct_excessive_bools = "deny"`).
   - Replace `bool` parameters with descriptive two-variant enums (for example, `enum CachePolicy { Bypass, UseCache }`) so call sites are self-documenting.
3. **Mandatory `// SAFETY:` comment on every `unsafe` block:**
   - Safe Rust is the default. Any `unsafe` block requires `undocumented_unsafe_blocks = "deny"` and `unsafe_op_in_unsafe_fn = "deny"`.
   - Every `unsafe` block MUST have an adjacent `// SAFETY: ...` comment stating the exact invariants upheld by the caller/code. Wrap FFI or OS primitives in minimal, safe abstractions.
4. **Mandatory `reason = "..."` on every `#[allow(...)]` attribute:**
   - Enforced via `allow_attributes_without_reason = "deny"`.
   - Blanket suppressions are forbidden. Scope any `#[allow(lint, reason = "...")]` to the smallest possible item and explain why the exception is sound.
5. **No silent lossy numeric `as` casts:**
   - Enforced via `cast_possible_truncation = "deny"`, `cast_sign_loss = "deny"`, and `cast_lossless = "deny"`.
   - Prefer `From`/`Into` for lossless widening and `TryFrom`/`TryInto`, `.checked_*()`, or `.saturating_*()` for narrowing or sign-changing conversions.
6. **Async and lock hygiene:**
   - Never hold a `std::sync::MutexGuard` (or `RwLock` guard) across an `.await` point (`await_holding_lock = "deny"`).
   - Never perform blocking `std::fs`, synchronous network I/O, or long CPU-bound work inside an `async fn`; use async primitives or offload explicitly to a bounded blocking pool.
7. **No `dbg!()` in production:**
   - Enforced via `dbg_macro = "deny"`, `print_stdout = "deny"`, and `print_stderr = "deny"` (with `allow-print-in-tests = true` for tests). Use structured logging/tracing in production binaries.
8. **Single `RUSTC_WRAPPER` and `./target` hygiene:**
   - Configure at most **one** `RUSTC_WRAPPER` (for example `sccache` OR `kache`). Never stack or chain `kache`, `sccache`, and `cargo-steward` together.
   - Keep `./target` size bounded with periodic cleanup (`cargo clean` or targeted artifact pruning) and never commit build artifacts (`/target` is ignored in [.gitignore](../../.gitignore)).
9. **Honest verification:**
   - Never report any lint, test, security, or hygiene check as passing if it was skipped, mocked, filtered, degraded, or not executed after the final edit.

---

## 2. Crate Boundary & Architecture Principles

As outlined in [docs/architecture/overview.md](../architecture/overview.md) and [ADR-0001](../adr/0001-repository-structure-and-governance.md), the workspace follows this strict layered dependency graph:

```text
painit-app  ──▶  painit-ui            ──▶  painit-core
     │                                    ▲
     ├───────▶  painit-platform  ──────────┤
     └───────▶  painit-plugin-host  ───────┘
```

- **`painit-core` MUST remain strictly UI-free and OS-GUI-free:** Zero dependencies on any windowing, rendering, toolkit, or desktop-specific crate. It owns domain types, business logic, state machines, and pure-Rust traits for persistence/platform services.
- **`painit-platform` isolates OS integrations:** Implements platform capabilities (filesystem paths, OS notifications, native integrations, system dialogs) behind traits consumed by core or composed by `painit-app`.
- **`painit-plugin-host` isolates the hybrid plugin runtime:** Owns `wasmtime` + WIT component execution and declarative `TOML`/`JSON` loaders; it never depends on `painit-ui` or `gpui`, and plugin UI is expressed as `painit-core` declarative primitives.
- **`painit-ui` owns presentation only:** Views, widgets, layout, and UI state binding built on GPUI ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) with domain types from `painit-core`.
- **`painit-app` is the thin composition root:** Binary entrypoint, CLI/startup wiring, configuration loading, logging setup, and dependency wiring.
- **No cyclic dependencies:** Dependencies flow strictly downward toward `painit-core`. Shared test helpers stay scoped to test targets and never leak into production dependencies.

---

## 3. Error Handling Strategy

- **Library crates (`painit-core`, `painit-platform`, `painit-ui`):**
  - Define explicit, domain-meaningful error enums using `thiserror`.
  - Do not erase library error types into `anyhow::Error` or `Box<dyn Error>` across crate boundaries; callers need matchable error variants to recover or present localized/clear UI messages.
- **Application boundary (`painit-app` / top-level entrypoints):**
  - Use `anyhow::Result` or a top-level `AppError` wrapper for startup wiring, fatal configuration errors, and boundary context enrichment (`.context("...")`).
  - Surface actionable, user-safe messages in the UI/stderr while logging full error chains for diagnostics.

---

## 4. Testing Strategy

- **Unit tests:** Co-located in `#[cfg(test)] mod tests` inside each module for pure domain logic, state transitions, invariants, and error paths.
- **Integration & E2E tests:** Placed under [tests/](../../tests/README.md) to exercise cross-crate workflows, public APIs, and headless `painit-core` scenarios without requiring a live display server.
- **Doc-tests:** All public API examples must compile and pass `cargo test --workspace --doc`.
- **Coverage expectations:** Every bugfix requires a regression test proving the failure before the fix; every feature spec must map acceptance criteria to automated tests.

---

## 5. Formatting, Supply-Chain, Security & UB Gates

- **Formatting ([rustfmt.toml](../../rustfmt.toml)):** Stable-only options (`edition = "2024"`, `max_width = 100`, `newline_style = "Unix"`, `use_small_heuristics = "Default"`). Enforced with `cargo fmt --all -- --check`.
- **Dependency & License Policy ([deny.toml](../../deny.toml)):** `cargo deny check` (also enforced in [ci.yml](../../.github/workflows/ci.yml)) verifies:
  - Advisories (`yanked = "warn"`).
  - Allowed licenses (`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Unicode-3.0`, `Zlib`, plus `BSL-1.0`, `CC0-1.0`, and `NCSA`; `MPL-2.0` is permitted only through scoped `[[licenses.exceptions]]` for `option-ext`, `dwrote`, and build-only `cbindgen`, documented in [deny.toml](../../deny.toml)).
  - Banned patterns (`multiple-versions = "warn"`, `wildcards = "deny"`).
  - Trusted sources (`unknown-registry = "deny"`, `unknown-git = "deny"`, `crates.io` index allowed).
- **Temporary `vendor/` `[patch.crates-io]` Shims:** Local patch shims under `vendor/` (for example [vendor/xattr/README.md](../../vendor/xattr/README.md)) are allowed **only** to resolve verified upstream build breakages without downgrading core dependencies. Every shim MUST document the upstream issue, forward cleanly to a maintained release where possible, and state the exact condition for removal.
- **Vulnerability Audits:** Run `cargo audit` against the RustSec advisory database regularly and in release prep (see [SECURITY.md](../../SECURITY.md)).
- **Undefined Behavior Verification (`miri`):** Any module containing `unsafe` code MUST pass `cargo +nightly miri test` on its unit tests (or document explicitly why a given OS FFI boundary cannot execute under Miri and verify it with sanitizers/bounds tests).

---

## 6. Build-Cache & `RUSTC_WRAPPER` Policy

- **Local development:** Do not combine or nest wrapper tools (`kache`, `sccache`, `cargo-steward`, custom `rustc` shims). If you enable a wrapper, use **one** tool cleanly in `RUSTC_WRAPPER`.
- **CI caching:** GitHub Actions uses `Swatinem/rust-cache@v2` in [ci.yml](../../.github/workflows/ci.yml) without conflicting wrappers.
- **Disk hygiene:** `./target` must never be committed. Periodically run `cargo clean` or `cargo-sweep` / `cargo-gc` to prevent unbounded local disk growth.

---

## 7. Copy-Ready `[workspace.lints]` Block (Phase 2 Bootstrap)

The root `Cargo.toml` copies this exact `[workspace.lints]` configuration and every member crate enables `[lints] workspace = true`. This configuration aligns directly with [clippy.toml](../../clippy.toml) and the engineering floor above:

```toml
[workspace.lints.rust]
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
unreachable_pub = "warn"
missing_debug_implementations = "warn"

[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
pedantic = { level = "warn", priority = -1 }
nursery = { level = "warn", priority = -1 }

# Error & panic discipline (tests exempted via clippy.toml)
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
panic_in_result_fn = "deny"
todo = "deny"
unimplemented = "deny"

# Readability, safety & attribute hygiene
fn_params_excessive_bools = "deny"
struct_excessive_bools = "deny"
undocumented_unsafe_blocks = "deny"
allow_attributes_without_reason = "deny"

# Async, casting & debug hygiene
await_holding_lock = "deny"
cast_possible_truncation = "deny"
cast_sign_loss = "deny"
cast_lossless = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"

# Complexity & robustness guardrails
cognitive_complexity = "warn"
indexing_slicing = "warn"
large_futures = "warn"
```
