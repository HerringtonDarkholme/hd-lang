#!/usr/bin/env bash
# Builds the stages that `selfhost/STAGES` lists, with stage0
# (scripts/stage0.sh), into target/stages/ where hd and tests load them
# (`hd_stages::StageDir`). Run it before cargo in a new checkout, and after an
# edit of a stage's inputs; run `--check` (as `.githooks/pre-commit` does) to
# verify no stage is missing or older than its sources. With `--hd` it leaves
# out `page`, the largest one, which only the website's compiler embeds
# (`hd_stages`'s `page` feature).
#
# With names of STAGES it builds those, and what cargo's build scripts read
# (the `.files` below). The other stages may stay old: the manifest lists only
# modules as new as their sources, so a test that loads an old one stops and
# names it. `scripts/test-cases.sh` runs cases with the stages that they need.
#
# For each stage it writes to target/stages/:
#   NAME.wasm           the module, which runs on V8 and on hd's own engine
#   NAME.inputs         stage0's pin and the inputs it was built from, which
#                       `build-stages.sh --check` compares with the checkout
#   hd-stages.manifest  text manifest of runtime/test `.wasm` digests, renamed
#                       atomically last after every `.wasm` is in place
# and for a line with src/bin/NAME_files.hd, NAME.files in place of the module:
# what that program writes of the files after `of`, or of the module if the
# line has none.
#
# Up to four stages build at once, and no more than HD_JOBS or the cores. Each
# gets half of those as its threads: the end of a build runs on one. Unasked,
# `hd` takes only the cores that the last minute's load left free
# (cli.jobs.default), which is one after a test run or a cargo build.
#
# cost: one read of each input and of each stage's record of them, 0.1 s; a stage
# whose inputs are those of its module builds nothing, and stage0 is not asked
# for. An edit of std lexes all of it again, 0.2 s.
set -euo pipefail
# Never let a caller's HD_STAGES or HD_STD make stage0 run this branch's stages
# or std instead of its own.
unset HD_STAGES HD_STD

root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
mode=build
without=
names=
for arg in "$@"; do
  case "$arg" in
    --hd) without=page ;;
    --check) mode=check ;;
    -*) echo "build-stages.sh: it takes --hd, --check, names of selfhost/STAGES, or nothing" >&2; exit 1 ;;
    *) names+="$arg " ;;
  esac
done
if [[ -n "$names" && "$mode$without" != build ]]; then
  echo "build-stages.sh: --hd and --check take no names" >&2
  exit 1
fi
out="$root/target/stages"
if [[ "$mode" == build ]]; then
  mkdir -p "$out/build"
fi
cd "$root/selfhost"

# compare OUT MODE WITHOUT NAME...: reads lines of STAGES and compares the inputs
# of each with the record of its last build. It prints a line for each stage
# whose manifest line is due (`list NAME.wasm`), and for each one to build or, with
# the mode `check`, that is old:
#   old WHAT                       in the mode `check`
#   build BYTES NAME PACKAGE RECORD SWAP...
# and leaves beside the folder PACKAGE its files (PACKAGE.list) and, for a line
# with `of`, those after it (PACKAGE.texts).
#
# cost: one process, and one read of each input and of each record: a process
# for each stage took 0.3 s of a run that built nothing.
compare() {
  perl -e '
    use strict;
    use File::Find;
    my ($out, $mode, $without, @names) = @ARGV;
    my %asked = map { $_ => 1 } @names;
    my (%text, %under);
    binmode STDOUT;
    sub text {
      my ($path) = @_;
      return \$text{$path} if defined $text{$path};
      open(my $in, "<:raw", $path) or die "build-stages.sh: $path: $!\n";
      local $/;
      $text{$path} = <$in> // "";
      return \$text{$path};
    }
    sub files {
      my ($at) = @_;
      return @{ $under{$at} //= do {
        my @found = grep { -f $_ } $at;
        -e $at or die "build-stages.sh: $at, which STAGES lists, is no file or folder\n";
        find({ no_chdir => 1, wanted => sub { push @found, $_ if -f $_ } }, $at) if -d $at;
        \@found;
      } };
    }
    sub keep {
      my ($path, $bytes) = @_;
      open(my $to, ">:raw", $path) or die "build-stages.sh: $path: $!\n";
      print $to $bytes;
      close($to) or die "build-stages.sh: $path: $!\n";
    }
    while (my $line = <STDIN>) {
      $line =~ s/\r?\n//;
      my ($name, $rest) = $line =~ /^([A-Za-z0-9_]+):\s*(.*)/ or next;
      my $writer = $name eq "stages_manifest";
      # A checkout whose stages came from a cache may have no writer.
      next if $writer && $mode eq "check" && !-f "$out/build/$name.inputs";
      my $known = delete $asked{$name};
      my ($listed, $of) = split / of /, $rest, 2;
      my @listed = split " ", $listed;
      # A build script of cargo reads a stage of files, and no manifest tells it
      # that one is old. So each of those is always built.
      my $made = grep({ $_ eq "src/bin/${name}_files.hd" } @listed) ? "$name.files" : "$name.wasm";
      my $wanted = $writer || !@names || $known || $made =~ /\.files$/;
      $wanted = 0 if $name eq $without;
      next if $name eq "page" && !$wanted;
      my @swaps = grep { /=/ } @listed;
      my @files = sort map { files($_) } grep { !/=/ } @listed;
      my @texts = sort grep { /\.(hd|md|contract)$/ } map { files("../$_") } split " ", $of // "";
      my @parts = map { ("== $_\n", ${ text($_) }) } "STAGE0", @files;
      for my $path (@texts) {
        $path =~ s{^\.\./}{};
        push @parts, "== $path\n", ${ text("../$path") };
      }
      my $record = join "", @parts, map { "== $_\n" } @swaps;
      my $folder = $writer ? "$out/build" : $out;
      my $inputs = "$folder/$name.inputs";
      my $new = -f "$folder/$made" && -f $inputs && -s $inputs == length $record;
      if ($new) {
        open(my $in, "<:raw", $inputs) or die "build-stages.sh: $inputs: $!\n";
        local $/;
        $new = <$in> eq $record;
      }
      # The manifest attests to a module that is as new as its sources, and to
      # no other: a test that loads one which was not built fails, and names it.
      print "list $made\n" if !$writer && $made =~ /\.wasm$/ && $name ne "page" && ($new || $wanted);
      next if $new || !$wanted;
      if ($mode eq "check") {
        print "old ", $writer ? "hd-stages.manifest" : $made, "\n";
        next;
      }
      keep("$out/.$name-record", $record);
      keep("$out/build/$name.list", join "", map { "$_\n" } @files);
      if (@texts) {
        keep("$out/build/$name.texts", join "", map { "$_\n" } @texts);
      } else {
        unlink "$out/build/$name.texts";
      }
      print join(" ", "build", length $record, $name, @swaps), "\n";
    }
    die "build-stages.sh: selfhost/STAGES has no stage `", join("`, `", sort keys %asked), "`\n" if %asked;
  ' -- "$@"
}

# build NAME: the module or the files of one stage, whose inputs are in the
# folder NAME of build/ and written down in .NAME-record.
build() {
  set -euo pipefail
  local name="$1" package="$out/build/$1" folder="$out" entry="src/bin/$1_stage.hd" made="$1.wasm"
  # Two programs that are no stages, and only `hd` stands beside them.
  if [[ "$name" == hd || "$name" == stages_manifest ]]; then entry="src/bin/$name.hd"; fi
  if [[ "$name" == stages_manifest ]]; then folder="$out/build"; fi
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
  fi
  # Unchanged `.files` outputs keep their mtime so `hd_driver` and `hd_testkit`
  # build scripts do not rerun on unrelated `selfhost/` edits.
  if [[ "$made" == *.files && -f "$out/$made" ]] && cmp -s "$module" "$out/$made"; then
    rm -f "$module"
  else
    mv "$module" "$folder/$made"
  fi
  mv "$out/.$name-record" "$folder/$name.inputs"
}

# What writes the manifest, as a line of STAGES. `tools/src/publish_crates.hd`
# runs it too.
writer="stages_manifest: hd.toml provider.ts src/bin/stages_manifest.hd src/host.hd src/hash/le.hd src/hash/mod.hd src/hash/xxh3.hd"

# shellcheck disable=SC2086 # the names are words
plan="$({ cat STAGES && echo "$writer"; } | compare "$out" "$mode" "$without" $names)"
stale='' old='' listed=''
while read -r what name rest; do
  case "$what" in
    list) listed+="$name"$'\n' ;;
    old) old+="$name"$'\n' ;;
    build) stale+="$name $rest"$'\n' ;;
  esac
done <<< "$plan"
listed="$(printf '%s' "$listed" | LC_ALL=C sort)"
attested="$(sed -n 's/^\([^ ]*\.wasm\) .*/\1/p' "$out/hd-stages.manifest" 2>/dev/null || true)"

if [[ "$mode" == check ]]; then
  if [[ "$attested" != "$listed" && "$old" != *hd-stages.manifest* ]]; then
    old+="hd-stages.manifest"$'\n'
  fi
  if [[ -n "$old" ]]; then
    while IFS= read -r item; do
      [[ -n "$item" ]] || continue
      echo "build-stages.sh: $item is missing or older than its sources" >&2
    done <<< "$old"
    echo "run: bash scripts/build-stages.sh${without:+ --hd}" >&2
    exit 1
  fi
  exit 0
fi

[[ -n "$stale" || "$attested" != "$listed" ]] || exit 0

# The manifest goes before a module that it lists does, and before one that it
# lists is known to be old: a build that fails or stops leaves none, so no test
# passes on the stages from before the edit, and the next run writes it.
rm -f "$out/hd-stages.manifest"
while read -r _ name swaps; do
  [[ -n "$name" ]] || continue
  # A package of the inputs alone: a module that STAGES does not list is
  # missing here, so none can change without the record changing. Each stage
  # keeps its folder, by which `hd` finds its last build: in a new one it starts
  # from the package's last, another stage's, and an edit costs three times as
  # much.
  package="$out/build/$name"
  rm -rf "${package:?}/src"
  mkdir -p "$package"
  tar -cf - -T "$package.list" | tar -xf - -C "$package"
  for swap in $swaps; do cp "${swap#*=}" "$package/${swap%%=*}"; done
  # Its manifest names no executable, since most of their modules are absent.
  awk '/^\[/ { skip = /^\[\[executable\]\]/ } !skip' hd.toml > "$package/hd.toml"
done <<< "$stale"

hd="$(bash "$root/scripts/stage0.sh")"
cores="${HD_JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}"
at_once=$((cores < 4 ? cores : 4))
export root out hd HD_CACHE="$out/cache" HD_JOBS=$(((cores + 1) / 2))
export -f build
# The largest first, so that none of them starts last and runs alone. When one
# fails, the others still finish, and xargs gives the failure.
# shellcheck disable=SC2016 # the inner shell reads its own arguments
if [[ -n "$stale" ]]; then
  printf '%s' "$stale" | sort -rn | cut -d' ' -f2 |
    xargs -P "$at_once" -n 1 bash -c 'build "$@"' build-stages.sh
fi

manifest_tmp="$(mktemp "$out/.hd-stages.manifest-XXXXXX")"
# shellcheck disable=SC2086 # stage names have no whitespace
"$hd" --engine wasmtime "$out/build/stages_manifest.wasm" -- "$manifest_tmp" "$out" $listed
mv "$manifest_tmp" "$out/hd-stages.manifest"
