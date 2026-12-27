#!/usr/bin/env bash
# Prints what CI's cache of the vendored Cranelift build is named after
# (.github/workflows/test.yml): the vendored tree, and which build of the other
# crates in target/ it was compiled against. Cargo compiles a crate again when
# a crate it uses is newer, so a build of Cranelift is of use only with the very
# files it was made from, and each time those are built again, by another branch
# or after their cache was dropped, this names another entry.
#
# regalloc2 stands for them all: one cache holds them, and only Cranelift uses
# it.
#
# cost: one look at each file of regalloc2's build, about six.
set -euo pipefail
cd "${BASH_SOURCE[0]%/*}/.."
tree=$(git rev-parse HEAD:vendor/cranelift-codegen)
built=$(
  { find target/*/build/regalloc2 -type f \( -name '*.rlib' -o -name '*.rmeta' \) 2>/dev/null || true; } |
    LC_ALL=C sort | perl -ne 'chomp; print "$_ ", (stat $_)[9], "\n"' | git hash-object --stdin
)
echo "$tree-$built"
