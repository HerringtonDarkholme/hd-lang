#!/usr/bin/env bash
# Records how often each part of the compiler runs, and writes the counts into
# target/stages/hd_native.wasm. The build of `hd` after it lays the compiler's machine
# code out by them (crates/README.md, "hd's Own Engine"), as rustc's releases are built
# with a profile of their own runs. What `hd` writes stays the same. Run
# scripts/build-stages.sh before it; the next run of that after an edit of the compiler
# makes the module again, with no counts.
#
#   bash scripts/engine-profile.sh [--target TRIPLE]
#   cargo build --locked --profile dist -p hd_command --features dist --bin hd
#
# cost: one more build of `hd_engine` and of the crates over it, and about a minute of
# runs on two cores.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
cd "$root"
target=()
built="$root/target/dist"
if [[ $# -eq 2 && "$1" == --target ]]; then
  target=("$@")
  built="$root/target/$2/dist"
elif [[ $# -ne 0 ]]; then
  echo "engine-profile.sh: it takes --target and a triple, or nothing" >&2
  exit 1
fi
out="$root/target/engine-profile"
rm -rf "$out"
mkdir -p "$out/records" "$out/hello"
HD_ENGINE_RECORDS="$out/records" cargo build --locked --profile dist -p hd_command \
  --features dist --bin hd ${target[@]+"${target[@]}"} \
  --message-format=json-render-diagnostics > "$out/build.jsonl"
exe=hd
[[ -x "$built/$exe" ]] || exe=hd.exe
# The next build takes its place.
cp "$built/$exe" "$out/$exe"
hd="$out/$exe"
node scripts/bootstrap-tools-std.ts "$out/build.jsonl"
export HD_STD="$root/target/tools-bootstrap/lib/std" HD_STAGES="$root/target/stages"
export HD_CACHE="$out/cache" HD_BOOTSTRAP=1

# What people do most: a first run, one that finds all in the cache, and one after an edit.
# In copies, so that no `build/` of the checkout changes.
mkdir -p "$out/compiler"
cp -R selfhost/hd.toml selfhost/provider.ts selfhost/src "$out/compiler"
printf '[package]\nname = "hello"\n\n[capabilities]\nConsole = true\n' > "$out/hello/hd.toml"
mkdir "$out/hello/src"
printf 'pub fn main() -> void $ Console:\n    println("hello")\n\ntests:\n    use std.testing.assert_equal\n\n    it("adds"):\n        assert_equal(1 + 1, 2)\n' \
  > "$out/hello/src/main.hd"
(
  cd "$out/hello"
  for _ in 1 2; do
    "$hd" check
    "$hd" run
    "$hd" test
    "$hd" build
    printf '\nfn more(n: i32) -> i32: n + 1\n' >> src/main.hd
  done
  cd "$out/compiler"
  for _ in 1 2; do
    "$hd" check
    "$hd" build src/bin/image_stage.hd
    "$hd" test src/own/insert.hd
    printf '\nfn more(n: i32) -> i32: n + 1\n' >> src/own/drop_flags.hd
  done
) > "$out/runs.log" 2>&1 || { cat "$out/runs.log" >&2; exit 1; }

(cd selfhost && "$hd" build --release --engine native --format native src/bin/stage_counts.hd)
"$hd" --engine native selfhost/build/release/files/stage_counts.native -- \
  "$out/records" "$HD_STAGES/hd_native.wasm"
# The manifest has the hash of each module.
rm "$HD_STAGES/hd-stages.manifest"
unset HD_STD HD_STAGES HD_CACHE
bash scripts/build-stages.sh
