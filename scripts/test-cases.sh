#!/usr/bin/env bash
# Builds the compiler's stages that one suite of the driver's tests loads, and
# runs the cases that CASES names: the loop after an edit in `selfhost/`.
#
#   scripts/test-cases.sh stages own/x.hd            stage cases (HD_STAGE_ONLY)
#   scripts/test-cases.sh conformance lang/x/y.hd    spec cases (HD_CONFORMANCE_ONLY)
#
# CASES is what the variable takes, a list with commas. The other variables of
# a suite, as HD_BLESS, hold as they do for `cargo test`.
#
# The other stages may stay old: the manifest then leaves them out, and a test
# that loads one stops with its name. Before a commit, build them all
# (`scripts/build-stages.sh`), as `.githooks/pre-commit` asks.
#
# Release builds, as everywhere. After an edit of one ownership pass, dev builds
# of `opt` and `code` took 0.6 s less, and then one case 1 s more and 147
# cases 31 s in place of 15 (4 cores, 2026-12-31).
#
# cost: a build of each stage below whose inputs changed, and cargo's look at
# the crates.
set -euo pipefail
usage() {
  echo "usage: test-cases.sh stages|conformance CASES" >&2
  exit 2
}
[[ $# -eq 2 && -n "$2" ]] || usage
# The stages of a build (`hd_stages::testing::Embedded`), and the runner's own.
stages=(driver front opt code cache)
case "$1" in
  stages)
    stages+=(cases tir_view)
    export HD_STAGE_ONLY="$2"
    set -- "$1"
    ;;
  conformance)
    stages+=(conformance)
    export HD_CONFORMANCE_ONLY="$2"
    # Its two std suites read the variable too, and fail when it names none
    # of their modules.
    set -- "$1" -- --exact specification_conformance_passes_except_known_failures
    ;;
  *) usage ;;
esac
cd -- "${BASH_SOURCE[0]%/*}/.."
bash scripts/build-stages.sh "${stages[@]}"
# As CI has them, the stages run as machine code in the test's process.
exec cargo test -q -p hd_driver --features native --test "$@"
