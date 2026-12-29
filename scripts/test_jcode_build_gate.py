#!/usr/bin/env python3
"""Unit tests for jcode_build_gate.py."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import jcode_build_gate as gate  # noqa: E402


class ClassifyTest(unittest.TestCase):
    def test_test_command(self) -> None:
        self.assertEqual(gate.classify("justrust test -p painit-ui --lib"), "test")

    def test_compile_commands(self) -> None:
        for command in (
            "justrust check -p painit-core",
            "justrust build --release",
            "justrust clippy --workspace",
            "cargo check -p painit-ui",
            "cd crates && justrust build",
        ):
            with self.subTest(command=command):
                self.assertEqual(gate.classify(command), "compile")

    def test_fmt(self) -> None:
        self.assertEqual(gate.classify("cargo fmt --all"), "fmt")

    def test_check_repo_script_is_not_throttled(self) -> None:
        self.assertIsNone(gate.classify("./scripts/check-repo.sh"))

    def test_ignores_non_build_commands(self) -> None:
        for command in (
            "git status --short",
            "justrust log --tail 50",
            "justrust show",
            "rg 'cargo test' crates",
            "cat Cargo.toml",
        ):
            with self.subTest(command=command):
                self.assertIsNone(gate.classify(command))


class RouteTest(unittest.TestCase):
    def test_test_runs_locally(self) -> None:
        self.assertEqual(
            gate.route_command("justrust test -p painit-ui --lib"),
            'justrust test --local="tests run locally" -p painit-ui --lib',
        )

    def test_compile_commands_run_hosted(self) -> None:
        self.assertEqual(
            gate.route_command("justrust check -p painit-core"),
            "justrust check --remote -p painit-core",
        )
        self.assertEqual(
            gate.route_command("justrust build --release"),
            "justrust build --remote --release",
        )
        self.assertEqual(
            gate.route_command("justrust clippy --workspace"),
            "justrust clippy --remote --workspace",
        )

    def test_explicit_routing_is_kept(self) -> None:
        for command in (
            "justrust test --local=needs-gpu -p painit-ui",
            "justrust build --remote",
            "justrust check --auto",
            "JUSTRUST_REMOTE=off justrust build",
        ):
            with self.subTest(command=command):
                self.assertEqual(gate.route_command(command), command)

    def test_leaves_other_commands_alone(self) -> None:
        for command in (
            "cargo fmt --all",
            "justrust log --tail 20",
            "git commit -m 'justrust build fix'",
        ):
            with self.subTest(command=command):
                self.assertEqual(gate.route_command(command), command)


class DecideTest(unittest.TestCase):
    def test_first_run_is_allowed(self) -> None:
        allowed, reason = gate.decide("test", "justrust test", {}, "fp", 100.0)
        self.assertTrue(allowed)
        self.assertEqual(reason, "")

    def test_unchanged_tree_after_green_run_is_denied(self) -> None:
        state = {
            "edits": 3,
            "last_build": {
                "at": 10.0,
                "ok": True,
                "fingerprint": "fp",
                "edits_at": 3,
            },
        }
        allowed, reason = gate.decide("test", "justrust test", state, "fp", 500.0)
        self.assertFalse(allowed)
        self.assertIn("Nothing in crates/", reason)

    def test_failed_run_can_be_retried(self) -> None:
        state = {
            "edits": 3,
            "last_build": {
                "at": 10.0,
                "ok": False,
                "fingerprint": "fp",
                "edits_at": 3,
            },
        }
        allowed, _ = gate.decide("compile", "justrust check", state, "fp", 11.0)
        self.assertTrue(allowed)

    def test_one_edit_after_green_run_is_denied(self) -> None:
        state = {
            "edits": 4,
            "last_build": {
                "at": 100.0,
                "ok": True,
                "fingerprint": "fp1",
                "edits_at": 3,
            },
        }
        allowed, reason = gate.decide("compile", "justrust check", state, "fp2", 110.0)
        self.assertFalse(allowed)
        self.assertIn("only one", reason)

    def test_batched_edits_after_green_run_are_allowed(self) -> None:
        state = {
            "edits": 5,
            "last_build": {
                "at": 100.0,
                "ok": True,
                "fingerprint": "fp1",
                "edits_at": 3,
            },
        }
        allowed, _ = gate.decide("compile", "justrust check", state, "fp2", 110.0)
        self.assertTrue(allowed)

    def test_old_green_run_allows_one_edit(self) -> None:
        state = {
            "edits": 4,
            "last_build": {
                "at": 100.0,
                "ok": True,
                "fingerprint": "fp1",
                "edits_at": 3,
            },
        }
        allowed, _ = gate.decide("test", "justrust test", state, "fp2", 400.0)
        self.assertTrue(allowed)

    def test_force_marker_skips_throttle(self) -> None:
        state = {
            "edits": 3,
            "last_build": {"at": 10.0, "ok": True, "fingerprint": "fp", "edits_at": 3},
        }
        allowed, _ = gate.decide(
            "test", "JCODE_BUILD_NOW=1 justrust test", state, "fp", 12.0
        )
        self.assertTrue(allowed)

    def test_fmt_without_edit_is_denied(self) -> None:
        state = {"edits": 2, "last_fmt": {"at": 10.0, "edits_at": 2}}
        allowed, reason = gate.decide("fmt", "cargo fmt --all", state, "fp", 500.0)
        self.assertFalse(allowed)
        self.assertIn("Nothing changed", reason)

    def test_fmt_after_one_edit_is_denied_when_recent(self) -> None:
        state = {"edits": 3, "last_fmt": {"at": 10.0, "edits_at": 2}}
        allowed, _ = gate.decide("fmt", "cargo fmt --all", state, "fp", 20.0)
        self.assertFalse(allowed)

    def test_fmt_after_batch_is_allowed(self) -> None:
        state = {"edits": 4, "last_fmt": {"at": 10.0, "edits_at": 2}}
        allowed, _ = gate.decide("fmt", "cargo fmt --all", state, "fp", 20.0)
        self.assertTrue(allowed)


class HookProcessTest(unittest.TestCase):
    """Run the hook as a process the way Jcode does."""

    def setUp(self) -> None:
        self.state_dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.state_dir.cleanup)

    def run_hook(self, mode: str, payload: dict, tool: str, status: str = "ok") -> str:
        env = dict(os.environ)
        env.update(
            {
                "XDG_STATE_HOME": self.state_dir.name,
                "JCODE_HOOK_SESSION_ID": "session-test",
                "JCODE_HOOK_TOOL_NAME": tool,
                "JCODE_HOOK_CWD": str(gate.REPO_ROOT),
                "JCODE_HOOK_STATUS": status,
            }
        )
        result = subprocess.run(
            [sys.executable, str(Path(gate.__file__)), mode],
            input=json.dumps(payload),
            capture_output=True,
            text=True,
            env=env,
            check=True,
        )
        return result.stdout

    def test_routes_test_command(self) -> None:
        out = self.run_hook(
            "pre", {"command": "justrust test -p painit-core --lib"}, "bash"
        )
        payload = json.loads(out)["hookSpecificOutput"]["updatedInput"]
        self.assertEqual(
            payload["command"],
            'justrust test --local="tests run locally" -p painit-core --lib',
        )

    def test_denies_repeat_after_green_run(self) -> None:
        command = "justrust check -p painit-core"
        self.run_hook("post", {"command": command}, "bash", status="ok")
        out = self.run_hook("pre", {"command": command}, "bash")
        decision = json.loads(out)["hookSpecificOutput"]
        self.assertEqual(decision["permissionDecision"], "deny")
        self.assertIn("Nothing in crates/", decision["permissionDecisionReason"])

    def test_failed_run_is_not_denied(self) -> None:
        command = "justrust check -p painit-core"
        self.run_hook("post", {"command": command}, "bash", status="error")
        out = self.run_hook("pre", {"command": command}, "bash")
        payload = json.loads(out)["hookSpecificOutput"]
        self.assertNotIn("permissionDecision", payload)
        self.assertIn("--remote", payload["updatedInput"]["command"])

    def test_outside_repo_is_untouched(self) -> None:
        env = dict(os.environ)
        env.update(
            {
                "XDG_STATE_HOME": self.state_dir.name,
                "JCODE_HOOK_SESSION_ID": "session-test",
                "JCODE_HOOK_TOOL_NAME": "bash",
                "JCODE_HOOK_CWD": tempfile.gettempdir(),
            }
        )
        result = subprocess.run(
            [sys.executable, str(Path(gate.__file__)), "pre"],
            input=json.dumps({"command": "justrust test"}),
            capture_output=True,
            text=True,
            env=env,
            check=True,
        )
        self.assertEqual(result.stdout, "")

    def test_post_reads_tool_input_from_env(self) -> None:
        env = dict(os.environ)
        env.update(
            {
                "XDG_STATE_HOME": self.state_dir.name,
                "JCODE_HOOK_SESSION_ID": "session-test",
                "JCODE_HOOK_TOOL_NAME": "bash",
                "JCODE_HOOK_CWD": str(gate.REPO_ROOT),
                "JCODE_HOOK_STATUS": "error",
                "JCODE_HOOK_TOOL_INPUT": json.dumps(
                    {"command": "justrust check -p painit-core"}
                ),
            }
        )
        subprocess.run(
            [sys.executable, str(Path(gate.__file__)), "post"],
            input="",
            capture_output=True,
            text=True,
            env=env,
            check=True,
        )
        state_path = (
            Path(self.state_dir.name) / "jcode-build-gate" / "session-test.json"
        )
        state = json.loads(state_path.read_text(encoding="utf-8"))
        self.assertFalse(state["last_build"]["ok"])

    def test_source_edit_counts(self) -> None:
        state_path = (
            Path(self.state_dir.name) / "jcode-build-gate" / "session-test.json"
        )
        self.run_hook(
            "pre", {"file_path": "crates/painit-core/src/lib.rs"}, "write"
        )
        self.run_hook("pre", {"file_path": "docs/roadmap.md"}, "write")
        state = json.loads(state_path.read_text(encoding="utf-8"))
        self.assertEqual(state["edits"], 1)


if __name__ == "__main__":
    unittest.main()
