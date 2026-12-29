cranelift-codegen 0.139.0-rc.1 (wasmtime 52.0.0-rc.1) with two hd patches. Published crates build against upstream Cranelift: crates.io ignores `[patch]`, and `publish-crates` drops it from the staged workspace, so only git and repository builds get these patches.

1. The loop-hoist fix from bytecodealliance/wasmtime#15741, for hd issue #3146. Drop it when wasmtime 53 includes the fix, or the first wasmtime release that does.

2. Loop placement for hd issue #3047, marked `hd patch (#3047)` in `machinst/buffer.rs`, `machinst/mod.rs` and `isa/aarch64/inst/mod.rs`. On Apple M cores, a hot loop that spans a 4 KiB boundary runs up to 18% slower at some placements. `MachTextSectionBuilder::append` reads each aarch64 function's backward branches (`MachInst::small_loops`). It then pads the function start, in steps of its alignment, by the least amount that keeps every loop of at most 1 KiB inside one 4 KiB page. Other architectures are unchanged. There is no upstream change to wait for. Drop this patch if upstream Cranelift places loops the same way, or if a 103-program cwasm sweep without the patch shows no placement spread on the Apple M cores hd measures on.

Delete this directory and the `[patch.crates-io]` entry in the root Cargo.toml once both patches are dropped. When upgrading Wasmtime while either patch is still needed, vendor the new cranelift-codegen, apply the remaining patch to it, and repeat the trim below.

Trimmed files (never compiled by hd, which ships only `x86_64` and `aarch64`):
- `src/isa/s390x/` (unused backend, including `inst/emit_tests.rs` and `.isle`)
- `src/isa/riscv64/` (unused backend, including `inst/emit_tests.rs` and `.isle`)
- `src/isa/pulley_shared/`, `src/isa/pulley32.rs`, `src/isa/pulley64.rs` (unused Pulley interpreter backend)
- `src/isa/aarch64/inst/emit_tests.rs` and `src/isa/x64/inst/emit_tests.rs` (`#[cfg(test)]`-only encoding tests)
- `src/spec/` and `src/isa/aarch64/spec/` (VeriISLE verification-only `.isle` specs, only included under `cfg(feature = "spec")`)

Minimal edits required for the trim:
- `build.rs`: keep only `Isa::X86` and `Isa::Arm64` in `isas`, drop `pulley_fallback`, and filter `build_isle` to compile only `"opt"` plus enabled ISAs (`"x64"` / `"aarch64"`).
- `src/isa/mod.rs`: drop `mod riscv64`, `mod s390x`, `mod pulley32`, `mod pulley64`, `mod pulley_shared`, return `Err(LookupError::SupportDisabled)` for them in `lookup`, and trim `ALL_ARCHITECTURES` to `["x86_64", "aarch64"]`.
- `src/isa/aarch64/inst/mod.rs` and `src/isa/x64/inst/mod.rs`: remove `#[cfg(test)] mod emit_tests;`.
