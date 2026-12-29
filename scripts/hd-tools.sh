#!/usr/bin/env bash
set -euo pipefail

tools_root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && { pwd -W 2>/dev/null || pwd; })"
if [[ $# -eq 0 ]]; then
  printf '%s\n' 'usage: hd-tools.sh TASK [ARGS...]' >&2
  exit 2
fi
tools_task="$1"
shift

# Exact local paths, then PATH; no compiler installation or build. CI sets
# HD=hd selects the compiler built from the commit being checked.
if [[ -n "${HD:-}" ]]; then
  tools_compiler="$(command -v -- "$HD" || true)"
elif [[ -x "$tools_root/target/release/hd" ]]; then
  tools_compiler="$tools_root/target/release/hd"
elif [[ -x "$tools_root/target/debug/hd" ]]; then
  tools_compiler="$tools_root/target/debug/hd"
else
  tools_compiler="$(command -v hd || true)"
fi
if [[ -z "$tools_compiler" || ! -x "$tools_compiler" ]]; then
  printf '%s\n' 'tools: no existing hd found; set HD or PATH to a compiler with an engine of its own' >&2
  exit 2
fi
case "$tools_compiler" in
  /* | [A-Za-z]:/* | [A-Za-z]:\\*) ;;
  *) tools_compiler="$PWD/$tools_compiler" ;;
esac
export HD_CACHE="${HD_CACHE:-$tools_root/target/tools-cache}"
# The caller's own count, for the hd that a task tests.
export HD_TOOLS_JOBS="${HD_JOBS:-}"
export HD_JOBS=2
export HD_TOOLS_HD="$tools_compiler"
# Preserve the invocation directory for driver tasks before entering the package.
# Git Bash supplies the native Windows path to the native runner.
export HD_TOOLS_ROOT="$tools_root"
if [[ "$OSTYPE" == msys* || "$OSTYPE" == cygwin* ]]; then
  export HD_TOOLS_CWD="$(pwd -W 2>/dev/null || pwd)"
else
  export HD_TOOLS_CWD="$PWD"
fi
# The published hd may run this, whose name for its engine a later one takes too.
tools_run_flags=(--release --engine wasmtime)
tools_deadline="${HD_TOOLS_TIME_LIMIT:-10min}"
# Two existing Cargo links may each take 15 minutes, plus Binaryen's 3.
if [[ "$tools_task" == build-web-compiler ]]; then
  tools_deadline="${HD_TOOLS_TIME_LIMIT:-40min}"
fi
# The full metrics run includes the existing ten-minute soak and suite checks.
if [[ "$tools_task" == metrics || "$tools_task" == metrics-conformance || "$tools_task" == bench ]]; then
  tools_deadline="${HD_TOOLS_TIME_LIMIT:-90min}"
fi
# A comparison runs every case twice, each time from a cold object store.
if [[ "$tools_task" == cli-conformance ]]; then
  tools_deadline="${HD_TOOLS_TIME_LIMIT:-60min}"
fi
if [[ "$tools_task" == publish-crates ]]; then
  tools_deadline="${HD_TOOLS_TIME_LIMIT:-9h}"
fi
# Keep the existing fuzzer driver's checked arithmetic and long-run deadline.
if [[ "$tools_task" == fuzz-programs ]]; then
  tools_run_flags=(--engine wasmtime)
  tools_deadline="${HD_TOOLS_TIME_LIMIT:-${HD_FUZZ_TIME_LIMIT:-1h}}"
  # The driver defaults to the same compiler selected by this bootstrap.
  tools_explicit=false
  # cost: one pass over caller arguments; no filesystem walk.
  for tools_arg in "$@"; do
    if [[ "$tools_arg" == --hd || "$tools_arg" == --hd=* ]]; then
      tools_explicit=true
    fi
  done
  if [[ "$tools_explicit" == false ]]; then
    set -- --hd "$tools_compiler" "$@"
  fi
fi
cd -- "$tools_root/tools"
exec "$tools_compiler" run "$tools_task" "${tools_run_flags[@]}" \
  --time-limit "$tools_deadline" -- "$@"
