#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
# dFX:AN-6971eec00f07a2f7

# Start restzerod. Prompts for sudo password interactively (no password stored).
set -euo pipefail

# Windows (Git Bash / MSYS / Cygwin): this script is the Linux helper.
# On Windows the engine ships as restzero.exe — one file that includes the
# driver installer, engine and dashboard.
if [[ "${OS:-}" == "Windows_NT" ]]; then
    echo "This script starts the Linux daemon."
    echo "On Windows, run restzero.exe instead (engine + dashboard in one file)."
    exit 1
fi
case "$(uname -s 2>/dev/null || true)" in
    MINGW*|MSYS*|CYGWIN*)
        echo "This script starts the Linux daemon."
        echo "On Windows, run restzero.exe instead (engine + dashboard in one file)."
        exit 1
        ;;
esac

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [[ -f "$SCRIPT_DIR/../Cargo.toml" && -d "$SCRIPT_DIR/../daemon" ]]; then
    # Running from a source checkout.
    ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
    BIN="$ROOT/target/release/restzerod"
    if [[ ! -x "$BIN" ]]; then
        echo "building release binary…"
        (cd "$ROOT" && cargo build --release)
    fi
elif [[ -x "$SCRIPT_DIR/restzerod" ]]; then
    # Running from an extracted release archive.
    ROOT="$SCRIPT_DIR"
    BIN="$ROOT/restzerod"
else
    echo "restzerod binary not found; run start.sh from the repo checkout or release archive" >&2
    exit 1
fi
cd "$ROOT"

# Keep profiles in the invoking user's config dir even though we run as root.
export RESTZERO_CONFIG_DIR="${RESTZERO_CONFIG_DIR:-$HOME/.config/restzero}"

mkdir -p run
if [[ -f run/restzerod.pid ]] && kill -0 "$(cat run/restzerod.pid)" 2>/dev/null; then
    echo "restzerod already running (pid $(cat run/restzerod.pid))"
    exit 0
fi

if [[ $EUID -eq 0 ]]; then
    "$BIN" "$@" >>run/restzerod.log 2>&1 &
else
    # -E preserves RESTZERO_CONFIG_DIR; sudo prompts for the password.
    sudo -E "$BIN" "$@" >>run/restzerod.log 2>&1 &
fi
echo $! >run/restzerod.pid
sleep 0.5
if kill -0 "$(cat run/restzerod.pid)" 2>/dev/null; then
    echo "restzerod started (pid $(cat run/restzerod.pid)), log: run/restzerod.log"
else
    echo "restzerod failed to start; last log lines:"
    tail -5 run/restzerod.log
    exit 1
fi
