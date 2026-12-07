#!/usr/bin/env bash
# Runs rebar's curated set and regex-redux on std.regex (bench/external/rebar) and on
# Rust regex, PCRE2, Go and V8, then prints the table (the hd rebar-report task).
# usage: bash bench/external/rebar/run.sh [REBAR_DIR] [CSV]
# HD names a compiler built with `--features wasmtime` whose adjacent
# lib/std is today's (default target/release/hd); HD_CACHE is passed through.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
rebar=${1:-$root/target/rebar}
csv=${2:-$rebar/hd.csv}
hd=${HD:-$root/target/release/hd}
commit=463d00f31887e84c38467805b9e3122c314b9521

if [ ! -d "$rebar" ]; then
    git clone https://github.com/BurntSushi/rebar "$rebar"
    git -C "$rebar" checkout --quiet "$commit"
    # The vendored PCRE2 ships pcre2posix.c without its header; rebar never
    # calls the POSIX wrapper, so the build leaves it out.
    rm "$rebar/engines/pcre2/upstream/src/pcre2posix.c"
fi

# hd's regex behaves like Go's, so hd runs every benchmark Go runs, with
# Go's count; the runner refuses the multi-pattern ones, as Go does.
if ! grep -q "name = \"hd/wasmtime\"" "$rebar/benchmarks/engines.toml"; then
    for engine in wasmtime node; do
        artifact=$([ $engine = wasmtime ] && echo cwasm || echo wasm)
        cat >> "$rebar/benchmarks/engines.toml" <<EOF

[[engine]]
  name = "hd/$engine"
  cwd = "$root/bench/external/rebar"
  [engine.version]
    bin = "$hd"
    args = ["--version"]
    regex = 'hd (?P<version>\S+)'
  [engine.run]
    bin = "$hd"
    args = ["build/release/rebar_runner.$artifact", "--engine", "$engine"]
  [[engine.build]]
    bin = "$hd"
    args = ["build", "--release", "--engine", "$engine"]
EOF
    done
    for file in "$rebar"/benchmarks/definitions/curated/*.toml "$rebar/benchmarks/definitions/imported/regex-redux.toml"; do
        perl -pi -e "s|^  'go/regexp',\$|  'go/regexp',\n  'hd/wasmtime',\n  'hd/node',|" "$file"
    done
fi

engines='^(rust/regex|pcre2|go/regexp|javascript/v8|hd/wasmtime|hd/node)$'
benches='^(curated/|imported/regex-redux)'
(cd "$rebar" && cargo build --release --quiet)
"$rebar/target/release/rebar" build --dir "$rebar/benchmarks" -e "$engines"
# One second per benchmark and engine, half a second of warmup: a whole
# run fits in ten minutes.
"$rebar/target/release/rebar" measure --dir "$rebar/benchmarks" -e "$engines" -f "$benches" \
    --max-time 1s --max-warmup-time 500ms --timeout 120s > "$csv"
HD="$hd" bash "$root/scripts/hd-tools.sh" rebar-report "$csv"
