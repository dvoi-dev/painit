#!/usr/bin/env python3
"""Jcode hook that batches and routes agent builds and tests for this repo.

Register it as a Jcode gate and observer in ``~/.jcode/config.toml``::

    [hooks]
    pre_tool  = "python3 /path/to/painit/scripts/jcode_build_gate.py pre"
    post_tool = "python3 /path/to/painit/scripts/jcode_build_gate.py post"

``pre`` runs before every tool call. For bash commands it

* rewrites ``justrust test`` to run locally (``--local="..."``) and
  ``justrust check|build|clippy|zigbuild`` to run hosted (``--remote``),
  unless the command already chooses where to build;
* refuses a compile or test run that would repeat the last one: nothing in
  ``crates/``, ``tests/``, or a ``Cargo.*`` file changed since the last green
  run, or one edit landed right after a green run finished;
* refuses a ``cargo fmt`` run when nothing changed since the last one.

A command that contains ``JCODE_BUILD_NOW=1`` skips the throttle. ``post``
records how the run ended (``JCODE_HOOK_STATUS``) so the next ``pre`` knows
whether a green run is worth protecting. ``pre`` reads the tool input from
stdin, ``post`` from ``JCODE_HOOK_TOOL_INPUT`` (Jcode passes it as an
environment variable there).

The hook is scoped to the repository that contains this script and fails
open: any error, a missing state directory, or an unknown command lets the
tool call through unchanged.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import sys
import time
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent

# A green compile or test younger than this, with fewer than
# MIN_EDITS_BEFORE_RUN edits behind it, is denied: batch the next edits first.
GREEN_WINDOW_SECONDS = 30.0
MIN_EDITS_BEFORE_RUN = 2
# The same window for `cargo fmt`, which is cheap but pointless after one edit.
FMT_WINDOW_SECONDS = 60.0

FORCE_MARKER = "JCODE_BUILD_NOW=1"

LOCAL_TEST_REASON = "tests run locally"

SOURCE_MARKERS = re.compile(r"(crates/|tests/|\.rs\b|Cargo\.(?:toml|lock))")
JUST_SUBCOMMANDS = {
    "check": "compile",
    "test": "test",
    "build": "compile",
    "clippy": "compile",
    "zigbuild": "compile",
    "run": "compile",
    "fmt": "fmt",
}
ROUTED_SUBCOMMANDS = {
    "test": f'--local="{LOCAL_TEST_REASON}"',
    "check": "--remote",
    "build": "--remote",
    "clippy": "--remote",
    "zigbuild": "--remote",
}
ROUTING_FLAGS = ("--local", "--remote", "--auto")
# A segment whose program is justrust (optionally behind env assignments or a
# path), followed by a routable subcommand.
JUST_RUN = re.compile(
    r"^((?:[A-Za-z_][A-Za-z0-9_]*=\S+\s+)*)(\S*justrust)\s+"
    r"(check|test|build|clippy|zigbuild)\b"
)
SEGMENT_SPLIT = re.compile(r"(\s*(?:&&|\|\||;|\||\n)\s*)")


def _state_path() -> Path:
    base = os.environ.get("XDG_STATE_HOME") or str(Path.home() / ".local" / "state")
    session = os.environ.get("JCODE_HOOK_SESSION_ID") or "default"
    safe = re.sub(r"[^A-Za-z0-9_.-]", "_", session)
    return Path(base) / "jcode-build-gate" / f"{safe}.json"


def _load_state(path: Path) -> dict[str, Any]:
    try:
        with path.open("r", encoding="utf-8") as handle:
            data = json.load(handle)
    except (OSError, ValueError):
        return {}
    return data if isinstance(data, dict) else {}


def _save_state(path: Path, state: dict[str, Any]) -> None:
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(".tmp")
        with tmp.open("w", encoding="utf-8") as handle:
            json.dump(state, handle)
        tmp.replace(path)
    except OSError:
        pass


def source_fingerprint(root: Path = REPO_ROOT) -> str:
    """Cheap fingerprint of the files a compile or test run reads."""
    count = 0
    newest = 0
    size = 0
    for name in ("crates", "tests"):
        base = root / name
        if not base.is_dir():
            continue
        for dirpath, dirnames, filenames in os.walk(base):
            dirnames[:] = [d for d in dirnames if not d.startswith(".")]
            for filename in filenames:
                try:
                    info = os.stat(os.path.join(dirpath, filename))
                except OSError:
                    continue
                count += 1
                newest = max(newest, info.st_mtime_ns)
                size += info.st_size
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "justrust.toml"):
        try:
            info = os.stat(root / name)
        except OSError:
            continue
        count += 1
        newest = max(newest, info.st_mtime_ns)
        size += info.st_size
    return f"{count}:{newest}:{size}"


def _segments(command: str) -> list[str]:
    parts = SEGMENT_SPLIT.split(command)
    return [part.strip() for index, part in enumerate(parts) if index % 2 == 0 and part.strip()]


def _program_tokens(segment: str) -> list[str]:
    try:
        tokens = shlex.split(segment)
    except ValueError:
        tokens = segment.split()
    while tokens and re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", tokens[0]):
        tokens.pop(0)
    return tokens


def classify(command: str) -> str | None:
    """Return "test", "compile", "fmt", or None for a bash command."""
    kind: str | None = None
    for segment in _segments(command):
        tokens = _program_tokens(segment)
        if not tokens:
            continue
        program = Path(tokens[0]).name
        if program not in ("justrust", "cargo"):
            continue
        for token in tokens[1:]:
            if token in JUST_SUBCOMMANDS:
                found = JUST_SUBCOMMANDS[token]
                if kind is None or found == "test":
                    kind = found
                break
    return kind


def has_routing_choice(command: str) -> bool:
    if "JUSTRUST_REMOTE" in command or "JUSTRUST_LOCAL_REASON" in command:
        return True
    for flag in ROUTING_FLAGS:
        if re.search(rf"(?<![\w-]){re.escape(flag)}(?:=|\s|$)", command):
            return True
    return False


def _route_segment(segment: str) -> str:
    body = segment.lstrip()
    lead = segment[: len(segment) - len(body)]
    match = JUST_RUN.match(body)
    if not match:
        return segment
    subcommand = match.group(3)
    flag = ROUTED_SUBCOMMANDS.get(subcommand)
    if flag is None:
        return segment
    return f"{lead}{match.group(1)}{match.group(2)} {subcommand} {flag}{body[match.end():]}"


def route_command(command: str) -> str:
    """Add the routing flag a justrust command needs, if it has none."""
    if has_routing_choice(command):
        return command
    parts = SEGMENT_SPLIT.split(command)
    for index in range(0, len(parts), 2):
        parts[index] = _route_segment(parts[index])
    return "".join(parts)


def _is_edit_tool(tool: str, payload: str) -> bool:
    if tool not in ("write", "edit", "multiedit", "apply_patch", "create"):
        return False
    return bool(SOURCE_MARKERS.search(payload))


def decide(
    kind: str | None,
    command: str,
    state: dict[str, Any],
    fingerprint: str,
    now: float,
) -> tuple[bool, str]:
    """Whether a bash command may run, and why not when it is denied."""
    if kind is None or FORCE_MARKER in command:
        return True, ""

    edits = int(state.get("edits", 0))

    if kind == "fmt":
        last = state.get("last_fmt")
        if not isinstance(last, dict):
            return True, ""
        since = edits - int(last.get("edits_at", 0))
        if since <= 0:
            return False, (
                "Nothing changed since the last cargo fmt in this session; "
                f"run it once before you commit (or add {FORCE_MARKER})."
            )
        elapsed = now - float(last.get("at", 0.0))
        if since < MIN_EDITS_BEFORE_RUN and elapsed < FMT_WINDOW_SECONDS:
            return False, (
                f"cargo fmt ran {elapsed:.0f}s ago and one edit landed since. "
                "Format once before you commit instead of after every edit "
                f"(or add {FORCE_MARKER})."
            )
        return True, ""

    last = state.get("last_build")
    if not isinstance(last, dict):
        return True, ""
    if not bool(last.get("ok", True)):
        return True, ""
    if fingerprint == last.get("fingerprint"):
        return False, (
            "Nothing in crates/, tests/, or Cargo.* changed since the last "
            "green build or test in this session; rerunning gives the same "
            f"result. Make the remaining edits first (or add {FORCE_MARKER})."
        )
    since = edits - int(last.get("edits_at", 0))
    elapsed = now - float(last.get("at", 0.0))
    if since < MIN_EDITS_BEFORE_RUN and elapsed < GREEN_WINDOW_SECONDS:
        return False, (
            f"A green build or test finished {elapsed:.0f}s ago and only one "
            "edit landed since. Batch the rest of the change, then run once "
            f"(or add {FORCE_MARKER})."
        )
    return True, ""


def _in_repo(cwd: str | None) -> bool:
    if not cwd:
        return False
    try:
        Path(cwd).resolve().relative_to(REPO_ROOT)
    except (OSError, ValueError):
        return False
    return True


def _hook_cwd() -> str:
    return os.environ.get("JCODE_HOOK_CWD") or os.getcwd()


def handle_pre() -> int:
    payload_text = sys.stdin.read()
    try:
        payload = json.loads(payload_text) if payload_text.strip() else {}
    except ValueError:
        return 0
    if not isinstance(payload, dict):
        return 0

    tool = os.environ.get("JCODE_HOOK_TOOL_NAME", "")
    if not _in_repo(_hook_cwd()):
        return 0

    path = _state_path()
    state = _load_state(path)

    if _is_edit_tool(tool, payload_text):
        state["edits"] = int(state.get("edits", 0)) + 1
        _save_state(path, state)
        return 0

    if tool != "bash":
        return 0
    command = payload.get("command")
    if not isinstance(command, str):
        return 0

    kind = classify(command)
    if kind is None:
        return 0

    allowed, reason = decide(kind, command, state, source_fingerprint(), time.time())
    if not allowed:
        state["denials"] = int(state.get("denials", 0)) + 1
        _save_state(path, state)
        print(
            json.dumps(
                {
                    "hookSpecificOutput": {
                        "permissionDecision": "deny",
                        "permissionDecisionReason": reason,
                    }
                }
            )
        )
        return 0

    routed = route_command(command)
    if routed != command:
        payload["command"] = routed
        print(json.dumps({"hookSpecificOutput": {"updatedInput": payload}}))
    return 0


def handle_post() -> int:
    payload_text = sys.stdin.read().strip()
    if not payload_text:
        payload_text = os.environ.get("JCODE_HOOK_TOOL_INPUT", "")
    try:
        payload = json.loads(payload_text) if payload_text.strip() else {}
    except ValueError:
        return 0
    if not isinstance(payload, dict):
        return 0
    tool = os.environ.get("JCODE_HOOK_TOOL_NAME", "")
    if tool != "bash" or not _in_repo(_hook_cwd()):
        return 0
    command = payload.get("command")
    if not isinstance(command, str):
        return 0
    kind = classify(command)
    if kind is None:
        return 0

    path = _state_path()
    state = _load_state(path)
    now = time.time()
    edits = int(state.get("edits", 0))
    if kind == "fmt":
        state["last_fmt"] = {"at": now, "edits_at": edits}
    else:
        state["last_build"] = {
            "at": now,
            "ok": os.environ.get("JCODE_HOOK_STATUS", "ok") == "ok",
            "fingerprint": source_fingerprint(),
            "edits_at": edits,
        }
    _save_state(path, state)
    return 0


def main(argv: list[str]) -> int:
    mode = argv[1] if len(argv) > 1 else "pre"
    try:
        if mode == "pre":
            return handle_pre()
        if mode == "post":
            return handle_post()
    except Exception:  # noqa: BLE001 - the hook must fail open
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
