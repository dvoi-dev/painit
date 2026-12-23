# Workflow and Git

## Branches and Pushes

- `main` is the long-lived branch. Committing and pushing straight to `main` is the default; a branch named `<type>/<short-kebab-description>` and a PR are optional when a review helps.
- CI runs on every push to `main`. If it turns red, fix it at once or revert your own commit. Never force-push `main`.
- A PR is squash-merged by default, and merges when CI is green.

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

- Commit small and often. A commit or PR may hold several topics.
- Commits carry no agent or tool names: no `Co-Authored-By` trailers for AI agents, no agent names in the message, and no agent as author. Commit under the owner's git identity.
- Mark a breaking change with `!` before the colon and describe it in the commit or PR.

Commit types are not cosmetic: [scripts/release-next.py](../../scripts/release-next.py) builds the changelog from them and derives the next [version](#versioning) from the commits. Use the type that matches the change.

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
- The plugin contract has its own `api_version` in `plugin.toml` and the [WIT file](../../crates/painit-plugin-host/wit/painit-plugin.wit). A breaking change to it needs a new `api_version`. A `PATCH` version must never break a compatible plugin.

## Releases

Releases are stateless and driven by Conventional Commits. There are no release PRs and no manual per-PR version bumps. The owner's periodic local release run uses [scripts/release-next.py](../../scripts/release-next.py):

1. It fetches `origin/main` and `refs/tags/v*` into an isolated bare mirror at `~/.painit/releases/source.git` (`PAINIT_RELEASE_HOME` overrides the directory) and creates a disposable `git worktree`. It never modifies or pushes from the developer's active checkout.
2. It exits cleanly with a short status message (exit `0`) when there are no new commits since the latest `vX.Y.Z` tag, when every new commit is documentation, CI, or test-only, or when `ci.yml` on `origin/main` is still running or red. The CI check uses `gh` and falls back to the GitHub API.
3. It derives the next version from the commits since the latest tag under the [versioning rules](#versioning); any `!` or `BREAKING CHANGE:` refuses the release (exit non-zero).
4. It updates `Cargo.toml`, `Cargo.lock` (asserting only workspace package versions changed), and `CHANGELOG.md` in the disposable worktree. `CHANGELOG.md` follows Keep a Changelog; manual entries are optional.
5. It commits `chore(release): vX.Y.Z` under the owner's git identity, pushes the commit to `origin/main`, and creates and pushes the annotated tag `vX.Y.Z` with the message `painit X.Y.Z`.
6. The [Release workflow](../../.github/workflows/release.yml) checks the tag against the workspace version and changelog, builds the Linux archive and AppImage, and publishes the GitHub release.

`scripts/release-next.py` supports `--status` (reports whether a release is due) and `--dry-run` (prints the planned version, commit list, and changelog diff without pushing). For an explicit version, run `scripts/quick-release.sh --version vX.Y.Z` (add `--dry-run` to preview). `PATCH` and `MINOR` overrides run normally; a `MAJOR` version or breaking change requires `--allow-major` and the owner's approval. See [ADR-0009](../adr/0009-automated-versioning-and-releases.md).
