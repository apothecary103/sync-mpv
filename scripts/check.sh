#!/usr/bin/env bash
# Runs all checks from AGENTS.md. CI runs the same script on Linux and macOS.
#
# Run it with `nix develop -c scripts/check.sh`.

set -euo pipefail
cd "$(dirname "$0")/.."

step() {
    echo "==> $*"
    "$@"
}

step cargo fmt --all --check
step cargo clippy --workspace --all-targets -- -D warnings
step cargo test --workspace
RUSTDOCFLAGS="-D warnings" step cargo doc --workspace --no-deps
