#!/usr/bin/env bash
# Builds the stages that `selfhost/STAGES` lists, with stage0
# (scripts/stage0.sh), for crates/hd_stages to embed. Run it before cargo in
# a new checkout, and after an edit of a stage's inputs; cargo says when.
#
# For each stage it writes to target/stages/:
#   NAME.wasm    the module, which runs on V8 and on Wasmtime
#   NAME.inputs  stage0's pin and the inputs it was built from, which
#                crates/hd_stages/build.rs compares with the checkout
#
# cost: one read of each input; a stage whose inputs are those of its module
# builds nothing, and stage0 is not asked for.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
[[ $# -eq 0 ]] || { echo "build-stages.sh: it takes no arguments" >&2; exit 1; }
out="$root/target/stages"
mkdir -p "$out"
cd "$root/selfhost"
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

hd=
while read -r name inputs; do
  [[ "$name" == *: ]] || continue
  name="${name%:}"
  # shellcheck disable=SC2086 # the inputs are words
  found="$(printf '%s\n' $inputs | grep -v =)"
  # shellcheck disable=SC2086
  swaps="$(printf '%s\n' $inputs | grep = || true)"
  # shellcheck disable=SC2086
  files="$(find $found -type f | LC_ALL=C sort)"
  record="$(mktemp "$out/.$name-XXXXXX")"
  for file in STAGE0 $files; do
    printf '== %s\n' "$file"
    cat "$file"
  done > "$record"
  for swap in $swaps; do printf '== %s\n' "$swap"; done >> "$record"
  if [[ -f "$out/$name.wasm" ]] && cmp -s "$record" "$out/$name.inputs"; then
    # Kept as it was, so its time does not change and cargo rebuilds nothing.
    mv "$record" "$out/.$name-last"
    continue
  fi
  # A package of the inputs alone: a module that STAGES does not list is
  # missing here, so none can change without the record changing. Its folder
  # is named by them, so it never holds a file of an earlier build.
  package="$out/build/$name-$(sha256 "$record")"
  for file in $files; do
    mkdir -p "$package/$(dirname "$file")"
    cp "$file" "$package/$file"
  done
  for swap in $swaps; do cp "${swap#*=}" "$package/${swap%%=*}"; done
  # Its manifest names no executable, since most of their modules are absent.
  awk '/^\[/ { skip = /^\[\[executable\]\]/ } !skip' hd.toml > "$package/hd.toml"
  [[ -n "$hd" ]] || hd="$(bash "$root/scripts/stage0.sh")"
  echo "build-stages.sh: building the $name stage" >&2
  # V8's build: a module for Wasmtime may use wide arithmetic, which V8 lacks.
  (cd "$package" && HD_CACHE="$out/cache" "$hd" build --release --engine node --format wasm "src/bin/${name}_stage.hd")
  # The record last: a run that stops between the two builds again.
  mv "$package/build/release/files/${name}_stage.wasm" "$out/$name.wasm"
  mv "$record" "$out/$name.inputs"
done < <(tr -d '\r' < STAGES)
