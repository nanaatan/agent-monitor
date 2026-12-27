#!/usr/bin/env bash
# Rewrites Cargo.lock after Cargo.toml gains a dependency. Run with `devenv shell lock-crates`.
# This is the one place cargo may reach crates.io: it needs the registry to resolve versions and checksums.
# The crates themselves are then fetched by Nix (importCargoLock, fixed-output) when the shell is entered.
# cargo's index and downloads stay in $CARGO_HOME (.devenv/state/cargo), never in ~/.cargo.
set -euo pipefail
cd "$DEVENV_ROOT"
off=.cargo.off
mv .cargo "$off"
trap 'rm -rf .cargo; mv "$off" .cargo' EXIT
cargo generate-lockfile
git diff --stat Cargo.lock
