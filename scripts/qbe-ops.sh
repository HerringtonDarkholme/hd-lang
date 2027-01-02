#!/usr/bin/env bash
# Writes selfhost/src/qbe/ops.hd, the numbers of QBE's operations, from
# vendor/qbe, and the numbers in selfhost/src/qbe/vector.hd of the names beside
# them. Run it after a change of vendor/qbe/ops.h: until then QBE refuses
# what the compiler gives it.
#
# cost: one build of QBE in a new folder, about ten seconds.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cp -R "$root/vendor/qbe/." "$work"
make -C "$work" clean qbe >/dev/null 2>&1 || { echo "qbe-ops.sh: QBE does not build" >&2; exit 1; }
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

rows="$root/selfhost/src/qbe/vector.hd"
awk '
  FILENAME != ARGV[2] { if ($1 " " $2 == "pub let") { sub(":", "", $3); of[$3] = $6 }; next }
  FNR == 1 {
    split("ONE TWO SWAP SHIFT NEGATE INVERT", names); for (k in names) of[names[k]] = (k - 1) * 2 ^ 24
    split("I32 I64 F32 F64 V128", types); for (k in types) of[types[k]] = (128 - k) * 2 ^ 16
  }
  /^    0x[0-9A-F]+, # / {
    sum = 0
    for (k = 3; k <= NF; k++) {
      if ($k !~ /^[0-9]+$/ && !($k in of)) { print "qbe-ops.sh: no operation " $k > "/dev/stderr"; exit 1 }
      sum += $k ~ /^[0-9]+$/ ? $k : of[$k]
    }
    sub(/0x[0-9A-F]+/, sprintf("0x%07X", sum))
  }
  { print }
' "$root/selfhost/src/qbe/ops.hd" "$rows" > "$work/vector.hd"
cp "$work/vector.hd" "$rows"
