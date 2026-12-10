#!/usr/bin/env bash
# Decide whether a change set touches documentation only.
#
# Reads changed paths from stdin, one per line, and prints `true` or `false`.
# An empty or unexpected list prints `false`, so the Rust checks still run.
#
# Documentation means:
#   - a file under docs/
#   - a *.md file in the repository root
#   - a LICENSE* file in the repository root
#   - an issue or pull request template under .github/
#
# Markdown under crates/ or tests/ can be a test fixture and is not
# documentation. No Rust code or test reads a file in this list with
# include_str!, include_bytes!, fs::read, fs::read_to_string, or File::open
# (checked 2026-12-10). Add such a path to RUST_READ_FILES if that changes.
set -euo pipefail

RUST_READ_FILES=()

is_docs_path() {
  local path="$1"
  local read_file

  # Only repository-relative paths without a `..` component are trusted.
  if [[ -z "$path" || "$path" == /* ]]; then
    return 1
  fi
  if [[ "/$path/" == */../* ]]; then
    return 1
  fi

  for read_file in "${RUST_READ_FILES[@]}"; do
    if [[ "$path" == "$read_file" ]]; then
      return 1
    fi
  done

  if [[ "$path" == docs/* ]]; then
    return 0
  fi
  if [[ "$path" != */* && "$path" == *.md ]]; then
    return 0
  fi
  if [[ "$path" != */* && "$path" == LICENSE* ]]; then
    return 0
  fi
  if [[ "$path" == .github/ISSUE_TEMPLATE/* ]]; then
    return 0
  fi
  if [[ "$path" == .github/PULL_REQUEST_TEMPLATE.md || "$path" == .github/pull_request_template.md ]]; then
    return 0
  fi

  return 1
}

docs_only=true
saw_path=false

while IFS= read -r path || [[ -n "$path" ]]; do
  path="${path%$'\r'}"
  [[ -z "$path" ]] && continue
  saw_path=true
  if ! is_docs_path "$path"; then
    docs_only=false
    break
  fi
done

# No paths at all is unclear, so run the checks.
if [[ "$saw_path" == false ]]; then
  docs_only=false
fi

printf '%s\n' "$docs_only"
