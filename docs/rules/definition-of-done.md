# Definition of Done (DoD)

A Pull Request is **Done** only when it satisfies the Universal Baseline and every item in the checklist for its category.

---

## 1. Universal Baseline (All PRs)

- [ ] **Scope verified:** Changes strictly address the linked issue, ADR, or spec with no unrelated edits.
- [ ] **English & formatting:** All text, comments, and identifiers are in clear English; files follow [.editorconfig](../../.editorconfig) and [.gitattributes](../../.gitattributes) (LF line endings, trailing newline, no trailing whitespace).
- [ ] **Repo hygiene green:** `./scripts/check-repo.sh` passes with exit code `0`.
- [ ] **PR hygiene & metadata:** Branch name follows `<type>/<short-kebab-description>`, PR title uses a valid Conventional Commit type, and [.github/PULL_REQUEST_TEMPLATE.md](../../.github/PULL_REQUEST_TEMPLATE.md) is completely filled out.
- [ ] **Docs & changelog synced:** Affected documentation and [CHANGELOG.md](../../CHANGELOG.md) `[Unreleased]` entries are updated in the same PR (or explicitly marked N/A for minor internal changes).
- [ ] **Honest verification recorded:** Exact commands run and observed results are documented in the PR description.

---

## 2. Governance & Documentation PRs

- [ ] **Relative links valid:** Every internal Markdown link resolves to an existing file or directory from the file's location.
- [ ] **Cross-file consistency:** Commit types, branch rules, lint rules, and phase status match [AGENTS.md](../../AGENTS.md), [docs/rules/engineering-standards.md](engineering-standards.md), [docs/rules/workflow-and-git.md](workflow-and-git.md), [clippy.toml](../../clippy.toml), [rustfmt.toml](../../rustfmt.toml), [deny.toml](../../deny.toml), and `.github/workflows/*`.
- [ ] **Indexes updated:** [docs/README.md](../README.md), [docs/adr/README.md](../adr/README.md), or [docs/specs/README.md](../specs/README.md) reflects any newly added or status-changed documents.
- [ ] **Architecture & shim discipline respected:** Accepted ADR decisions ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md), [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)) and crate boundaries are honored, and any temporary `vendor/` compatibility shim documents its exact removal trigger.
- [ ] **Config syntax checked:** Any touched `.toml` or `.yml`/`.yaml` file is validated cleanly (and `rustfmt.toml` passes `rustfmt --config-path rustfmt.toml --check`).

---

## 3. Feature PRs (Phase 2+)

- [ ] **ADR & Spec linked:** Governing `Accepted` ADR(s) and approved Spec in [docs/specs/](../specs/README.md) are linked and all acceptance criteria are met.
- [ ] **Crate boundaries intact:** `painit-core` remains strictly UI-free, OS-GUI-free, and `wasmtime`-free per [docs/architecture/overview.md](../architecture/overview.md), and `painit-plugin-host` has zero `gpui` dependencies.
- [ ] **Rust engineering floor satisfied:**
  - Zero production `.unwrap()`, `.expect()`, `panic!`, or `dbg!()`.
  - Zero boolean function parameters (`max-fn-params-bools = 0`).
  - Every `unsafe` block has a `// SAFETY:` comment and `miri` check where applicable.
  - Every `#[allow(...)]` has `reason = "..."`.
  - No silent lossy `as` casts; no `std::sync::MutexGuard` held across `.await`; no blocking `std::fs` in `async fn`.
- [ ] **Automated checks green:**
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  - `cargo test --workspace --all-targets`
  - `cargo test --workspace --doc`
  - `cargo deny check`
- [ ] **Tests added:** Unit and integration tests cover new happy paths, boundary conditions, and error variants.
- [ ] **Docs & changelog updated:** User-facing docs, architecture docs (if boundaries changed), and [CHANGELOG.md](../../CHANGELOG.md) are updated.

---

## 4. Bugfix PRs (Phase 2+)

- [ ] **Root cause documented:** The PR explains *why* the bug occurred and *how* the fix prevents recurrence.
- [ ] **Regression test added:** A test exists that fails without the fix and passes with the fix.
- [ ] **Engineering floor & CI green:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, and `cargo test --workspace --doc` all pass without weakened assertions or unjustified `#[allow(...)]`.
- [ ] **Changelog updated:** Added under `Fixed` in [CHANGELOG.md](../../CHANGELOG.md) when user-visible.

---

## 5. ADR & Refactor PRs

### ADR PRs
- [ ] **Template followed:** Follows [docs/adr/0000-template.md](../adr/0000-template.md) with clear Context, Decision Drivers, Considered Options, Decision Outcome (or explicit `Proposed` status), and Consequences.
- [ ] **No premature lock-in:** Pending ADRs evaluate alternatives objectively without committing code or dependencies prematurely.
- [ ] **Index updated:** Registered in [docs/adr/README.md](../adr/README.md) with matching status and date.

### Refactor PRs
- [ ] **Behavior preserved:** External behavior is unchanged unless paired with an approved Spec/ADR.
- [ ] **Existing tests unmodified in intent:** All existing tests pass without relaxing assertions; new unit tests added for extracted modules if needed.
- [ ] **Cleanliness:** Dead code removed, comments/docstrings updated to reflect new symbol names, and full Rust CI suite passes.

---

## 6. Honest Verification Rule

**Never report a check as passing unless you executed it after your final edit and directly observed a clean exit.**

- State the **exact command**, **scope**, and **observed result** (including warnings or counts).
- If a check was skipped (for example, local `cargo deny check` skipped because `cargo-deny` is not installed locally, or YAML parsing skipped because `PyYAML` is absent), label it explicitly as **`SKIPPED`** with the exact reason.
- Never extrapolate, infer, or round unprinted results as observed tool output.
