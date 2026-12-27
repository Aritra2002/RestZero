#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
# dFX:AN-34dd71b116529e7f

"""Validate a release tag against the repo version files and print notes.

Usage:
  scripts/release-notes.py             # validate current Cargo version
  scripts/release-notes.py v1.0.0      # validate tag and print its notes
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
RC_FILES = [
    ROOT / "restzerod-win/resources/restzero.rc",
    ROOT / "restzerod-win/resources/restzerod-win.rc",
    ROOT / "ui/resources/restzero-ui.rc",
]


def fail(message: str) -> int:
    print(f"release-notes: FAIL {message}", file=sys.stderr)
    return 1


def cargo_version() -> str | None:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    package = re.search(
        r"(?ms)^\[workspace\.package\]\s*$(.*?)(?=^\[|\Z)", text
    )
    if not package:
        return None
    version = re.search(
        r'(?m)^version\s*=\s*"([^"]+)"\s*$', package.group(1)
    )
    return version.group(1) if version else None


def main(argv: list[str]) -> int:
    if len(argv) > 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2

    project_version = cargo_version()
    if project_version is None:
        return fail("could not read [workspace.package].version from Cargo.toml")

    if len(argv) == 2:
        tag = argv[1]
        match = TAG_RE.match(tag)
        if not match:
            return fail(f"tag {tag!r} must look like vMAJOR.MINOR.PATCH")
        version = ".".join(match.groups())
    else:
        tag = f"v{project_version}"
        match = TAG_RE.match(tag)
        if not match:
            return fail(
                f"Cargo.toml version {project_version!r} must be MAJOR.MINOR.PATCH"
            )
        version = project_version

    if len(argv) == 2 and version != project_version:
        return fail(
            f"tag {tag} does not match Cargo.toml version {project_version}"
        )

    major, minor, patch = match.groups()
    rc_numeric = f"{int(major)},{int(minor)},{int(patch)},0"
    for rc_path in RC_FILES:
        rel = rc_path.relative_to(ROOT).as_posix()
        if not rc_path.is_file():
            return fail(f"missing Windows resource file {rel}")
        rc = rc_path.read_text(encoding="utf-8")
        for field in ("FILEVERSION", "PRODUCTVERSION"):
            if not re.search(
                rf"(?m)^{field}\s+{re.escape(rc_numeric)}\s*$", rc
            ):
                return fail(
                    f"{rel}: {field} must be {rc_numeric} for version {version}"
                )
        for field in ("FileVersion", "ProductVersion"):
            needle = f'VALUE "{field}", "{version}\\0"'
            if needle not in rc:
                return fail(f"{rel}: missing or stale {field} for {version}")

    changelog_path = ROOT / "CHANGELOG.md"
    if not changelog_path.is_file():
        return fail("CHANGELOG.md is missing")
    changelog = changelog_path.read_text(encoding="utf-8")
    heading = re.compile(
        rf"^## \[{re.escape(version)}\] - (\d{{4}}-\d{{2}}-\d{{2}})\s*$",
        re.M,
    )
    matches = list(heading.finditer(changelog))
    if len(matches) != 1:
        return fail(
            f"CHANGELOG.md must have exactly one "
            f"'## [{version}] - YYYY-MM-DD' section"
        )
    start = matches[0].end()
    next_heading = re.search(r"^## ", changelog[start:], re.M)
    end = start + next_heading.start() if next_heading else len(changelog)
    body = changelog[start:end].strip()
    if not body:
        return fail(f"CHANGELOG.md section for {version} is empty")

    print(body)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
