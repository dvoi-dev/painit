#!/usr/bin/env python3
"""Tests for the desktop entry that scripts/install.sh writes."""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT_PATH = Path(__file__).with_name("install.sh")

STRING_ESCAPES = {"s": " ", "n": "\n", "t": "\t", "r": "\r", "\\": "\\"}
EXEC_ESCAPES = set('"`$\\')


def unescape_desktop_string(value: str) -> str:
    """Applies the desktop-entry string escape rules."""
    result = []
    index = 0
    while index < len(value):
        char = value[index]
        if char != "\\":
            result.append(char)
            index += 1
            continue
        index += 1
        if index >= len(value) or value[index] not in STRING_ESCAPES:
            raise ValueError(f"invalid desktop entry string escape in {value!r}")
        result.append(STRING_ESCAPES[value[index]])
        index += 1
    return "".join(result)


def parse_exec(value: str) -> list[str]:
    """Splits an Exec value into arguments, expanding `%%` to a literal `%`."""
    value = unescape_desktop_string(value)
    arguments: list[str] = []
    index = 0
    while index < len(value):
        if value[index] == " ":
            index += 1
            continue
        argument = []
        if value[index] == '"':
            index += 1
            while index < len(value) and value[index] != '"':
                if value[index] == "\\":
                    index += 1
                    if index >= len(value) or value[index] not in EXEC_ESCAPES:
                        raise ValueError(f"invalid Exec quote escape in {value!r}")
                    argument.append(value[index])
                else:
                    argument.append(value[index])
                index += 1
            if index >= len(value):
                raise ValueError(f"unterminated quote in Exec value {value!r}")
            index += 1
        else:
            while index < len(value) and value[index] != " ":
                argument.append(value[index])
                index += 1
        arguments.append("".join(argument).replace("%%", "%"))
    return arguments


@unittest.skipUnless(
    sys.platform.startswith("linux") and shutil.which("bash"),
    "install.sh installs a Linux desktop entry with GNU install",
)
class DesktopExecTests(unittest.TestCase):
    def test_special_characters_in_prefix_survive_the_desktop_entry(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            binary = root / "painit-fake"
            binary.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            binary.chmod(0o755)
            prefix = root / 'a$b\\c"d`e%f g'
            completed = subprocess.run(
                ["bash", str(SCRIPT_PATH), "--prefix", str(prefix), "--binary", str(binary)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(completed.returncode, 0, completed.stderr)
            desktop = prefix / "share/applications/painit.desktop"
            exec_lines = [
                line[len("Exec=") :]
                for line in desktop.read_text(encoding="utf-8").splitlines()
                if line.startswith("Exec=")
            ]
            self.assertEqual(len(exec_lines), 1)
            expected = str(prefix.resolve() / "bin/painit")
            self.assertEqual(parse_exec(exec_lines[0]), [expected, "%u"])


if __name__ == "__main__":
    unittest.main()
