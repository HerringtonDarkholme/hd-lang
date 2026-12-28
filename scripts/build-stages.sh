#!/usr/bin/env bash
# Builds the stages that `selfhost/STAGES` lists, with stage0
# (scripts/stage0.sh), for crates/hd_stages to embed. Run it before cargo in
# a new checkout, and after an edit of a stage's inputs; cargo says when.
# With `--hd` it leaves out `page`, the largest one, which only the website's
# compiler holds (hd_stages' `page` feature).
#
# For each stage it writes to target/stages/:
#   NAME.wasm    the module, which runs on V8 and on Wasmtime
#   NAME.inputs  stage0's pin and the inputs it was built from, which
#                crates/hd_stages/build.rs compares with the checkout
# and for a line with src/bin/NAME_files.hd, NAME.files in place of the module:
# what that program writes of the files after `of`, or of the module if the
# line has none.
#
# Up to four stages build at once, and no more than HD_JOBS or the cores. Each
# gets half of those as its threads: the end of a build runs on one. Unasked,
# `hd` takes only the cores that the last minute's load left free
# (cli.jobs.default), which is one after a test run or a cargo build.
#
# cost: one read of each input; a stage whose inputs are those of its module
# builds nothing, and stage0 is not asked for. An edit of std lexes all of it
# again, 0.2 s.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
[[ $# -eq 0 || "$*" == --hd ]] || { echo "build-stages.sh: it takes --hd or nothing" >&2; exit 1; }
without="${1:+page}"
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

# build NAME PACKAGE RECORD: the module or the files of one stage, whose
# inputs are in the folder PACKAGE of build/ and written down in RECORD.
build() {
  set -euo pipefail
  local name="$1" package="$out/build/$2" record="$out/$3" entry="src/bin/$1_stage.hd" made="$1.wasm"
  # The program `hd` is no stage.
  if [[ "$name" == hd ]]; then entry=src/bin/hd.hd; fi
  local files="src/bin/$1_files.hd" built="$package/build/release/files" module
  if [[ -f "$package/$files" ]]; then made="$name.files"; fi
  echo "build-stages.sh: building $made" >&2
  # V8's build: a module for Wasmtime may use wide arithmetic, which V8 lacks.
  if [[ ! -f "$package.texts" ]]; then
    (cd "$package" && "$hd" build --release --engine node --format wasm "$entry")
    module="$built/$(basename "$entry" .hd).wasm"
  fi
  if [[ -f "$package/$files" ]]; then
    (cd "$package" && "$hd" build --release --engine node --format wasm "$files")
    # From the root, so each path is the one its reader looks for.
    # shellcheck disable=SC2046 # the paths are words
    (cd "$root" && "$hd" --engine wasmtime "$built/$(basename "$files" .hd).wasm" -- \
      "target/stages/.$made" $(if [[ -f "$package.texts" ]]; then cat "$package.texts"; else echo "${module#"$root/"}"; fi))
    module="$out/.$made"
  fi
  # The record last: a run that stops between the two builds again.
  mv "$module" "$out/$made"
  mv "$record" "$out/$name.inputs"
}

stale=
while read -r name inputs; do
  [[ "$name" == *: ]] || continue
  name="${name%:}"
  [[ "$name" != "$without" ]] || continue
  made="$name.wasm" texts=
  if [[ "$inputs" == *" src/bin/${name}_files.hd "* ]]; then made="$name.files"; fi
  if [[ "$inputs" == *" of "* ]]; then
    # shellcheck disable=SC2086 # the folders are words
    texts="$(cd "$root" && find ${inputs##* of } -type f \( -name '*.hd' -o -name '*.md' -o -name '*.contract' \) | LC_ALL=C sort)"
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
  [[ -z "$texts" ]] || printf '%s\n' "$texts" > "$package.texts"
  # Names alone, since the path of the checkout may hold a space.
  stale+="$(($(wc -c < "$record"))) $name ${package##*/} ${record##*/}"$'\n'
done < <(tr -d '\r' < STAGES)
[[ -n "$stale" ]] || exit 0

hd="$(bash "$root/scripts/stage0.sh")"
cores="${HD_JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}"
at_once=$((cores < 4 ? cores : 4))
export root out hd HD_CACHE="$out/cache" HD_JOBS=$(((cores + 1) / 2))
export -f build
# The largest first, so that none of them starts last and runs alone. When one
# fails, the others still finish, and xargs gives the failure.
# shellcheck disable=SC2016 # the inner shell reads its own arguments
printf '%s' "$stale" | sort -rn | cut -d' ' -f2- |
  xargs -P "$at_once" -n 3 bash -c 'build "$@"' build-stages.sh
