#!/usr/bin/env bash
# The suites of the compiler (`selfhost/src/suites`,
# docs/compiler/testing-the-compiler.md), built from this checkout by its `hd`:
#
#   hd-suites.sh conformance|cases|checks [--exact] [NAME...]
#   hd-suites.sh reasons|count-modules|count-audit ...
#   hd-suites.sh --program    writes the path of the program alone, for the tests
#                             in Rust (`hd_testkit::suites`)
#
# HD names the compiler that builds it, or target/release/hd does, or
# target/debug/hd. HD_SUITES names one that is built, and HD_SUITE_ENGINE the
# program that runs hd's own engine (`crates/hd_host/src/bin/suite_engine.rs`),
# which cargo builds without it.
#
# cost: 0.1 s when nothing changed, 20 s after an edit of the compiler, and 60 s
# from nothing, on 4 cores.
set -euo pipefail

root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && { pwd -W 2>/dev/null || pwd; })"
if [[ $# -eq 0 ]]; then
  echo "usage: hd-suites.sh COMMAND [ARGS...]" >&2
  exit 2
fi

suites="${HD_SUITES:-}"
if [[ -z "$suites" ]]; then
  compiler=
  for at in "$(command -v -- "${HD:-}" || true)" "$root"/target/{release,debug}/hd{,.exe}; do
    if [[ -n "$at" && -x "$at" ]]; then
      compiler="$at"
      break
    fi
  done
  if [[ -z "$compiler" ]]; then
    echo "hd-suites.sh: no hd to build the suites with; run: bash scripts/build-stages.sh --hd && cargo build --release -p hd_command --features native --bin hd" >&2
    exit 2
  fi
  (cd "$root/selfhost" && "$compiler" build --release --engine native src/bin/suites.hd) >&2
  suites="$root/selfhost/build/release/files/suites"
  if [[ ! -f "$suites" ]]; then suites+=.exe; fi
fi
if [[ "$1" == --program ]]; then
  printf '%s\n' "$suites"
  exit
fi
if [[ -z "${HD_SUITE_ENGINE:-}" && ("$1" != conformance || "${HD_CONFORMANCE_ENGINE:-node}" == native*) ]]; then
  cargo build --quiet --release -p hd_host --features suite-engine --bin suite-engine
fi
cd "$root"
exec "$suites" "$@"
