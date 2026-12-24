#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

failures=0
warnings=0

pass() {
  printf '[PASS] %s\n' "$1"
}

fail() {
  printf '[FAIL] %s\n' "$1" >&2
  failures=$((failures + 1))
}

warn() {
  printf '[WARN] %s\n' "$1"
  warnings=$((warnings + 1))
}

skip() {
  printf '[SKIP] %s\n' "$1"
}

if ! command -v python3 >/dev/null 2>&1; then
  fail "python3 is required for TOML, YAML, Markdown link, and line-ending checks"
  exit 1
fi

if ! file_list="$(mktemp)"; then
  fail "Could not create a temporary file"
  exit 1
fi
trap 'rm -f "$file_list"' EXIT

# Tracked files plus new files Git does not ignore; ignored folders are skipped.
if ! git ls-files -z --cached --others --exclude-standard >"$file_list"; then
  fail "git is required to list the repository files"
  exit 1
fi

# (a) Required files
required_files=(
  "AGENTS.md"
  "LICENSE"
  "README.md"
  "CONTRIBUTING.md"
  "SECURITY.md"
  "CHANGELOG.md"
  ".gitignore"
  ".editorconfig"
  ".gitattributes"
  "rustfmt.toml"
  "clippy.toml"
  "deny.toml"
  "docs/rules/engineering-standards.md"
  "docs/rules/workflow-and-git.md"
  "docs/README.md"
  "docs/roadmap.md"
  "docs/architecture/overview.md"
  "docs/adr/README.md"
  "docs/adr/0000-template.md"
  "docs/adr/0001-repository-structure-and-governance.md"
  "docs/adr/0002-desktop-gui-framework-selection.md"
  "crates/README.md"
  "assets/README.md"
  "tests/README.md"
  "scripts/README.md"
  "scripts/check-repo.sh"
  "scripts/detect-docs-only.sh"
  ".github/CODEOWNERS"
  ".github/PULL_REQUEST_TEMPLATE.md"
  ".github/dependabot.yml"
  ".github/ISSUE_TEMPLATE/config.yml"
  ".github/ISSUE_TEMPLATE/bug_report.yml"
  ".github/ISSUE_TEMPLATE/feature_request.yml"
  ".github/ISSUE_TEMPLATE/adr_proposal.yml"
  ".github/workflows/ci.yml"
  ".github/workflows/pr-hygiene.yml"
)

missing_files=0
for file in "${required_files[@]}"; do
  if [[ ! -f "$file" ]]; then
    fail "Missing required file: $file"
    missing_files=$((missing_files + 1))
  fi
done
if [[ "$missing_files" -eq 0 ]]; then
  pass "All ${#required_files[@]} required files exist"
fi

# (b) Required directories
required_dirs=(
  "docs/rules"
  "docs/architecture"
  "docs/adr"
  "crates"
  "assets"
  "tests"
  "scripts"
  ".github/ISSUE_TEMPLATE"
  ".github/workflows"
)

missing_dirs=0
for dir in "${required_dirs[@]}"; do
  if [[ ! -d "$dir" ]]; then
    fail "Missing required directory: $dir"
    missing_dirs=$((missing_dirs + 1))
  fi
done
if [[ "$missing_dirs" -eq 0 ]]; then
  pass "All ${#required_dirs[@]} required directories exist"
fi

# (c) Shell syntax and executable checks for scripts/*.sh
sh_count=0
sh_errors=0
while IFS= read -r -d '' script; do
  sh_count=$((sh_count + 1))
  if ! bash -n "$script"; then
    fail "Shell syntax check failed: $script"
    sh_errors=$((sh_errors + 1))
  fi
  if [[ ! -x "$script" ]]; then
    fail "Shell script is not executable: $script"
    sh_errors=$((sh_errors + 1))
  fi
done < <(find scripts -maxdepth 1 -type f -name '*.sh' -print0 | sort -z)

if [[ "$sh_count" -eq 0 ]]; then
  fail "No scripts/*.sh files found"
elif [[ "$sh_errors" -eq 0 ]]; then
  pass "All $sh_count shell script(s) in scripts/ passed bash -n and executable checks"
fi

# (d) Validate all .toml files via Python tomllib
toml_output=""
if toml_output=$(python3 - "$file_list" <<'PY'
import pathlib
import sys
import tomllib

repo_files = sorted(
    path
    for path in map(pathlib.Path, pathlib.Path(sys.argv[1]).read_text().split("\0")[:-1])
    if path.is_file()
)
toml_files = [p for p in repo_files if p.suffix == ".toml"]
errors = []
for path in toml_files:
    try:
        with path.open("rb") as f:
            tomllib.load(f)
    except Exception as exc:
        errors.append(f"{path}: {exc}")

if errors:
    for err in errors:
        print(err, file=sys.stderr)
    sys.exit(1)

print(len(toml_files))
PY
); then
  pass "All $toml_output TOML file(s) parsed cleanly with tomllib"
else
  fail "TOML validation failed"
fi

# (e) Validate all .yml / .yaml files via PyYAML when installed
if python3 -c "import yaml" >/dev/null 2>&1; then
  yaml_output=""
  if yaml_output=$(python3 - "$file_list" <<'PY'
import pathlib
import sys
import yaml

repo_files = sorted(
    path
    for path in map(pathlib.Path, pathlib.Path(sys.argv[1]).read_text().split("\0")[:-1])
    if path.is_file()
)
yaml_files = [p for p in repo_files if p.suffix in (".yml", ".yaml")]
errors = []
for path in yaml_files:
    try:
        with path.open("r", encoding="utf-8") as f:
            list(yaml.safe_load_all(f))
    except Exception as exc:
        errors.append(f"{path}: {exc}")

if errors:
    for err in errors:
        print(err, file=sys.stderr)
    sys.exit(1)

print(len(yaml_files))
PY
  ); then
    pass "All $yaml_output YAML file(s) parsed cleanly with PyYAML (yaml.safe_load_all)"
  else
    fail "YAML validation failed"
  fi
else
  skip "PyYAML is not installed; skipping YAML syntax parsing (install PyYAML to enable)"
  warn "YAML files were not parsed because PyYAML is unavailable"
fi

# (f) Verify all relative internal Markdown links across *.md files
link_output=""
if link_output=$(python3 - "$file_list" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(".").resolve()
repo_files = sorted(
    path
    for path in map(pathlib.Path, pathlib.Path(sys.argv[1]).read_text().split("\0")[:-1])
    if path.is_file()
)
md_files = [root / p for p in repo_files if p.suffix == ".md"]

fence_re = re.compile(r"^\s{0,3}(`{3,}|~{3,})")
link_re = re.compile(r"!?\[[^\]]*\]\(([^)\n]+)\)")


def strip_inline_code(line: str) -> str:
    out = []
    i = 0
    n = len(line)
    while i < n:
        if line[i] == "`":
            j = i
            while j < n and line[j] == "`":
                j += 1
            tick_len = j - i
            close_idx = line.find("`" * tick_len, j)
            if close_idx != -1:
                i = close_idx + tick_len
                continue
        out.append(line[i])
        i += 1
    return "".join(out)


def extract_target(raw: str) -> str:
    s = raw.strip()
    if s.startswith("<"):
        end = s.find(">")
        if end != -1:
            return s[1:end].strip()
    parts = s.split()
    return parts[0] if parts else ""


broken = []
checked_links = 0

for md_path in md_files:
    try:
        text = md_path.read_text(encoding="utf-8")
    except Exception as exc:
        broken.append(f"{md_path.relative_to(root)}: unable to read UTF-8 ({exc})")
        continue

    in_fence = False
    fence_char = ""
    fence_len = 0

    for lineno, line in enumerate(text.splitlines(), start=1):
        m = fence_re.match(line)
        if m:
            marker = m.group(1)
            if not in_fence:
                in_fence = True
                fence_char = marker[0]
                fence_len = len(marker)
                continue
            elif marker[0] == fence_char and len(marker) >= fence_len and line.strip() == marker:
                in_fence = False
                fence_char = ""
                fence_len = 0
                continue
        if in_fence:
            continue

        cleaned = strip_inline_code(line)
        for match in link_re.finditer(cleaned):
            target = extract_target(match.group(1))
            if not target:
                continue
            lower = target.lower()
            if (
                target.startswith("#")
                or lower.startswith("http://")
                or lower.startswith("https://")
                or lower.startswith("mailto:")
                or lower.startswith("tel:")
            ):
                continue

            path_part = target.split("#", 1)[0].split("?", 1)[0]
            if not path_part:
                continue

            checked_links += 1
            if path_part.startswith("/"):
                resolved = (root / path_part.lstrip("/")).resolve()
            else:
                resolved = (md_path.parent / path_part).resolve()

            if not resolved.exists():
                rel_md = md_path.relative_to(root)
                broken.append(f"{rel_md}:{lineno}: broken link '{target}'")

if broken:
    for err in broken:
        print(err, file=sys.stderr)
    sys.exit(1)

print(f"{checked_links} link(s) across {len(md_files)} Markdown file(s)")
PY
); then
  pass "All relative internal Markdown links resolved ($link_output)"
else
  fail "Broken relative internal Markdown link(s) detected"
fi

# (g) Verify no CRLF (\r) line endings in text/config/markdown/script files
crlf_output=""
if crlf_output=$(python3 - "$file_list" <<'PY'
import pathlib
import sys

repo_files = sorted(
    path
    for path in map(pathlib.Path, pathlib.Path(sys.argv[1]).read_text().split("\0")[:-1])
    if path.is_file()
)
binary_suffixes = {
    ".png", ".jpg", ".jpeg", ".gif", ".ico", ".icns",
    ".woff2", ".ttf", ".otf", ".pdf", ".zip", ".gz", ".tar",
    ".wasm", ".exe", ".dll", ".so", ".dylib",
}
checked = 0
crlf_files = []

for path in repo_files:
    if path.suffix.lower() in binary_suffixes:
        continue
    checked += 1
    data = path.read_bytes()
    if b"\r" in data:
        crlf_files.append(str(path))

if crlf_files:
    for p in crlf_files:
        print(f"CRLF/CR detected in: {p}", file=sys.stderr)
    sys.exit(1)

print(checked)
PY
); then
  pass "All $crlf_output text/config/markdown/script file(s) use LF line endings (no CR/CRLF)"
else
  fail "CRLF/CR line endings detected"
fi

# (h) Keep the AppStream metadata, desktop entry, and GPUI app_id in step
if appstream_output=$(python3 - <<'PY' 2>&1
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

linux = Path("assets/linux")
metainfo = linux / "dev.dvoi.painit.metainfo.xml"
desktop = linux / "painit.desktop"
ui_lib = Path("crates/painit-ui/src/lib.rs")
errors = []

try:
    root = ET.parse(metainfo).getroot()
except (OSError, ET.ParseError) as exc:
    print(f"{metainfo}: {exc}")
    sys.exit(1)

def text(tag):
    node = root.find(tag)
    return node.text.strip() if node is not None and node.text else ""

component_id = text("id")
if root.tag != "component" or root.get("type") != "desktop-application":
    errors.append(f"{metainfo}: root must be <component type=\"desktop-application\">")
for tag in ("id", "name", "summary", "metadata_license", "project_license", "description", "launchable"):
    if root.find(tag) is None:
        errors.append(f"{metainfo}: missing <{tag}>")

launchable = text("launchable")
if launchable != desktop.name:
    errors.append(f"{metainfo}: launchable {launchable!r} must equal {desktop.name!r}")

wm_class = re.search(r"^StartupWMClass=(.+)$", desktop.read_text(encoding="utf-8"), re.M)
if not wm_class or wm_class.group(1).strip() != component_id:
    errors.append(f"{desktop}: StartupWMClass must equal the AppStream id {component_id!r}")

if f'app_id: Some("{component_id}"' not in ui_lib.read_text(encoding="utf-8"):
    errors.append(f"{ui_lib}: WindowOptions::app_id must equal the AppStream id {component_id!r}")

for error in errors:
    print(error)
sys.exit(1 if errors else 0)
PY
); then
  pass "AppStream metadata, desktop entry, and GPUI app_id agree"
else
  printf '%s\n' "$appstream_output" >&2
  fail "AppStream metadata is invalid or out of step"
fi

# (i) Unit tests of the repository scripts
if python3 -B -m unittest discover -s scripts -p 'test_*.py'; then
  pass "Script unit tests passed"
else
  fail "Script unit tests failed"
fi

printf '\nSummary: %d failure(s), %d warning(s)\n' "$failures" "$warnings"
if [[ "$failures" -gt 0 ]]; then
  exit 1
fi
exit 0
