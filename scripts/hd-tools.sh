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
# HD=hd to select setup-hd's pinned stage0 even when main's build is present.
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
  printf '%s\n' 'tools: no existing hd found; set HD or PATH to a Wasmtime-enabled compiler' >&2
  exit 2
fi
case "$tools_compiler" in
  /* | [A-Za-z]:/* | [A-Za-z]:\\*) ;;
  *) tools_compiler="$PWD/$tools_compiler" ;;
esac
export HD_CACHE="${HD_CACHE:-$tools_root/target/tools-cache}"
export HD_JOBS=2
# Preserve the invocation directory for driver tasks before entering the package.
# Git Bash supplies the native Windows path to the native Wasmtime runner.
export HD_TOOLS_ROOT="$tools_root"
if [[ "$OSTYPE" == msys* || "$OSTYPE" == cygwin* ]]; then
  export HD_TOOLS_CWD="$(pwd -W 2>/dev/null || pwd)"
else
  export HD_TOOLS_CWD="$PWD"
fi
tools_run_flags=(--release --engine wasmtime)
tools_deadline="${HD_TOOLS_TIME_LIMIT:-10min}"
# The full metrics run includes the existing ten-minute soak and suite checks.
if [[ "$tools_task" == metrics || "$tools_task" == metrics-conformance ]]; then
  tools_deadline="${HD_TOOLS_TIME_LIMIT:-90min}"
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
if [[ "$tools_task" == metrics ]]; then
  # cost: one cached build and one artifact launch. The build process exits before
  # native metric tasks compile, so compiler memory does not overlap their work.
  "$tools_compiler" build tasks/metrics.hd --release --engine wasmtime
  exec "$tools_compiler" build/release/files/metrics.cwasm --engine wasmtime \
    --time-limit "$tools_deadline" -- "$@"
fi
exec "$tools_compiler" run "$tools_task" "${tools_run_flags[@]}" \
  --time-limit "$tools_deadline" -- "$@"
