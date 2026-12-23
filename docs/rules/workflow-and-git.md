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

Commit types are not cosmetic: [scripts/release-next.py](../../scripts/release-next.py) builds the changelog from them and derives the next [version](#versioning) from the commits. Use the type that matches the change.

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

[CHANGELOG.md](../../CHANGELOG.md) follows Keep a Changelog. Manual entries under `[Unreleased]` are optional for anything a user or contributor notices. The automated release folds them into the next `## [X.Y.Z]` section alongside Conventional Commit highlights grouped by features, fixes, and performance, then resets `[Unreleased]`. Purely internal changes need no manual entry.

## Versioning

Versions are `MAJOR.MINOR.PATCH`.

| Part | Raised when | Decided by |
| --- | --- | --- |
| `MAJOR` | The owner says so, including any breaking change | Owner only |
| `MINOR` | A major new feature lands, such as a whole new area of the app; `PATCH` resets to `0` | Owner or agent, through a `Release: minor` footer |
| `PATCH` | Any other app-affecting commit lands: fixes, small features, and small changes | Automated release |

- Normal development commits and PRs must **never** edit `Cargo.toml` versions or workspace package versions in `Cargo.lock`. Only the release commit changes them.
- For a major feature, put `Release: minor` on its own line at the end of the commit message, and keep it in the squash-merge message. The owner or the agent decides; no separate approval is needed. When in doubt, leave it out. Without the footer a `feat` raises `PATCH`.
- From `1.0.0` on, any `feat` commit raises `MINOR`, as Semantic Versioning requires. See [ADR-0010](../adr/0010-milestone-minor-versions.md).
- Accurate [Conventional Commit](#commits-and-pr-titles) types are mandatory because the periodic release run reads the commits since the latest `vX.Y.Z` tag.
- Ask the owner before making a breaking change, meaning anything that stops working after the update: old settings, commands, shortcuts, or plugins. The owner decides whether it goes in and which version part it raises. A commit with `!` or a `BREAKING CHANGE:` footer refuses automated releases.
- All crates share one version. The release tooling updates `[workspace.package].version` and the `painit-*` entries under `[workspace.dependencies]` in [Cargo.toml](../../Cargo.toml) together with `Cargo.lock`.
- The plugin contract has its own `api_version` in `plugin.toml` and the [WIT file](../../crates/painit-plugin-host/wit/painit-plugin.wit). A breaking change to it needs an ADR and a new `api_version`. A `PATCH` version must never break a compatible plugin.

## Releases

Releases are stateless and driven by Conventional Commits. There are no release PRs and no manual per-PR version bumps. The owner's periodic local release run uses [scripts/release-next.py](../../scripts/release-next.py):

1. The script fetches `origin/main` and `refs/tags/v*` into an isolated bare mirror at `~/.painit/releases/source.git` (`PAINIT_RELEASE_HOME` overrides the directory) and creates a disposable `git worktree`. It never modifies or pushes from the developer's active checkout.
2. It exits cleanly with a short status message (exit `0`) when there are no new commits since the latest `vX.Y.Z` tag, when every new commit is documentation, CI, or test-only, or when `ci.yml` on `origin/main` is still running or red. The CI check uses `gh` and falls back to the GitHub API.
3. It derives the next version from the commits since the latest tag under the [versioning rules](#versioning); any `!` or `BREAKING CHANGE:` refuses the release (exit non-zero).
4. It updates `Cargo.toml`, `Cargo.lock` (asserting only workspace package versions changed), and `CHANGELOG.md` in the disposable worktree.
5. It commits `chore(release): vX.Y.Z` under the owner's git identity, pushes the commit to `origin/main`, and creates and pushes the annotated tag `vX.Y.Z` with the message `painit X.Y.Z`.
6. The [Release workflow](../../.github/workflows/release.yml) checks the tag against the workspace version and changelog, builds the Linux archive and AppImage, and publishes the GitHub release.

`scripts/release-next.py` supports `--status` (reports whether a release is due) and `--dry-run` (prints the planned version, commit list, and changelog diff without pushing). For an explicit version, run `scripts/quick-release.sh --version vX.Y.Z` (add `--dry-run` to preview). `PATCH` and `MINOR` overrides run normally; a `MAJOR` version or breaking change requires `--allow-major` and the owner's approval. See [ADR-0009](../adr/0009-automated-versioning-and-releases.md).
