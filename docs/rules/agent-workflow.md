# Agent Operational Workflow (SOP)

This Standard Operating Procedure (SOP) governs all AI coding agents operating in the `painit` repository. It complements [AGENTS.md](../../AGENTS.md) with concrete step-by-step execution rules.

---

## 1. Pre-Flight Checklist

Before editing any file or running generators:

1. **Read the core governance docs:** Review [AGENTS.md](../../AGENTS.md), [docs/rules/engineering-standards.md](engineering-standards.md), [docs/rules/workflow-and-git.md](workflow-and-git.md), and [docs/rules/definition-of-done.md](definition-of-done.md).
2. **Verify current project phase & boundaries:** Check [docs/roadmap.md](../roadmap.md), [docs/architecture/overview.md](../architecture/overview.md), and the active [Cargo.toml](../../Cargo.toml) workspace layout.
   - Do not introduce GUI frameworks outside [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) (**GPUI**), plugin runtimes outside [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md) (**Hybrid Wasm + Declarative**), or `gpui`/`wasmtime` dependencies into `painit-core`.
3. **Confirm exact file scope:** Identify the exact list of files you are authorized to create or modify. Do not touch files outside your assignment.
4. **Inspect existing state:** Run read-only checks (`git status --short`, list target directories, read sibling files) so your terminology, paths, and conventions match existing repository files verbatim.

---

## 2. Scope Discipline

- **Strict ownership:** Modify only files required for the assigned task or explicitly delegated to you.
- **Git & PR autonomy (no unapproved merges):** You may autonomously create branches (`<type>/<short-kebab-description>`), commit changes, push non-`main` branches, and open Pull Requests. Never merge a Pull Request autonomously—merging is allowed **only** with explicit permission from the user or coordinator.
- **No speculative dependencies or unapproved shims:** Do not add crates, `[patch.crates-io]` overrides, or `vendor/` shims unless justified by a real build/spec requirement and documented with explicit removal criteria per [engineering-standards.md](engineering-standards.md).
- **Preserve unrelated documentation:** Keep existing comments, docstrings, and formatting unrelated to your change intact.
- **Canonical consistency:** Reuse the exact 11 Conventional Commit types (`feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `ci`, `build`, `perf`, `style`, `revert`), branch format (`<type>/<short-kebab-description>`), and engineering floor rules everywhere.

---

## 3. When to Proceed vs. Stop and Ask

### Proceed Autonomously
- Implementing unambiguous documentation, configuration, or code changes strictly within an `Accepted` ADR/Spec and assigned file scope.
- Fixing broken relative Markdown links, formatting, or lint violations inside files you own.
- Running read-only verification scripts (`./scripts/check-repo.sh`, `cargo fmt --check`, `cargo clippy`, `cargo test`, `tomllib` / YAML checks).
- Creating branches, committing changes, pushing non-`main` branches, and opening Pull Requests in accordance with [workflow-and-git.md](workflow-and-git.md) and [definition-of-done.md](definition-of-done.md).

### Stop and Ask / Escalate
- **Merging Pull Requests:** Never merge a Pull Request autonomously; always obtain explicit permission from the user or coordinator before merging.
- **Unresolved architectural decisions:** Any choice requiring an ADR (especially GUI framework selection in [ADR-0002](../adr/0002-desktop-gui-framework-selection.md), storage format, or IPC protocol) that is not yet `Accepted`.
- **Ambiguous requirements:** Conflicting instructions, unclear feature acceptance criteria, or missing specs in [docs/specs/](../specs/README.md).
- **Policy or security exceptions:** Requests to add banned dependencies/licenses to [deny.toml](../../deny.toml), weaken clippy lints in [clippy.toml](../../clippy.toml), introduce undocumented `unsafe`, or bypass CI checks.
- **Cross-scope edits:** Discovering a bug or inconsistency in a file owned by another agent or outside your authorized scope—report it with exact file/line details rather than silently editing someone else's file.

---

## 4. How to Draft ADRs and Feature Specs

### Drafting an ADR
1. Check [docs/adr/README.md](../adr/README.md) for the next sequential 4-digit number (`0003`, `0004`, ...).
2. Copy [docs/adr/0000-template.md](../adr/0000-template.md) into `docs/adr/<NNNN>-<kebab-title>.md`.
3. Set `Status: Proposed` unless the user explicitly directs recording an already-agreed `Accepted` decision.
4. Present objective decision drivers, at least two realistic options with explicit pros/cons, and consequences. Never fabricate benchmark numbers or unverified crate capabilities.
5. Add the new ADR to the index table in [docs/adr/README.md](../adr/README.md).

### Drafting a Feature Spec
1. Check [docs/specs/README.md](../specs/README.md) for the next sequential 4-digit ID.
2. Copy [docs/specs/0000-template.md](../specs/0000-template.md) into `docs/specs/<NNNN>-<kebab-title>.md`.
3. Link any prerequisite ADRs, define clear non-goals, specify crate boundaries (`painit-core` vs. `painit-platform` vs. `painit-ui`), and list testable acceptance criteria tied to [definition-of-done.md](definition-of-done.md).
4. Update the index in [docs/specs/README.md](../specs/README.md).

---

## 5. Multi-Agent Collision Prevention

When multiple agents operate in the same workspace:

1. **Disjoint file ownership:** Each agent must own a strictly non-overlapping set of files. Never edit a file owned by another agent concurrently.
2. **Coordinate shared contracts first:** Agree on canonical file paths, commit types, lint settings, and link targets before writing files that cross-reference each other.
3. **Never revert or overwrite peer work:** If you detect unexpected changes in files you do not own, stop and inspect rather than overwriting or running destructive `git checkout`/`git reset` commands.
4. **Independent verification:** Have a separate verification agent (or fresh check pass) validate cross-file links, syntax, and consistency after all authors finish.

---

## 6. Verification Reporting Format

Every completion report MUST follow this exact factual structure:

```markdown
### Files Created / Modified
- `path/to/file` — brief description of change

### Verification Results
- `<exact command>` -> `PASS` (exit 0; observed summary)
- `<exact command>` -> `SKIPPED` (reason: e.g., `cargo-deny` is not installed locally; verified via CI)
- `<exact command>` -> `FAIL` (exit code and exact error output)
```

**Reporting rules:**
- Include only commands actually executed **after** your final edit.
- Quote observed exit codes, counts, and warnings verbatim—never invent or extrapolate results.
- Flag any missing dependency (for example, `PyYAML` not installed locally) honestly as a gap or partial check.
