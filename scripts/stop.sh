#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
# dFX:AN-6f418f238a4ae9db

# Stop restzerod. SIGINT lets it ungrab the pad and save the profile.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [[ -f "$SCRIPT_DIR/../Cargo.toml" && -d "$SCRIPT_DIR/../daemon" ]]; then
    # Running from a source checkout.
    cd "$SCRIPT_DIR/.."
else
    # Running from an extracted release archive.
    cd "$SCRIPT_DIR"
fi

PIDFILE=run/restzerod.pid
if [[ ! -f "$PIDFILE" ]]; then
    echo "not running (no $PIDFILE)"
    exit 0
fi
pid=$(cat "$PIDFILE")
if ! kill -0 "$pid" 2>/dev/null; then
    echo "not running (stale pidfile)"
    rm -f "$PIDFILE"
    exit 0
fi

kill -INT "$pid"
for _ in $(seq 1 30); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.2
done
if kill -0 "$pid" 2>/dev/null; then
    echo "still alive after 6s, sending SIGKILL"
    kill -9 "$pid" 2>/dev/null || true
fi
rm -f "$PIDFILE"
echo "restzerod stopped"
