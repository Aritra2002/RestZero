<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-1dc7dc8967cec73d
-->

# Releasing RestZero

Releases use [Semantic Versioning](https://semver.org/) (`MAJOR.MINOR.PATCH`)
and are published by the [Release workflow](.github/workflows/release.yml).
Pushing a version tag builds and verifies one desktop executable per platform.
Each executable starts its own engine. The Windows build also bundles the
ViGEmBus installer.

## Version locations

Keep these in sync when cutting a release:

1. `[workspace.package].version` in `Cargo.toml` (all crates inherit it).
2. `FILEVERSION`, `PRODUCTVERSION`, `FileVersion` and `ProductVersion` in:
   - `restzerod-win/resources/restzero.rc`
   - `restzerod-win/resources/restzerod-win.rc`
   - `ui/resources/restzero-ui.rc`
3. The new versioned section in `CHANGELOG.md`:
   `## [X.Y.Z] - YYYY-MM-DD`.
4. Refresh `Cargo.lock` with Cargo and commit it with the release.
5. Update the changelog links and example filenames in `README.md` and
   `docs/windows-setup.md`. Keep the download links pointing to `releases/latest`
   so they work before the new tag is published.

`scripts/release-notes.py` checks the workspace version, Windows resources,
versioned changelog section and optional tag. Review the printed notes and
the download links before tagging:

```bash
python3 scripts/provenance.py stamp
cargo +1.100.1 test --workspace --locked
python3 scripts/release-notes.py
python3 scripts/provenance.py verify
```

Update `CHANGELOG.md` under `[Unreleased]` during development. At release
time, move the relevant entries under the new version heading and date, then
run the [local release check](#local-release-check) before committing.

## Tag and publish

Use a new version tag. The workflow replaces an existing GitHub Release
with the same tag. From the reviewed release commit on `main`, replace
`X.Y.Z` with the new version:

```bash
tag=vX.Y.Z
python3 scripts/release-notes.py "$tag"
git tag -a "$tag" -m "RestZero $tag"
git push origin main
git push origin "$tag"
```

The `Release` workflow triggered by the tag:

1. Uses **Rust 1.100.1** on both runners. Ubuntu **22.04** runs the workspace
   tests and builds Linux x86_64 for glibc compatibility. Ubuntu **24.04**
   cross-compiles Windows x86_64 with MinGW (`x86_64-pc-windows-gnu`).
2. Checks per-file provenance and validates the tag, version and notes.
3. Regenerates `MANIFEST.sha256` from the tagged checkout and both builds.
   Verifies the hashes, attribution, Windows resources and each executable's
   embedded `dFX-build-v1:…` ID against that checkout.
4. Copies the executables under their download names and publishes exactly
   these four assets:
   - `restzero-vX.Y.Z-linux-x86_64`
   - `restzero-vX.Y.Z-windows-x86_64.exe`
   - `MANIFEST.sha256`
   - `SHA256SUMS`

`SHA256SUMS` covers both downloads and `MANIFEST.sha256`. Download those
four files into an empty directory and run `sha256sum --check SHA256SUMS`
there to verify a published release. Keep binaries and `SHA256SUMS` outside
the tracked source tree. Helper scripts and standalone development engines
stay in the source distribution.

## Local release check

On x86_64 Linux, install the dependencies listed in the workflow. The Windows
cross-build needs `gcc-mingw-w64-x86-64` and `binutils-mingw-w64-x86-64`
(including `x86_64-w64-mingw32-windres`). From the repository root:

```bash
rustup target add --toolchain 1.100.1 x86_64-pc-windows-gnu
cargo +1.100.1 build --release --locked -p restzero-ui --bin restzero-ui
cargo +1.100.1 build --release --locked --target x86_64-pc-windows-gnu \
  -p restzerod-win --bin restzero
python3 scripts/provenance.py verify-binaries --require
python3 scripts/make-manifest.py
python3 scripts/make-manifest.py --verify
./scripts/verify-provenance.sh --require-binaries
```

The manifest uses `target/release/restzero-ui` and
`target/x86_64-pc-windows-gnu/release/restzero.exe`. When cross-compiling
Linux on another architecture, stage the executable x86_64 build at the
first path before verification. Set `RESTZERO_LINUX_RUNNER` to the path of
one executable such as `qemu-x86_64`, and `QEMU_LD_PREFIX` to its x86_64
Linux sysroot. The verifier passes the Linux binary and `--version` to the
runner. The Windows check inspects the executable without launching it.

Documentation (`docs/`, `*.md`, `LICENSE`, `NOTICE`) is excluded from the
build ID and from Cargo's `rerun-if-changed` set, so doc-only edits do not
require rebuilding release binaries. `MANIFEST.sha256` still records the
current documentation hashes, so regenerate it before invoking
`verify-provenance.sh --require-binaries` after a doc edit.
