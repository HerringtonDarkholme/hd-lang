#!/usr/bin/env bash
# Records how often each part of the compiler's stages runs, for the machine
# code that hd's own engine makes of them (crates/README.md, "hd's Own Engine").
# It writes the counts into the modules in target/stages/, which every later
# `hd` loads until an input of a stage changes; other engines skip them. What
# `hd` writes stays the same. Run scripts/build-stages.sh --hd before it.
#
#   bash scripts/engine-profile.sh
#   scripts/own-engine.sh build --release -p hd_command --features wasmtime
#
# With counts, `hd check` of selfhost/ takes a tenth less processor time.
#
# cost: one release build of `hd`, whose crates but `hd_engine` and those over
# it are those of any other such build, and about four minutes of its runs.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
[[ $# -eq 0 ]] || { echo "engine-profile.sh: it takes no arguments" >&2; exit 1; }
cd "$root"
out="$root/target/engine-profile"
rm -rf "$out"
mkdir -p "$out/records" "$out/work"
HD_ENGINE_RECORDS="$out/records" scripts/own-engine.sh build --release \
  -p hd_command --features wasmtime
# A later build takes its place in target/.
cp target/release/hd "$out/hd"

# A copy, so its `build/` and the cache are not the checkout's.
cp -r selfhost/hd.toml selfhost/provider.ts selfhost/src "$out/work"
(
  cd "$out/work"
  export HD_CACHE="$out/cache"
  "$out/hd" check --tests
  "$out/hd" build --engine node --format wasm src/bin/front_stage.hd
  "$out/hd" build --release --engine node --format wasm src/bin/opt_stage.hd
)

stage0="$(bash scripts/stage0.sh)"
stages=()
for module in target/stages/*.wasm; do
  # The page's modules run in a browser alone.
  [[ "$module" == */page.wasm ]] || stages+=("$module")
done
(cd selfhost && "$stage0" build --release --engine wasmtime --format wasm src/bin/stage_counts.hd)
"$stage0" --engine wasmtime selfhost/build/release/files/stage_counts.wasm -- \
  "$out/records" "${stages[@]}"
# With no other work, it writes the manifest of the changed modules.
rm target/stages/hd-stages.manifest
bash scripts/build-stages.sh --hd
