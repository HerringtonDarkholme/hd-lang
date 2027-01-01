#!/usr/bin/env bash
# Makes a profile to build `hd` with (crates/README.md, "Stages As Machine
# Code"): how often each branch of `hd` ran while it did the work below.
# `rustc` lays the code out by it. What `hd` writes stays the same.
#
#   bash scripts/hd-profile.sh     a release's: writes
#                                  target/profile/hd.profdata, and the
#                                  part of the stages, stages.profdata, for
#                                  `cargo install` (crates/hd_native/codegen).
#                                  A cold check takes a fifth less time.
#   RUSTFLAGS="-Cprofile-use=$PWD/target/profile/hd.profdata" cargo rustc \
#     --profile dist -p hd_command --features dist --bin hd --target TARGET \
#     -- $(bash scripts/hd-profile.sh --flags TARGET)
#
#   bash scripts/hd-profile.sh --flags TARGET    the flags that keep a release
#                                  small, for its last step alone
#
#   bash scripts/hd-profile.sh --stages    CI's: writes stages.profdata
#                                  alone, of the stages as CI's Linux tests
#                                  build them (.github/cargo-tests.toml).
#                                  .github/workflows/test.yml keeps
#                                  it for them.
#
# One profile serves every target, since the stages are the same Rust on each:
# of the functions of one part of the optimizer, ARM64 finds all but 2 of 851
# in a profile from x86-64. `rustc` ignores one that differs. The flags reach
# no build script, thanks to `--target`.
#
# One profile serves later commits too, as a function's symbol says what it is
# and not where it stands (crates/hd_native/codegen/names.rs).
#
# cost: one dist build, about ten minutes on four cores, and two minutes of
# its runs. With --stages, one build of the tests' `hd`, whose crates but
# `hd_native` are those of any other build, and three minutes of its runs.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
[[ $# -eq 0 || "$*" == --stages || ($# -eq 2 && "$1" == --flags) ]] ||
  { echo "hd-profile.sh: it takes --stages, --flags TARGET or nothing" >&2; exit 1; }
cd "$root"
out="$root/target/profile"

# With a profile, LLVM copies a function into its busy callers of up to ten
# times the usual size. Between the crates, which ThinLTO does while it links
# `hd`, most of that gained nothing: these limits take about 4 MB of 52 off
# `hd`, and its speed stays (2027-01-01, #3384). It copies fewer and smaller
# functions from one crate to another, and into a busy call. They are for that
# step alone: a check took 16% more time where each crate was compiled with
# them too.
if [[ "${1-}" == --flags ]]; then
  llvm="-import-instr-limit=10 -import-hot-multiplier=30 -inline-threshold=50 -hot-callsite-threshold=500"
  link=""
  case "$2" in
    # The blocks of a busy function that hardly run move behind all of them.
    # The linker is LLVM's here, which keeps equal functions once and the busy
    # ones together.
    x86_64-unknown-linux-gnu)
      llvm+=" -enable-split-machine-functions"
      link="-Clink-arg=-Wl,--icf=all -Clink-arg=-Wl,-z,keep-text-section-prefix" ;;
  esac
  # shellcheck disable=SC2086 # flags are words
  printf -- '-Cllvm-args=%s ' $llvm
  echo "$link"
  exit
fi

target="$(rustc -vV | sed -n 's/^host: //p')"
merge="$(rustc --print target-libdir)/../bin/llvm-profdata"
[[ -x "$merge" ]] || rustup component add llvm-tools
rm -rf "$out/raw" "$out/work"
mkdir -p "$out/work"

if [[ $# -eq 0 ]]; then
  RUSTFLAGS="-Cprofile-generate=$out/raw" cargo build --locked --profile dist \
    -p hd_command --features dist --target "$target" --target-dir "$out/build" \
    --message-format=json-render-diagnostics > "$out/build.jsonl"
  hd="$out/build/$target/dist/hd"
else
  # Only the stages count (crates/hd_native/codegen/main.rs). The packages and
  # features are CI's, so its caches have the other crates.
  HD_STAGES_COUNTS="$out/raw" cargo --config .github/cargo-tests.toml build --locked --release \
    --all-features -p hd_command -p hd_driver --bin hd --test conformance \
    --message-format=json-render-diagnostics > "$out/build.jsonl"
  built() {
    jq -r --arg name "$1" 'select(.executable != null and .target.name == $name).executable' "$out/build.jsonl"
  }
  hd="$(built hd)"
  # Small programs are most of what the tests compile: two samples of 5 % of
  # some areas, of all kinds of cases and of the optimized pipeline.
  for mode in HD_CONFORMANCE_ENGINE=native "HD_CONFORMANCE_PHASE=runtime HD_CONFORMANCE_PIPELINE=optimized"; do
    # shellcheck disable=SC2086 # a mode is words
    (cd crates/hd_driver && env $mode HD_CONFORMANCE_ONLY=std/,lang/traits/,lang/functions/ HD_CONFORMANCE_SHARD=0/20 \
      "$(built conformance)" --exact specification_conformance_passes_except_known_failures)
  done
fi
node scripts/bootstrap-tools-std.ts "$out/build.jsonl"

# A copy, so its `build/` and the cache are not the checkout's.
cp -r selfhost/hd.toml selfhost/src "$out/work"
export HD_STD="$root/target/tools-bootstrap/lib/std" HD_STAGES="$root/target/stages" HD_CACHE="$out/work/cache" HD_BOOTSTRAP=1
cd "$out/work"
"$hd" check
"$hd" build src/bin/front_stage.hd
"$hd" build --release --format wasm src/bin/opt_stage.hd
"$hd" build --release --format native src/bin/opt_stage.hd
"$merge" merge -o "$out/hd.profdata" "$out"/raw/*.profraw
# The names of the stages' functions hold the names of their crates. In the
# format before this LLVM's, so that the oldest `rustc` that builds hd reads it:
# 1.98, a major version of LLVM behind, silently took nothing of the newer one.
"$merge" merge --write-prev-version \
  --function='hd_(front|opt|code|host_abi|cache)_|hd_native_rt' \
  -o "$out/stages.profdata" "$out/hd.profdata"
