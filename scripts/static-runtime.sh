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
# Needs the host's C compiler, for the link.
#
# It builds Rust's standard library too, without what only a panic of Rust uses
# (src/bin/static_runtime/stop.rs says what such a panic does then): the one that Rust
# has for the target holds the texts of its panics and a reader of debug information.
# RUSTC_BOOTSTRAP lets a stable Rust take those options, as Firefox and the Linux kernel
# have it, and rust-toolchain.toml says which Rust it is. It is for size, since the
# program's own code does the work: on the whole a quarter of what it was.
#
# cost: one build of `hd_host` without the compiler, of its dependencies and of std, half
# a minute on four cores.
set -euo pipefail
cd "${BASH_SOURCE[0]%/*}/.."
[[ "$(uname -s)" == Linux ]] || exit 0
target="$(uname -m)-unknown-linux-musl"
rustup target add "$target"
rustup component add rust-src
export "CC_${target//-/_}=${CC:-cc}"
export RUSTC_BOOTSTRAP=1 RUSTFLAGS="${RUSTFLAGS:-} -Cforce-unwind-tables=no"
cargo build --locked --profile runtime --target "$target" -p hd_host \
  --no-default-features --features runtime-bin,slim --bin hd-runtime-min-offline \
  -Zbuild-std=std,panic_abort -Zbuild-std-features= -Zpanic-immediate-abort \
  --config 'profile.runtime.panic="immediate-abort"' \
  --config 'profile.runtime.opt-level="s"' "$@"
