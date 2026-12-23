# ADR-0012: Open AI Workflow and Slimmer Rules

- **Status:** Accepted
- **Date:** 2026-12-24
- **Deciders:** `@dvoi-dev`
- **Amends:** [ADR-0001](0001-repository-structure-and-governance.md) decisions 4 and 6, [ADR-0006](0006-lean-governance.md)

## Context

The rule set had grown into several documents with approval gates (owner sign-off for merges, rule changes, ADRs, lint weakening), PR ceremony (drafts, one topic per PR, Definition of Done), and detailed process requirements (reporting format, screenshots, measurements). In daily use the owner drives the project through direct requests, and most of these steps added ceremony without catching defects. The machine gates (fmt, clippy, tests, deny, repository checks) already carry the quality floor.

## Decision Drivers

- Rules must earn their place by preventing a real problem.
- Agents should be able to move work forward without asking for routine permissions.
- The automated release and the repository checks must keep working.

## Considered Options

1. **Keep the rule set as it was.** Safe, but slows every change with approval and reporting overhead.
2. **Remove all rules.** Fast, but loses the protections against force-pushes, agent attribution, breaking changes, and dishonest checks.
3. **Keep a small hard core and leave the rest to the agent.**

## Decision

Option 3:

- The hard limits in [AGENTS.md](../../AGENTS.md) stay: no force-push or CI bypass, no agent or tool names in commits, breaking changes and MAJOR versions only by the owner, honest check results, no overwriting other work, English only.
- Committing and pushing straight to `main` is the default. Branches, PRs, draft PRs, the one-topic rule and `MPR` are gone.
- Agents may change rules, architecture, dependencies that pass `deny.toml`, and their own merges without asking first. Rule changes are named in the commit.
- The former `docs/rules/agent-workflow.md` and `docs/rules/definition-of-done.md` are removed. The remaining rules live in [workflow-and-git.md](../rules/workflow-and-git.md) and [engineering-standards.md](../rules/engineering-standards.md).
- ADRs are optional documentation for architecture decisions, not a gate before implementation. The crate-boundary rules in [architecture/overview.md](../architecture/overview.md) still apply.
- The `bool` parameter ban (ADR-0001 decision 4) is dropped from `clippy.toml`. The remaining Rust rules stay: no panics in production, `// SAFETY:` on `unsafe`, `reason` on `#[allow]`, no lock across `.await` or blocking in async/UI, `tracing` instead of `dbg!`/`println!`.
- Tests and the machine gates stay the quality anchor: `./scripts/check-repo.sh`, fmt, clippy, tests, doc tests, `cargo deny check`, and the CI-only checks.

## Consequences

- Fewer documents and approval gates; agents can complete routine work alone.
- The owner still decides breaking changes and MAJOR versions, and force-push remains forbidden.
- Reviews and PRs happen when they add value, not by default.
- Historical ADRs keep their text; where they reference removed files, the links point at the remaining documents.
