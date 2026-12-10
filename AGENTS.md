# AGENTS.md — painit Master Agent & Contributor Guide

**Project:** `painit` (`dvoi-dev/dvoix`) — a local-first, plugin-based, pure-Rust Markdown note-taking Desktop Application (Linux Wayland/X11 primary focus, cross-platform Windows & macOS).

**Current Phase:** **Phase 3 — Desktop MVP (In Progress)**.

**Language Standard:** All repository documentation, code comments, commit messages, issues, and PRs MUST be written in clear English.

> [!IMPORTANT]
> **Architecture Decisions Locked:** [SPEC-0001](docs/specs/0001-core-note-app-and-plugin-platform.md) is **Approved**, [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md) (**GPUI**) is **Accepted**, [ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md) (**Hybrid: `wasmtime` + WIT & declarative manifests**) is **Accepted**, and [ADR-0005](docs/adr/0005-rich-content-rendering-dependencies.md) (**rich content in `painit-rich`**) is **Accepted**. The Phase 2 workspace bootstrap (`Cargo.toml` + the crates in [docs/architecture/overview.md](docs/architecture/overview.md)) is complete, and Phase 3 implementation is in progress. Do NOT introduce alternative GUI, plugin, or rich-content rendering frameworks without an accepted superseding ADR.

---

## 1. Required Reading Order

Read these documents in order before making changes:

1. **This file (`AGENTS.md`)** — project boundaries, engineering floor, and hard prohibitions.
2. **[README.md](README.md)** & **[docs/roadmap.md](docs/roadmap.md)** — project overview and delivery phases.
3. **[docs/rules/agent-workflow.md](docs/rules/agent-workflow.md)** (AI agents) or **[CONTRIBUTING.md](CONTRIBUTING.md)** (human contributors) — operational SOP.
4. **[docs/rules/engineering-standards.md](docs/rules/engineering-standards.md)** — Rust engineering floor, crate boundaries, lints, and build hygiene.
5. **[docs/rules/workflow-and-git.md](docs/rules/workflow-and-git.md)** & **[docs/rules/definition-of-done.md](docs/rules/definition-of-done.md)** — git conventions, PR rules, and DoD checklists.
6. **[docs/architecture/overview.md](docs/architecture/overview.md)**, **[docs/adr/README.md](docs/adr/README.md)**, and **[docs/specs/README.md](docs/specs/README.md)** — architecture blueprint, ADRs, and specs.

---

## 2. Repository Layout Map

| Path | Purpose | Key Files |
| :--- | :--- | :--- |
| `/` | Root governance, metadata, and toolchain configs | [README.md](README.md), [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md), [rustfmt.toml](rustfmt.toml), [clippy.toml](clippy.toml), [deny.toml](deny.toml), [.editorconfig](.editorconfig), [.gitattributes](.gitattributes), [.gitignore](.gitignore) |
| `docs/rules/` | Binding engineering, git, DoD, and agent rules | [engineering-standards.md](docs/rules/engineering-standards.md), [workflow-and-git.md](docs/rules/workflow-and-git.md), [definition-of-done.md](docs/rules/definition-of-done.md), [agent-workflow.md](docs/rules/agent-workflow.md) |
| `docs/user/` | End-user guide to vaults, editing, Markdown, search, graph, canvas, Bases, PDF, and keys | [docs/user/README.md](docs/user/README.md) |
| `docs/` | Roadmap, architecture, ADRs, and specs | [docs/README.md](docs/README.md), [docs/roadmap.md](docs/roadmap.md), [docs/architecture/overview.md](docs/architecture/overview.md), [docs/adr/README.md](docs/adr/README.md), [docs/specs/README.md](docs/specs/README.md) |
| `crates/` | Rust workspace crates | [crates/README.md](crates/README.md) |
| `vendor/` | Legacy compatibility shims for upstream crate breakages (currently unused) | [vendor/xattr/README.md](vendor/xattr/README.md) |
| `assets/` | Application icons, fonts, and static resources | [assets/README.md](assets/README.md) |
| `tests/` | Workspace integration and E2E tests (Phase 3+) | [tests/README.md](tests/README.md) |
| `scripts/` | Repository hygiene and developer automation | [scripts/README.md](scripts/README.md), [scripts/check-repo.sh](scripts/check-repo.sh) |
| `.plans/` | Tracked Wave 2 agent handoff execution plans | [.plans/README.md](.plans/README.md) |
| `.github/` | Ownership, templates, Dependabot, and CI workflows | [CODEOWNERS](.github/CODEOWNERS), [PULL_REQUEST_TEMPLATE.md](.github/PULL_REQUEST_TEMPLATE.md), [dependabot.yml](.github/dependabot.yml), [ci.yml](.github/workflows/ci.yml), [pr-hygiene.yml](.github/workflows/pr-hygiene.yml) |

---

## 3. Non-Negotiable Rust Engineering Floor

All Rust code in `painit` must adhere to the following baseline (enforced via [clippy.toml](clippy.toml), [rustfmt.toml](rustfmt.toml), [deny.toml](deny.toml), and the `[workspace.lints]` policy in [docs/rules/engineering-standards.md](docs/rules/engineering-standards.md)):

1. **Zero production panics:** Never use `.unwrap()`, `.expect()`, or `panic!` in production code. Propagate errors with `?` and `thiserror` (libraries) or `anyhow`/typed app errors (binary boundary). Tests are exempted via `clippy.toml` (`allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-print-in-tests = true`).
2. **Zero boolean function parameters:** `max-fn-params-bools = 0` (`fn_params_excessive_bools = "deny"`). Use explicit, self-documenting enums instead of `bool` flags.
3. **Documented `unsafe` only:** Every `unsafe` block MUST carry a `// SAFETY: ...` comment explaining why invariants hold (`undocumented_unsafe_blocks = "deny"`).
4. **Reasoned `#[allow(...)]` only:** Every `#[allow(...)]` attribute MUST include `reason = "..."` (`allow_attributes_without_reason = "deny"`).
5. **No silent lossy `as` casts:** Enforce `cast_possible_truncation`, `cast_sign_loss`, and `cast_lossless`. Use `TryFrom`/`TryInto`, `From`/`Into`, or checked/saturating arithmetic.
6. **Async & lock hygiene:** Never hold a `std::sync::MutexGuard` across an `.await` point (`await_holding_lock = "deny"`), and never call blocking `std::fs` inside `async fn`.
7. **No `dbg!()` in production:** `dbg_macro = "deny"`. Use structured diagnostics instead of ad-hoc debug macros.
8. **Single `RUSTC_WRAPPER` & `./target` hygiene:** Never stack build wrappers (e.g., `kache`, `sccache`, `cargo-steward`); configure at most one wrapper and keep `./target` bounded.
9. **Honest verification:** Never claim a check passed if it was skipped, mocked, degraded, or not run.

---

## 4. Git, Branch, Commit & PR Rules

Full details live in [docs/rules/workflow-and-git.md](docs/rules/workflow-and-git.md). Summary:

- **Trunk-based workflow:** `main` is the single protected trunk branch. Never push directly to `main`; all changes enter through Pull Requests.
- **Branch naming:** `<type>/<short-kebab-description>` (e.g., `feat/audio-capture`, `docs/adr-gui-stack`, `chore/repo-setup`).
- **Conventional Commits (exact 11 allowed types):** `feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `ci`, `build`, `perf`, `style`, `revert`.
- **PR titles & merges:** PR titles must match Conventional Commits (enforced by [.github/workflows/pr-hygiene.yml](.github/workflows/pr-hygiene.yml)) and are squash-merged into `main`.
- **Agent Git autonomy:** Automated agents are allowed to create branches, commit changes, push non-`main` branches, and open Pull Requests autonomously. Merging Pull Requests autonomously is **forbidden** and requires explicit permission from the human user/coordinator.
- **Versioning & releases:** Lockstep workspace SemVer (`[workspace.package].version`) with an independent plugin `api_version` contract; releases require a dedicated `chore/release-vX.Y.Z` PR and post-merge annotated tag per [docs/rules/workflow-and-git.md](docs/rules/workflow-and-git.md) §7.

---

## 5. ADR-First, Spec-First & Documentation Sync Rules

- **ADR-First:** Architectural decisions (workspace layout, GUI framework, persistence, IPC/concurrency model) must be proposed and `Accepted` in [docs/adr/](docs/adr/README.md) before implementation begins. See [docs/adr/0001-repository-structure-and-governance.md](docs/adr/0001-repository-structure-and-governance.md) and [docs/adr/0002-desktop-gui-framework-selection.md](docs/adr/0002-desktop-gui-framework-selection.md).
- **Spec-First:** User-facing features require an approved specification in [docs/specs/](docs/specs/README.md) based on [docs/specs/0000-template.md](docs/specs/0000-template.md) before code is written.
- **Documentation Sync:** Any change to architecture, governance, public behavior, or tooling MUST update the affected docs (`docs/architecture/overview.md`, `docs/roadmap.md`, `docs/rules/*`, and [CHANGELOG.md](CHANGELOG.md)) in the same PR.

---

## 6. Verification & Honesty Rule

Before finishing any task or opening a PR:

1. Run repository hygiene verification:
   ```bash
   ./scripts/check-repo.sh
   ```
2. Validate config syntax when touching `.toml` or `.yml` files, and validate [rustfmt.toml](rustfmt.toml) when modified (`printf 'fn main() {}\n' | rustfmt --config-path rustfmt.toml --check`).
3. Run the full Rust CI suite after every Rust change (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, `cargo test --workspace --doc`, and `cargo deny check`).
4. Report **only** commands you actually executed and observed after your final edit. Clearly mark any skipped or blocked check (such as local `cargo deny check` when `cargo-deny` is not installed locally and covered by CI).

---

## 7. Explicit Forbidden Actions

- **Do NOT** introduce alternative GUI or plugin runtimes outside the accepted [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md) (**GPUI**) and [ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md) (**Hybrid Wasm + Declarative**) decisions without a new accepted ADR.
- **Do NOT** leak `gpui`, OS-GUI, or `wasmtime` dependencies into `crates/painit-core`.
- **Do NOT** commit or push directly to `main`, force-push shared history, or bypass CI/review gates.
- **Do NOT** merge Pull Requests autonomously as an automated agent; merging is allowed **only** with explicit permission from the human user/coordinator (creating branches, committing, pushing non-`main` branches, and opening PRs autonomously are permitted).
- **Do NOT** introduce `.unwrap()`, `.expect()`, `panic!`, `dbg!()`, boolean parameters, undocumented `unsafe`, unreasoned `#[allow(...)]`, or stacked `RUSTC_WRAPPER`s.
- **Do NOT** modify files outside your assigned task scope or fabricate verification results.
