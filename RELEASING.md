<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-1dc7dc8967cec73d
-->

# Releasing RestZero

Releases use [Semantic Versioning](https://semver.org/) (`MAJOR.MINOR.PATCH`)
and are published as GitHub Releases by the `Release` workflow in
`.github/workflows/release.yml`. Pushing a tag such as `v1.0.0` builds Linux
and Windows binaries, verifies provenance, and attaches the downloadable
archives to the release.

## Version locations

Keep these in sync when cutting a release:

1. `[workspace.package].version` in `Cargo.toml` (all crates inherit it).
2. `FILEVERSION`, `PRODUCTVERSION`, `FileVersion` and `ProductVersion` in:
   - `restzerod-win/resources/restzero.rc`
   - `restzerod-win/resources/restzerod-win.rc`
   - `ui/resources/restzero-ui.rc`
3. The new versioned section in `CHANGELOG.md`:
   `## [X.Y.Z] - YYYY-MM-DD`.
4. `Cargo.lock` is updated automatically by Cargo; commit it with the release.

`scripts/release-notes.py` validates all of these and prints the changelog
section for the release notes. Run it before tagging:

```bash
python3 scripts/provenance.py stamp
cargo test --workspace
python3 scripts/release-notes.py
python3 scripts/provenance.py verify
```

Update `CHANGELOG.md` under `[Unreleased]` during development; at release
time, move those entries under the new version heading and date.

## Tag and publish

```bash
git add .
git commit -s -m "release: v1.0.0"
git tag -a v1.0.0 -m "RestZero v1.0.0"
git push origin main
git push origin v1.0.0
```

The `Release` workflow triggered by the tag:

1. Verifies per-file provenance headers and that the tag matches
   `Cargo.toml`, the Windows resources, and `CHANGELOG.md`.
2. Runs `cargo test --workspace`.
3. Builds Linux release binaries and cross-compiles the Windows release
   binaries (`x86_64-pc-windows-gnu`).
4. Generates `MANIFEST.sha256` and verifies that every binary's embedded
   `dFX-build-v1:…` build ID matches the tagged source tree.
5. Packages and publishes:
   - `restzero-vX.Y.Z-linux-x86_64.tar.gz`
   - `restzero-vX.Y.Z-windows-x86_64.zip`
   - `MANIFEST.sha256`
   - `SHA256SUMS`

No release binaries or archives are committed to the repository.

## Local release check

Build both platform outputs locally and run the full gate:

```bash
cargo build --release --workspace
cargo build --release --target x86_64-pc-windows-gnu \
  -p restzerod-win -p restzero-ui --bins
python3 scripts/provenance.py verify-binaries --require
python3 scripts/make-manifest.py
./scripts/verify-provenance.sh --require-binaries
```

The Windows cross-build requires `gcc-mingw-w64-x86-64` and
`binutils-mingw-w64-x86-64` (or equivalent mingw tooling providing
`x86_64-w64-mingw32-windres`).

Documentation (`docs/`, `*.md`, `LICENSE`, `NOTICE`) is excluded from the
build ID and from Cargo's `rerun-if-changed` set, so doc-only edits do not
require rebuilding release binaries. `MANIFEST.sha256` still records the
current documentation hashes, so regenerate it before invoking
`verify-provenance.sh --require-binaries` after a doc edit.
