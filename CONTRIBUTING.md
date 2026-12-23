# Contributing to painit

1. Read [AGENTS.md](AGENTS.md). It links every rule document.
2. Commit and push straight to `main`, or open a PR when a review helps ([Workflow and Git](docs/rules/workflow-and-git.md)).
3. Use accurate [Conventional Commits](docs/rules/workflow-and-git.md#commits-and-pr-titles). Normal changes never edit `Cargo.toml` versions; periodic release runs derive the next version from the commits since the latest tag ([Versioning](docs/rules/workflow-and-git.md#versioning)).
4. Follow the [Engineering Standards](docs/rules/engineering-standards.md) and run the [checks](docs/rules/engineering-standards.md#checks).

Issues are optional. Architecture changes are recorded in an [ADR](docs/adr/README.md).

Contributions are licensed under the [MIT License](LICENSE).

Report security problems privately as described in [SECURITY.md](SECURITY.md), never in a public issue.
