#!/usr/bin/env bash
# Checks that every test build asks for one set of features
# (crates/README.md, "One Feature Set"): a package that the tests of
# `hd_driver` build has the same features in every other selection that
# builds it, so cargo keeps one copy of it.
#
# cost: one `cargo tree` per selection, which compiles nothing.
set -euo pipefail
cd "$(dirname "$0")/.."

selections=(
  "-p hd_driver"
  "-p hd_command --features hd_command/wasmtime"
  "-p hd_command"
  "-p hd_check"
  "-p hd_deps"
  "-p hd_doc"
  "-p hd_lint"
  "-p hd_lsp"
  "-p hd_resolve"
  "-p hd_run_wasmtime"
  "-p hd_syntax"
  "-p hd_wasm"
)
for selection in "${selections[@]}"; do
  # A row is the selection, a package, its version and one feature.
  # shellcheck disable=SC2086 # a selection is words
  cargo tree --locked $selection -e normal,build,dev,features --prefix none -f '{p} [{f}]' |
    sed -nE 's/^([^ ]+ v[^ ]+) (\([^)]*\) )*\[(.*)\]$/\1 \3/p' |
    awk -v selection="${selection// /_}" '{
      print selection, $1, $2, "-"
      n = split($3, f, ",")
      for (i = 1; i <= n; i++) print selection, $1, $2, f[i]
    }' | LC_ALL=C sort -u
done | awk '
  { package = $2 " " $3 }
  $1 != last { last = $1; selections[++count] = $1 }
  { built[$1, package] = 1; has[$1, package, $4] = 1; features[package, $4] = 1 }
  END {
    for (key in features) {
      split(key, k, SUBSEP)
      if (!((selections[1], k[1]) in built)) continue
      mine = (selections[1], k[1], k[2]) in has
      for (i = 2; i <= count; i++) {
        if (!((selections[i], k[1]) in built)) continue
        if (((selections[i], k[1], k[2]) in has) == mine) continue
        printf "%s: `%s` is on in only one of %s and %s\n", k[1], k[2], selections[1], selections[i]
        bad = 1
      }
    }
    if (bad) print "ask for it in crates/hd_features/Cargo.toml (crates/README.md, \"One Feature Set\")"
    exit bad
  }'
