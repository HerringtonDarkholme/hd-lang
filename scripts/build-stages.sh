#!/usr/bin/env bash
# Builds the stages that `selfhost/STAGES` lists, with stage0
# (scripts/stage0.sh), into target/stages/ where hd and tests load them
# (`hd_program::Programs`). Run it before cargo in a new checkout, and after an
# edit of a stage's inputs; run `--check` (as `.githooks/pre-commit` does) to
# verify no stage is missing or older than its sources.
#
# For each stage it writes to target/stages/:
#   NAME.wasm           the module, which runs on V8 and on hd's own engine
#   NAME.inputs         stage0's pin and the inputs it was built from, which
#                       `build-stages.sh --check` compares with the checkout
#   hd-stages.manifest  text manifest of runtime/test `.wasm` digests, renamed
#                       atomically last after every `.wasm` is in place
# and for a line with src/bin/NAME_files.hd, NAME.files in place of the module:
# what that program writes of the files after `of`.
#
# The program `hd_native`, the compiler in one process for the system's memory,
# is none that stage0 can build: it builds src/bin/bootstrap.hd from the line's
# files, and that compiles the line's src/bin/hd_native.hd, as Go's toolchain1
# builds its toolchain2. hd_native.wasm holds it in the low IR that this commit's
# engine makes machine code of, and is the same for every machine. The same run makes
# src/bin/image_stage.hd, the program that makes the image of a module, and
# src/bin/image_files.hd writes image.files of it: what crates/hd_engine has QBE make the
# first machine code of, as it can run no other program to make it. And it makes
# src/bin/frames_stage.hd, frames.wasm, which executables hold for their panics, and those
# that only tests in Rust run (src/bin/{host_abi,durable,abi_model}_stage.hd).
#
# Up to four stages build at once, and no more than HD_JOBS or the cores. Each
# gets half of those as its threads: the end of a build runs on one. Unasked,
# `hd` takes only the cores that the last minute's load left free
# (cli.jobs.default), which is one after a test run or a cargo build.
#
# cost: one read of each input; a stage whose inputs are those of its module
# builds nothing, and stage0 is not asked for. An edit of std lexes all of it
# again, 0.2 s. An edit of a file of hd_native, or of std, compiles all of it again:
# 180 s and 6.1 GB with stage0, on one thread, until stage0 is a release whose checker
# and std take the compiler's threads (src/unified/alone.hd), and 54 s on four
# cores with the checkout's own hd, or 100 s the first time after cargo built that.
#
# The checkout's own hd, target/release/hd or else target/debug/hd, builds
# bootstrap.hd in place of stage0, with the threads, as an edit of Go's compiler is
# built by the one before it. The module is the same, since this commit's compiler
# makes it either way. What that hd runs, the modules and the std that it was built
# with, stays in target/stages/given/ until cargo builds it again. Where it cannot
# build, stage0 does, which costs the first attempt once more.
#
# HD_STAGES_HD=PATH names another hd for it. HD_STAGES_HD= (empty) takes stage0, also
# for a module that the checkout's hd made: run it before you hand over a change, for
# the code of selfhost/ has to compile with stage0. CI, and a checkout with no hd,
# always take stage0.
set -euo pipefail
# Never let a caller's HD_STAGES or HD_STD make stage0 run this branch's stages
# or std instead of its own.
unset HD_STAGES HD_STD

root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
mode=build
for arg in "$@"; do
  case "$arg" in
    --check) mode=check ;;
    *) echo "build-stages.sh: it takes --check, or nothing" >&2; exit 1 ;;
  esac
done
out="$root/target/stages"
given=
if [[ -n "${HD_STAGES_HD:-}" ]]; then
  given="$(realpath "$HD_STAGES_HD")"
elif [[ -z "${HD_STAGES_HD+set}" && -z "${CI:-}" ]]; then
  for own in "$root/target/release/hd" "$root/target/debug/hd"; do
    if [[ -z "$given" && -x "$own" ]]; then given="$own"; fi
  done
fi
if [[ "$mode" == build ]]; then
  mkdir -p "$out"
fi
cd "$root/selfhost"
# The programs that hd_native's run makes beside it.
beside="frames host_abi durable abi_model"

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

# there FILE...: whether each is there.
there() {
  local file
  for file in "$@"; do [[ -f "$file" ]] || return 1; done
}

# stand_aside PACKAGE: puts the files back that others stand in for, which they
# do for stage0 alone.
stand_aside() {
  local file
  while IFS= read -r file; do
    mv "$file" "${file%.own}"
  done < <(find "$1/src" -name '*.hd.own')
}

# with_given PACKAGE: bootstrap.hd, built and run by the hd that the checkout has. In a
# copy of PACKAGE, so that stage0 finds its own as it was.
with_given() {
  local package="$out/build/hd_native.given"
  mkdir -p "$package"
  rm -rf "${package:?}/src"
  cp -R "$1/." "$package/"
  rm -rf "${package:?}/build/release/files"
  stand_aside "$package"
  (
    export HD_JOBS="$cores" HD_BOOTSTRAP=1
    if [[ ! -d "${given%/*}/lib/stages" ]]; then export HD_STAGES="$out/given" HD_STD="$out/given/std"; fi
    cd "$package" &&
      "$given" build --release --engine native --format native src/bin/bootstrap.hd &&
      "$given" --engine native build/release/files/bootstrap.native -- \
        "$package" "$root/lib/std" "$root/lib/rt_entry.hd" "$cores" "${programs[@]}"
  )
}

# build NAME PACKAGE RECORD: the module or the files of one stage, whose
# inputs are in the folder PACKAGE of build/ and written down in RECORD.
build() {
  set -euo pipefail
  local name="$1" package="$out/build/$2" record="$out/$3" entry="src/bin/$1_stage.hd" made="$1.wasm"
  local files="src/bin/$1_files.hd" built="$package/build/release/files" module
  if [[ -f "$package/$files" ]]; then made="$name.files"; fi
  echo "build-stages.sh: building $made" >&2
  if [[ "$name" == hd_native ]]; then
    module="$out/.$made"
    local sources=("$package" "$root/lib/std" "$root/lib/rt_entry.hd") image="$out/.image"
    local programs=(bin.hd_native "$module" bin.image_stage "$image.wasm") program
    for program in $beside; do programs+=("bin.${program}_stage" "$out/.$program.wasm"); done
    # Before the files are there that stage0 refuses.
    (cd "$package" && "$hd" build --release --engine native src/bin/image_files.hd)
    if [[ -n "$given" ]] && with_given "$package"; then
      touch "$out/given/made"
    else
      [[ -z "$given" ]] ||
        echo "build-stages.sh: $given does not build hd_native, so stage0 does" >&2
      # It needs more memory than 32 bits address. A stage0 whose `native` programs have
      # OS memory needs neither the target nor the format, and refuses them.
      (cd "$package" && "$hd" build --release --engine native --target wasm64 --format wasm src/bin/bootstrap.hd)
      stand_aside "$package"
      "$hd" --engine native "$built/bootstrap.wasm" -- "${sources[@]}" 1 "${programs[@]}"
      rm -f "$out/given/made"
    fi
    "$hd" --engine native "$built/image_files.native" -- "$image.files" "$image.wasm"
    # Most edits of the compiler change nothing that the engine's build reads.
    if [[ -f "$out/image.files" ]] && cmp -s "$image.files" "$out/image.files"; then
      rm -f "$image.files"
    else
      mv "$image.files" "$out/image.files"
    fi
    rm -f "$image.wasm" "$out/hd-stages.manifest"
    for program in $beside; do
      # A checkout of before this stage was part of hd_native takes the record for its own.
      rm -f "$out/$program.inputs"
      mv "$out/.$program.wasm" "$out/$program.wasm"
    done
  # V8's build: a module for `native` may use wide arithmetic, which V8 lacks.
  elif [[ ! -f "$package.texts" ]]; then
    (cd "$package" && "$hd" build --release --engine node --format wasm "$entry")
    module="$built/$(basename "$entry" .hd).wasm"
  fi
  if [[ -f "$package/$files" ]]; then
    (cd "$package" && "$hd" build --release --engine native "$files")
    # From the root, so each path is the one its reader looks for.
    # shellcheck disable=SC2046 # the paths are words
    (cd "$root" && "$hd" --engine native "$built/$(basename "$files" .hd).native" -- \
      "target/stages/.$made" $(if [[ -f "$package.texts" ]]; then cat "$package.texts"; else echo "${module#"$root/"}"; fi))
    module="$out/.$made"
  fi
  # Unchanged `.files` outputs keep their mtime so `hd_program`'s
  # build script does not rerun on unrelated `selfhost/` edits.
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
  if [[ "$inputs" != *" src/bin/${name}_files.hd"* ]]; then
    manifest_files+="$name.wasm"$'\n'
  fi
  # hd_native's run makes these beside it.
  others=()
  if [[ "$name" == hd_native ]]; then
    others=("$out/image.files")
    for program in $beside; do
      others+=("$out/$program.wasm")
      manifest_files+="$program.wasm"$'\n'
    done
  fi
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
    if ! there "$out/$made" "$out/$name.inputs" ${others[@]+"${others[@]}"} || ! cmp -s "$record" "$out/$name.inputs"; then
      old_stages+="$made"$'\n'
    fi
    continue
  fi
  if there "$out/$made" ${others[@]+"${others[@]}"} &&
    [[ "$name" != hd_native || -n "$given" || ! -f "$out/given/made" ]] &&
    cmp -s "$record" "$out/$name.inputs"; then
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
  for swap in $swaps; do
    if [[ -f "$package/${swap%%=*}" ]]; then mv "$package/${swap%%=*}" "$package/${swap%%=*}.own"; fi
    cp "${swap#*=}" "$package/${swap%%=*}"
  done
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
    echo "run: bash scripts/build-stages.sh" >&2
    exit 1
  fi
  exit 0
fi

# `tools/src/publish_crates.hd` runs the manifest's writer too.
[[ -n "$stale" || ! -f "$out/hd-stages.manifest" || ! -f "$out/build/stages_manifest.wasm" ]] || exit 0

hd="$(bash "$root/scripts/stage0.sh")"
cores="${HD_JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}"
at_once=$((cores < 4 ? cores : 4))
# hd's own package may use `std.rt` (`module.rt.own-compiler`).
# An hd that cargo built runs the modules of target/stages/, which this run
# replaces, and the std of the checkout. One of a release has its own.
if [[ -n "$given" && ! -d "${given%/*}/lib/stages" ]] &&
  [[ "$given" -nt "$out/given/hd-stages.manifest" || "$(cat "$out/given/of" 2>/dev/null)" != "$given" ]]; then
  if [[ -n "$(find "$root/lib/std" -newer "$given" -print -quit)" ]]; then
    echo "build-stages.sh: lib/std is newer than $given, so stage0 builds hd_native" >&2
    given=
  elif [[ ! -f "$out/hd-stages.manifest" || ! -f "$out/std.files" ]]; then
    echo "build-stages.sh: target/stages/ has no manifest for $given, so stage0 builds hd_native" >&2
    given=
  else
    rm -rf "${out:?}/given"
    mkdir "$out/given"
    # A new module is a new file, so these stay as they are.
    ln "$out"/*.wasm "$out/given/"
    cp -R "$root/lib/std" "$out/given/std"
    # With its manifest, the first part of std.files, which gets hd's version as in
    # crates/hd_program/src/std_manifest.rs (`with_version`).
    version="$(HD_STAGES="$out/given" "$given" --version || true)"
    perl -e 'binmode STDIN; binmode STDOUT; undef $/; my $all = <STDIN>;
      my $own = substr($all, 4, unpack("V", $all));
      print substr($own, 0, 24), pack("V/a*", shift), substr($own, 28);' -- "${version#hd }" \
      < "$out/std.files" > "$out/given/std/hd-std.manifest"
    cp "$out/hd-stages.manifest" "$out/given/"
    printf '%s' "$given" > "$out/given/of"
  fi
fi
export root out hd given cores beside HD_CACHE="$out/cache" HD_JOBS=$(((cores + 1) / 2)) HD_BOOTSTRAP=1
export -f build stand_aside with_given
# The largest first, so that none of them starts last and runs alone. When one
# fails, the others still finish, and xargs gives the failure.
# shellcheck disable=SC2016 # the inner shell reads its own arguments
if [[ -n "$stale" ]]; then
  printf '%s' "$stale" | sort -rn | cut -d' ' -f2- |
    xargs -P "$at_once" -n 3 bash -c 'build "$@"' build-stages.sh
fi

# Build the tiny manifest writer once (cached in target/stages/build/) and
# atomically rename `hd-stages.manifest` last, after every `.wasm` is in place.
manifest_bin="$out/build/stages_manifest.native"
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
  (cd "$manifest_pkg" && "$hd" build --release --engine native src/bin/stages_manifest.hd)
  mv "$manifest_pkg/build/release/files/stages_manifest.native" "$manifest_bin"
  mv "$manifest_rec" "$out/build/stages_manifest.inputs"
else
  rm -f "$manifest_rec"
fi
sorted_manifest="$(printf '%s' "$manifest_files" | LC_ALL=C sort)"
manifest_tmp="$(mktemp "$out/.hd-stages.manifest-XXXXXX")"
# shellcheck disable=SC2086 # stage names have no whitespace
"$hd" --engine native "$manifest_bin" -- "$manifest_tmp" "$out" $sorted_manifest
if [[ -f "$out/hd-stages.manifest" ]] && cmp -s "$manifest_tmp" "$out/hd-stages.manifest"; then
  rm -f "$manifest_tmp"
else
  mv "$manifest_tmp" "$out/hd-stages.manifest"
fi
