## Summary

<!-- Briefly describe what this PR changes and why. -->

## Related Issue / ADR / Spec

<!-- Link the tracking issue, ADR, or feature spec (e.g., Closes #123, Refs ADR-0002). -->

- Issue:
- ADR / Spec:

## Type of Change

Select the primary [Conventional Commit](https://www.conventionalcommits.org/) type matching the PR title:

- [ ] `feat` — New feature or capability
- [ ] `fix` — Bug fix
- [ ] `docs` — Documentation only
- [ ] `chore` — Maintenance, dependencies, or repository housekeeping
- [ ] `refactor` — Code restructuring without behavior change
- [ ] `test` — Adding or updating tests
- [ ] `ci` — CI/CD workflow or automation changes
- [ ] `build` — Build system or packaging configuration
- [ ] `perf` — Performance improvement
- [ ] `style` — Formatting or style-only changes
- [ ] `revert` — Revert a previous commit

## Verification Evidence

<!-- List only checks you actually ran after your final edit and their observed results. -->

- `./scripts/check-repo.sh`: <!-- pass / fail / not run -->
- Rust checks (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, `cargo test --workspace --doc`): <!-- pass / fail / not run -->
- `cargo deny check`: <!-- pass / skipped locally (verified in CI) / N/A (docs-only) -->

## Definition of Done

Aligned with [Definition of Done](../docs/rules/definition-of-done.md), [Workflow and Git Rules](../docs/rules/workflow-and-git.md), and [Engineering Standards](../docs/rules/engineering-standards.md):

- [ ] PR title follows Conventional Commits (`<type>: <description>`) and branch uses `<type>/<short-kebab-description>`.
- [ ] Scope is focused and matches the linked issue, ADR, or spec (no unrelated edits).
- [ ] All verification checks above were run honestly after the final edit (no skipped/unverified claims).
- [ ] Relevant documentation and [CHANGELOG.md](../CHANGELOG.md) (`[Unreleased]`) are updated if applicable.
- [ ] All new files and docs are written in crisp English with valid relative links and LF line endings.
- [ ] (When Rust code is present) Zero production `.unwrap()`, `.expect()`, `panic!()`, `dbg!()`, or boolean fn parameters; `// SAFETY:` on any `unsafe`; `reason = "..."` on any `#[allow(...)]`.
