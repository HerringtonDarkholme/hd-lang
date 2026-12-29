#!/usr/bin/env bash
# Runs cargo with hd's own engine (`crates/hd_engine`) wherever a crate asks for
# Wasmtime, so `scripts/own-engine.sh test -p hd_run_wasmtime` runs that crate's
# tests on it.
#
# It replaces the package, not a cargo feature: one feature would be on in every
# build with `--all-features`, and the crates that name Wasmtime's types would
# need a second copy.
#
# cost: one copy of Cargo.lock, whose own file names Wasmtime. The two kinds of
# build have their own files in target/, so changing between them builds nothing
# again.
set -euo pipefail
cd "$(dirname "$0")/.."
# Cargo knows no path as Git Bash writes it.
here="$(pwd -W 2>/dev/null || pwd)"
mkdir -p target/own-engine
cp Cargo.lock target/own-engine/Cargo.lock
exec cargo \
  --config "patch.crates-io.wasmtime.path='$here/crates/hd_engine/wasmtime'" \
  --config "resolver.lockfile-path='$here/target/own-engine/Cargo.lock'" \
  "$@"
