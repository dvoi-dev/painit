# Documentation

| Area | Purpose |
| --- | --- |
| [user/](user/README.md) | User guide |
| [roadmap.md](roadmap.md) | Ordered list of work still to come, with sub-points |
| [plugin-sdk.md](plugin-sdk.md) | Plugin SDK: declarative and Wasm plugin authoring guide |
| [architecture/overview.md](architecture/overview.md) | Crates, responsibilities, and allowed dependencies |
| [performance/obsidian-vs-painit.md](performance/obsidian-vs-painit.md) | Obsidian vs painit performance comparison |
| [adr/](adr/README.md) | Architecture decisions |
| [rules/workflow-and-git.md](rules/workflow-and-git.md) | Commits, versioning, releases |
| [rules/engineering-standards.md](rules/engineering-standards.md) | Rust rules, tests, checks |

## Scoria reference checkout

A local, git-ignored checkout of the [Scoria](https://github.com/RAGTUX-COM/Scoria) source
lives in `.temp/Scoria/`. Use it as a reference for how Scoria implements a feature or file
format; it is not part of the painit repository. Recreate it with:

```bash
git clone --depth 1 https://github.com/RAGTUX-COM/Scoria .temp/Scoria
```
