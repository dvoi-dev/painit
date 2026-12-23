# Agent Workflow

How AI agents work in this repository.

## Before You Start

1. Read the documents listed in [AGENTS.md](../../AGENTS.md).
2. Run `git status --short` and read the files around your change, so that names and conventions match.
3. Work out which files the task needs and change only those.

## What You May Do Alone

- Commit and push, either straight to `main` under the [direct-push rules](workflow-and-git.md#direct-pushes-to-main) or on a branch with a draft PR (see [Pull Requests](workflow-and-git.md#pull-requests)).
- Implement what the owner asked for. A request in chat is enough; no issue is required.
- Never edit `Cargo.toml` versions in normal work. Use accurate [Conventional Commit](workflow-and-git.md#commits-and-pr-titles) types; the periodic release run derives the next version from the commits.
- Fix whatever you notice is broken or out of date, inside or outside your task: bugs, failing or missing tests, docs, broken links, and lint findings. Fix it right away instead of reporting it, in its own commit or PR. The hard limits in [AGENTS.md](../../AGENTS.md) still apply.
- Merge your own PR under the [self-merge rules](workflow-and-git.md#merging).
- Mark a major new feature with a `Release: minor` footer ([Versioning](workflow-and-git.md#versioning)).
- Declare a PR an [`MPR`](workflow-and-git.md#pull-requests) when its topics belong together.
- Add or update dependencies under the [dependency rules](#dependencies).
- Periodic release runs may publish `PATCH` and `MINOR` releases, including the push and tag, through `scripts/release-next.py` once `ci.yml` on `main` is green ([Releases](workflow-and-git.md#releases)).
- When a request can be read more than one way, pick the most likely reading, state it in the PR description, and go on.

## When to Ask First

- Before merging a PR that the [self-merge rules](workflow-and-git.md#merging) exclude.
- Before changing any rule in `AGENTS.md` or `docs/rules/`. Propose the change and wait for approval.
- Before making a [breaking change](workflow-and-git.md#versioning) or a `MAJOR` release. The owner also decides its version; automated releases refuse breaking commits.
- When an architecture decision has no accepted ADR.
- When requirements contradict each other.
- Before weakening a lint, a CI check, or [deny.toml](../../deny.toml).

Only when the right fix for something outside your task is not clear, report it with file and line instead. Never hide such a fix inside an unrelated commit.

## Proving a Change

- A behavior change counts as done only when a test or a real run of the app exercises that behavior. A passing build proves nothing on its own.
- Claim a speedup only with measurements before and after the change, and put the command and the numbers in the PR or commit.
- For a visible UI change, take screenshots of the running app before and after, look at them yourself, and attach them to the PR. If no display is available, say so in the PR and name what you checked instead.

## Dependencies

- Patch and minor updates, and new crates whose licenses and sources [deny.toml](../../deny.toml) already allows, need no approval. `cargo deny check` must pass.
- Add a crate, a `[patch.crates-io]` entry, or a `vendor/` shim only when the task really needs it.
- Ask before a major update that is a breaking change for users, and before loosening `deny.toml`.

See [engineering-standards.md](engineering-standards.md#dependencies-and-security).

## Several Agents at Once

- Each agent owns its own files; no two agents edit the same file at the same time.
- Agree on shared names, paths, and interfaces before starting.
- Never overwrite, revert, or reset changes you did not make. Stop and look first.
- Have one fresh pass check the combined result.

## Reporting

At the end, list the changed files and every check with its real result:

```markdown
### Changed files
- `path/to/file`: what changed

### Checks
- `<exact command>`: PASS
- `<exact command>`: SKIPPED (reason)
- `<exact command>`: FAIL (exact error)
```

Only list commands you ran after your final edit, and never guess a result.
