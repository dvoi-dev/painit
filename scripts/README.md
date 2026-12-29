# Repository Scripts

This directory contains automation and repository hygiene scripts for `painit`.

## Available Scripts

- [`check-repo.sh`](check-repo.sh): Verifies repository structure, required governance and documentation files, shell syntax (`bash -n`), TOML syntax (`tomllib`), YAML syntax (`PyYAML` when available), relative internal Markdown links, LF line endings, and the script unit tests (`test_*.py`), so CI runs them.
- [`detect-docs-only.sh`](detect-docs-only.sh): Reads changed paths from stdin and prints `true` when every path is documentation (files under `docs/`, root `*.md` and `LICENSE*`, and issue or pull request templates), so CI can skip the Rust checks for documentation-only changes.
- [`install.sh`](install.sh): Builds a release binary and installs it with the desktop entry, AppStream metadata, icons, and license files into a prefix (`~/.local` by default); `--prefix`, `--binary`, `--skip-build`, and `--uninstall` cover prebuilt binaries, custom prefixes, and removal.
- [`third-party-licenses.sh`](third-party-licenses.sh): Regenerates `THIRD_PARTY_LICENSES.txt` from `Cargo.lock` with `cargo-about` ([`about.toml`](../about.toml), [`about.hbs`](../about.hbs)); `--check` fails when the committed file is out of date, which CI runs. Run it after every dependency change.
- [`release-next.py`](release-next.py): Creates the next `PATCH` or `MINOR` release from Conventional Commits on `origin/main` in an isolated bare mirror and disposable worktree, updates `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md`, pushes the release commit and annotated tag in one atomic push, and refuses breaking changes. `--status`, `--dry-run`, and `--version` support inspection and explicit overrides.
- [`quick-release.sh`](quick-release.sh): Manual wrapper for an explicit `--version vX.Y.Z`; forwards `--dry-run` and requires `--allow-major` before a `MAJOR` release.
- [`jcode_build_gate.py`](jcode_build_gate.py): Jcode `pre_tool` and `post_tool` hook that keeps agent builds batched and routed: it adds `--local="..."` to `justrust test` and `--remote` to `justrust check`, `build`, and `clippy`, refuses a compile or test run that would repeat the last green one (or a `cargo fmt` with nothing new to format), and fails open. Register it in `~/.jcode/config.toml` under `[hooks]` as `pre_tool = "python3 <repo>/scripts/jcode_build_gate.py pre"` and `post_tool = "python3 <repo>/scripts/jcode_build_gate.py post"`; `JCODE_BUILD_NOW=1` in a command skips the throttle. State lives in `$XDG_STATE_HOME/jcode-build-gate/`.
- [`test_install.py`](test_install.py): Tests that `install.sh` writes a desktop entry whose `Exec` line survives the desktop-entry string and Exec quoting layers for prefixes with spaces, quotes, backslashes, backticks, dollar signs, and percent signs, and that it installs the binary from wherever Cargo puts it.
- [`test_jcode_build_gate.py`](test_jcode_build_gate.py): Unit tests for command classification, routing rewrites, the repeat-run throttle, and the hook process contract.
- [`test_release_next.py`](test_release_next.py): Unit tests for version calculation, path classification, `Cargo.toml`/`Cargo.lock` rewriting, changelog generation, and publishing to a temporary local remote (`python3 -m unittest discover -s scripts -p 'test_*.py'`).

Run from the repository root:

```bash
./scripts/check-repo.sh
```

## Scripting Conventions

All shell scripts in `scripts/` must follow these standards:

- **Shebang and strict mode:** Start with `#!/usr/bin/env bash` and `set -euo pipefail`.
- **Syntax validation:** Every `scripts/*.sh` file must pass `bash -n`.
- **Line endings:** Use LF (`\n`) only, enforced via [`.editorconfig`](../.editorconfig) and [`.gitattributes`](../.gitattributes).
- **Permissions:** Executable scripts must have the executable bit set (`chmod +x`).
- **Portability and clarity:** Resolve paths relative to the script/repository root so scripts behave consistently regardless of the caller's working directory.
