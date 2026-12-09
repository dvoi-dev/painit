# Repository Scripts

This directory contains automation and repository hygiene scripts for `painit`.

## Available Scripts

- [`check-repo.sh`](check-repo.sh): Verifies repository structure, required governance and documentation files, shell syntax (`bash -n`), TOML syntax (`tomllib`), YAML syntax (`PyYAML` when available), relative internal Markdown links, and LF line endings.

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
