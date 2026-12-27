#!/usr/bin/env bash
set -euo pipefail

# Writes THIRD_PARTY_LICENSES.txt from the locked dependency graph. With
# --check it only verifies that the committed file is current. Needs
# cargo-about.

cd "$(dirname "${BASH_SOURCE[0]}")/.."

output=THIRD_PARTY_LICENSES.txt
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

# cargo-about reads every platform's manifests, which a build does not download.
cargo fetch --locked --quiet
# --frozen keeps the result the same everywhere: no license data from the network.
cargo about generate --frozen --fail --workspace about.hbs -o "$tmp"
# Upstream license files mix line endings and trailing blanks.
sed -i 's/\r$//; s/\r/\n/g; s/[[:blank:]]*$//' "$tmp"

if [[ "${1:-}" == "--check" ]]; then
  if ! diff -u "$output" "$tmp" | head -n 40; then
    printf '%s is out of date; run scripts/third-party-licenses.sh\n' "$output" >&2
    exit 1
  fi
else
  install -m644 "$tmp" "$output"
  printf 'Wrote %s\n' "$output"
fi
