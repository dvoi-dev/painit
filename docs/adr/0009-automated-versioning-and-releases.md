# ADR-0009: Automated Versioning and Releases

- **Status:** Accepted
- **Date:** 2026-12-20
- **Deciders:** `@dvoi-dev`
- **Amends:** [ADR-0006](0006-lean-governance.md)
- **Amended by:** [ADR-0010](0010-milestone-minor-versions.md) (when `MINOR` and `PATCH` are raised)
- **Related:** [workflow-and-git.md](../rules/workflow-and-git.md), [agent-workflow.md](../rules/agent-workflow.md)

## Context

The repository previously asked every PR that changed the shipped app to edit the workspace version by hand and later open a `chore/release-vX.Y.Z` PR. That made version numbers depend on discipline across many PRs, risked merge conflicts in `Cargo.toml` and `Cargo.lock`, and left the changelog and release tag out of step when a release was delayed.

The owner now runs a periodic local ambient agent that is allowed to publish routine `PATCH` and `MINOR` releases. The release workflow already verifies that a pushed `vX.Y.Z` tag matches `[workspace.package].version` and has a matching `## [X.Y.Z]` section in `CHANGELOG.md`, then builds and publishes the GitHub release. The versioning rules need to match that automated flow while keeping `MAJOR` releases and breaking changes under the owner's control.

## Decision Drivers

- Version numbers must follow Semantic Versioning from the actual commit history.
- Normal development must not create version conflicts or rely on manual bumps.
- The owner must approve every breaking change and `MAJOR` release.
- Releases must run from an isolated checkout so an ambient agent never changes the developer's active tree.
- Each rule has one canonical home in [workflow-and-git.md](../rules/workflow-and-git.md).

## Considered Options

1. **Keep manual per-PR version bumps and release PRs.**
2. **Use an external release service or GitHub Action to bump versions.**
3. **Use a stateless local release script driven by Conventional Commits.**

## Decision

Option 3:

- Normal development commits and PRs never edit `Cargo.toml` versions or version fields in `Cargo.lock`.
- Conventional Commit types are mandatory and accurate (`feat`, `fix`, `perf`, and so on), because `scripts/release-next.py` derives the next version from the commits since the latest `vX.Y.Z` tag: app-affecting commits bump `PATCH` by default, a `Release: minor` footer bumps `MINOR` for a major feature ([ADR-0010](0010-milestone-minor-versions.md)), and docs, CI, or test-only changes trigger no release.
- A commit with `!` or a `BREAKING CHANGE:` footer refuses the automated release. Breaking changes and `MAJOR` releases remain owner-only and need an explicit override with `--allow-major`.
- `scripts/release-next.py` runs from an isolated bare mirror (`~/.painit/releases/source.git`, configurable with `PAINIT_RELEASE_HOME`) and a disposable `git worktree`. It fetches `origin/main` and `v*` tags, waits for `ci.yml` on `origin/main` to be green, updates `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md`, commits `chore(release): vX.Y.Z` under the owner's git identity, pushes `main`, and pushes the annotated tag `vX.Y.Z`. The Release workflow then builds and publishes the GitHub release.
- `CHANGELOG.md` may carry optional manual `[Unreleased]` notes. The automated release folds them into the new section alongside Conventional Commit highlights grouped by features, fixes, and performance, then resets `[Unreleased]`.
- `scripts/quick-release.sh --version vX.Y.Z` is the manual override. It refuses `MAJOR` versions unless `--allow-major` is passed.
- The plugin contract keeps its independent `api_version` in `plugin.toml` and the WIT file; app versions do not bump it.

## Rationale

Conventional Commits already describe every change in the repository, so deriving `MINOR` and `PATCH` from them removes manual editing, keeps `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md` moving in one release commit, and lets the ambient agent run repeatedly without an event queue or timer state. Keeping the mirror and worktree isolated means a release never disturbs the developer's checkout, and refusing breaking changes makes the owner's approval gate explicit rather than relying on memory.

## Consequences

### Positive

- Normal PRs no longer touch version fields, so version conflicts disappear.
- `PATCH` and `MINOR` releases can run periodically and safely once `main` CI is green.
- The changelog, workspace version, lockfile, and tag are updated in one commit.
- `MAJOR` and breaking changes remain an explicit owner decision.

### Negative / Trade-offs

- A mislabeled commit changes the release type; commit types are now part of the release contract.
- Running the release tool requires `python3`, `git`, `gh` (or a GitHub API token), and access to the repository's `origin`.
- A baseline tag must exist before automatic bumping starts; the script refuses to release when the workspace version is ahead of the latest tag.

## Related Records

- [ADR-0006](0006-lean-governance.md) is amended so automated `PATCH` and `MINOR` releases do not contradict the owner-only release decision.
