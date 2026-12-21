# Documentation

| Area | Purpose |
| --- | --- |
| [user/](user/README.md) | User guide |
| [roadmap.md](roadmap.md) | Plain list of features still to come |
| [architecture/overview.md](architecture/overview.md) | Crates, responsibilities, and allowed dependencies |
| [adr/](adr/README.md) | Architecture decisions |
| [rules/workflow-and-git.md](rules/workflow-and-git.md) | Branches, commits, PRs, versioning, releases |
| [rules/engineering-standards.md](rules/engineering-standards.md) | Rust rules, tests, required checks |
| [rules/definition-of-done.md](rules/definition-of-done.md) | Checklist for PRs |
| [rules/agent-workflow.md](rules/agent-workflow.md) | How AI agents work here |

Each fact or rule has one home; other documents link to it.

## Scoria reference checkout

A local, git-ignored checkout of the [Scoria](https://github.com/RAGTUX-COM/Scoria) source
lives in `.temp/Scoria/`. Use it as a reference for how Scoria implements a feature or file
format; it is not part of the painit repository. Recreate it with:

```bash
git clone --depth 1 https://github.com/RAGTUX-COM/Scoria .temp/Scoria
```
