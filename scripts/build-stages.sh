#!/usr/bin/env bash
# Builds the stages that `selfhost/STAGES` lists, with stage0
# (scripts/stage0.sh), into target/stages/ where hd and tests load them
# (`hd_stages::StageDir`). Run it before cargo in a new checkout, and after an
# edit of a stage's inputs; run `--check` (as `.githooks/pre-commit` does) to
# verify no stage is missing or older than its sources. With `--hd` it leaves
# out `page`, the largest one, which only the website's compiler embeds
# (`hd_stages`'s `page` feature).
#
# For each stage it writes to target/stages/:
#   NAME.wasm           the module, which runs on V8 and on hd's own engine
#   NAME.inputs         stage0's pin and the inputs it was built from, which
#                       `build-stages.sh --check` compares with the checkout
#   hd-stages.manifest  text manifest of runtime/test `.wasm` digests, renamed
#                       atomically last after every `.wasm` is in place
# and for a line with src/bin/NAME_files.hd, NAME.files in place of the module:
# what that program writes of the files after `of`, or of the module if the
# line has none. That of `qbe` writes qbe-counted.files too, for `HD_WORK`.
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
# Never let a caller's HD_STAGES or HD_STD make stage0 run this branch's stages
# or std instead of its own.
unset HD_STAGES HD_STD

root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
mode=build
without=
for arg in "$@"; do
  case "$arg" in
    --hd) without=page ;;
    --check) mode=check ;;
    *) echo "build-stages.sh: it takes --hd, --check, or nothing" >&2; exit 1 ;;
  esac
done
out="$root/target/stages"
if [[ "$mode" == build ]]; then
  mkdir -p "$out"
fi
cd "$root/selfhost"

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
  # V8's build: a module for `native` may use wide arithmetic, which V8 lacks.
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
    # What a program writes beside its file.
    local beside="$out/.$name-counted.files"
    [[ ! -f "$beside" ]] || mv "$beside" "$out/$name-counted.files"
  fi
  # Unchanged `.files` outputs keep their mtime so `hd_driver` and `hd_testkit`
  # build scripts do not rerun on unrelated `selfhost/` edits.
  if [[ "$made" == *.files && -f "$out/$made" ]] && cmp -s "$module" "$out/$made"; then
    rm -f "$module"
  else
    # The manifest of the module before goes first: a run that stops here leaves
    # none, so `--check` fails and the next run writes it.
    [[ "$made" == *.files ]] || rm -f "$out/hd-stages.manifest"
    mv "$module" "$out/$made"
  fi
  mv "$record" "$out/$name.inputs"
}

manifest_inputs="hd.toml provider.ts src/bin/stages_manifest.hd src/host.hd src/hash/le.hd src/hash/mod.hd src/hash/xxh3.hd"
tmp_check=
if [[ "$mode" == check ]]; then
  tmp_check="$(mktemp)"
  trap 'rm -f "$tmp_check"' EXIT
fi

stale=
old_stages=
manifest_files=
while read -r name inputs; do
  [[ "$name" == *: ]] || continue
  name="${name%:}"
  if [[ "$inputs" != *" src/bin/${name}_files.hd"* && "$name" != page ]]; then
    manifest_files+="$name.wasm"$'\n'
  fi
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
  if [[ "$mode" == check ]]; then
    record="$tmp_check"
  else
    record="$(mktemp "$out/.$name-XXXXXX")"
  fi
  # shellcheck disable=SC2086 # the files are words
  record "" STAGE0 $files > "$record"
  # shellcheck disable=SC2086
  [[ -z "$texts" ]] || record "$root/" $texts >> "$record"
  for swap in $swaps; do printf '== %s\n' "$swap"; done >> "$record"
  if [[ "$mode" == check ]]; then
    if [[ ! -f "$out/$made" || ! -f "$out/$name.inputs" ]] || ! cmp -s "$record" "$out/$name.inputs"; then
      old_stages+="$made"$'\n'
    fi
    continue
  fi
  if [[ -f "$out/$made" ]] && cmp -s "$record" "$out/$name.inputs"; then
    # Kept as it was, so its time does not change and cargo rebuilds nothing.
    mv "$record" "$out/.$name-last"
    continue
  fi
  # A package of the inputs alone: a module that STAGES does not list is
  # missing here, so none can change without the record changing. Each stage
  # keeps its folder, by which `hd` finds its last build: in a new one it starts
  # from the package's last, another stage's, and an edit costs three times as
  # much.
  package="$out/build/$name"
  rm -rf "${package:?}/src" "$package.texts"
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

if [[ "$mode" == check ]]; then
  if [[ ! -f "$out/hd-stages.manifest" ]]; then
    old_stages+="hd-stages.manifest"$'\n'
  elif [[ -f "$out/build/stages_manifest.inputs" ]]; then
    # shellcheck disable=SC2086 # fixed input list
    record "" STAGE0 $manifest_inputs > "$tmp_check"
    if ! cmp -s "$tmp_check" "$out/build/stages_manifest.inputs"; then
      old_stages+="hd-stages.manifest"$'\n'
    fi
  fi
  if [[ -n "$old_stages" ]]; then
    while IFS= read -r item; do
      [[ -n "$item" ]] || continue
      echo "build-stages.sh: $item is missing or older than its sources" >&2
    done <<< "$old_stages"
    echo "run: bash scripts/build-stages.sh${without:+ --hd}" >&2
    exit 1
  fi
  exit 0
fi

# `tools/src/publish_crates.hd` runs the manifest's writer too.
[[ -n "$stale" || ! -f "$out/hd-stages.manifest" || ! -f "$out/build/stages_manifest.wasm" ]] || exit 0

hd="$(bash "$root/scripts/stage0.sh")"
cores="${HD_JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}"
at_once=$((cores < 4 ? cores : 4))
export root out hd HD_CACHE="$out/cache" HD_JOBS=$(((cores + 1) / 2))
export -f build
# The largest first, so that none of them starts last and runs alone. When one
# fails, the others still finish, and xargs gives the failure.
# shellcheck disable=SC2016 # the inner shell reads its own arguments
if [[ -n "$stale" ]]; then
  printf '%s' "$stale" | sort -rn | cut -d' ' -f2- |
    xargs -P "$at_once" -n 3 bash -c 'build "$@"' build-stages.sh
fi

# Build the tiny manifest writer once (cached in target/stages/build/) and
# atomically rename `hd-stages.manifest` last, after every `.wasm` is in place.
manifest_bin="$out/build/stages_manifest.wasm"
manifest_rec="$(mktemp "$out/.stages_manifest-XXXXXX")"
# shellcheck disable=SC2086 # fixed input list
record "" STAGE0 $manifest_inputs > "$manifest_rec"
if [[ ! -f "$manifest_bin" ]] || ! cmp -s "$manifest_rec" "$out/build/stages_manifest.inputs"; then
  manifest_pkg="$out/build/stages_manifest"
  rm -rf "${manifest_pkg:?}/src"
  mkdir -p "$manifest_pkg"
  # shellcheck disable=SC2086
  tar -cf - $manifest_inputs | tar -xf - -C "$manifest_pkg"
  awk '/^\[/ { skip = /^\[\[executable\]\]/ } !skip' hd.toml > "$manifest_pkg/hd.toml"
  (cd "$manifest_pkg" && "$hd" build --release --engine node --format wasm src/bin/stages_manifest.hd)
  mv "$manifest_pkg/build/release/files/stages_manifest.wasm" "$manifest_bin"
  mv "$manifest_rec" "$out/build/stages_manifest.inputs"
else
  rm -f "$manifest_rec"
fi
sorted_manifest="$(printf '%s' "$manifest_files" | LC_ALL=C sort)"
manifest_tmp="$(mktemp "$out/.hd-stages.manifest-XXXXXX")"
# shellcheck disable=SC2086 # stage names have no whitespace
"$hd" --engine wasmtime "$manifest_bin" -- "$manifest_tmp" "$out" $sorted_manifest
if [[ -f "$out/hd-stages.manifest" ]] && cmp -s "$manifest_tmp" "$out/hd-stages.manifest"; then
  rm -f "$manifest_tmp"
else
  mv "$manifest_tmp" "$out/hd-stages.manifest"
fi
