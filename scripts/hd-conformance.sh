#!/usr/bin/env bash
# The Rust hd under the conformance command contract
# (spec/conformance/README.md, Command Contract).
#
# `hd` has no `parse` command (the CLI specification removed it), so
# `parse FILE` runs the parser alone, through the program
# selfhost/src/bin/parse_check.hd, which target/debug/hd builds; an unchanged
# one comes from its cache. Every other action goes to that hd. It is built in
# the dev profile when it is missing, under cargo's target directory:
# CARGO_TARGET_DIR when it is set, else target/ at the repository root.
#
# hd prints `error: PATH:LINE:COL: CODE: message`, `warning: PATH:LINE:COL:
# CODE: message` and indented `panic: CODE: message` lines; the contract
# reads `PATH:LINE:COL: CODE: message`, `PATH:LINE:COL: warning: CODE:
# message` and `CODE: message`. This adapter rewrites those lines and passes
# everything else through. A program's own standard output (`hd FILE`) is
# compared exactly, so only `check` and `test` output is rewritten there.
set -euo pipefail
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}

contract() {
    sed -E \
        -e 's/^error: (.*:[0-9]+:[0-9]+: )/\1/' \
        -e 's/^warning: (.*:[0-9]+:[0-9]+: )/\1warning: /' \
        -e 's/^[[:space:]]+panic: //'
}

hd="$target/debug/hd"
[ -x "$hd" ] || { bash "$root/scripts/build-stages.sh" && cargo build -q --manifest-path "$root/Cargo.toml" -p hd_command; } >&2
case "${1-}" in
    parse)
        shift
        (cd "$root/selfhost" && HD_BOOTSTRAP=1 "$hd" build --release --engine node --format wasm src/bin/parse_check.hd) >&2
        exec "$hd" "$root/selfhost/build/release/files/parse_check.wasm" -- "$@"
        ;;
    check | test) "$hd" "$@" 2> >(contract >&2) | contract ;;
    *) "$hd" "$@" 2> >(contract >&2) ;;
esac
