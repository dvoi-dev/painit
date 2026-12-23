# ADR-0001: Repository Structure and Engineering Governance

- **Status:** Accepted (decision 3 amended by [ADR-0006](0006-lean-governance.md), decisions 4 and 6 amended by [ADR-0012](0012-open-ai-workflow-and-slimmer-rules.md))
- **Date:** 2026-12-06
- **Deciders:** `@dvoi-dev`
- **Related Issues / Specs:** Initial Phase 0 Repository & Governance Setup

## Context

**painit** (`dvoi-dev/painit`) is a new pure-Rust desktop application starting from a clean repository. Without explicit structural boundaries, documentation standards, and automated lint gates established up front, multi-contributor and AI-assisted development tends to accumulate inconsistent conventions, entangled UI/domain dependencies, silent panics, and unreviewed framework lock-in.

Before writing application code or creating `Cargo.toml`, the project needs an authoritative baseline for repository layout, language, Rust engineering standards, and decision-making workflow.

## Decision Drivers

- **Pure-Rust desktop architecture:** Keep business logic decoupled from GUI and OS-specific code so core functionality remains deterministic and headless-testable.
- **High correctness and safety floor:** Eliminate common Rust footguns (`.unwrap()`, undocumented `unsafe`, lossy casts, lock-across-await bugs, boolean flag parameters) from day one.
- **Deterministic collaboration:** Ensure human contributors and AI coding agents follow one shared set of Git, PR, documentation, and verification rules.
- **Deliberate technology choices:** Prevent premature selection of a GUI framework or crate stack before product specs and evaluation criteria are reviewed.

## Considered Options

1. **Code-first single-crate prototype:** Initialize `Cargo.toml` immediately with an ad-hoc GUI crate and minimal docs.
2. **Governance-first layered workspace baseline (Chosen):** Establish Phase 0 repository hygiene, strict Rust lint configs, ADR/Spec workflows, and a layered multi-crate blueprint before writing application code.

## Decision

We adopt **Option 2 (Governance-first layered workspace baseline)** with the following binding rules:

1. **English-only repository:** All documentation, comments, identifiers, commit messages, PRs, and issues must be written in clear English.
2. **Layered workspace structure (active in Phase 2):** Application code under [`crates/`](../../crates/README.md) is organized into workspace crates with strict inward dependency direction (see [docs/architecture/overview.md](../architecture/overview.md)):
   - `painit-core` — pure domain logic with **zero** UI or OS-GUI dependencies
   - `painit-platform` — OS and desktop environment adapters depending on `painit-core`
   - `painit-plugin-host` — plugin runtime depending on `painit-core`
   - `painit-rich` — rich-content engines with no workspace dependencies
   - `painit-ui` — pure-Rust GUI views and presentation logic depending on `painit-core` and `painit-rich`
   - `painit-app` — thin binary composition root wiring `painit-core`, `painit-platform`, `painit-plugin-host`, and `painit-ui`
3. **ADR-first & Spec-first workflow:**
   - Significant architectural decisions require an ADR in [docs/adr/](README.md). No `Cargo.toml` or GUI framework selection may occur until [ADR-0002](0002-desktop-gui-framework-selection.md) is accepted.
   - Product features require an approved specification in `docs/specs/` before implementation.
4. **Strict Rust engineering floor:** Enforced via [rustfmt.toml](../../rustfmt.toml), [clippy.toml](../../clippy.toml), [deny.toml](../../deny.toml), and [docs/rules/engineering-standards.md](../rules/engineering-standards.md):
   - Zero production `.unwrap()`, `.expect()`, or `panic!` (tests exempted via `clippy.toml`).
   - Zero boolean function parameters (`max-fn-params-bools = 0`); use descriptive enums (dropped by [ADR-0012](0012-open-ai-workflow-and-slimmer-rules.md)).
   - Mandatory `// SAFETY:` comment on every `unsafe` block.
   - Mandatory `reason = "..."` on every `#[allow(...)]` attribute.
   - No silent lossy numeric `as` casts.
   - No holding `std::sync::MutexGuard` across `.await` and no blocking `std::fs` inside `async fn`.
   - No `dbg!()` in production code.
   - Single `RUSTC_WRAPPER` policy (never stack multiple wrappers).
   - Binary desktop policy: `Cargo.lock` will be committed once `Cargo.toml` is introduced in Phase 2.
5. **Trunk-based Git & Conventional Commits:**
   - Work targets `main` via short-lived branches named `<type>/<short-kebab-description>`.
   - Commits and PR titles use the 11 allowed Conventional Commit types: `feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `ci`, `build`, `perf`, `style`, `revert` (see [docs/rules/workflow-and-git.md](../rules/workflow-and-git.md)).
6. **Honest verification:** Every change must satisfy [AGENTS.md](../../AGENTS.md) and report only actually executed, passing checks.

## Consequences

### Positive
- Clean separation between domain logic and future GUI/platform crates from the first commit of code.
- Tooling configs (`rustfmt.toml`, `clippy.toml`, `deny.toml`, CI workflows) are ready before workspace bootstrap.
- Clear guardrails for both human contributors and AI agents ([AGENTS.md](../../AGENTS.md)).

### Negative / Trade-offs
- Slightly longer pre-code setup phase (Phase 0 and Phase 1) before running the first desktop window.
- Strict lint floor requires explicit error handling and enum modeling upfront instead of quick prototyping shortcuts.

### Follow-Up Actions
- Complete Phase 0 hygiene checks (`./scripts/check-repo.sh`).
- Author initial product specs in `docs/specs/` and evaluate GUI candidates in [ADR-0002](0002-desktop-gui-framework-selection.md) during Phase 1.
