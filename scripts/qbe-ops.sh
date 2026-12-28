#!/usr/bin/env bash
# Writes selfhost/src/qbe/ops.hd, the numbers of QBE's operations, from
# vendor/qbe. Run it after a change of vendor/qbe/ops.h: until then QBE refuses
# what the compiler gives it.
#
# cost: one build of QBE in a new folder, about ten seconds.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cp -R "$root/vendor/qbe/." "$work"
make -C "$work" qbe >/dev/null 2>&1 || { echo "qbe-ops.sh: QBE does not build" >&2; exit 1; }
"$work/qbe" -l | awk '
  NR == 1 {
    print "## The numbers of QBE\x27s operations. `scripts/qbe-ops.sh` writes this file from"
    print "## `vendor/qbe`; QBE refuses the words of another set of operations."
    print ""
    print "## What the operations below are: a hash of their names and numbers."
    print "pub let OPERATIONS: u32 = " $1
    print "## Of no operation."
    print "pub let NONE: u32 = 0"
    next
  }
  { print "pub let " toupper($2) ": u32 = " $1 }
' > "$root/selfhost/src/qbe/ops.hd"
