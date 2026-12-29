#!/usr/bin/env python3
"""Create the next painit release from Conventional Commits on origin/main.

The script never touches the developer's active checkout. It keeps an isolated
bare mirror under ``$PAINIT_RELEASE_HOME`` (default ``~/.painit/releases``),
works in a disposable git worktree of ``origin/main``, updates the workspace
version, ``Cargo.lock``, and ``CHANGELOG.md``, commits and pushes the release
commit, and pushes the annotated release tag. The Release workflow then builds
and publishes the GitHub release.

Releases raise PATCH by default. A ``Release: minor`` commit footer raises MINOR
for a major feature; from 1.0.0 on, any ``feat`` commit does too.

Breaking changes (``!`` or ``BREAKING CHANGE:``) and MAJOR bumps are refused
unless the owner passes an explicit MAJOR version with ``--allow-major``.
"""

from __future__ import annotations

import argparse
import copy
import dataclasses
import datetime as dt
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import urllib.error
import urllib.request
from pathlib import Path
from typing import Sequence

GENERATED_CHANGELOG_SECTIONS = ("Added", "Fixed", "Performance", "Changed")

SEMVER_TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
CONVENTIONAL_COMMIT_RE = re.compile(
    r"^(?P<kind>[A-Za-z]+)(?:\((?P<scope>[^)]*)\))?(?P<breaking>!)?:\s*(?P<description>.+)$"
)
BREAKING_BODY_RE = re.compile(r"^BREAKING[ -]CHANGE:\s*\S", re.MULTILINE)
MINOR_FOOTER_RE = re.compile(r"^Release:[ \t]*minor[ \t]*\r?$", re.MULTILINE | re.IGNORECASE)


class ReleaseError(Exception):
    """A release could not be prepared."""


class BreakingChangeError(ReleaseError):
    """A breaking change requires the owner's explicit approval."""


@dataclasses.dataclass(frozen=True, order=True)
class Version:
    """A semantic version without prerelease or build metadata."""

    major: int
    minor: int
    patch: int

    def __str__(self) -> str:
        return f"{self.major}.{self.minor}.{self.patch}"

    def tag(self) -> str:
        return f"v{self}"


@dataclasses.dataclass(frozen=True)
class Commit:
    """One commit between the latest tag and origin/main."""

    sha: str
    subject: str
    body: str = ""

    @property
    def short_sha(self) -> str:
        return self.sha[:7]

    @property
    def header(self) -> re.Match[str] | None:
        return CONVENTIONAL_COMMIT_RE.match(self.subject)

    @property
    def kind(self) -> str | None:
        match = self.header
        return match.group("kind").lower() if match else None


@dataclasses.dataclass(frozen=True)
class ReleaseDecision:
    """A computed next release version."""

    version: Version
    bump: str


@dataclasses.dataclass(frozen=True)
class NoRelease:
    """Why no release is due."""

    reason: str


def parse_version(value: str) -> Version:
    """Parse ``vX.Y.Z`` or ``X.Y.Z``."""
    raw = value[1:] if value.startswith("v") else value
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", raw)
    if not match:
        raise ReleaseError(f"not a semantic version: {value!r}")
    major, minor, patch = (int(group) for group in match.groups())
    return Version(major, minor, patch)


def parse_log(output: str) -> list[Commit]:
    """Parse ``git log --format=%H%x00%s%x00%b%x1e`` output."""
    commits: list[Commit] = []
    for record in output.split("\x1e"):
        record = record.strip("\n")
        if not record:
            continue
        parts = record.split("\x00")
        if len(parts) < 2:
            continue
        sha = parts[0].strip()
        subject = parts[1].strip()
        body = "\x00".join(parts[2:]).strip() if len(parts) > 2 else ""
        commits.append(Commit(sha=sha, subject=subject, body=body))
    return commits


def is_breaking(commit: Commit) -> bool:
    """Whether a commit marks a breaking change."""
    header = commit.header
    if header and header.group("breaking") == "!":
        return True
    return BREAKING_BODY_RE.search(commit.body) is not None


def requests_minor(latest: Version, commit: Commit) -> bool:
    """Whether a commit raises MINOR instead of the default PATCH."""
    if MINOR_FOOTER_RE.search(commit.body):
        return True
    return latest.major >= 1 and commit.kind == "feat"


def derive_next_version(latest: Version, commits: Sequence[Commit]) -> tuple[Version, str]:
    """Compute the next MINOR or PATCH version, refusing breaking changes."""
    if not commits:
        raise ReleaseError("no new commits to release")
    breaking = [commit for commit in commits if is_breaking(commit)]
    if breaking:
        subjects = "; ".join(f"{commit.short_sha} {commit.subject}" for commit in breaking)
        raise BreakingChangeError(
            f"breaking change requires an explicit owner-approved MAJOR release: {subjects}"
        )
    if any(requests_minor(latest, commit) for commit in commits):
        return Version(latest.major, latest.minor + 1, 0), "minor"
    return Version(latest.major, latest.minor, latest.patch + 1), "patch"


def is_docs_path(path: str) -> bool:
    """Mirror ``scripts/detect-docs-only.sh`` path classification."""
    if not path or path.startswith("/"):
        return False
    if ".." in path.split("/"):
        return False
    if path.startswith("docs/"):
        return True
    if "/" not in path and path.endswith(".md"):
        return True
    if "/" not in path and path.startswith("LICENSE"):
        return True
    if path.startswith(".github/ISSUE_TEMPLATE/"):
        return True
    return path in (
        ".github/PULL_REQUEST_TEMPLATE.md",
        ".github/pull_request_template.md",
    )


def is_ci_path(path: str) -> bool:
    """Whether a path belongs to CI configuration."""
    return path.startswith(".github/workflows/") or path.startswith(".github/actions/")


def is_test_path(path: str) -> bool:
    """Whether a path belongs to tests or test support files."""
    if not path or path.startswith("/") or ".." in path.split("/"):
        return False
    parts = path.split("/")
    if "tests" in parts:
        return True
    name = parts[-1]
    if name == "tests.rs" or name.endswith("_test.rs"):
        return True
    return name.startswith("test_") and name.endswith(".py")


def is_docs_ci_test_only(paths: Sequence[str]) -> bool:
    """Whether every changed path is documentation, CI, or a test."""
    return bool(paths) and all(
        is_docs_path(path) or is_ci_path(path) or is_test_path(path) for path in paths
    )


def decide_release(
    latest: Version,
    commits: Sequence[Commit],
    changed_paths: Sequence[str],
) -> ReleaseDecision | NoRelease:
    """Decide whether a release is due, or raise on a breaking change."""
    if not commits:
        return NoRelease(f"no new commits since v{latest}")
    if is_docs_ci_test_only(changed_paths):
        return NoRelease("all new commits are documentation, CI, or test changes")
    version, bump = derive_next_version(latest, commits)
    return ReleaseDecision(version=version, bump=bump)


def discover_workspace_packages(root: Path) -> frozenset[str]:
    """Return the crate names of every member of the workspace at ``root``."""
    try:
        data = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise ReleaseError(f"Cargo.toml is unreadable: {error}") from error
    members = data.get("workspace", {}).get("members", [])
    if not isinstance(members, list) or not members:
        raise ReleaseError("Cargo.toml has no [workspace] members")
    names: set[str] = set()
    for pattern in members:
        for member in sorted(root.glob(str(pattern))):
            manifest = member / "Cargo.toml"
            if not manifest.is_file():
                continue
            try:
                member_data = tomllib.loads(manifest.read_text(encoding="utf-8"))
            except (OSError, tomllib.TOMLDecodeError) as error:
                raise ReleaseError(f"{manifest} is unreadable: {error}") from error
            name = member_data.get("package", {}).get("name")
            if not isinstance(name, str) or not name:
                raise ReleaseError(f"{manifest} has no [package] name")
            names.add(name)
    if not names:
        raise ReleaseError(f"no workspace packages found under {root}")
    return frozenset(names)


def workspace_dependency_names(
    cargo_toml: str, package_names: frozenset[str]
) -> frozenset[str]:
    """Names in ``[workspace.dependencies]`` that point at a workspace crate."""
    try:
        data = tomllib.loads(cargo_toml)
    except tomllib.TOMLDecodeError as error:
        raise ReleaseError(f"Cargo.toml is not valid TOML: {error}") from error
    dependencies = data.get("workspace", {}).get("dependencies", {})
    if not isinstance(dependencies, dict):
        return frozenset()
    return frozenset(
        name
        for name, spec in dependencies.items()
        if isinstance(spec, dict) and "path" in spec and name in package_names
    )


def rewrite_cargo_toml(
    text: str, old: Version, new: Version, dependency_names: frozenset[str]
) -> str:
    """Update the workspace version and every workspace dependency entry."""
    old_text = str(old)
    new_text = str(new)
    section: str | None = None
    package_updates = 0
    dependency_updates: set[str] = set()
    updated_lines: list[str] = []

    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            section = stripped[1:-1].strip()
        if section == "workspace.package":
            match = re.match(r'^(\s*version\s*=\s*")([^"]+)(".*)$', line)
            if match:
                if match.group(2) != old_text:
                    raise ReleaseError(
                        f"Cargo.toml [workspace.package] version is {match.group(2)!r}, "
                        f"expected {old_text!r}"
                    )
                line = match.group(1) + new_text + match.group(3)
                package_updates += 1
        elif section == "workspace.dependencies":
            match = re.match(
                r'^(\s*(?P<name>painit-[A-Za-z0-9_-]+)\s*=\s*\{[^}]*\bversion\s*=\s*")'
                r'(?P<version>[^"]+)(".*)$',
                line,
            )
            if match:
                name = match.group("name")
                if name in dependency_names:
                    if match.group("version") != old_text:
                        raise ReleaseError(
                            f"Cargo.toml dependency {name} version is "
                            f"{match.group('version')!r}, expected {old_text!r}"
                        )
                    line = (
                        line[: match.start("version")]
                        + new_text
                        + line[match.end("version") :]
                    )
                    dependency_updates.add(name)
        updated_lines.append(line)

    if package_updates != 1:
        raise ReleaseError(
            "Cargo.toml must have exactly one [workspace.package] version line, "
            f"found {package_updates}"
        )
    missing = sorted(dependency_names - dependency_updates)
    if missing:
        raise ReleaseError(f"Cargo.toml is missing workspace dependencies: {', '.join(missing)}")

    result = "\n".join(updated_lines)
    if text.endswith("\n"):
        result += "\n"
    return result


def rewrite_cargo_lock(
    text: str, old: Version, new: Version, package_names: frozenset[str]
) -> str:
    """Update only workspace package versions in Cargo.lock and verify that."""
    old_text = str(old)
    new_text = str(new)
    lines = text.splitlines()
    updated_lines = list(lines)
    updated_packages: set[str] = set()

    index = 0
    while index < len(lines):
        if lines[index].strip() != "[[package]]":
            index += 1
            continue
        end = index + 1
        while end < len(lines) and not lines[end].startswith("[["):
            end += 1
        name: str | None = None
        version_index: int | None = None
        version_value: str | None = None
        for offset in range(index + 1, end):
            stripped = lines[offset].strip()
            name_match = re.match(r'^name\s*=\s*"([^"]+)"$', stripped)
            if name_match:
                name = name_match.group(1)
            version_match = re.match(r'^version\s*=\s*"([^"]+)"$', stripped)
            if version_match:
                version_index = offset
                version_value = version_match.group(1)
        if name in package_names:
            if version_index is None or version_value is None:
                raise ReleaseError(f"Cargo.lock package {name} has no version")
            if version_value != old_text:
                raise ReleaseError(
                    f"Cargo.lock package {name} version is {version_value!r}, "
                    f"expected {old_text!r}"
                )
            updated_lines[version_index] = re.sub(
                r'(^\s*version\s*=\s*")[^"]+(")',
                rf"\g<1>{new_text}\g<2>",
                updated_lines[version_index],
            )
            updated_packages.add(name)
        index = end

    missing = sorted(package_names - updated_packages)
    if missing:
        raise ReleaseError(f"Cargo.lock is missing workspace packages: {', '.join(missing)}")

    result = "\n".join(updated_lines)
    if text.endswith("\n"):
        result += "\n"

    try:
        old_data = tomllib.loads(text)
        new_data = tomllib.loads(result)
    except tomllib.TOMLDecodeError as error:
        raise ReleaseError(f"Cargo.lock is not valid TOML: {error}") from error

    expected = copy.deepcopy(old_data)
    for package in expected.get("package", []):
        if package.get("name") in package_names:
            package["version"] = new_text
    if new_data != expected:
        raise ReleaseError("Cargo.lock update changed more than workspace package versions")
    return result


def read_workspace_version(cargo_toml: str) -> Version:
    """Read ``[workspace.package].version`` from root Cargo.toml text."""
    try:
        data = tomllib.loads(cargo_toml)
    except tomllib.TOMLDecodeError as error:
        raise ReleaseError(f"Cargo.toml is not valid TOML: {error}") from error
    try:
        raw = data["workspace"]["package"]["version"]
    except (KeyError, TypeError) as error:
        raise ReleaseError("Cargo.toml has no [workspace.package] version") from error
    if not isinstance(raw, str):
        raise ReleaseError("Cargo.toml [workspace.package] version is not a string")
    return parse_version(raw)


def split_unreleased(changelog: str) -> tuple[list[str], str, list[str]]:
    """Split changelog lines around the ``## [Unreleased]`` section."""
    lines = changelog.splitlines()
    try:
        start = lines.index("## [Unreleased]")
    except ValueError as error:
        raise ReleaseError("CHANGELOG.md has no ## [Unreleased] section") from error
    end = len(lines)
    for index in range(start + 1, len(lines)):
        if lines[index].startswith("## ["):
            end = index
            break
    body = "\n".join(lines[start + 1 : end]).strip("\n")
    return lines[:start], body, lines[end:]


def parse_manual_sections(body: str) -> tuple[list[tuple[str, list[str]]], list[str]]:
    """Parse manual ``###`` subsections out of an Unreleased body."""
    sections: list[tuple[str, list[str]]] = []
    preamble: list[str] = []
    heading: str | None = None
    current: list[str] = []

    for line in body.splitlines():
        if line.startswith("### "):
            if heading is not None:
                sections.append((heading, trim_blank_lines(current)))
            heading = line[4:].strip()
            current = []
        elif heading is None:
            if line.strip():
                preamble.append(line)
        else:
            current.append(line)
    if heading is not None:
        sections.append((heading, trim_blank_lines(current)))
    return sections, preamble


def trim_blank_lines(lines: Sequence[str]) -> list[str]:
    start = 0
    end = len(lines)
    while start < end and not lines[start].strip():
        start += 1
    while end > start and not lines[end - 1].strip():
        end -= 1
    return list(lines[start:end])


def commit_highlight(commit: Commit) -> str:
    """Render one commit as a changelog bullet."""
    header = commit.header
    if header:
        description = header.group("description").strip()
        scope = header.group("scope")
        text = f"{scope}: {description}" if scope else description
    else:
        text = commit.subject.strip()
    return f"- {text} ({commit.short_sha})"


def generated_highlights(commits: Sequence[Commit]) -> dict[str, list[str]]:
    """Group Conventional Commit highlights for the generated release notes."""
    groups: dict[str, list[str]] = {heading: [] for heading in GENERATED_CHANGELOG_SECTIONS}
    for commit in commits:
        kind = commit.kind
        if kind == "chore" and commit.subject.startswith("chore(release):"):
            continue
        if kind == "feat":
            groups["Added"].append(commit_highlight(commit))
        elif kind == "fix":
            groups["Fixed"].append(commit_highlight(commit))
        elif kind == "perf":
            groups["Performance"].append(commit_highlight(commit))
        elif kind in ("docs", "ci", "test", "style"):
            continue
        else:
            groups["Changed"].append(commit_highlight(commit))
    return {heading: entries for heading, entries in groups.items() if entries}


def strip_commit_suffix(entry: str) -> str:
    """Drop a trailing `` (sha)`` so manual and generated entries compare equal."""
    return re.sub(r" \([0-9a-f]{7,}\)$", "", entry.strip())


def update_changelog(
    changelog: str,
    version: Version,
    date: str,
    commits: Sequence[Commit],
) -> str:
    """Add a release section and reset ``[Unreleased]``."""
    before, unreleased_body, after = split_unreleased(changelog)
    manual_sections, preamble = parse_manual_sections(unreleased_body)
    manual_texts = {
        strip_commit_suffix(line)
        for _, lines in manual_sections
        for line in lines
        if line.strip()
    }
    generated = generated_highlights(commits)
    if not preamble and not generated and not any(lines for _, lines in manual_sections):
        # The release is justified by changed paths although every commit is
        # typed docs, ci, test, or style: list those commits instead.
        changed = [
            commit_highlight(commit)
            for commit in commits
            if not commit.subject.startswith("chore(release):")
        ]
        if changed:
            generated = {"Changed": changed}

    order: list[str] = []
    content: dict[str, list[str]] = {}
    for heading, lines in manual_sections:
        if heading not in content:
            order.append(heading)
            content[heading] = []
        content[heading].extend(lines)
    for heading, entries in generated.items():
        entries = [
            entry
            for entry in entries
            if strip_commit_suffix(entry) not in manual_texts
        ]
        if not entries:
            continue
        if heading not in content:
            order.append(heading)
            content[heading] = []
        content[heading].extend(entries)

    if not preamble and not any(content[heading] for heading in order):
        raise ReleaseError("release would produce an empty changelog section")

    release_lines: list[str] = [f"## [{version}] - {date}", ""]
    if preamble:
        release_lines.extend(preamble)
        release_lines.append("")
    for heading in order:
        entries = content[heading]
        if not entries:
            continue
        release_lines.append(f"### {heading}")
        release_lines.append("")
        release_lines.extend(entries)
        release_lines.append("")
    while release_lines and not release_lines[-1].strip():
        release_lines.pop()

    new_lines = (
        before
        + ["## [Unreleased]", ""]
        + release_lines
        + [""]
        + after
    )
    result = "\n".join(new_lines)
    if changelog.endswith("\n"):
        result += "\n"
    return result


def atomic_write_many(files: dict[Path, str]) -> None:
    """Write all files to temporary siblings, then replace them together."""
    prepared: list[tuple[Path, Path]] = []
    try:
        for path, content in files.items():
            descriptor, temp_name = tempfile.mkstemp(
                prefix=f".{path.name}.", suffix=".tmp", dir=path.parent
            )
            temp_path = Path(temp_name)
            prepared.append((temp_path, path))
            with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as handle:
                handle.write(content)
                handle.flush()
                os.fsync(handle.fileno())
        for temp_path, path in prepared:
            os.replace(temp_path, path)
    except BaseException:
        for temp_path, _ in prepared:
            try:
                temp_path.unlink(missing_ok=True)
            except OSError:
                pass
        raise


def run_command(
    args: Sequence[str],
    *,
    cwd: Path | None = None,
    check: bool = True,
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    """Run a subprocess and wrap failures in ``ReleaseError``."""
    command = list(args)
    process_env = os.environ.copy()
    process_env.setdefault("GIT_TERMINAL_PROMPT", "0")
    if env:
        process_env.update(env)
    try:
        result = subprocess.run(
            command,
            cwd=cwd,
            env=process_env,
            text=True,
            encoding="utf-8",
            errors="replace",
            capture_output=True,
            check=False,
        )
    except OSError as error:
        raise ReleaseError(f"{' '.join(command)} could not run: {error}") from error
    if check and result.returncode != 0:
        detail = result.stderr.strip() or result.stdout.strip() or f"exit {result.returncode}"
        raise ReleaseError(f"{' '.join(command)} failed: {detail}")
    return result


def git(
    mirror: Path | None,
    args: Sequence[str],
    *,
    check: bool = True,
    cwd: Path | None = None,
) -> subprocess.CompletedProcess[str]:
    """Run a git command, optionally in ``mirror``."""
    if mirror is not None:
        cwd = mirror
    command = ["git"]
    if cwd is not None:
        command.extend(["-C", str(cwd)])
    command.extend(args)
    return run_command(command, check=check)


def git_stdout(
    mirror: Path | None,
    args: Sequence[str],
    *,
    cwd: Path | None = None,
) -> str:
    return git(mirror, args, cwd=cwd).stdout.strip()


def get_origin_url(repo_root: Path) -> str:
    result = git(repo_root, ["remote", "get-url", "origin"], check=False)
    url = result.stdout.strip()
    if result.returncode != 0 or not url:
        raise ReleaseError("the repository has no origin remote")
    return url


def ensure_mirror(mirror: Path, source_url: str) -> None:
    """Create or refresh the bare mirror and fetch main plus v* tags."""
    if not (mirror / "HEAD").exists():
        mirror.parent.mkdir(parents=True, exist_ok=True)
        git(None, ["init", "--bare", str(mirror)])
        git(mirror, ["remote", "add", "origin", source_url])
    else:
        current = git(mirror, ["remote", "get-url", "origin"], check=False)
        if current.returncode != 0:
            git(mirror, ["remote", "add", "origin", source_url])
        elif current.stdout.strip() != source_url:
            git(mirror, ["remote", "set-url", "origin", source_url])
    git(
        mirror,
        [
            "fetch",
            "--force",
            "--prune",
            "origin",
            "+refs/heads/main:refs/remotes/origin/main",
            "+refs/tags/v*:refs/tags/v*",
        ],
    )


def latest_version_tag(mirror: Path, main_ref: str) -> tuple[Version, str]:
    """Return the highest ``vX.Y.Z`` tag reachable from origin/main."""
    output = git_stdout(mirror, ["tag", "--merged", main_ref, "--list", "v*"])
    candidates: list[tuple[Version, str]] = []
    for tag in output.splitlines():
        match = SEMVER_TAG_RE.match(tag.strip())
        if match:
            version = Version(*(int(group) for group in match.groups()))
            candidates.append((version, tag.strip()))
    if not candidates:
        raise ReleaseError(f"no vX.Y.Z tag is reachable from {main_ref}")
    return max(candidates)


def commits_between(mirror: Path, base: str, head: str) -> list[Commit]:
    output = git_stdout(
        mirror,
        ["log", "--format=%H%x00%s%x00%b%x1e", f"{base}..{head}"],
    )
    return parse_log(output)


def changed_paths_between(mirror: Path, base: str, head: str) -> list[str]:
    output = git_stdout(mirror, ["diff", "--name-only", f"{base}..{head}"])
    return [line.strip() for line in output.splitlines() if line.strip()]


def read_file_at(mirror: Path, commit: str, path: str) -> str:
    return git_stdout(mirror, ["show", f"{commit}:{path}"])


def repo_slug_from_url(url: str) -> str | None:
    """Extract owner/repo from an HTTPS or SSH GitHub URL."""
    patterns = (
        r"^https?://github\.com/([^/]+)/([^/]+?)(?:\.git)?/?$",
        r"^git@github\.com:([^/]+)/([^/]+?)(?:\.git)?/?$",
        r"^ssh://git@github\.com/([^/]+)/([^/]+?)(?:\.git)?/?$",
    )
    for pattern in patterns:
        match = re.match(pattern, url.strip())
        if match:
            return f"{match.group(1)}/{match.group(2)}"
    return None


def ci_state(source_url: str, head_sha: str, cwd: Path) -> tuple[str, str]:
    """Return (state, detail) for ci.yml on origin/main.

    States are ``green``, ``running``, ``red``, or ``unknown``. ``gh`` is tried
    first; the GitHub API is the fallback when ``gh`` is unavailable.
    """
    slug = repo_slug_from_url(source_url)
    runs: list[dict[str, object]] | None = None
    errors: list[str] = []

    gh_command = ["gh", "run", "list"]
    if slug:
        gh_command.extend(["--repo", slug])
    gh_command.extend(
        [
            "--workflow",
            "ci.yml",
            "--branch",
            "main",
            "--limit",
            "10",
            "--json",
            "status,conclusion,headSha,databaseId,url",
        ]
    )
    try:
        result = run_command(gh_command, cwd=cwd, check=False)
        if result.returncode == 0:
            parsed = json.loads(result.stdout or "[]")
            if isinstance(parsed, list):
                runs = [item for item in parsed if isinstance(item, dict)]
        else:
            errors.append(result.stderr.strip() or f"gh exit {result.returncode}")
    except (OSError, ReleaseError, json.JSONDecodeError) as error:
        errors.append(str(error))

    if runs is None and slug:
        try:
            token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
            request = urllib.request.Request(
                "https://api.github.com/repos/"
                f"{slug}/actions/workflows/ci.yml/runs?branch=main&per_page=10",
                headers={
                    "Accept": "application/vnd.github+json",
                    "User-Agent": "painit-release-next",
                },
            )
            if token:
                request.add_header("Authorization", f"Bearer {token}")
            with urllib.request.urlopen(request, timeout=30) as response:
                payload = json.load(response)
            raw_runs = payload.get("workflow_runs", []) if isinstance(payload, dict) else []
            runs = []
            for run in raw_runs:
                if not isinstance(run, dict):
                    continue
                runs.append(
                    {
                        "status": run.get("status"),
                        "conclusion": run.get("conclusion"),
                        "headSha": run.get("head_sha"),
                        "databaseId": run.get("id"),
                        "url": run.get("html_url"),
                    }
                )
        except (OSError, urllib.error.URLError, json.JSONDecodeError) as error:
            errors.append(str(error))

    if runs is None:
        return "unknown", "; ".join(errors) or "could not query GitHub Actions"

    matching = [run for run in runs if run.get("headSha") == head_sha]
    if not matching:
        return "running", f"no ci.yml run for {head_sha[:7]} yet"
    run = matching[0]
    run_id = run.get("databaseId") or "unknown"
    status = str(run.get("status") or "unknown")
    if status != "completed":
        return "running", f"ci.yml run {run_id} is {status}"
    conclusion = str(run.get("conclusion") or "unknown")
    if conclusion != "success":
        return "red", f"ci.yml run {run_id} concluded {conclusion}"
    return "green", f"ci.yml run {run_id} passed"


def owner_identity(repo_root: Path) -> tuple[str, str]:
    """Read the owner's git identity; never fall back to a tool name."""
    name = git(repo_root, ["config", "user.name"], check=False).stdout.strip()
    email = git(repo_root, ["config", "user.email"], check=False).stdout.strip()
    if not name or not email:
        raise ReleaseError("git user.name and user.email must be configured")
    return name, email


def add_worktree(mirror: Path, release_home: Path, commit: str) -> tuple[Path, Path]:
    """Create a disposable detached worktree and return (temp_dir, worktree)."""
    release_home.mkdir(parents=True, exist_ok=True)
    temp_dir = Path(tempfile.mkdtemp(prefix="release-worktree-", dir=release_home))
    worktree = temp_dir / "tree"
    git(mirror, ["worktree", "add", "--detach", str(worktree), commit])
    return temp_dir, worktree


def remove_worktree(mirror: Path, temp_dir: Path, worktree: Path) -> None:
    git(mirror, ["worktree", "remove", "--force", str(worktree)], check=False)
    shutil.rmtree(temp_dir, ignore_errors=True)
    git(mirror, ["worktree", "prune"], check=False)


def print_commit_list(commits: Sequence[Commit]) -> None:
    for commit in commits:
        print(f"  {commit.short_sha} {commit.subject}")


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Release the next painit PATCH or MINOR version from Conventional "
            "Commits on origin/main using an isolated bare mirror."
        )
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="print the planned release, commits, and changelog diff without pushing",
    )
    parser.add_argument(
        "--status",
        action="store_true",
        help="report whether a release is due without changing anything",
    )
    parser.add_argument(
        "--version",
        metavar="VERSION",
        help="override the computed version (vX.Y.Z or X.Y.Z)",
    )
    parser.add_argument(
        "--allow-major",
        action="store_true",
        help="allow an explicit MAJOR version override",
    )
    parser.add_argument(
        "--repo-url",
        help="override the source repository URL (defaults to origin of this checkout)",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    args = build_arg_parser().parse_args(argv)
    script_dir = Path(__file__).resolve().parent
    repo_root = script_dir.parent
    release_home = Path(
        os.environ.get("PAINIT_RELEASE_HOME", str(Path.home() / ".painit" / "releases"))
    ).expanduser()
    mirror = release_home / "source.git"
    source_url = args.repo_url or os.environ.get("PAINIT_RELEASE_SOURCE_URL") or get_origin_url(repo_root)

    try:
        ensure_mirror(mirror, source_url)
        main_ref = "refs/remotes/origin/main"
        head_sha = git_stdout(mirror, ["rev-parse", main_ref])
        latest_version, latest_tag = latest_version_tag(mirror, main_ref)
        tag_sha = git_stdout(mirror, ["rev-parse", f"{latest_tag}^{{commit}}"])
        workspace_version = read_workspace_version(read_file_at(mirror, head_sha, "Cargo.toml"))

        if workspace_version < latest_version:
            raise ReleaseError(
                f"workspace version {workspace_version} is behind latest tag {latest_tag}"
            )
        if workspace_version > latest_version:
            message = (
                f"workspace version {workspace_version} is ahead of latest tag "
                f"{latest_tag}; publish the {workspace_version.tag()} baseline tag first"
            )
            if args.status or args.dry_run:
                print(f"Latest tag: {latest_tag}")
                print(f"origin/main: {head_sha[:7]}")
                print(f"Workspace version: {workspace_version}")
                commits = commits_between(mirror, tag_sha, head_sha)
                print(f"Commits since {latest_tag}: {len(commits)}")
                if args.dry_run and commits:
                    paths = changed_paths_between(mirror, tag_sha, head_sha)
                    print("New commits:")
                    print_commit_list(commits)
                    print(
                        "App-affecting changes: "
                        + ("no" if is_docs_ci_test_only(paths) else "yes")
                    )
                print(f"No release due: {message}")
                return 0
            # Fail loudly: periodic runs cannot recover from this by themselves.
            raise ReleaseError(message)

        commits = commits_between(mirror, tag_sha, head_sha)
        paths = changed_paths_between(mirror, tag_sha, head_sha)

        if args.status:
            print(f"Latest tag: {latest_tag}")
            print(f"origin/main: {head_sha[:7]}")
            print(f"Commits since {latest_tag}: {len(commits)}")
            if not commits:
                print(f"No release due: no new commits since {latest_tag}")
                return 0
            print(
                "App-affecting changes: "
                + ("no" if is_docs_ci_test_only(paths) else "yes")
            )
            try:
                decision = decide_release(latest_version, commits, paths)
            except BreakingChangeError as error:
                print(f"No automatic release due: {error}")
                return 0
            if isinstance(decision, NoRelease):
                print(f"No release due: {decision.reason}")
                return 0
            state, detail = ci_state(source_url, head_sha, repo_root)
            print(f"CI on main: {state} ({detail})")
            print(f"Release due: {decision.version.tag()} ({decision.bump})")
            return 0

        if not commits:
            print(f"No release due: no new commits since {latest_tag}")
            return 0
        if is_docs_ci_test_only(paths):
            print("No release due: all new commits are documentation, CI, or test changes")
            return 0

        state, detail = ci_state(source_url, head_sha, repo_root)
        if state in ("running", "red"):
            print(f"No release due: {detail}")
            return 0
        if state == "unknown":
            if args.dry_run:
                print(f"Warning: could not confirm CI on main is green ({detail})")
            else:
                print(f"No release due: could not confirm CI on main is green ({detail})")
                return 0

        breaking = [commit for commit in commits if is_breaking(commit)]
        if args.version:
            target = parse_version(args.version)
            if target <= latest_version:
                raise ReleaseError(
                    f"--version {target} must be greater than latest tag {latest_tag}"
                )
            if target.major > latest_version.major:
                if not args.allow_major:
                    raise ReleaseError(
                        f"MAJOR release {target} requires --allow-major (owner approval)"
                    )
                bump = "major"
            else:
                if breaking:
                    raise BreakingChangeError(
                        "breaking changes require a MAJOR version and --allow-major"
                    )
                bump = "minor" if target.minor > latest_version.minor else "patch"
        else:
            target, bump = derive_next_version(latest_version, commits)

        if args.dry_run:
            print(f"Planned release: {target.tag()} ({bump})")
            print(f"Latest tag: {latest_tag}")
            print(f"origin/main: {head_sha[:7]}")
            print("Commits:")
            print_commit_list(commits)
            print(f"CI on main: {state} ({detail})")

        temp_dir, worktree = add_worktree(mirror, release_home, head_sha)
        try:
            cargo_path = worktree / "Cargo.toml"
            lock_path = worktree / "Cargo.lock"
            changelog_path = worktree / "CHANGELOG.md"
            old_cargo = cargo_path.read_text(encoding="utf-8")
            old_lock = lock_path.read_text(encoding="utf-8")
            old_changelog = changelog_path.read_text(encoding="utf-8")

            package_names = discover_workspace_packages(worktree)
            dependency_names = workspace_dependency_names(old_cargo, package_names)
            new_cargo = rewrite_cargo_toml(
                old_cargo, workspace_version, target, dependency_names
            )
            new_lock = rewrite_cargo_lock(
                old_lock, workspace_version, target, package_names
            )
            new_changelog = update_changelog(
                old_changelog, target, dt.date.today().isoformat(), commits
            )

            atomic_write_many(
                {
                    cargo_path: new_cargo,
                    lock_path: new_lock,
                    changelog_path: new_changelog,
                }
            )

            if args.dry_run:
                diff = git_stdout(None, ["diff", "--", "CHANGELOG.md"], cwd=worktree)
                print("Changelog diff:")
                print(diff if diff else "(no changelog diff)")
                return 0

            name, email = owner_identity(repo_root)
            git(worktree, ["add", "Cargo.toml", "Cargo.lock", "CHANGELOG.md"])
            git(
                worktree,
                [
                    "-c",
                    f"user.name={name}",
                    "-c",
                    f"user.email={email}",
                    "commit",
                    "-m",
                    f"chore(release): {target.tag()}",
                ],
            )
            git(
                worktree,
                [
                    "-c",
                    f"user.name={name}",
                    "-c",
                    f"user.email={email}",
                    "tag",
                    "-a",
                    target.tag(),
                    "-m",
                    f"painit {target}",
                ],
            )
            # One atomic push: main must never carry a release without its tag.
            git(
                worktree,
                [
                    "push",
                    "--atomic",
                    "origin",
                    "HEAD:refs/heads/main",
                    f"refs/tags/{target.tag()}",
                ],
            )
            print(f"Released {target.tag()} ({bump})")
            print(f"Tag: {target.tag()} -> chore(release): {target.tag()}")
            return 0
        finally:
            remove_worktree(mirror, temp_dir, worktree)
    except ReleaseError as error:
        print(f"release-next: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
