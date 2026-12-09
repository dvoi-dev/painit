# Workflow and Git Standards

This document defines how work is planned, branched, committed, reviewed, and merged in `painit`.

---

## 1. Trunk-Based Development on `main`

- `main` is the single long-lived trunk branch and must remain healthy and deployable at all times.
- **No direct commits to `main`:** All changes—code, configuration, governance, and documentation—MUST land via Pull Requests.
- **No history rewrites on `main`:** Force-pushing to `main` is strictly forbidden.
- **Short-lived branches:** Keep feature and docs branches short-lived and rebased or merged cleanly against `main` to minimize drift.

---

## 2. Branch Naming Convention

Every branch MUST follow:

```text
<type>/<short-kebab-description>
```

- `<type>` MUST be one of the 11 allowed Conventional Commit types listed below.
- `<short-kebab-description>` MUST use lowercase ASCII letters, digits, and hyphens (`a-z`, `0-9`, `-`).

**Examples:**
- `feat/audio-capture`
- `docs/adr-gui-stack`
- `chore/repo-setup`
- `fix/window-dpi-scaling`
- `ci/rust-cache-setup`

---

## 3. Conventional Commits

All commit messages and **all Pull Request titles** MUST follow [Conventional Commits](https://www.conventionalcommits.org/) syntax:

```text
<type>(<optional-scope>): <imperative lowercase summary>
```

For breaking changes, append `!` before the colon (`feat(core)!: ...`) and include a `BREAKING CHANGE:` footer when appropriate.

### Allowed Commit & PR Types (Canonical List)

This exact 11-type list is enforced on PR titles by [.github/workflows/pr-hygiene.yml](../../.github/workflows/pr-hygiene.yml):

| Type | When to Use |
| :--- | :--- |
| `feat` | A new user-facing or crate-level feature |
| `fix` | A bug fix |
| `docs` | Documentation, rules, ADRs, or specs only |
| `chore` | Repository maintenance, tooling setup, or routine housekeeping |
| `refactor` | Code restructuring with no external behavior change |
| `test` | Adding or updating tests without production code changes |
| `ci` | CI/CD workflow changes (`.github/workflows/*`) |
| `build` | Build system, `Cargo.toml`, packaging, or dependency updates |
| `perf` | Performance improvements |
| `style` | Formatting or whitespace changes with zero semantic change |
| `revert` | Reverting a previous commit or PR |

---

## 4. Issue-First, ADR-First & Spec-First Workflow

1. **Issue-First:** Open or link a GitHub Issue using the structured templates in `.github/ISSUE_TEMPLATE/` (`bug_report.yml`, `feature_request.yml`, `adr_proposal.yml`) before starting non-trivial work.
2. **ADR-First:** Any architectural or cross-cutting technical decision (workspace boundaries, GUI framework choice, storage engine, concurrency model) requires an ADR in [docs/adr/](../adr/README.md) written from [docs/adr/0000-template.md](../adr/0000-template.md). Implementation may NOT start until the ADR reaches `Accepted`.
   - In particular, **no GUI framework crate or `Cargo.toml`** may be added until [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) is `Accepted`.
3. **Spec-First:** Any new product capability requires a feature specification in [docs/specs/](../specs/README.md) written from [docs/specs/0000-template.md](../specs/0000-template.md) and approved before coding begins.

---

## 5. Pull Request Sizing, Review & Merge Rules

- **Focused & small PRs:** Aim for single-purpose PRs (ideally under ~400 changed lines excluding lockfiles or generated fixtures). Split unrelated refactors, governance updates, and features into separate PRs.
- **Complete PR template:** Fill out every applicable section of [.github/PULL_REQUEST_TEMPLATE.md](../../.github/PULL_REQUEST_TEMPLATE.md), including linked Issues/ADRs/Specs, verification evidence, and the Definition of Done checklist.
- **Code review & ownership:** Obtain approval from the required owners defined in [.github/CODEOWNERS](../../.github/CODEOWNERS).
- **CI gates:** All workflows in [.github/workflows/ci.yml](../../.github/workflows/ci.yml) and [.github/workflows/pr-hygiene.yml](../../.github/workflows/pr-hygiene.yml) must pass.
- **Squash-merge:** PRs are squash-merged into `main` so each PR becomes one clean Conventional Commit on trunk. Delete the source branch immediately after merge.

---

## 6. `CHANGELOG.md` Update Rules

[CHANGELOG.md](../../CHANGELOG.md) follows **Keep a Changelog 1.1.0** (`Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`, `Security`).

- **When an update IS required:** Add a concise bullet under `[Unreleased]` in the same PR for any user-visible feature, bugfix, breaking change, security fix, or significant governance/tooling change.
- **When an update may be omitted:** Purely internal `test`, `style`, or minor `chore` PRs that do not alter user behavior, contributor workflows, or repository governance (note `"N/A — internal maintenance"` in the PR description).
- **Formatting:** Write user-centric entries in past/present-clear English, referencing the PR or ADR ID where helpful.

---

## 7. Versioning and Release Policy

**painit** follows [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html) with the following binding rules:

1. **Lockstep Workspace Version:**
   - All core workspace crates share a single version via `[workspace.package].version` in the root [Cargo.toml](../../Cargo.toml) (`MAJOR.MINOR.PATCH`, optional `-rc.N` prerelease suffix). Independent version drift across core workspace crates is not allowed.
2. **Pre-`1.0.0` (`0.x.y`) Bump Rules:**
   - **`0.MINOR.0`:** New feature milestone, new approved `SPEC`, or breaking workspace/config change (`feat` milestone or `feat!:`).
   - **`0.MINOR.PATCH`:** Bugfixes, UX polish, performance improvements, and security/dependency fixes (`fix`, `perf`, `security`).
3. **Post-`1.0.0` (`1.x.y`) Strict SemVer Rules:**
   - **`MAJOR.0.0`:** Breaking change to vault metadata semantics, configuration schemas, or public contracts (`!:` / `BREAKING CHANGE:`).
   - **`MAJOR.MINOR.0`:** Backward-compatible new features (`feat`).
   - **`MAJOR.MINOR.PATCH`:** Backward-compatible bugfixes and security patches (`fix`).
4. **Decoupled Plugin API Version (`api_version`):**
   - The hybrid plugin host contract ([wit/painit-plugin.wit](../../crates/painit-plugin-host/wit/painit-plugin.wit) and `api_version` in `plugin.toml`) carries its own independent SemVer contract version (for example `0.1`, `0.2`, `1.0`).
   - Application patch releases (`0.1.0` -> `0.1.1`) MUST NOT break compatible plugins. Breaking changes to the WIT interface require an accepted ADR update and an explicit `api_version` bump.
5. **Wave 2 Release Targets:**
   - **`v0.1.0` (Daily-Driver Release):** Phase 3 MVP + multi-OS CI & `cargo-audit` + persistent index cache (`ADR-0004`) + daily-driver UX polish + Phase 4 desktop packaging.
   - **`v0.2.0` (Plugin SDK & Graph View):** `painit-plugin-sdk` + declarative 2D canvas primitives + first-party Graph View plugin (`SPEC-0002`).
   - **`v0.3.0` (Infinite Canvas):** First-party Infinite Canvas plugin (`SPEC-0003`).
6. **Mandatory Release Procedure (Never Skip):**
   - Open a dedicated release PR (`chore/release-vX.Y.Z`) that updates `[workspace.package].version` in [Cargo.toml](../../Cargo.toml), refreshes `Cargo.lock`, and promotes `[Unreleased]` in [CHANGELOG.md](../../CHANGELOG.md) to `## [X.Y.Z] - YYYY-MM-DD` (plus a fresh `## [Unreleased]` heading).
   - Verify all gates pass (`./scripts/check-repo.sh`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, `cargo test --workspace --doc`, `cargo deny check`, `cargo audit`, and multi-OS CI).
   - Only **after** the release PR lands on `main`, create and push an annotated tag (`git tag -a vX.Y.Z -m "Release vX.Y.Z" && git push origin vX.Y.Z`) to trigger automated release artifact builds and SHA-256 checksum generation.
