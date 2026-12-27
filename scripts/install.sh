#!/usr/bin/env bash
set -euo pipefail

# Installs painit into a prefix together with its desktop entry, AppStream
# metadata, icons, and license files. Without --binary it builds a release
# binary from this repository first. The layout matches the release archive and
# the Arch package, so the default prefix ~/.local unpacks into the same tree.

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

ICON_SIZES=(16 32 48 64 128 256 512 1024)
LICENSE_FILES=(
  LICENSE
  THIRD_PARTY_NOTICES.md
  THIRD_PARTY_LICENSES.txt
  assets/fonts/LICENSE-Inter.txt
  assets/fonts/OFL-KaTeX.txt
  assets/fonts/FONT_NOTICE-KaTeX.txt
)

usage() {
  cat <<'EOF'
Usage: scripts/install.sh [options]

Installs painit into a prefix (default: $PREFIX or ~/.local).

Options:
  --prefix DIR    Prefix to install into (default: $PREFIX or ~/.local)
  --binary FILE   Install this already-built binary instead of building
  --skip-build    Install the release binary from Cargo's target directory
                  without rebuilding it
  --uninstall     Remove the files this script installs from the prefix
  -h, --help      Show this help

The binary goes to DIR/bin/painit, together with the desktop entry, AppStream
metadata, hicolor icons, and license files below DIR/share. When DIR/bin is not
on PATH, the desktop entry's Exec line gets the absolute binary path.
EOF
}

die() {
  printf 'install: %s\n' "$1" >&2
  exit 1
}

prefix="${PREFIX:-$HOME/.local}"
binary=""
build=1
uninstall=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix)
      [[ $# -ge 2 ]] || die "--prefix needs a directory"
      prefix="$2"
      shift 2
      ;;
    --prefix=*)
      prefix="${1#*=}"
      shift
      ;;
    --binary)
      [[ $# -ge 2 ]] || die "--binary needs a file"
      binary="$2"
      build=0
      shift 2
      ;;
    --binary=*)
      binary="${1#*=}"
      build=0
      shift
      ;;
    --skip-build)
      build=0
      shift
      ;;
    --uninstall)
      uninstall=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument: $1 (try --help)"
      ;;
  esac
done

[[ -n "$prefix" ]] || die "the prefix must not be empty"
if command -v realpath >/dev/null 2>&1; then
  prefix="$(realpath -m -- "$prefix")"
elif [[ "$prefix" != /* ]]; then
  prefix="$PWD/$prefix"
fi
while [[ "$prefix" != "/" && "$prefix" == */ ]]; do
  prefix="${prefix%/}"
done

share_dir="$prefix/share"
bin_dest="$prefix/bin/painit"
desktop_dest="$share_dir/applications/painit.desktop"
metainfo_dest="$share_dir/metainfo/dev.dvoi.painit.metainfo.xml"
icons_dir="$share_dir/icons/hicolor"
licenses_dest="$share_dir/licenses/painit"

refresh_caches() {
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$share_dir/applications" >/dev/null 2>&1 ||
      printf 'install: warning: update-desktop-database failed\n' >&2
  fi
  if [[ -d "$icons_dir" ]] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$icons_dir" >/dev/null 2>&1 ||
      printf 'install: warning: gtk-update-icon-cache failed\n' >&2
  fi
}

if [[ "$uninstall" -eq 1 ]]; then
  rm -f "$bin_dest" "$desktop_dest" "$metainfo_dest"
  for file in "${LICENSE_FILES[@]}"; do
    rm -f "$licenses_dest/$(basename "$file")"
  done
  for size in "${ICON_SIZES[@]}"; do
    rm -f "$icons_dir/${size}x${size}/apps/painit.png"
  done
  # Remove now-empty directories without touching anything else in the prefix.
  rmdir --ignore-fail-on-non-empty \
    "$licenses_dest" \
    "$share_dir/applications" \
    "$share_dir/metainfo" \
    "$share_dir/licenses" 2>/dev/null || true
  for size in "${ICON_SIZES[@]}"; do
    rmdir --ignore-fail-on-non-empty "$icons_dir/${size}x${size}/apps" 2>/dev/null || true
    rmdir --ignore-fail-on-non-empty "$icons_dir/${size}x${size}" 2>/dev/null || true
  done
  rmdir --ignore-fail-on-non-empty "$icons_dir" "$prefix/bin" 2>/dev/null || true
  refresh_caches
  printf 'Removed painit from %s\n' "$prefix"
  exit 0
fi

for file in \
  assets/linux/painit.desktop \
  assets/linux/dev.dvoi.painit.metainfo.xml \
  "${LICENSE_FILES[@]}"; do
  [[ -f "$REPO_ROOT/$file" ]] || die "missing source file: $file"
done
for size in "${ICON_SIZES[@]}"; do
  [[ -f "$REPO_ROOT/assets/icons/painit-$size.png" ]] ||
    die "missing source file: assets/icons/painit-$size.png"
done

# Reads the string value of a key from Cargo's one-line JSON on stdin.
json_string() {
  local value
  value="$(sed -n 's/.*"'"$1"'":"\(\([^"\\]\|\\.\)*\)".*/\1/p' | tail -n 1)"
  value="${value//\\\"/\"}"
  printf '%s' "${value//\\\\/\\}"
}

# CARGO_TARGET_DIR, build.target-dir and build.target move the binary, so ask
# Cargo where it is instead of assuming target/release.
if [[ "$build" -eq 1 ]]; then
  printf 'Building painit (release)...\n' >&2
  messages="$(cd "$REPO_ROOT" && cargo build --locked --release \
    --package painit-app --bin painit --message-format=json-render-diagnostics)"
  binary="$(printf '%s\n' "$messages" | json_string executable)"
  [[ -n "$binary" ]] || die "cargo did not report the built binary"
elif [[ -z "$binary" ]]; then
  if command -v cargo >/dev/null 2>&1; then
    metadata="$(cd "$REPO_ROOT" && cargo metadata --no-deps --format-version=1)"
    target_dir="$(printf '%s\n' "$metadata" | json_string target_directory)"
    [[ -n "$target_dir" ]] || die "cargo did not report its target directory"
  else
    target_dir="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
  fi
  binary="$target_dir/release/painit"
fi
[[ -f "$binary" ]] || die "binary not found: $binary"
[[ -x "$binary" ]] || die "binary is not executable: $binary"

install -Dm755 "$binary" "$bin_dest"
install -Dm644 "$REPO_ROOT/assets/linux/dev.dvoi.painit.metainfo.xml" "$metainfo_dest"

# The template's Exec=painit %u relies on painit being in PATH. When the
# installed binary is not what PATH resolves, name it in the desktop entry with
# the quoting the desktop entry specification requires: quote for Exec first,
# then escape backslashes again for the desktop-entry string layer that is
# unescaped before Exec quoting is parsed.
on_path=0
if command -v painit >/dev/null 2>&1; then
  found="$(command -v painit)"
  if [[ "$(readlink -f "$found")" == "$(readlink -f "$bin_dest")" ]]; then
    on_path=1
  fi
fi

install -d "$share_dir/applications"
desktop_tmp="$(mktemp "$share_dir/applications/.painit.desktop.XXXXXX")"
if [[ "$on_path" -eq 0 ]]; then
  escaped="${bin_dest//%/%%}"
  escaped="${escaped//\\/\\\\}"
  escaped="${escaped//\"/\\\"}"
  escaped="${escaped//\`/\\\`}"
  escaped="${escaped//\$/\\\$}"
  # String-level escaping runs before Exec quoting: a literal backslash needs
  # four backslashes in the file and a literal dollar sign two.
  escaped="${escaped//\\/\\\\}"
  EXEC_LINE="Exec=\"$escaped\" %u" awk '
    /^Exec=/ { print ENVIRON["EXEC_LINE"]; next }
    { print }
  ' "$REPO_ROOT/assets/linux/painit.desktop" >"$desktop_tmp"
else
  cp "$REPO_ROOT/assets/linux/painit.desktop" "$desktop_tmp"
fi
chmod 644 "$desktop_tmp"
mv "$desktop_tmp" "$desktop_dest"

for size in "${ICON_SIZES[@]}"; do
  install -Dm644 "$REPO_ROOT/assets/icons/painit-$size.png" \
    "$icons_dir/${size}x${size}/apps/painit.png"
done

for file in "${LICENSE_FILES[@]}"; do
  install -Dm644 "$REPO_ROOT/$file" "$licenses_dest/$(basename "$file")"
done

if command -v ldd >/dev/null 2>&1; then
  if missing="$(ldd "$bin_dest" 2>/dev/null | grep 'not found' || true)" &&
    [[ -n "$missing" ]]; then
    printf 'install: warning: missing shared libraries:\n%s\n' "$missing" >&2
  fi
fi

refresh_caches

printf 'Installed painit to %s\n' "$bin_dest"
printf 'Desktop entry: %s\n' "$desktop_dest"
if [[ "$on_path" -eq 0 ]]; then
  printf 'Note: %s/bin is not on PATH; the desktop entry uses the absolute path.\n' \
    "$prefix"
  printf 'Add it to PATH to run painit from a shell.\n'
fi
