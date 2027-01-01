#!/usr/bin/env bash
# Runs the checks that need no graphics card, driver or receiver. Without Rust, it uses the Nix
# development shell.
#
# Usage: packaging/check.sh [quick | libraries | application]
set -euo pipefail
cd "$(dirname "$0")/.."

# Git sets these for hooks, and they would mislead Nix.
unset $(git rev-parse --local-env-vars)
command -v cargo >/dev/null || exec nix develop -c packaging/check.sh "$@"

quick() {
    cargo fmt --check
    (cd apps/desktop && cargo fmt --check)
    cargo test -q --locked -p comments
}

libraries() {
    cargo clippy -q --locked --workspace --all-targets -- -D warnings
    for features in "" screen speaker; do
        cargo clippy -q --locked -p underplay-source --no-default-features --features "$features" -- -D warnings
    done
    RUSTDOCFLAGS="-D warnings" cargo doc -q --locked --workspace --no-deps
    cargo test -q --locked --workspace
}

application() {
    cd apps/desktop
    cargo clippy -q --locked --all-targets --features fake -- -D warnings
    cargo test -q --locked --features fake
}

if [ $# -gt 0 ]; then
    "$1"
    exit
fi
quick
(libraries) & libraries=$!
(application) & application=$!
failed=0
wait $libraries || { echo "The checks of the libraries failed" >&2; failed=1; }
wait $application || { echo "The checks of the application failed" >&2; failed=1; }
exit $failed
