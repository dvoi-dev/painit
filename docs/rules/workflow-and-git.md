# Workflow and Git

## Branches

- `main` is the only long-lived branch. Changes reach it through a PR or, under the [direct-push rules](#direct-pushes-to-main), by a direct push.
- Branch names follow `<type>/<short-kebab-description>`, for example `fix/window-dpi-scaling`.
- Keep branches short-lived and delete them after the merge.

## Commits and PR Titles

Commits and PR titles follow [Conventional Commits](https://www.conventionalcommits.org/):

```text
<type>(<optional-scope>): <imperative lowercase summary>
```

| Type | Use for |
| --- | --- |
| `feat` | New feature |
| `fix` | Bug fix |
| `perf` | Performance improvement |
| `refactor` | Restructuring without a behavior change |
| `docs` | Documentation, rules, or ADRs only |
| `test` | Tests only |
| `ci` | CI workflows |
| `build` | Build system, packaging, or dependencies |
| `style` | Formatting only |
| `chore` | Other maintenance |
| `revert` | Reverting an earlier change |

- Commit small and often, and push each working step. On a draft PR this costs no CI minutes.
- Commits carry no agent or tool names: no `Co-Authored-By` trailers for AI agents, no agent names in the message, and no agent as author. Commit under the owner's git identity.

Mark a breaking change with `!` before the colon and describe it in the PR. [pr-hygiene.yml](../../.github/workflows/pr-hygiene.yml) enforces the types on PR titles.

## Pull Requests

- **One topic per PR.** There is no line limit.
- **`MPR` (Multi PR):** Several topics may share one PR when they belong together. The agent or the owner decides; no separate approval is needed. Such a PR carries `[MPR]` at the start of its summary, for example `feat: [MPR] add export and redesign settings`, and its description lists every topic.
- Issues are optional. Link one if it exists.
- Fill out the [PR template](../../.github/PULL_REQUEST_TEMPLATE.md) and meet the [Definition of Done](definition-of-done.md).
- **Open every PR as a draft.** CI skips draft PRs to save billed minutes, so pushes to a draft cost nothing. Run the [required checks](engineering-standards.md#required-checks) locally while it is a draft. When the PR should be checked or merged, mark it ready for review. CI then runs, and again on every later push.
- All CI checks must pass, on a PR that is ready for review.
- PRs are squash-merged.

## Direct Pushes to `main`

An agent may commit and push straight to `main`, without a branch or PR, when all of these hold:

- The [required checks](engineering-standards.md#required-checks) pass locally after the final edit.
- The local `main` is up to date with `origin/main`, and only your own unpushed commits are rebased.
- The change is not one of those that need the owner's permission under [Merging](#merging).

CI runs on every push to `main`. If it turns red, the agent who pushed fixes it at once or reverts its own commit. Never force-push `main`. Use a PR instead when the change needs the owner, or when a review or a CI run before `main` is worth it.

## Merging

An agent may squash-merge its own PR without asking when all of these hold:

- Every CI check has passed on the final commit.
- The PR meets the [Definition of Done](definition-of-done.md).
- A bug fix keeps existing behavior intact apart from the bug, and the existing tests pass without weaker assertions.

Every other PR needs the owner's permission to merge. That always includes a PR that:

- makes a [breaking change](#versioning),
- changes `AGENTS.md` or anything in `docs/rules/`,
- adds or changes an ADR,
- is a release of a `MAJOR` version,
- weakens a lint, a CI check, or [deny.toml](../../deny.toml).

## Architecture Decisions

Decisions about crate boundaries, frameworks, storage formats, or public contracts need an accepted ADR before implementation. See [docs/adr/README.md](../adr/README.md).

## Changelog

[CHANGELOG.md](../../CHANGELOG.md) follows Keep a Changelog. Add a short entry under `[Unreleased]` in the same PR for anything a user or contributor notices. Purely internal changes need no entry.

## Versioning

Versions are `MAJOR.MINOR.PATCH`.

| Part | Raised when | Decided by |
| --- | --- | --- |
| `MAJOR` | The owner says so | Owner only |
| `MINOR` | The PR adds a feature; `PATCH` resets to `0` | Agent |
| `PATCH` | The PR fixes or improves existing behavior | Agent |

- The agent raises the version in every PR that changes the shipped app. PRs that only touch docs, CI, tests, or internal maintenance leave it alone.
- Each PR raises the version once. An `MPR` uses the highest part any of its topics needs.
- Ask the owner before making a breaking change, meaning anything that stops working after the update: old settings, commands, shortcuts, or plugins. The owner decides whether it goes in and which version part it raises.
- All crates share one version. Change `[workspace.package].version` and the `painit-*` entries under `[workspace.dependencies]` in [Cargo.toml](../../Cargo.toml) together, and commit the updated `Cargo.lock`.
- The plugin contract has its own `api_version` in `plugin.toml` and the [WIT file](../../crates/painit-plugin-host/wit/painit-plugin.wit). A breaking change to it needs an ADR and a new `api_version`. A `PATCH` version must never break a compatible plugin.

## Releases

An agent may release a `PATCH` or `MINOR` version on its own once CI on `main` is green. A `MAJOR` release needs the owner. Then:

1. Open a `chore/release-vX.Y.Z` PR that moves `[Unreleased]` in the changelog to `## [X.Y.Z] - YYYY-MM-DD`.
2. Run every check in [engineering-standards.md](engineering-standards.md#required-checks) plus `cargo audit`.
3. Merge the release PR under the [merging rules](#merging), then push the annotated tag `vX.Y.Z`.
