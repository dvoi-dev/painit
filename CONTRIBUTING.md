# Contributing to painit

1. Read [AGENTS.md](AGENTS.md). It links every rule document.
2. Create a branch and keep the PR to one topic, or use the [direct-push rules](docs/rules/workflow-and-git.md#direct-pushes-to-main) ([Workflow and Git](docs/rules/workflow-and-git.md)).
3. Use accurate [Conventional Commits](docs/rules/workflow-and-git.md#commits-and-pr-titles). Normal changes never edit `Cargo.toml` versions; periodic release runs derive `PATCH` and `MINOR` versions from the commits since the latest tag ([ADR-0009](docs/adr/0009-automated-versioning-and-releases.md)).
4. Follow the [Engineering Standards](docs/rules/engineering-standards.md) and run the [required checks](docs/rules/engineering-standards.md#required-checks).
5. Go through the [Definition of Done](docs/rules/definition-of-done.md) and fill out the PR template.

Issues are optional. Architecture changes need an [ADR](docs/adr/README.md) first.

Contributions are licensed under the [Apache License 2.0](LICENSE).

Report security problems privately as described in [SECURITY.md](SECURITY.md), never in a public issue.
