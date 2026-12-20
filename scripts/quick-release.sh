#!/usr/bin/env bash
# Manually release an explicit version with scripts/release-next.py.
#
# Examples:
#   scripts/quick-release.sh --version v0.13.0 --dry-run
#   scripts/quick-release.sh --version v0.13.0
#   scripts/quick-release.sh --version v1.0.0 --allow-major
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

usage() {
  cat <<'EOF'
Usage: scripts/quick-release.sh --version vX.Y.Z [--dry-run] [--allow-major]

Release an explicit version through scripts/release-next.py. MAJOR versions and
breaking changes need the owner's --allow-major flag.
EOF
}

version=""
dry_run=false
allow_major=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      if [[ $# -lt 2 ]]; then
        echo "quick-release: --version needs a value like v0.11.0" >&2
        exit 2
      fi
      version="$2"
      shift 2
      ;;
    --version=*)
      version="${1#*=}"
      shift
      ;;
    --dry-run)
      dry_run=true
      shift
      ;;
    --allow-major)
      allow_major=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "quick-release: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -z "$version" ]]; then
  echo "quick-release: --version is required" >&2
  usage >&2
  exit 2
fi

if [[ ! "$version" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "quick-release: version must look like vX.Y.Z (got: $version)" >&2
  exit 2
fi

args=(--version "$version")
if [[ "$dry_run" == true ]]; then
  args+=(--dry-run)
fi
if [[ "$allow_major" == true ]]; then
  args+=(--allow-major)
fi

exec python3 "$SCRIPT_DIR/release-next.py" "${args[@]}"
