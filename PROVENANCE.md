<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-9940dfd28d45eb50
-->

# Provenance and authorship

- Author: **Aritra Naskar**
- GitHub: [@aritra2002](https://github.com/aritra2002)
- Repository: <https://github.com/aritra2002/restzero>

This project is licensed under `AGPL-3.0-or-later`. The full terms are in
`LICENSE`; the attribution notice is in `NOTICE`. Contributions are accepted
under the Developer Certificate of Origin (see `CONTRIBUTING.md`):
contributors keep copyright in their own changes, while the original
project attribution remains with Aritra Naskar.

## Layers of provenance

1. **Visible attribution.** Eligible project files carry an SPDX header,
   existing copyright lines and a per-file path fingerprint. For example,
   in a Rust file:

   ```rust
   // SPDX-License-Identifier: AGPL-3.0-or-later
   // Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
   // dFX:AN-0123456789abcdef
   ```

   Contributors may add their own `Copyright (C) …` line below the existing
   ones; `stamp` preserves all copyright lines already in the header. New
   contributor-authored files do not need an Aritra copyright line.

   The comment style follows the file type: `//` for `.rs` and `.rc`,
   `#` for `.toml`, `.sh`, `.py`, `.yml` and `CODEOWNERS`, and an HTML
   comment for `.md`. A shebang always stays on line 1.

2. **Per-file verifiable fingerprint.** The token after `dFX:AN-` is the
   first 16 lowercase hex characters of:

   ```text
   SHA-256(
     "dFX-provenance-v1\n" +
     "Aritra Naskar\n" +
     "aritra2002\n" +
     repo_relative_posix_path
   )
   ```

   The token depends only on the **path**, not on file content. Normal code
   edits never invalidate it. Adding, moving or renaming a file requires
   `python3 scripts/provenance.py stamp` to insert/refresh the header;
   moving a file without refreshing its token fails verification.
   `python3 scripts/provenance.py verify` checks every eligible file.

3. **Compiled attribution.** `restzero-core` embeds the author name,
   GitHub handle, repository, license and build ID. They are printed by
   `--version` on the engine executables and `restzero-ui`, shown in the
   dashboard footer/tooltip and window title, and checked by tests.

4. **Build ID.** `core/build.rs` hashes the compiled source tree and embeds
   `dFX-build-v1:<sha256>` into `restzero-core` (and therefore every
   binary). The digest is computed as:

   ```text
   outer = SHA-256("dFX-build-v1\n" +
       for each source file in sorted POSIX-path order:
           path + "\0" + hex(SHA-256(file_bytes)) + "\n")
   build_id = "dFX-build-v1:" + hex(outer)
   ```

   The source set is every regular file under the repository root except
   generated/runtime directories (`target/`, `run/`, `.git/`,
   `__pycache__/`), third-party `vendor/` assets, the generated
   `MANIFEST.sha256`, and documentation (`docs/`, `*.md` / `*.markdown`,
   `LICENSE`, `NOTICE`). Documentation is not compiled, so editing it
   neither changes the build ID nor triggers a rebuild; the build script
   also omits documentation from its `rerun-if-changed` list. Paths are
   relative POSIX paths, sorted lexicographically. A rebuilt binary from
   edited or stripped source gets a different build ID.

5. **Windows PE version metadata.** The three Windows executables embed
   `CompanyName`, `LegalCopyright`, `ProductName`, `OriginalFilename`,
   `FileDescription`, `ProductVersion` and a repository comment in their
   version resources.

6. **Manifest.** `MANIFEST.sha256` records SHA-256 hashes for the source
   tree and, when present, release binaries. Regenerate after legitimate
   changes:

   ```bash
   python3 scripts/make-manifest.py
   ```

## Files covered by the per-file header

The `stamp`/`verify` commands cover project files with extensions `.rs`,
`.toml`, `.sh`, `.py`, `.md`, `.rc` and `.yml`, plus `CODEOWNERS`,
discovered recursively while skipping `target/`, `run/`, `.git/`,
`__pycache__/` and third-party `vendor/` directories. `LICENSE` (verbatim
legal text), `NOTICE`, generated manifests, binaries and third-party files
are intentionally outside the per-file header set. The license and notice
are still included in the manifest, but are excluded from the build digest
along with other documentation.

## Verification

Contributor / pull-request check (no release artifacts required):

```bash
python3 scripts/provenance.py verify
cargo test --workspace
```

Maintainer release check (requires rebuilt binaries and a fresh manifest):

```bash
python3 scripts/make-manifest.py
python3 scripts/make-manifest.py --verify
./scripts/verify-provenance.sh --require-binaries
```

`make-manifest.py` and `verify-provenance.sh` are the full release gate. They
are not part of the PR check because `MANIFEST.sha256` records release
binaries and build IDs, which contributors should not have to rebuild.

`verify-provenance.sh` also checks existing release binaries for the
embedded author, GitHub handle, license and a build ID that matches the
current source tree. Missing binaries are reported as skipped unless
`--require-binaries` is passed.

Tagged GitHub Releases are built from the tagged source tree by
`.github/workflows/release.yml`. The workflow runs the tests and
provenance gate, regenerates `MANIFEST.sha256` from the tagged tree and
built binaries, and publishes Linux and Windows archives together with
`MANIFEST.sha256` and `SHA256SUMS`. Every release binary therefore carries
the same `dFX-build-v1:…` ID as the tagged source tree; the version shown by
`--version`, the dashboard, and PE metadata comes from the same tag.
See `RELEASING.md` for the release procedure.

The embedded comments and tokens are **not copy protection** and cannot
prevent a determined person with a copy of the source from deleting
them. Removing copyright and license notices while distributing the work
violates the AGPL; the compiled attribution, PE metadata, build ID,
signed/public releases and copyright law are the layers that keep
authorship verifiable after comments are stripped.
