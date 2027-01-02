#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
# dFX:AN-aab0124e6e23d80a

"""Visible, path-bound provenance headers for RestZero.

Usage:
  scripts/provenance.py stamp
  scripts/provenance.py verify
  scripts/provenance.py build-id
  scripts/provenance.py verify-binaries [--require]
"""

from __future__ import annotations

import hashlib
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
AUTHOR = "Aritra Naskar"
GITHUB_USER = "aritra2002"
GITHUB_URL = "https://github.com/aritra2002"
LICENSE_SPDX = "AGPL-3.0-or-later"
PROVENANCE_VERSION = "dFX-provenance-v1"
BUILD_PREFIX = "dFX-build-v1:"

ELIGIBLE_SUFFIXES = {".rs", ".toml", ".sh", ".py", ".md", ".rc", ".yml"}
ELIGIBLE_NAMES = {"CODEOWNERS"}
SKIP_DIRS = {"target", "run", ".git", "vendor", "__pycache__"}
# Files excluded from the source-tree build digest (must match core/build.rs).
# Documentation is not compiled, so editing it must not trigger an app rebuild
# or change the build ID.
DIGEST_SKIP_DIRS = {"target", "run", ".git", "vendor", "__pycache__", "docs"}
DIGEST_SKIP_FILES = {"MANIFEST.sha256", "LICENSE", "NOTICE"}
DIGEST_SKIP_SUFFIXES = {".md", ".markdown"}

RELEASE_BINARIES = [
    "target/release/restzero-ui",
    "target/x86_64-pc-windows-gnu/release/restzero.exe",
]
WINDOWS_BINARIES = {p for p in RELEASE_BINARIES if p.endswith(".exe")}


def walk_files(skip_dirs: set[str]):
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = sorted(d for d in dirnames if d not in skip_dirs)
        for name in sorted(filenames):
            path = Path(dirpath) / name
            if path.is_file():
                yield path.relative_to(ROOT).as_posix(), path


def eligible_files():
    for rel, path in walk_files(SKIP_DIRS):
        if path.suffix in ELIGIBLE_SUFFIXES or path.name in ELIGIBLE_NAMES:
            yield rel, path


def digest_source_files():
    for rel, path in walk_files(DIGEST_SKIP_DIRS):
        if path.name in DIGEST_SKIP_FILES:
            continue
        if path.suffix.lower() in DIGEST_SKIP_SUFFIXES:
            continue
        yield rel, path


def fingerprint(rel: str) -> str:
    payload = f"{PROVENANCE_VERSION}\n{AUTHOR}\n{GITHUB_USER}\n{rel}"
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()[:16]


def style_for(path: Path) -> str:
    if path.suffix == ".md":
        return "md"
    if path.suffix in {".rs", ".rc"}:
        return "//"
    return "#"


def is_header_field(line: str) -> bool:
    return (
        line.startswith("SPDX-License-Identifier:")
        or line.startswith("Copyright (C)")
        or line.startswith("dFX:AN-")
    )


def header_lines(
    style: str, rel: str, copyrights: list[str]
) -> list[str]:
    inner = [
        f"SPDX-License-Identifier: {LICENSE_SPDX}",
        *copyrights,
        f"dFX:AN-{fingerprint(rel)}",
    ]
    if style == "md":
        return ["<!--", *inner, "-->"]
    return [f"{style} {line}" for line in inner]


def split_shebang(text: str) -> tuple[str, str]:
    if text.startswith("#!"):
        first, sep, rest = text.partition("\n")
        if not sep:
            return text, ""
        return first + "\n", rest
    return "", text


def parse_header(body: str, style: str) -> tuple[list[str], str]:
    """Return (copyright_lines, body_without_header).

    A header is recognised only at the very start of the file (after any
    shebang) and only when every line in it is a provenance field. Any
    `Copyright (C) ...` lines are preserved verbatim; contributors may add
    their own and stamping will keep them. Existing headers without extra
    copyright lines round-trip unchanged.
    """
    lines = body.splitlines(keepends=True)
    if not lines:
        return [], body
    if style == "md":
        if lines[0].strip() != "<!--":
            return [], body
        close = None
        for i in range(1, min(len(lines), 16)):
            if lines[i].strip() == "-->":
                close = i
                break
        if close is None:
            return [], body
        fields = [line.strip() for line in lines[1:close] if line.strip()]
        if (
            not fields
            or not fields[0].startswith("SPDX-License-Identifier:")
            or not all(is_header_field(line) for line in fields)
        ):
            return [], body
        copyrights = [line for line in fields if line.startswith("Copyright (C)")]
        rest = lines[close + 1 :]
    else:
        prefix = f"{style} "
        fields: list[str] = []
        i = 0
        while i < len(lines):
            raw = lines[i]
            if not raw.startswith(prefix):
                break
            payload = raw[len(prefix) :].strip()
            if not is_header_field(payload):
                break
            fields.append(payload)
            i += 1
        if not fields or not fields[0].startswith("SPDX-License-Identifier:"):
            return [], body
        copyrights = [line for line in fields if line.startswith("Copyright (C)")]
        rest = lines[i:]

    if rest and rest[0].strip() == "":
        rest = rest[1:]
    return copyrights, "".join(rest)


def render_with_header(text: str, style: str, rel: str) -> str:
    shebang, body = split_shebang(text)
    copyrights, body = parse_header(body, style)
    header = "\n".join(header_lines(style, rel, copyrights)) + "\n\n"
    return shebang + header + body


def cmd_stamp() -> int:
    updated = 0
    unchanged = 0
    for rel, path in eligible_files():
        old = path.read_text(encoding="utf-8")
        new = render_with_header(old, style_for(path), rel)
        if new != old:
            path.write_text(new, encoding="utf-8")
            updated += 1
        else:
            unchanged += 1
    print(f"provenance: stamped {updated} file(s), {unchanged} already current")
    return 0


def cmd_verify() -> int:
    errors: list[str] = []
    checked = 0
    for rel, path in eligible_files():
        checked += 1
        text = path.read_text(encoding="utf-8")
        expected = render_with_header(text, style_for(path), rel)
        if text != expected:
            first = text.splitlines()[0] if text else "<empty>"
            errors.append(f"{rel}: missing or stale header (starts with {first!r})")
    if errors:
        for error in errors:
            print(f"provenance: FAIL {error}", file=sys.stderr)
        print(
            f"provenance: {len(errors)} of {checked} eligible file(s) failed; "
            "run 'python3 scripts/provenance.py stamp'",
            file=sys.stderr,
        )
        return 1
    print(f"provenance: OK — {checked} file(s) verified")
    return 0


def expected_build_id() -> str:
    outer = hashlib.sha256()
    outer.update(b"dFX-build-v1\n")
    for rel, path in sorted(digest_source_files()):
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        outer.update(rel.encode("utf-8"))
        outer.update(b"\0")
        outer.update(digest.encode("ascii"))
        outer.update(b"\n")
    return BUILD_PREFIX + outer.hexdigest()


def cmd_build_id() -> int:
    print(expected_build_id())
    return 0


def cmd_verify_binaries(require: bool) -> int:
    expected = expected_build_id()
    errors: list[str] = []
    seen = 0
    missing: list[str] = []
    pattern = re.compile(rb"dFX-build-v1:[0-9a-f]{64}")
    for rel in RELEASE_BINARIES:
        path = ROOT / rel
        if not path.is_file():
            missing.append(rel)
            continue
        seen += 1
        data = path.read_bytes()
        for label, needle in (
            ("author", AUTHOR.encode("utf-8")),
            ("GitHub handle", GITHUB_USER.encode("utf-8")),
            ("license", LICENSE_SPDX.encode("utf-8")),
            ("build ID", expected.encode("ascii")),
        ):
            if needle not in data:
                errors.append(f"{rel}: missing compiled {label}")
        ids = set(pattern.findall(data))
        if not ids:
            errors.append(f"{rel}: no dFX-build-v1 build ID found")
        elif ids != {expected.encode("ascii")}:
            got = ", ".join(sorted(i.decode() for i in ids))
            errors.append(
                f"{rel}: embedded build ID does not match current source "
                f"(found {got}; expected {expected}) — rebuild this artifact"
            )
        if rel in WINDOWS_BINARIES:
            for label, text in (
                ("PE author metadata", AUTHOR),
                ("PE GitHub resource", "github.com/aritra2002"),
                ("PE license metadata", LICENSE_SPDX),
            ):
                if text.encode("utf-16le") not in data:
                    errors.append(f"{rel}: missing UTF-16LE {label}")
        if not path.name.endswith(".exe") and os.access(path, os.X_OK):
            # Cross-build hosts can run the same --version check via QEMU.
            # Accept one explicit executable, never a shell command.
            runner = os.environ.get("RESTZERO_LINUX_RUNNER")
            command = [str(path), "--version"]
            if runner:
                command.insert(0, runner)
            try:
                result = subprocess.run(
                    command,
                    capture_output=True,
                    text=True,
                    timeout=15,
                    check=False,
                )
            except (OSError, subprocess.TimeoutExpired) as exc:
                errors.append(f"{rel}: could not run --version: {exc}")
            else:
                out = result.stdout
                if result.returncode != 0:
                    errors.append(
                        f"{rel}: --version exited {result.returncode}: "
                        f"{result.stderr.strip()}"
                    )
                for label, needle in (
                    ("author", AUTHOR),
                    ("GitHub handle", GITHUB_USER),
                    ("license", LICENSE_SPDX),
                    ("build ID", expected),
                ):
                    if needle not in out:
                        errors.append(f"{rel}: --version output missing {label}")
        if not any(e.startswith(f"{rel}:") for e in errors):
            print(f"provenance: OK binary {rel} ({expected})")

    for rel in missing:
        if require:
            errors.append(f"{rel}: missing (required)")
        else:
            print(f"provenance: SKIP missing binary {rel}")

    if errors:
        for error in errors:
            print(f"provenance: FAIL {error}", file=sys.stderr)
        return 1
    if seen == 0:
        print("provenance: no release binaries found to verify")
    else:
        print(f"provenance: OK — {seen} release binary/binaries verified")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    cmd = argv[1]
    if cmd == "stamp":
        return cmd_stamp()
    if cmd == "verify":
        return cmd_verify()
    if cmd == "build-id":
        return cmd_build_id()
    if cmd == "verify-binaries":
        return cmd_verify_binaries("--require" in argv[2:])
    print(f"unknown command: {cmd}\n{__doc__.strip()}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
