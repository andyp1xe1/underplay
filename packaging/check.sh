#!/usr/bin/env bash
# Runs all checks that need no graphics card, driver or receiver. Without Rust, it uses the Nix
# development shell. `quick` checks only the formatting and the comments.
#
# Usage: packaging/check.sh [quick]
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
    cargo test -q --locked --workspace
    for features in "" screen speaker; do
        cargo clippy -q --locked -p underplay-source --no-default-features --features "$features" -- -D warnings
    done
    RUSTDOCFLAGS="-D warnings" cargo doc -q --locked --workspace --no-deps
    cargo clippy -q --locked -p underplay --all-targets --features fake -- -D warnings
    cargo test -q --locked -p underplay-send --lib --features fake
}

application() {
    cd apps/desktop
    cargo clippy -q --locked --all-targets -- -D warnings
    cargo clippy -q --locked --all-targets --features fake -- -D warnings
    cargo test -q --locked --features fake
}

quick
[ "${1:-}" = quick ] && exit
(libraries) & libraries=$!
(application) & application=$!
failed=0
wait $libraries || { echo "The checks of the libraries failed" >&2; failed=1; }
wait $application || { echo "The checks of the application failed" >&2; failed=1; }
exit $failed
