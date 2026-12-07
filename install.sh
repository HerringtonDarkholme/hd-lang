#!/bin/sh
# Install a prebuilt hd release for this machine (macOS or Linux).
#
#   curl -fsSL https://raw.githubusercontent.com/HerringtonDarkholme/hd-lang/main/install.sh | sh
#
# Environment:
#   HD_VERSION  release tag to install, for example v0.0.8 (default: latest)
#   HD_INSTALL  installation directory (default: ~/.local/hd)
#
# The archive holds `hd` and its matching `lib/std`; the whole directory is
# replaced, as an upgrade must replace both together. Windows: use install.ps1.
set -eu

repo="HerringtonDarkholme/hd-lang"
version="${HD_VERSION:-latest}"
dest="${HD_INSTALL:-$HOME/.local/hd}"

say() { printf '%s\n' "$*"; }
fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

case "$(uname -s)" in
  Darwin) os="apple-darwin" ;;
  Linux) os="unknown-linux-gnu" ;;
  MINGW* | MSYS* | CYGWIN*) fail "on Windows, run install.ps1 in PowerShell instead" ;;
  *) fail "no prebuilt hd for $(uname -s); build from source with: cargo install --locked --git https://github.com/$repo hd-lang" ;;
esac

case "$(uname -m)" in
  arm64 | aarch64) arch="aarch64" ;;
  x86_64 | amd64) arch="x86_64" ;;
  *) fail "no prebuilt hd for $(uname -m); build from source with: cargo install --locked --git https://github.com/$repo hd-lang" ;;
esac
# An x86_64 shell under Rosetta on Apple silicon still gets the native
# build; an Intel Mac has none.
if [ "$os" = "apple-darwin" ] && [ "$arch" = "x86_64" ]; then
  [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = "1" ] ||
    fail "no prebuilt hd for Intel macOS; build from source with: cargo install --locked --git https://github.com/$repo hd-lang"
  arch="aarch64"
fi

asset="hd-$arch-$os.tar.gz"
if [ "$version" = "latest" ]; then
  base="https://github.com/$repo/releases/latest/download"
else
  base="https://github.com/$repo/releases/download/$version"
fi

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q "$1" -O "$2"; }
else
  fail "needs curl or wget"
fi
if command -v sha256sum >/dev/null 2>&1; then
  digest() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then
  digest() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
  fail "needs sha256sum or shasum to verify the download"
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

say "Downloading $asset ($version)"
fetch "$base/$asset" "$work/$asset" || fail "could not download $base/$asset"
fetch "$base/SHA256SUMS" "$work/SHA256SUMS" || fail "could not download $base/SHA256SUMS"

want="$(awk -v name="$asset" '$2 == name { print $1 }' "$work/SHA256SUMS")"
[ -n "$want" ] || fail "SHA256SUMS lists no $asset"
got="$(digest "$work/$asset")"
[ "$got" = "$want" ] || fail "checksum mismatch for $asset (expected $want, got $got)"

mkdir -p "$work/hd"
tar -xzf "$work/$asset" -C "$work/hd"
[ -x "$work/hd/hd" ] && [ -d "$work/hd/lib/std" ] || fail "$asset does not contain hd and lib/std"

# Replace the installation as a whole: hd and lib/std must match.
mkdir -p "$(dirname "$dest")"
if [ -e "$dest" ]; then
  rm -rf "$dest.old"
  mv "$dest" "$dest.old"
fi
mv "$work/hd" "$dest"
rm -rf "$dest.old"

say "Installed $("$dest/hd" --version) in $dest"
case ":$PATH:" in
  *":$dest:"*) ;;
  *)
    say ""
    say "Add hd to your PATH, for example in ~/.profile, ~/.bashrc or ~/.zshrc:"
    say "  export PATH=\"$dest:\$PATH\""
    ;;
esac
