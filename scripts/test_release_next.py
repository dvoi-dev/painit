#!/usr/bin/env python3
"""Unit tests for scripts/release-next.py."""

from __future__ import annotations

import contextlib
import io
import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPT_PATH = Path(__file__).with_name("release-next.py")
SPEC = importlib.util.spec_from_file_location("release_next", SCRIPT_PATH)
if SPEC is None or SPEC.loader is None:
    raise RuntimeError("could not load scripts/release-next.py")
release_next = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = release_next
SPEC.loader.exec_module(release_next)

Version = release_next.Version
Commit = release_next.Commit

WORKSPACE_PACKAGES = (
    "painit-app",
    "painit-core",
    "painit-highlight",
    "painit-platform",
    "painit-plugin-host",
    "painit-rich",
    "painit-ui",
)
WORKSPACE_DEPENDENCIES = tuple(
    name for name in WORKSPACE_PACKAGES if name != "painit-app"
)


def write_workspace(root: Path, names: tuple[str, ...] = WORKSPACE_PACKAGES) -> None:
    """Write a Cargo.toml with the given workspace members and their manifests."""
    for name in names:
        crate = root / "crates" / name
        crate.mkdir(parents=True, exist_ok=True)
        (crate / "Cargo.toml").write_text(
            f'[package]\nname = "{name}"\nversion.workspace = true\n',
            encoding="utf-8",
        )


def commit(subject: str, body: str = "", sha: str = "abcdef1234567890") -> Commit:
    return Commit(sha=sha, subject=subject, body=body)


class VersionCalculationTests(unittest.TestCase):
    def test_feat_bumps_patch_before_1_0(self) -> None:
        latest = Version(0, 10, 4)
        decision = release_next.decide_release(
            latest,
            [commit("feat(editor): add outline folding"), commit("fix: keep caret")],
            ["crates/painit-ui/src/editor.rs"],
        )
        self.assertIsInstance(decision, release_next.ReleaseDecision)
        self.assertEqual(decision.version, Version(0, 10, 5))
        self.assertEqual(decision.bump, "patch")

    def test_release_minor_footer_bumps_minor(self) -> None:
        for body in ("Release: minor", "Adds a Git modal.\n\nRelease: Minor\nRefs: #1"):
            with self.subTest(body=body):
                self.assertEqual(
                    release_next.derive_next_version(
                        Version(0, 10, 4),
                        [commit("fix: keep caret"), commit("feat(git): add Git manager", body)],
                    ),
                    (Version(0, 11, 0), "minor"),
                )

    def test_release_minor_in_prose_is_ignored(self) -> None:
        for body in ("Explain the Release: minor footer.", "Release: minor fixes only"):
            with self.subTest(body=body):
                self.assertEqual(
                    release_next.derive_next_version(
                        Version(0, 10, 4), [commit("feat: add toggle", body)]
                    ),
                    (Version(0, 10, 5), "patch"),
                )

    def test_feat_bumps_minor_from_1_0(self) -> None:
        self.assertEqual(
            release_next.derive_next_version(Version(1, 2, 3), [commit("feat: add toggle")]),
            (Version(1, 3, 0), "minor"),
        )

    def test_minor_footer_does_not_allow_a_breaking_change(self) -> None:
        with self.assertRaises(release_next.BreakingChangeError):
            release_next.derive_next_version(
                Version(0, 10, 0), [commit("feat!: rewrite storage", "Release: minor")]
            )

    def test_fix_bumps_patch(self) -> None:
        latest = Version(0, 10, 4)
        decision = release_next.decide_release(
            latest,
            [commit("fix(core): avoid indexing hidden files"), commit("perf: speed up scan")],
            ["crates/painit-core/src/lib.rs"],
        )
        self.assertIsInstance(decision, release_next.ReleaseDecision)
        self.assertEqual(decision.version, Version(0, 10, 5))
        self.assertEqual(decision.bump, "patch")

    def test_breaking_change_bang_is_refused(self) -> None:
        with self.assertRaises(release_next.BreakingChangeError):
            release_next.decide_release(
                Version(0, 10, 0),
                [commit("feat(settings)!: rename every key")],
                ["crates/painit-core/src/settings.rs"],
            )

    def test_breaking_change_footer_is_refused(self) -> None:
        with self.assertRaises(release_next.BreakingChangeError):
            release_next.derive_next_version(
                Version(0, 10, 0),
                [commit("feat: rewrite storage", "BREAKING CHANGE: old vault layout is gone")],
            )

    def test_docs_ci_test_only_is_skipped(self) -> None:
        decision = release_next.decide_release(
            Version(0, 10, 0),
            [commit("docs: update guide"), commit("ci: extend workflow")],
            [
                "docs/user/README.md",
                "README.md",
                "LICENSE",
                ".github/workflows/ci.yml",
                "tests/fixtures/vault/a.md",
                "crates/painit-ui/src/workspace_view/tests.rs",
            ],
        )
        self.assertIsInstance(decision, release_next.NoRelease)
        self.assertIn("documentation", decision.reason)

    def test_no_commits_is_up_to_date(self) -> None:
        decision = release_next.decide_release(Version(0, 10, 0), [], [])
        self.assertIsInstance(decision, release_next.NoRelease)
        self.assertIn("no new commits", decision.reason)

    def test_app_change_in_docs_only_commit_is_not_skipped(self) -> None:
        decision = release_next.decide_release(
            Version(0, 10, 0),
            [commit("docs: mention new flag")],
            ["docs/user/README.md", "crates/painit-app/src/main.rs"],
        )
        self.assertIsInstance(decision, release_next.ReleaseDecision)
        self.assertEqual(decision.bump, "patch")


class CargoTomlTests(unittest.TestCase):
    def test_rewrite_updates_workspace_and_all_painit_dependencies(self) -> None:
        text = """[workspace]
members = ["crates/*"]

[workspace.package]
version = "0.10.0"
edition = "2024"

[workspace.dependencies]
painit-core = { version = "0.10.0", path = "crates/painit-core" }
painit-highlight = { version = "0.10.0", path = "crates/painit-highlight" }
painit-platform = { version = "0.10.0", path = "crates/painit-platform" }
painit-plugin-host = { version = "0.10.0", path = "crates/painit-plugin-host" }
painit-rich = { version = "0.10.0", path = "crates/painit-rich" }
painit-ui = { version = "0.10.0", path = "crates/painit-ui" }
serde = "1.0"
"""
        updated = release_next.rewrite_cargo_toml(
            text,
            Version(0, 10, 0),
            Version(0, 11, 0),
            frozenset(WORKSPACE_DEPENDENCIES),
        )
        self.assertIn('[workspace.package]\nversion = "0.11.0"', updated)
        for name in WORKSPACE_DEPENDENCIES:
            self.assertIn(f'{name} = {{ version = "0.11.0"', updated)
        self.assertNotIn("0.10.0", updated)
        self.assertIn('serde = "1.0"', updated)

    def test_rewrite_rejects_a_stale_version(self) -> None:
        text = """[workspace.package]
version = "0.9.0"

[workspace.dependencies]
painit-core = { version = "0.9.0", path = "crates/painit-core" }
painit-highlight = { version = "0.9.0", path = "crates/painit-highlight" }
painit-platform = { version = "0.9.0", path = "crates/painit-platform" }
painit-plugin-host = { version = "0.9.0", path = "crates/painit-plugin-host" }
painit-rich = { version = "0.9.0", path = "crates/painit-rich" }
painit-ui = { version = "0.9.0", path = "crates/painit-ui" }
"""
        with self.assertRaises(release_next.ReleaseError):
            release_next.rewrite_cargo_toml(
                text,
                Version(0, 10, 0),
                Version(0, 11, 0),
                frozenset(WORKSPACE_DEPENDENCIES),
            )

    def test_discovers_every_workspace_member(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_workspace(root)
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers = ["crates/*"]\n', encoding="utf-8"
            )
            self.assertEqual(
                release_next.discover_workspace_packages(root),
                frozenset(WORKSPACE_PACKAGES),
            )

    def test_workspace_dependencies_only_include_path_crates(self) -> None:
        text = (
            '[workspace.dependencies]\n'
            'painit-core = { version = "0.10.0", path = "crates/painit-core" }\n'
            'painit-highlight = { version = "0.10.0", path = "crates/painit-highlight" }\n'
            'serde = "1.0"\n'
        )
        self.assertEqual(
            release_next.workspace_dependency_names(
                text, frozenset({"painit-core", "painit-highlight"})
            ),
            frozenset({"painit-core", "painit-highlight"}),
        )


class CargoLockTests(unittest.TestCase):
    def lock_text(self) -> str:
        packages = "\n".join(
            f'[[package]]\nname = "{name}"\nversion = "0.10.0"\ndependencies = []\n'
            for name in WORKSPACE_PACKAGES
        )
        return (
            'version = 4\n\n'
            + packages
            + '[[package]]\nname = "serde"\nversion = "1.0.200"\n'
        )

    def test_rewrite_changes_only_workspace_packages(self) -> None:
        updated = release_next.rewrite_cargo_lock(
            self.lock_text(),
            Version(0, 10, 0),
            Version(0, 11, 0),
            frozenset(WORKSPACE_PACKAGES),
        )
        self.assertNotIn('version = "0.10.0"', updated)
        for name in WORKSPACE_PACKAGES:
            self.assertIn(f'name = "{name}"\nversion = "0.11.0"', updated)
        self.assertIn('name = "serde"\nversion = "1.0.200"', updated)

    def test_rewrite_reports_missing_package(self) -> None:
        text = self.lock_text().replace('name = "painit-rich"\n', 'name = "other"\n')
        with self.assertRaises(release_next.ReleaseError):
            release_next.rewrite_cargo_lock(
                text,
                Version(0, 10, 0),
                Version(0, 11, 0),
                frozenset(WORKSPACE_PACKAGES),
            )


class ChangelogTests(unittest.TestCase):
    def test_generates_release_section_and_resets_unreleased(self) -> None:
        changelog = """# Changelog

## [Unreleased]

### Added

- Manual note about a setting.

## [0.10.0] - 2026-12-20

### Added

- Previous release.
"""
        commits = [
            commit("feat(cli): add a query flag", sha="111111111111"),
            commit("fix(core): stop duplicating links", sha="222222222222"),
            commit("perf(index): avoid extra scans", sha="333333333333"),
            commit("chore(release): v0.11.0", sha="444444444444"),
        ]
        updated = release_next.update_changelog(
            changelog, Version(0, 11, 0), "2026-12-21", commits
        )
        self.assertIn("## [Unreleased]\n\n## [0.11.0] - 2026-12-21", updated)
        self.assertIn("- Manual note about a setting.", updated)
        self.assertIn("### Added\n\n- Manual note about a setting.\n- cli: add a query flag (1111111)", updated)
        self.assertIn("### Fixed\n\n- core: stop duplicating links (2222222)", updated)
        self.assertIn("### Performance\n\n- index: avoid extra scans (3333333)", updated)
        self.assertNotIn("4444444", updated)
        self.assertIn("## [0.10.0] - 2026-12-20", updated)
        unreleased = updated.split("## [Unreleased]", 1)[1].split("## [0.11.0]", 1)[0]
        self.assertEqual(unreleased.strip(), "")

    def test_manual_entry_is_not_duplicated_by_its_commit(self) -> None:
        changelog = """# Changelog

## [Unreleased]

### Changed

- license: switch the project to MIT

## [0.10.0] - 2026-12-20

### Added

- Previous release.
"""
        commits = [
            commit("chore(license): switch the project to MIT", sha="76f3c8491e9d")
        ]
        updated = release_next.update_changelog(
            changelog, Version(0, 11, 0), "2026-12-21", commits
        )
        self.assertEqual(updated.count("switch the project to MIT"), 1)
        self.assertNotIn("76f3c84", updated)

    def test_empty_release_notes_are_refused(self) -> None:
        changelog = "# Changelog\n\n## [Unreleased]\n\n## [0.10.0] - 2026-12-20\n"
        with self.assertRaises(release_next.ReleaseError):
            release_next.update_changelog(changelog, Version(0, 11, 0), "2026-12-21", [])

    def test_path_justified_release_lists_otherwise_skipped_commits(self) -> None:
        changelog = "# Changelog\n\n## [Unreleased]\n\n## [0.10.0] - 2026-12-20\n"
        for subject in (
            "ci: tighten repository checks",
            "style: cargo fmt",
            "docs: explain the flag",
            "test: cover the parser",
        ):
            with self.subTest(subject=subject):
                commits = [
                    commit(subject, sha="555555555555"),
                    commit("chore(release): v0.10.0", sha="444444444444"),
                ]
                decision = release_next.decide_release(
                    Version(0, 10, 0), commits, ["scripts/check-repo.sh"]
                )
                self.assertIsInstance(decision, release_next.ReleaseDecision)
                updated = release_next.update_changelog(
                    changelog, decision.version, "2026-12-21", commits
                )
                self.assertIn("### Changed", updated)
                self.assertIn("(5555555)", updated)
                self.assertNotIn("4444444", updated)

    def test_skipped_types_stay_hidden_next_to_a_listed_change(self) -> None:
        changelog = "# Changelog\n\n## [Unreleased]\n\n## [0.10.0] - 2026-12-20\n"
        updated = release_next.update_changelog(
            changelog,
            Version(0, 10, 1),
            "2026-12-21",
            [commit("fix: keep caret"), commit("style: cargo fmt", sha="555555555555")],
        )
        self.assertNotIn("cargo fmt", updated)


class HelpersTests(unittest.TestCase):
    def test_parse_log_reads_subject_and_body(self) -> None:
        output = (
            "aaaaaaa1111111111111111111111111111111111\x00feat(core): add thing\x00"
            "body line\x1e\n"
            "bbbbbbb2222222222222222222222222222222222\x00fix: repair thing\x00\x1e\n"
        )
        commits = release_next.parse_log(output)
        self.assertEqual(len(commits), 2)
        self.assertEqual(commits[0].subject, "feat(core): add thing")
        self.assertEqual(commits[0].body, "body line")
        self.assertEqual(commits[1].kind, "fix")

    def test_repo_slug_parses_common_remotes(self) -> None:
        self.assertEqual(
            release_next.repo_slug_from_url("https://github.com/dvoi-dev/painit.git"),
            "dvoi-dev/painit",
        )
        self.assertEqual(
            release_next.repo_slug_from_url("git@github.com:dvoi-dev/painit.git"),
            "dvoi-dev/painit",
        )


class PublishIdentityTests(unittest.TestCase):
    """Publishing uses the owner identity even without any ambient Git identity."""

    def git(self, *args: str, cwd: Path | None = None) -> str:
        assert self.tmp is not None
        env = {
            "PATH": os.environ.get("PATH", ""),
            "HOME": str(self.tmp),
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_TERMINAL_PROMPT": "0",
        }
        result = subprocess.run(
            ["git", *args],
            cwd=cwd,
            env=env,
            check=True,
            capture_output=True,
            text=True,
        )
        return result.stdout.strip()

    def build_remote(self, tmp: Path) -> tuple[Path, Path]:
        """A local origin one feat commit past v0.10.0, and its clone."""
        self.tmp = tmp
        origin = tmp / "origin.git"
        work = tmp / "work"
        self.git("init", "--bare", "--initial-branch=main", str(origin))
        self.git("init", "--initial-branch=main", str(work))
        self.git("remote", "add", "origin", str(origin), cwd=work)

        write_workspace(work)
        dependencies = "\n".join(
            f'{name} = {{ version = "0.10.0", path = "crates/{name}" }}'
            for name in WORKSPACE_DEPENDENCIES
        )
        (work / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["crates/*"]\n\n'
            '[workspace.package]\nversion = "0.10.0"\n\n'
            f"[workspace.dependencies]\n{dependencies}\n",
            encoding="utf-8",
        )
        packages = "\n".join(
            f'[[package]]\nname = "{name}"\nversion = "0.10.0"\n'
            for name in WORKSPACE_PACKAGES
        )
        (work / "Cargo.lock").write_text(f"version = 4\n\n{packages}", encoding="utf-8")
        (work / "CHANGELOG.md").write_text(
            "# Changelog\n\n## [Unreleased]\n\n## [0.10.0] - 2026-12-20\n",
            encoding="utf-8",
        )
        setup = [
            "-c",
            "user.name=Setup",
            "-c",
            "user.email=setup@example.com",
        ]
        self.git("add", "-A", cwd=work)
        self.git(*setup, "commit", "-m", "chore: initial", cwd=work)
        self.git(*setup, "tag", "-a", "v0.10.0", "-m", "painit 0.10.0", cwd=work)
        self.git("push", "origin", "main", "v0.10.0", cwd=work)

        (work / "feature.txt").write_text("feature\n", encoding="utf-8")
        self.git("add", "feature.txt", cwd=work)
        self.git(*setup, "commit", "-m", "feat(core): add a feature", cwd=work)
        self.git("push", "origin", "main", cwd=work)
        return origin, work

    def release(self, tmp: Path, origin: Path, *args: str) -> tuple[int, str]:
        output = io.StringIO()
        env = {
            "PAINIT_RELEASE_HOME": str(tmp / "release-home"),
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
        }
        with (
            mock.patch.dict(os.environ, env),
            mock.patch.object(
                release_next,
                "owner_identity",
                return_value=("Owner Name", "owner@example.com"),
            ),
            mock.patch.object(release_next, "ci_state", return_value=("green", "test")),
            contextlib.redirect_stdout(output),
            contextlib.redirect_stderr(output),
        ):
            code = release_next.main(["--repo-url", str(origin), *args])
        return code, output.getvalue()

    def test_publish_creates_annotated_tag_without_ambient_identity(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            origin, _ = self.build_remote(tmp)
            code, output = self.release(tmp, origin)

            self.assertEqual(code, 0, output)
            self.assertEqual(
                self.git("--git-dir", str(origin), "cat-file", "-t", "v0.10.1"),
                "tag",
            )
            self.assertEqual(
                self.git("--git-dir", str(origin), "log", "-1", "--format=%s", "main"),
                "chore(release): v0.10.1",
            )
            self.assertIn(
                "owner@example.com",
                self.git(
                    "--git-dir",
                    str(origin),
                    "for-each-ref",
                    "--format=%(taggeremail)",
                    "refs/tags/v0.10.1",
                ),
            )
            self.assertIn(
                'version = "0.10.1"',
                self.git("--git-dir", str(origin), "show", "main:Cargo.toml"),
            )

    def test_rejected_tag_leaves_main_untouched_and_is_retried(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            origin, _ = self.build_remote(tmp)
            before = self.git("--git-dir", str(origin), "rev-parse", "main")
            hook = origin / "hooks" / "update"
            hook.write_text(
                '#!/bin/sh\ncase "$1" in refs/tags/*) exit 1 ;; esac\n', encoding="utf-8"
            )
            hook.chmod(0o755)

            code, output = self.release(tmp, origin)

            self.assertEqual(code, 1, output)
            self.assertEqual(self.git("--git-dir", str(origin), "rev-parse", "main"), before)

            hook.unlink()
            code, output = self.release(tmp, origin)
            self.assertEqual(code, 0, output)
            self.assertEqual(
                self.git("--git-dir", str(origin), "cat-file", "-t", "v0.10.1"), "tag"
            )

    def test_untagged_workspace_version_fails_outside_inspection(self) -> None:
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            origin, work = self.build_remote(tmp)
            manifest = work / "Cargo.toml"
            manifest.write_text(
                manifest.read_text(encoding="utf-8").replace("0.10.0", "0.10.1"),
                encoding="utf-8",
            )
            self.git(
                "-c", "user.name=Setup", "-c", "user.email=setup@example.com",
                "commit", "-am", "chore(release): v0.10.1", cwd=work,
            )
            self.git("push", "origin", "main", cwd=work)

            code, output = self.release(tmp, origin)
            self.assertEqual(code, 1, output)
            self.assertIn("ahead of latest tag", output)
            for flag in ("--status", "--dry-run"):
                with self.subTest(flag=flag):
                    code, output = self.release(tmp, origin, flag)
                    self.assertEqual(code, 0, output)
                    self.assertIn("No release due", output)


if __name__ == "__main__":
    unittest.main()
