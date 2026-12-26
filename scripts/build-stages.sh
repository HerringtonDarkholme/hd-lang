#!/usr/bin/env bash
# Builds the stages that `selfhost/STAGES` lists, with stage0
# (scripts/stage0.sh), for crates/hd_stages to embed. Run it before cargo in
# a new checkout, and after an edit of a stage's inputs; cargo says when.
#
# For each stage it writes to target/stages/:
#   NAME.wasm    the module, which runs on V8 and on Wasmtime
#   NAME.inputs  stage0's pin and the inputs it was built from, which
#                crates/hd_stages/build.rs compares with the checkout
# and for a line with `of`, NAME.files in place of the module: what
# src/bin/std_files.hd writes of the files after `of`.
#
# cost: one read of each input; a stage whose inputs are those of its module
# builds nothing, and stage0 is not asked for. An edit of std lexes all of it
# again, 0.2 s.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
[[ $# -eq 0 ]] || { echo "build-stages.sh: it takes no arguments" >&2; exit 1; }
out="$root/target/stages"
mkdir -p "$out"
cd "$root/selfhost"
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

# record UNDER FILE...: each file after a line with its name, read below
# UNDER. One process for all of them: one a file took ten seconds of an
# unchanged checkout.
record() {
  perl -e 'my $under = shift; binmode STDOUT; undef $/;
    for my $file (@ARGV) {
      open(my $in, "<:raw", "$under$file") or die "$under$file: $!\n";
      print "== $file\n", scalar(<$in>) // "";
    }' -- "$@"
}

hd=
while read -r name inputs; do
  [[ "$name" == *: ]] || continue
  name="${name%:}"
  entry="src/bin/${name}_stage.hd" made="$name.wasm" texts=
  if [[ "$inputs" == *" of "* ]]; then
    entry=src/bin/std_files.hd made="$name.files"
    # shellcheck disable=SC2086 # the folders are words
    texts="$(cd "$root" && find ${inputs##* of } -type f \( -name '*.hd' -o -name '*.md' \) | LC_ALL=C sort)"
    inputs="${inputs%% of *}"
  fi
  # shellcheck disable=SC2086 # the inputs are words
  found="$(printf '%s\n' $inputs | grep -v =)" swaps="$(printf '%s\n' $inputs | grep = || true)"
  # shellcheck disable=SC2086
  files="$(find $found -type f | LC_ALL=C sort)"
  record="$(mktemp "$out/.$name-XXXXXX")"
  # shellcheck disable=SC2086 # the files are words
  record "" STAGE0 $files > "$record"
  # shellcheck disable=SC2086
  [[ -z "$texts" ]] || record "$root/" $texts >> "$record"
  for swap in $swaps; do printf '== %s\n' "$swap"; done >> "$record"
  if [[ -f "$out/$made" ]] && cmp -s "$record" "$out/$name.inputs"; then
    # Kept as it was, so its time does not change and cargo rebuilds nothing.
    mv "$record" "$out/.$name-last"
    continue
  fi
  # A package of the inputs alone: a module that STAGES does not list is
  # missing here, so none can change without the record changing. Its folder
  # is named by them, so it never holds a file of an earlier build.
  package="$out/build/$name-$(sha256 "$record")"
  mkdir -p "$package"
  # shellcheck disable=SC2086 # the files are words
  tar -cf - $files | tar -xf - -C "$package"
  for swap in $swaps; do cp "${swap#*=}" "$package/${swap%%=*}"; done
  # Its manifest names no executable, since most of their modules are absent.
  awk '/^\[/ { skip = /^\[\[executable\]\]/ } !skip' hd.toml > "$package/hd.toml"
  [[ -n "$hd" ]] || hd="$(bash "$root/scripts/stage0.sh")"
  echo "build-stages.sh: building $made" >&2
  # V8's build: a module for Wasmtime may use wide arithmetic, which V8 lacks.
  (cd "$package" && HD_CACHE="$out/cache" "$hd" build --release --engine node --format wasm "$entry")
  module="$package/build/release/files/$(basename "$entry" .hd).wasm"
  if [[ -n "$texts" ]]; then
    # From the root, so each path is the one its reader looks for.
    # shellcheck disable=SC2086 # the paths are words
    (cd "$root" && HD_CACHE="$out/cache" "$hd" --engine wasmtime "$module" -- "target/stages/.$made" $texts)
    module="$out/.$made"
  fi
  # The record last: a run that stops between the two builds again.
  mv "$module" "$out/$made"
  mv "$record" "$out/$name.inputs"
done < <(tr -d '\r' < STAGES)
