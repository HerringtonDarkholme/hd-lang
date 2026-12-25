#!/usr/bin/env bash
# Prints the path of the stage0 `hd`: the earlier release that
# `selfhost/STAGE0` pins, which builds the compiler's stages written in hd
# (selfhost/) for an `hd` that has none yet. In order:
#
# 1. HD_STAGE0, the path of an `hd` built from the pinned tag, for a machine
#    with no release. Only its version can be checked, so it needs
#    HD_STAGE0_LOCAL=1 beside it, and CI refuses it.
# 2. the copy an earlier run kept in target/stage0/, under its checksum.
# 3. the release's archive, run only once its SHA-256 is the pinned one:
#    the file HD_STAGE0_ARCHIVE names, for a build with no network, else
#    the download.
#
# Never an `hd` on PATH: another version might build another stage, and
# nothing would say so. A script, as rustc's bootstrap downloads its stage0
# outside Cargo's build scripts: a build script that used the network would
# fail offline and surprise people.
#
# cost: with a kept copy, one read of STAGE0 and one `hd --version`; else
# one hash and unpacking of the archive, once per pinned release.
set -euo pipefail
root="$(cd -- "${BASH_SOURCE[0]%/*}/.." && pwd)"
pin="$root/selfhost/STAGE0"
fail() {
  printf 'stage0.sh: %s\n' "$*" >&2
  exit 1
}
# Before anything else, so a mistyped flag never starts a download.
[[ $# -eq 0 ]] || fail "it takes no arguments; HD_STAGE0_ARCHIVE names the release's archive"
field() { sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" "$pin"; }
version="$(field version)"
tag="$(field tag)"
[[ -n "$version" && -n "$tag" ]] || fail "$pin names no version and tag"

# is_pinned HD: whether HD runs and says it is the pinned version.
is_pinned() { [[ "$("$1" --version 2>/dev/null | tr -d '\r')" == "hd $version" ]]; }
sha256() {
  if command -v sha256sum >/dev/null; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

if [[ -n "${HD_STAGE0:-}" ]]; then
  [[ -f "$HD_STAGE0" ]] || fail "HD_STAGE0=$HD_STAGE0 is no file"
  printf 'stage0.sh: HD_STAGE0=%s has SHA-256 %s\n' "$HD_STAGE0" "$(sha256 "$HD_STAGE0")" >&2
  [[ "${HD_STAGE0_LOCAL:-}" == 1 ]] ||
    fail "HD_STAGE0 may be any build of hd; set HD_STAGE0_LOCAL=1 to say it is one of $tag, or HD_STAGE0_ARCHIVE to the release's archive"
  [[ -z "${CI:-}" ]] || fail "HD_STAGE0 is for a local build; CI uses the pinned release"
  is_pinned "$HD_STAGE0" || fail "HD_STAGE0=$HD_STAGE0 does not run as hd $version, which selfhost/STAGE0 pins"
  printf '%s\n' "$HD_STAGE0"
  exit 0
fi

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) archive=hd-aarch64-apple-darwin.tar.gz ;;
  Linux-aarch64 | Linux-arm64) archive=hd-aarch64-unknown-linux-gnu.tar.gz ;;
  Linux-x86_64) archive=hd-x86_64-unknown-linux-gnu.tar.gz ;;
  MINGW*-x86_64 | MSYS*-x86_64) archive=hd-x86_64-pc-windows-msvc.zip ;;
  *) fail "hd $version has no release for $(uname -s) $(uname -m); build hd from $tag, and set HD_STAGE0 to its path and HD_STAGE0_LOCAL=1" ;;
esac
want="$(field sha256 | awk -v name="$archive" '$2 == name { print $1 }')"
[[ "$want" =~ ^[0-9a-f]{64}$ ]] || fail "$pin has no checksum of $archive"
exe=hd
[[ "$archive" == *.zip ]] && exe=hd.exe

# Under its checksum, so another pin never finds this copy.
kept="$root/target/stage0/$want"
if [[ ! -x "$kept/$exe" ]]; then
  mkdir -p "$root/target/stage0"
  # Beside the kept copy, so the rename at the end is one step and two runs
  # at once never see half of one. A run that fails leaves it for
  # `cargo clean`.
  work="$(mktemp -d "$root/target/stage0/.new-XXXXXX")"
  from="${HD_STAGE0_ARCHIVE:-}"
  if [[ -z "$from" ]]; then
    from="$work/$archive"
    url="https://github.com/HerringtonDarkholme/hd-lang/releases/download/$tag/$archive"
    printf 'stage0.sh: downloading hd %s from %s\n' "$version" "$url" >&2
    curl --fail --silent --show-error --location --retry 2 "$url" -o "$from" ||
      fail "cannot download $url; with no network, set HD_STAGE0_ARCHIVE to the path of $archive"
  fi
  got="$(sha256 "$from")"
  [[ "$got" == "$want" ]] || fail "$from has SHA-256 $got; selfhost/STAGE0 pins $want for $archive"
  if [[ "$archive" == *.zip ]]; then
    # Git Bash may have no `unzip`, and its own `tar` reads no zip; the one
    # that Windows has does.
    "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -xf "$from" -C "$work"
  else
    tar -xzf "$from" -C "$work"
  fi
  [[ -x "$work/$exe" ]] || fail "$archive holds no $exe"
  # A folder without `hd`, as CI's Rust cache restores it: `mv` would put the
  # new copy inside it. It goes into the new copy instead.
  if [[ -d "$kept" && ! -x "$kept/$exe" ]]; then
    mv "$kept" "$work/.incomplete" 2>/dev/null || true
  fi
  # Another run may have kept its copy first; it has the same bytes.
  mv "$work" "$kept" 2>/dev/null || [[ -x "$kept/$exe" ]] || fail "cannot write $kept"
fi
is_pinned "$kept/$exe" || {
  # Its own words and exit status say why: a missing library, a signal.
  status=0
  said="$("$kept/$exe" --version 2>&1)" || status=$?
  fail "$kept/$exe does not run as hd $version (exit $status: ${said:-no output}); delete $kept and run this again"
}
printf '%s\n' "$kept/$exe"
