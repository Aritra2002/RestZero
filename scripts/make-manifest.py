#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
# dFX:AN-c7244b13deb9ef3b

"""Write or verify MANIFEST.sha256 for RestZero source and release binaries.

Usage:
  scripts/make-manifest.py            # write MANIFEST.sha256
  scripts/make-manifest.py --verify   # verify MANIFEST.sha256 strictly
"""

from __future__ import annotations

import hashlib
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "MANIFEST.sha256"
SKIP_DIRS = {"target", "run", ".git", "__pycache__", ".pytest_cache"}

RELEASE_BINARIES = [
    "target/release/restzerod",
    "target/release/restzero-ui",
    "target/x86_64-pc-windows-gnu/release/restzero.exe",
    "target/x86_64-pc-windows-gnu/release/restzerod-win.exe",
    "target/x86_64-pc-windows-gnu/release/restzero-ui.exe",
]
LINE = re.compile(r"^([0-9a-f]{64})  (.+)$")


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def source_files() -> dict[str, Path]:
    entries: dict[str, Path] = {}
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS)
        for name in sorted(filenames):
            path = Path(dirpath) / name
            rel = path.relative_to(ROOT).as_posix()
            if rel == "MANIFEST.sha256":
                continue
            if path.is_file():
                entries[rel] = path
    return entries


def write_manifest() -> int:
    entries: dict[str, Path] = source_files()
    for rel in RELEASE_BINARIES:
        path = ROOT / rel
        if path.is_file():
            entries[rel] = path
    lines = [
        f"{file_sha256(path)}  {rel}"
        for rel, path in sorted(entries.items())
    ]
    MANIFEST.write_text("\n".join(lines) + "\n", encoding="utf-8")
    binaries = sum(1 for rel in entries if rel in RELEASE_BINARIES)
    print(
        f"manifest: wrote MANIFEST.sha256 — {len(entries)} file(s), "
        f"{binaries} release binary/binaries"
    )
    return 0


def verify_manifest() -> int:
    errors: list[str] = []
    if not MANIFEST.is_file():
        print(
            "manifest: FAIL MANIFEST.sha256 is missing; run "
            "'python3 scripts/make-manifest.py'",
            file=sys.stderr,
        )
        return 1
    listed: dict[str, str] = {}
    for lineno, raw in enumerate(
        MANIFEST.read_text(encoding="utf-8").splitlines(), start=1
    ):
        if not raw.strip():
            continue
        match = LINE.match(raw)
        if not match:
            errors.append(f"MANIFEST.sha256:{lineno}: malformed line")
            continue
        digest, rel = match.groups()
        if rel.startswith("/") or ".." in Path(rel).parts:
            errors.append(f"MANIFEST.sha256:{lineno}: unsafe path {rel!r}")
            continue
        if rel in listed:
            errors.append(f"MANIFEST.sha256:{lineno}: duplicate path {rel!r}")
            continue
        listed[rel] = digest

    current = source_files()
    for rel in sorted(set(current) - set(listed)):
        errors.append(f"unlisted source file: {rel}")
    for rel in sorted(set(listed) - set(current)):
        if rel not in RELEASE_BINARIES:
            errors.append(f"manifest lists unknown file: {rel}")
    for rel in RELEASE_BINARIES:
        path = ROOT / rel
        if path.is_file() and rel not in listed:
            errors.append(f"unlisted release binary: {rel}")

    checked = 0
    for rel, digest in sorted(listed.items()):
        path = ROOT / rel
        if not path.is_file():
            errors.append(f"missing file: {rel}")
            continue
        actual = file_sha256(path)
        if actual != digest:
            errors.append(f"hash mismatch: {rel}")
        checked += 1

    if errors:
        for error in errors:
            print(f"manifest: FAIL {error}", file=sys.stderr)
        print(
            "manifest: verify failed; after intentional changes rebuild and "
            "regenerate with 'python3 scripts/make-manifest.py'",
            file=sys.stderr,
        )
        return 1
    print(f"manifest: OK — {checked} entry/entries verified")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) == 1:
        return write_manifest()
    if argv[1:] == ["--verify"]:
        return verify_manifest()
    print(__doc__.strip(), file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
