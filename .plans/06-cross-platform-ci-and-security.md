# Plan 06 — Cross-Platform CI, Security & Housekeeping (`v0.1.0`)

- **Branch:** `ci/cross-platform-and-security` (create from `main`)
- **Depends On:** Current `main` (Wave 1 complete)
- **Parallel With:** Plan `07` (`docs/adr-0004-and-plugin-specs`)
- **Target Release:** `v0.1.0`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/rules/workflow-and-git.md](../docs/rules/workflow-and-git.md)
  - [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md)
  - [docs/rules/definition-of-done.md](../docs/rules/definition-of-done.md)
  - [.github/workflows/ci.yml](../.github/workflows/ci.yml)
  - [.github/dependabot.yml](../.github/dependabot.yml)
  - [deny.toml](../deny.toml)

---

## Goal

Extend CI beyond Ubuntu Linux so **Windows** and **macOS** GPUI/platform builds are verified continuously on every PR and `main` push, add `cargo-audit` RustSec vulnerability scanning to CI, and triage/update stale GitHub Actions dependency PRs.

---

## Owned Files (Scope Boundary)

Modify **only**:
- [`.github/workflows/ci.yml`](../.github/workflows/ci.yml)
- Any minimal `#[cfg(target_os = "windows")]` / `#[cfg(target_os = "macos")]` compilation fixes in `crates/painit-platform/**` or `crates/painit-ui/**` ONLY if the new OS runners expose an actual build/clippy/test failure
- [`docs/roadmap.md`](../docs/roadmap.md) & [`CHANGELOG.md`](../CHANGELOG.md)

Do **NOT** add new product features or touch `docs/adr/0004*` / `docs/specs/0002*`.

---

## Step-by-Step Tasks

1. **Create branch:** `git checkout -b ci/cross-platform-and-security` from up-to-date `main`.
2. **Multi-OS CI matrix in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml):**
   - Keep `repo-hygiene` running fast on `ubuntu-latest`.
   - Split or parameterize `rust-checks` across `ubuntu-latest`, `windows-latest`, and `macos-latest` (`fail-fast: false` so all OS failures surface at once).
   - Install Linux GUI build dependencies (`if: runner.os == 'Linux'`) only on Ubuntu.
   - Run `cargo fmt --all -- --check` once on Linux, and run `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, and `cargo test --workspace --doc` on all three OSes.
   - Keep `EmbarkStudios/cargo-deny-action@v2` (`check`) active and add a **`rustsec/audit-check@v2`** (or `cargo audit`) security advisory check job/step.
3. **Verify & fix any Windows/macOS compile issues (if discovered in CI):**
   - Check `crates/painit-platform` (e.g., atomic rename/permissions tests that might be Unix-specific) and `crates/painit-ui` (GPUI DirectX/Metal builds).
   - Keep any OS-specific code cleanly isolated in `crates/painit-platform` (never scatter `#[cfg(target_os = ...)]` into `painit-core`).
4. **Dependabot housekeeping note:**
   - Note in the PR description whether open Dependabot PRs `#1` (`actions/checkout`) and `#2` (`amannn/action-semantic-pull-request`) can be closed/superseded or merged after this PR.
5. **Update [`CHANGELOG.md`](../CHANGELOG.md)** under `[Unreleased]`.

---

## Verification Commands (Run After Final Edit)

```bash
./scripts/check-repo.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

If `cargo-audit` is installed locally, run `cargo audit`; otherwise report it honestly as verified via CI. Push the branch and verify the opened PR passes all 3 OS jobs in GitHub Actions!
