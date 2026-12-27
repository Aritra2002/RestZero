#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
# dFX:AN-af11b62679490d9c

# Verify visible attribution, path fingerprints, manifest hashes and built
# release binaries. Pass --require-binaries to fail when a release artifact
# has not been built.
set -euo pipefail

cd "$(dirname "$0")/.."

require=()
for arg in "$@"; do
    case "$arg" in
        --require-binaries) require+=(--require) ;;
        *)
            echo "usage: scripts/verify-provenance.sh [--require-binaries]" >&2
            exit 2
            ;;
    esac
done

echo "== per-file headers and fingerprints =="
python3 scripts/provenance.py verify

echo "== manifest =="
python3 scripts/make-manifest.py --verify

echo "== release binaries =="
python3 scripts/provenance.py verify-binaries "${require[@]}"
