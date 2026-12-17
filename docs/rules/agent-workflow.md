# Agent Workflow

How AI agents work in this repository.

## Before You Start

1. Read the documents listed in [AGENTS.md](../../AGENTS.md).
2. Run `git status --short` and read the files around your change, so that names and conventions match.
3. Work out which files the task needs and change only those.

## What You May Do Alone

- Create branches, commit, push any branch except `main`, and open PRs as drafts (see [Pull Requests](workflow-and-git.md#pull-requests)).
- Implement what the owner asked for. A request in chat is enough; no issue is required.
- Raise the MINOR or PATCH version as described in [workflow-and-git.md](workflow-and-git.md#versioning).
- Fix broken links, formatting, and lint findings in files you are already changing.
- Fix a bug you find outside your task, in its own PR.
- Merge your own PR under the [self-merge rules](workflow-and-git.md#merging).
- Declare a PR an [`MPR`](workflow-and-git.md#pull-requests) when its topics belong together.
- Add or update dependencies under the [dependency rules](#dependencies).
- Push the release tag after a release PR is merged.
- When a request can be read more than one way, pick the most likely reading, state it in the PR description, and go on.

## When to Ask First

- Before merging a PR that the [self-merge rules](workflow-and-git.md#merging) exclude.
- Before changing any rule in `AGENTS.md` or `docs/rules/`. Propose the change and wait for approval.
- Before making a [breaking change](workflow-and-git.md#versioning). The owner also decides its version.
- When an architecture decision has no accepted ADR.
- When requirements contradict each other.
- Before weakening a lint, a CI check, or [deny.toml](../../deny.toml).

If you find a bug outside your task, fix it in a separate PR, or report it with file and line if the fix is not clear. Never fix it silently inside an unrelated PR.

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
