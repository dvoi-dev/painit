# Agent Workflow

How AI agents work in this repository.

## Before You Start

1. Read the documents listed in [AGENTS.md](../../AGENTS.md).
2. Run `git status --short` and read the files around your change, so that names and conventions match.
3. Work out which files the task needs and change only those.

## What You May Do Alone

- Create branches, commit, push any branch except `main`, and open PRs.
- Implement what the owner asked for. A request in chat is enough; no issue is required.
- Raise the MINOR or PATCH version as described in [workflow-and-git.md](workflow-and-git.md#versioning).
- Fix broken links, formatting, and lint findings in files you are already changing.

## When to Ask First

- Before merging a PR.
- Before changing any rule in `AGENTS.md` or `docs/rules/`. Propose the change and wait for approval.
- Before making a [breaking change](workflow-and-git.md#versioning). The owner also decides its version.
- When a second topic should go into the same PR. Only the owner can declare an `MPR`.
- When an architecture decision has no accepted ADR.
- When requirements conflict or are unclear.
- Before weakening a lint, a CI check, or [deny.toml](../../deny.toml).

If you find a bug outside your task, report it with file and line instead of fixing it silently.

## Dependencies

Add a crate, a `[patch.crates-io]` entry, or a `vendor/` shim only when the task really needs it. See [engineering-standards.md](engineering-standards.md#dependencies-and-security).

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
