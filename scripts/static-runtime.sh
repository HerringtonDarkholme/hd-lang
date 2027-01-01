#!/usr/bin/env bash
# Builds the runtime stub of Linux's standalone programs without the network,
# `hd-runtime-min-offline`, as a static executable: linked with musl, which
# Rust has for its target, so that a program starts with no dynamic linker
# (crates/hd_host/DESIGN.md, "Standalone executables"). The release archive
# takes it from target/TARGET/runtime (tools/src/release_pack.hd). Elsewhere it
# does nothing.
#
#   scripts/static-runtime.sh    for this machine's processor; RUSTFLAGS and
#                                CARGO_BUILD_JOBS are the caller's
#
# Needs the host's C compiler, for the C and assembly of `ring`, which the
# linker then drops, and for the link.
#
# cost: one release build of `hd_host` without the compiler and of its
# dependencies, about a minute on four cores.
set -euo pipefail
cd "${BASH_SOURCE[0]%/*}/.."
[[ "$(uname -s)" == Linux ]] || exit 0
target="$(uname -m)-unknown-linux-musl"
rustup target add "$target"
export "CC_${target//-/_}=${CC:-cc}"
cargo build --locked --profile runtime --target "$target" -p hd_host \
  --no-default-features --features runtime-bin --bin hd-runtime-min-offline
