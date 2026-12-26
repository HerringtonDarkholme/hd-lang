#!/usr/bin/env bash
# Makes the profile that a release builds `hd` with (crates/README.md, "Stages
# As Machine Code"): how often each branch of `hd` ran while it checked and
# built `selfhost`, the largest program in hd. `rustc` lays the code out by
# it, and a cold check takes a fifth less time. What `hd` writes stays the
# same.
#
#   bash scripts/hd-profile.sh     writes target/profile/hd.profdata, and the
#                                  part of the stages, stages.profdata, for
#                                  `cargo install` (crates/hd_native/codegen)
#   RUSTFLAGS="-Cprofile-use=$PWD/target/profile/hd.profdata" cargo build \
#     --profile dist -p hd_command --features dist --target TARGET
#
# One profile serves every target, since the stages are the same Rust on each:
# of the functions of one part of the optimizer, ARM64 finds all but 2 of 851
# in a profile from x86-64. `rustc` ignores one that differs. The flags reach
# no build script, thanks to `--target`.
#
# cost: one dist build, about ten minutes on four cores, and two minutes of
# its runs.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
[[ $# -eq 0 ]] || { echo "hd-profile.sh: it takes no arguments" >&2; exit 1; }
cd "$root"
out="$root/target/profile"
target="$(rustc -vV | sed -n 's/^host: //p')"
merge="$(rustc --print target-libdir)/../bin/llvm-profdata"
[[ -x "$merge" ]] || rustup component add llvm-tools
rm -rf "$out/raw" "$out/work"
mkdir -p "$out/work"

RUSTFLAGS="-Cprofile-generate=$out/raw" cargo build --locked --profile dist \
  -p hd_command --features dist --target "$target" --target-dir "$out/build" \
  --message-format=json-render-diagnostics > "$out/build.jsonl"
node scripts/bootstrap-tools-std.ts "$out/build.jsonl"
hd="$out/build/$target/dist/hd"

# A copy, so its `build/` and the cache are not the checkout's.
cp -r selfhost/hd.toml selfhost/src "$out/work"
export HD_STD="$root/target/tools-bootstrap/lib/std" HD_CACHE="$out/work/cache"
cd "$out/work"
"$hd" check
"$hd" build src/bin/front_stage.hd
"$hd" build --release --format wasm src/bin/opt_stage.hd
"$merge" merge -o "$out/hd.profdata" "$out"/raw/*.profraw
# The names of the stages' functions hold the names of their crates. In the
# format before this LLVM's, so that the oldest `rustc` that builds hd reads it:
# 1.98, a major version of LLVM behind, silently took nothing of the newer one.
"$merge" merge --write-prev-version \
  --function='hd_(front|opt|code|packages|host_abi)_|hd_native_rt' \
  -o "$out/stages.profdata" "$out/hd.profdata"
