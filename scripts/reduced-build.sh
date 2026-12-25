#!/usr/bin/env bash
# Builds `hd` without the Rust implementation of the ported stages and runs
# a few programs through it (crates/README.md, "Builds Without The Ported
# Rust"). The stages' modules come from the `hd` on PATH, or `$1`; `$2` is
# a reduced build made already.
# cost: one release build of hd_command, whose third-party crates a build
# with `--features wasmtime` has made already, and three small hd builds.
set -euo pipefail
cd "$(dirname "$0")/.."

other="${1:-hd}"
build_stage() {
  (cd "$1" && "$other" build --release --engine wasmtime --format wasm "src/bin/$2_stage.hd")
}
declines=crates/hd_driver/tests/programs/selfhost_front_declines
build_stage selfhost front
build_stage selfhost check
build_stage "$declines" front
hd="${2:-}"
if [[ -z "$hd" ]]; then
  bash scripts/build-stages.sh
  cargo build --release --locked -p hd_command --no-default-features --features wasmtime
  # Kept apart: a default build writes the same path.
  cp target/release/hd target/hd-reduced
  hd="$PWD/target/hd-reduced"
fi

work="$(mktemp -d)"
export HD_CACHE="$work/cache"
# expect STATUS TEXT COMMAND...: the command's exit status, and TEXT in what it prints.
expect() {
  local status="$1" text="$2" got=0 out
  shift 2
  out="$("$@" 2>&1)" || got=$?
  if [[ "$got" != "$status" || "$out" != *"$text"* ]]; then
    printf '%s\nexit %s, expected %s and `%s`: %s\n' "$out" "$got" "$status" "$text" "$*" >&2
    exit 1
  fi
}
mkdir -p "$work/app/src"
printf '[package]\nname = "app"\n' > "$work/app/hd.toml"
# Its documentation's example is a doc test, which `hd test` parses apart.
cat > "$work/app/src/lib.hd" <<'H'
## Doubles x.
##
## ```hd
## use pkg.{twice}
## use std.testing.assert_equal
##
## assert_equal(twice(2), 4)
## ```
pub fn twice(x: i32) -> i32:
    x * 2
H
cp "$work/app/src/lib.hd" "$work/whole.hd"
printf 'pub fn main() -> void $ Console:\n    println(missing)\n' > "$work/name.hd"
printf 'pub fn main() -> void $ Console:\n    println((1)\n' > "$work/syntax.hd"
printf 'pub fn main() -> void $ Console:\n    println("ran")\n' > "$work/run.hd"
expect 0 "ran" "$hd" "$work/run.hd"
expect 101 "unknown-name" "$hd" check "$work/name.hd"
expect 101 "unclosed-delimiter" "$hd" check "$work/syntax.hd"
expect 0 "" "$hd" fmt --check "$work/whole.hd"
(cd "$work/app" && expect 0 "1 passed" "$hd" test)
# The check stage beside the front stage, both given: `run.hd` is cached by
# neither, since a stage's key is part of the compiler's.
HD_SELFHOST=check expect 0 "ran" "$hd" "$work/run.hd"
# A file the ported stage declines has no Rust stage to go to.
export HD_SELFHOST_PATH="$PWD/$declines"
expect 101 "the ported \`syntax\` stage has no result for" "$hd" check "$work/run.hd"
expect 101 "it declined it, and this build has no Rust \`syntax\` stage" "$hd" check "$work/run.hd"
expect 101 "this build has no Rust \`syntax\` stage" "$hd" fmt --check "$work/whole.hd"
# This one has no check stage, and this `hd` cannot build it.
HD_SELFHOST=check expect 101 "it cannot build its \`check\` stage" "$hd" check "$work/run.hd"
export HD_SELFHOST_PATH="$work/app"
expect 101 "so it cannot build its \`front\` stage" "$hd" check "$work/run.hd"
echo "the reduced build passes"
