# SIMD, The hd Way

Status: proposal, 2026-11-30; domain: `std.simd` (stdlib tier), plus two
std-only compiler-known types and one TIR operation family (language tier
and compiler); **not accepted**. It answers #875's 2026-11-28 direction and
the 2026-11-30 order, including the owner's note that the design "may also
need to handle future native backend". Records under review:
[Const Generic Parameters](../../spec/lang/04-type-system.md#const-generic-parameters),
[Intrinsic Methods](../../spec/lang/09-traits.md#intrinsic-methods),
[Standard Library Primitives](../../spec/std/README.md#standard-library-primitives),
[CONST_VALUES.md](CONST_VALUES.md), [BACKEND_NEUTRAL_TIR.md](BACKEND_NEUTRAL_TIR.md).

## The Proposal

- **One generic vector type.** `std.simd` gains `Simd[T, N]` and
  `Mask[T, N]`, on the const generics already built (stage 1, #1110):
  Rust's `std::simd` and Zig's `@Vector(N, T)`. `N` is the programmer's
  choice and is the same on every target.
- **Ordinary operators plus named operations.** `+ - * & | ^ ~ << >>` work
  lane-wise. Compares, `splat`, `reduce_*`, `shuffle`, `swizzle` and
  `select` use Rust's names.
- **Defined everywhere.** Every operation is an `@intrinsic` with an hd
  reference body, as std's byte scans are today. A shared TIR pass splits
  or scalarizes what a target lacks; backends only lower.
- **Std goes first.** The #428 scans move from `crates/hd_wasm/src/scan.rs`
  into std hd code on `Simd`, and the 951-line helper file goes.

```text
use std.simd.Simd

type Bytes16 = Simd[u8, 16]

## The first `byte` at or after `from`, else the length: 16 bytes per step.
pub fn index_of_byte(text: string, from: usize, byte: u8) -> usize:
    needle := Bytes16::splat(byte)
    let at = from
    while at < text.len():
        # Lanes past the end hold a byte that never matches.
        hits := Bytes16::load_str_or(text, at, byte ^ 1).simd_eq(needle)
        match hits.first_set():
            .Some(lane) => return at + lane
            .None => pass
        at += 16
    text.len()
```

On Wasm the loop body is `v128.load`, `i8x16.eq`, `i8x16.bitmask` and
`i32.ctz`. On x86 the probes give `pcmpeqb`, `pmovmskb`, `tzcnt`. On NEON
the lowering asked here is `cmeq`, `shrn`, `rbit`, `clz`. The full API is the checked package
[simd/](simd/); run `hd check` and `hd fmt --check` in that folder.

## Open Questions

Argued with options and examples in
[Questions For The Owner](#questions-for-the-owner).

1. Lane count: `Simd[T, N]` on stage 1 const generics, not ten fixed 128-bit types. **Recommended.**
2. Width model: `N` fixed in the source and split or padded per target; no target-natural width and no scalable vectors yet. **Recommended.**
3. Width-changing operations (`widen`, `sum_pairs`, `dot`) for the 128-bit shapes now; the generic forms wait for symbolic const arithmetic. **Recommended.**
4. Integer lanes wrap on overflow, as Rust's `std::simd`; no debug check. **Recommended.**
5. Shuffle and swizzle indices are a vector value: an out-of-range index gives a zero lane, and constant indices compile to one fixed shuffle. **Recommended.**
6. Native targets: one CPU baseline per build, no runtime dispatch yet. **Recommended.**
7. `bitcast` between different sizes: zero-fill, not a compile-time error. **Recommended, weakly.**
8. Move the #428 scans into std on `Simd` and delete `scan.rs`, gated on equal speed. **Recommended.**

## Problems It Solves

Measured on Rust nightly 1.99 (`std::simd`) compiled to wasm32, scalar
without `simd128` against SIMD with it, on a 1 MiB text corpus. Each figure
is the best of seven V8 runs on an Apple M3 Max (method in
[Appendix D](#appendix-d-today-in-hd)).

| Use | Today in hd | With `Simd` | Speedup, V8 | Speedup, wasmtime |
| --- | --- | --- | --- | --- |
| Byte scan (`find`, JSON, `lines`) | Rust helper in `scan.rs`, linked by the compiler | std hd code, same instructions | 12.4x over a byte loop | 23.7x |
| Regex literal prefilter | `bytes_index_pair` helper | first and last byte at 16 offsets per step | 5.8x | 9.5x |
| Hex encode | byte loop and table | `swizzle` twice and `interleave` per 16 bytes | 9.5x | 18x |
| Base64 encode | 3-to-4 byte loop | 12 bytes to 16 per step | 2.9x | 1.5x |
| Adler-32 | 4-way unrolled loop | `sum_pairs` and `dot` per 16 bytes | 3.7x (2.0x with `cast` only) | 4.4x |
| DEFLATE match, 258 bytes | 8 bytes per step (SWAR) | 16 bytes per step | 1.6x over SWAR | 1.8x |
| DEFLATE match, real text | 8 bytes per step | 16 bytes per step | **0.89x, slower** | 0.8x |

Two findings change plans. The byte scans are already SIMD through the
compiler; moving them to std removes Rust code without losing speed. The
DEFLATE match finder sees 148,798 matches averaging 6.4 bytes on text, so
16-byte steps lose to 8-byte ones: `deflate.hd` keeps its SWAR loop.

## How It Works

**Types.** `Simd[T, N]` holds `N` lanes of `T`, a `Lane`: `i8` to `u64`,
`f32`, `f64`. It is a value, copied like a number. `Mask[T, N]` is one
`bool` per lane; its representation is the target's (all-ones lanes on Wasm,
NEON and SSE, `k` registers on AVX-512). Both are std-only compiler-known
types.

| Group | Operations |
| --- | --- |
| Make | `splat`, `from_fn`, `from_list` (a constant literal becomes a vector constant), `lanes` |
| Memory | `load`, `load_or`, `store`; `load_str`, `load_str_or` for a string's bytes |
| Lane-wise | `+ - * & \| ^ << >>`, `simd_min`, `simd_max`, `saturating_add`, `saturating_sub`, `cast[U]` |
| Compare | `simd_eq`, `simd_ne`, `simd_lt`, `simd_le`, `simd_gt`, `simd_ge`, giving a `Mask` |
| Across lanes | `reduce_sum`, `reduce_min`, `reduce_max`, `reverse`, `interleave`, `shuffle`, `swizzle` |
| Mask | `any`, `all`, `count`, `first_set`, `set_lanes`, `select`, `first_n`, `& \| ~`, `to_bitmask` |
| 128-bit shapes | `widen`, `sum_pairs`, `dot` (question 3) |

**Safety.** No operation has undefined behavior. `load` and `store` check
`at + N <= len` once per vector, not per lane, and panic
`index-out-of-bounds`. `lane(i)` checks `i < N`; the check folds away for a
constant `i`. A `shuffle` or `swizzle` index past the lanes gives a zero
lane, as Wasm's `i8x16.swizzle`, NEON's `tbl` and Rust's `swizzle_dyn` do.
Shift counts are taken modulo the lane width, as Rust masks them.

**Tails.** Three forms, all defined. A scalar loop; `load_or` with a fill
that cannot match; or the last `N` items loaded again, with `Mask::first_n`
removing lanes already seen, as `scan.rs` does. A masked load is one
instruction only on AVX-512; on Wasm the probe shows sixteen `v128.load8_lane`.
So `load_or` lowers to one full load when `N` items remain and to a
byte copy once at the end.

**Portable masks.** A mask-to-bits is one instruction on Wasm and x86, and
seven more after the compare on NEON. The API leads with `first_set`, `any`, `count` and
`set_lanes`, which are cheap on every target. NEON's `first_set` is
`shrn` to a 4-bit-per-lane word, then `ctz / 4`. `to_bitmask` exists, priced
in its doc line, for `N` of 16 and 32.

**Widths.** `N` is fixed in the source; hd never picks it per target. A
target with `W`-bit vectors splits `N · bits` into `W`-bit pieces, or pads a
short vector. `Simd[u8, 32]` is one `vpaddb ymm` on AVX2 and two
`i8x16.add` on Wasm, SSE2 and NEON (probes). On SVE hardware, fixed
vectors lower to NEON: the probe with `+sve` emits the NEON code unchanged.

**What a target lacks.** One TIR pass, `simd_legalize`, runs in the
[`Lowered`](BACKEND_NEUTRAL_TIR.md) phase over a per-target table of native
`(operation, lane type, width)` triples. It splits wide vectors and
scalarizes the rest: `u32` division becomes four scalar divisions on every
target (probes). A Wasm build without `simd128` is the same table with no
rows. The backend never sees an operation it lacks.

**The TIR.** A lane-wise operation is the existing `Prim` tag on
vector-typed operands. Everything else is one new tag, `Vector`, whose
`Meta` word names a closed `VecOp` (about 40). Each backend maps one
`VecOp` to an instruction or a fixed short sequence; no backend decides.

```tir
%v = Vector.load_str[u8 x 16] %text, %at    # one bounds check
%n = Vector.splat[u8 x 16] %byte
%m = Prim.eq[u8 x 16] %v, %n                # lane-wise: the type says so
%i = Vector.first_set[u8 x 16] %m           # usize?
```

| TIR operation | Wasm backend | LLVM backend (later) |
| --- | --- | --- |
| `Prim.eq[u8 x 16]` | `i8x16.eq` | `icmp eq <16 x i8>` |
| `first_set` | `i8x16.bitmask`, `i32.ctz` | `cttz` of the mask bits; aarch64: `shrn` form |
| `swizzle` | `i8x16.swizzle` | `tbl` (aarch64), `pshufb` after an index clamp (x86) |
| `shuffle`, constant indices | `i8x16.shuffle` | `shufflevector` |
| `Prim.add[u8 x 32]` | (split by `simd_legalize`) two `i8x16.add` | `add <32 x i8>`; LLVM splits |

For LLVM the table lists every triple as native: LLVM's own legalizer
splits and scalarizes, as the probes show.

**Targets and features.** Wasm builds assume `simd128`, as `scan.rs`
already does: every engine hd runs on has it. Relaxed SIMD is out: its
results vary by engine. A native build picks one CPU baseline, as a
hypothetical `hd build --target x86_64-v3` would; a package cannot ask for one. Runtime
dispatch waits (question 6).

**The scalar fallback.** Each operation's reference body is a lane loop
over `from_fn` and `lane`, and defines the result. Tests compare the
vector lowering with it. Compiled without `simd128`, `std::simd` code
runs at 0.4x to 1.5x the speed of hand-written scalar code (Appendix D).

**The hd way.** Capability: none; it is pure compute. Cost: zero when
unused; no helper is linked and `simd_legalize` skips bodies with no
`Vector` operation. Names follow Rust's `std::simd`, with `first_n` from
Highway, `widen`, `sum_pairs` and `dot` from Wasm, and `set_lanes` new.

## Cost

| Component | Lines | Per-run cost |
| --- | --- | --- |
| `Simd`, `Mask` known types; layout `BackendRepr::Vector` | +180 Rust | none |
| TIR `Vector` tag, `VecOp`, verifier, wire, printer | +300 Rust | linear in operations |
| `simd_legalize` in `Lowered`, with per-target tables | +350 Rust | bodies with a `Vector` op only; linear in operations times pieces |
| Wasm lowering of `VecOp` | +350 Rust | one table lookup per op |
| `std.simd` reference bodies | +450 hd | compiled when used |
| #428 scans in std hd code | +250 hd, −100 hd reference bodies | |
| `scan.rs`, its helpers, emit and wire cases | −1,070 Rust | |
| **Net** | **+110 Rust, +600 hd** | Growth-OK needed |

Web compiler gzip: estimated +12 KB against the 2 MB cap, measured at stage
4. A vector program's Wasm grows only by the instructions it uses. A gap
the package hit: `a * Simd::splat(g)` does not infer the right operand
(`cannot-infer-type`); write `Bytes16::splat(g)`.

## Appendix A. Stress Test

Code from std and well-known libraries, rewritten in the package's
[examples.hd](simd/src/examples.hd); `hd check` passes on all of it.

| Case | What happened | What the design does |
| --- | --- | --- |
| `memchr` (Rust `memchr` crate, std `bytes_index`) | Fits; the overlap tail needs `Mask::first_n` | `first_n` added (Highway's `FirstN`) |
| simdjson-style escape scan | Needs `<`, two `==` and `\|` per 16 bytes | Fits; `needs_escape` |
| base64 (Muła and Lemire) | Needs a byte shuffle, a `u32` reinterpretation and a table swizzle | `bitcast`, constant `swizzle`; question 5, 7 |
| zlib `adler32` | `cast` alone gives 2.0x; Wasm's `dot` gives 3.7x | 128-bit-shape `widen`, `sum_pairs`, `dot`; question 3 |
| Go `compress/flate` `matchLen` | SIMD slower on real matches | Keep SWAR; measured, not guessed |
| Rust `regex` literal prefilter | Candidates are many lanes per step | `set_lanes` iterates them, portable on NEON |
| `Simd[i32, 24]` (24 hourly readings) | Not a power of two | Padded to 32 lanes per target; `reduce_min` ignores padding |
| `Simd[u8, 4096]` | 256 Wasm adds per `+` | Allowed; cost linear in `N`, stated |
| `a * Simd::splat(g)` | `cannot-infer-type` on the right operand | Write the type; a checker gap, reported |
| Rust `swizzle_dyn` on wasm32 | 273 instructions: Rust picks its form when std is built, without `simd128` | hd picks per target in `simd_legalize`, never in a library `cfg` |
| Swift `SIMD16` `replacing(with:where:)` | A lane loop through the stack; `any()` calls a generic `min` | Operations are intrinsics with fixed lowerings, not generic library code |
| A mask turned into bits on NEON | Seven instructions after the compare, against one on x86 | Lead with `first_set`, `any`, `set_lanes` |
| `load_or` on a short tail | 16 lane loads on Wasm and NEON | Full load when `N` remain, one copy at the end |

## Appendix B. Prior Art

**Zig `@Vector`.** Built-in type, ordinary operators, builtins for the rest;
shuffle masks are compile-time. hd takes the operators and any `N`; it
rejects compile-time-only masks for now (question 5).
[Zig vectors](https://ziglang.org/documentation/master/#Vectors)

```zig
const V16 = @Vector(16, u8);
export fn eq_mask(p: [*]const u8, c: u8) u16 {
    const v: V16 = p[0..16].*;
    return @bitCast(v == @as(V16, @splat(c)));   // i8x16.eq, i8x16.bitmask
}
out.* = @shuffle(u8, a.*, b.*, @Vector(16, i32){ 0, -1, 1, -2, 2, -3, 3, -4, 4, -5, 5, -6, 6, -7, 7, -8 });
out.* = @select(u8, k.* == @as(V16, @splat(0)), a.*, b.*);   // v128.bitselect
```

**Rust `std::simd`.** `Simd<T, N>` on const generics, `Mask<T, N>`,
`simd_*` compare names, wrapping arithmetic, masked shifts, at most 64 lanes.
hd takes the shape and names; it drops the 64-lane limit and picks
lowerings in the compiler. [core::simd](https://doc.rust-lang.org/std/simd/index.html),
[swizzle_dyn.rs](https://github.com/rust-lang/rust/blob/master/library/portable-simd/crates/core_simd/src/swizzle_dyn.rs)

```rust
let v = u8x16::from_array(*p);
v.simd_eq(u8x16::splat(c)).to_bitmask()       // i8x16.eq, i8x16.bitmask
k.simd_eq(u8x16::splat(0)).select(a, b)        // v128.bitselect
a.interleave(b).0                              // i8x16.shuffle 0,16,1,17,...
table.swizzle_dyn(idx)                         // 273 scalar instructions on wasm32
```

**Rust `core::arch::wasm32`.** One untyped `v128` and Wasm's instruction
set by name. hd uses it as the lowering vocabulary, not the API.

```rust
let w = i32x4_dot_i16x8(u16x8_extend_low_u8x16(v), weights);   // adler32 at 3.7x
```

**MoonBit `@v128`.** One untyped `V128`, Wasm-named functions, each an
`#intrinsic` with a portable fallback body; experimental and hidden.
hd takes the intrinsic-with-reference-body model, as std's scans already
use it, and adds lane types. Source: `~/.moon/lib/core/v128/simd_memory.mbt`.

```moonbit
#intrinsic("%v128.i8x16_swizzle")
pub fn i8x16_swizzle(value : V128, indices : V128) -> V128 {
  pack_u8x16_by(i => {
    let index = u8_lane(indices, i).to_int()
    if index < 16 { u8_lane(value, index) } else { 0 }
  })
}
```

**Swift `SIMD16<UInt8>`.** Generic library types over a `SIMD` protocol.
The probe (`swiftc -O`, arm64) shows `&+` as one `add.16b`, but
`replacing(with:where:)` as a lane loop and `any()` as a call. hd
rejects library-level generic lowering.
[SIMD](https://developer.apple.com/documentation/swift/simd)

```swift
a.replacing(with: b, where: k .!= 0)   // a 16-step loop through the stack
any(a .== SIMD16(repeating: c))        // bl ...SIMD...min
```

**Mojo `SIMD[dtype, width]`.** Every scalar is a width-1 `SIMD`; width is a
parameter, often `simdwidthof[dtype]()`, the target's natural width.
hd rejects target-dependent types (question 2). Not probed: no Mojo
compiler here, and the names below are from its docs, not checked. [Mojo SIMD](https://docs.modular.com/mojo/stdlib/builtin/simd/SIMD/)

```mojo
alias width = simdwidthof[DType.uint8]()
var v = SIMD[DType.uint8, width].load(ptr, i)
var hits = (v == SIMD[DType.uint8, width](c)).reduce_or()
```

**C# `Vector128<T>` and `Vector<T>`.** Fixed `Vector128`/`256`/`512`
beside `Vector<T>`, sized by the JIT at run time; `IsHardwareAccelerated`
picks a path. hd takes fixed widths; the JIT's choice has no AOT
equivalent. Not probed: no .NET here; names from its docs, not checked.
[Vector128](https://learn.microsoft.com/dotnet/api/system.runtime.intrinsics.vector128)

```csharp
var v = Vector128.LoadUnsafe(ref src, (nuint)i);
uint bits = Vector128.Equals(v, Vector128.Create(c)).ExtractMostSignificantBits();
```

**Google Highway.** Length-agnostic code through a descriptor `d`, with
`FirstN`, `FindFirstTrue`, `CountTrue`, and runtime dispatch over targets.
hd takes the mask vocabulary, not the descriptors yet. Not probed; names
from its quick reference, not checked.
[Highway quick reference](https://github.com/google/highway/blob/master/g3doc/quick_reference.md)

```cpp
const hn::ScalableTag<uint8_t> d;
auto hits = hn::Eq(hn::LoadU(d, p + i), hn::Set(d, c));
intptr_t first = hn::FindFirstTrue(d, hits);
```

## Appendix C. Alternatives Considered

- **Ten closed 128-bit types.** No new rule, but ten copies of the API and
  no 256-bit form for native targets (question 1).
- **Auto-vectorization only.** No user API; the compiler finds loops. hd's
  optimizer has no vectorizer. LLVM's left the probe's byte-scan loop
  scalar under `simd128` (0.331 ms against 0.323 without). It can come
  later beside `Simd`.
- **Keep compiler helpers per kernel (#428's approach).** Each kernel is
  Rust in `hd_wasm`; a native backend would need each again. Rejected by
  the backend-neutral TIR rule.
- **Expose Wasm's instruction set (MoonBit, `core::arch`).** Untyped `v128`
  values and Wasm names do not port to NEON or AVX.

## Appendix D. Today In hd

- Std scans: `bytes_index`, `bytes_index_set`, `bytes_index_pair`,
  `bytes_mismatch`, `utf8_valid_len` in
  [spec/std/README.md](../../spec/std/README.md#standard-library-primitives),
  each with an hd reference body; `hd_wasm` links a `simd128` helper
  (`crates/hd_wasm/src/scan.rs`, 951 lines; closed #428). Earlier probe
  (2026-10-17): 22x on V8 for a 1 MiB scan, in [CONST_VALUES.md](CONST_VALUES.md).
- Const generics stage 1 is built; `Simd[T, N < const usize]` checks today.
  `N / 2` does not (`nonconstant-generic-argument`).
- `adler32` in `lib/std/hash.hd`: about 0.35 ns per byte; the Rust scalar
  baseline measured 0.28.

**Probes, 2026-11-30.** Zig 0.17.1 (`-O ReleaseFast`, `-mcpu=generic+simd128`
for Wasm; `x86_64`, `x86_64_v3`, `x86_64_v4`, `aarch64` and
`aarch64 +sve` natively), Rust 1.99 nightly `std::simd` (wasm32
`+simd128`, x86-64 v1 to v4, `apple-m1`), Swift 6.4, read from `--emit asm`.

| Operation | Wasm `simd128` | x86 SSE2 | AVX2 | AVX-512 | NEON |
| --- | --- | --- | --- | --- | --- |
| lane-wise add `u8x16` | `i8x16.add` | `paddb` | `vpaddb xmm` | `vpaddb xmm` | `add.16b` |
| splat, compare, to bits | `i8x16.splat`, `i8x16.eq`, `i8x16.bitmask` | `pcmpeqb`, `pmovmskb` (splat: 3) | `vpbroadcastb`, `vpcmpeqb`, `vpmovmskb` | `vpcmpeqb` to `k0`, `kmovd` | `cmeq` + `and`, `ext`, `zip1`, `addv`, `umov` |
| first set lane | `bitmask`, `ctz` | `pmovmskb`, `bsf` | `vpmovmskb`, `tzcnt` | `kmovw`, `tzcnt` | LLVM's `uminv` form, 12; hand `shrn` form, 5 after `cmeq` |
| any lane | `v128.any_true` | `pmovmskb`, `test` | same | `kortestw` | `umaxv` |
| reduce sum `u32x4` | 2 `i8x16.shuffle`, 2 `i32x4.add`, extract | 2 `pshufd`, 2 `paddd` | 2 adds | 2 adds | `addv.4s` |
| shuffle (interleave) | `i8x16.shuffle 0,16,1,17,…` | `punpcklbw` | `vpunpcklbw` | same | `st2` into memory |
| select | `v128.bitselect` | `pand`, `pandn`, `por` | `vpblendvb` | `vmovdqu8 {k1}` | `bsl` |
| dynamic swizzle | `i8x16.swizzle` | none: scalar | `pshufb` after an index clamp (Rust source; its probe is scalar, Appendix A) | same | `tbl` |
| `u8x32` add | 2 `i8x16.add` | 2 `paddb` | 1 `vpaddb ymm` | 1 `vpaddb ymm` | 2 `add.16b` |
| `u8` multiply | `extmul_low`, `extmul_high`, `shuffle` | 4 unpacks, 2 `pmullw`, 2 `pand`, `packuswb` | 6, one `vpmullw ymm` | 4, ending `vpmovwb` | `mul.16b` |
| `u32` divide | 4 scalar `i32.div_u` | 4 scalar | 4 scalar | 4 scalar | 4 scalar |
| masked tail load | 16 `v128.load8_lane`, 223 in all | a branch per lane | a branch per lane | 9 in all (`vmovdqu8 {k1}{z}`) | a branch per lane |
| tail of a counting loop | vector loop, scalar rest unrolled by 4 | same shape | same | same | same |

Without `simd128` Zig scalarizes `@Vector` (compare-to-bits: 111
instructions). Swift's `&+` is `add.16b`; its `replacing` is a stack loop.

**Speed.** A `no_std` Rust crate holds each kernel twice, plain and
`std::simd`; built with and without `simd128`. Node 24 (V8) times runs of
50 ms or more, best of 7. Wasmtime 50 times N runs and one run from the
command line, best of 3, and divides the difference by N − 1. Corpus: 1 MiB
of `spec/` and `docs/compiler/` Markdown. Outputs match across builds.

| Kernel, ms per MiB | Scalar | SIMD | SIMD code without `simd128` |
| --- | --- | --- | --- |
| hex | 0.539 | 0.057 | 0.636 |
| base64 | 0.487 | 0.167 | 1.325 |
| adler32, `cast` / `dot` | 0.294 / 0.290 | 0.149 / 0.078 | 0.197 |
| match, 258 bytes, 65,279 calls (byte / SWAR) | 8.437 / 1.923 | 1.202 | 5.046 |
| match finder on the corpus (byte / SWAR) | 2.744 / 2.528 | 2.852 | 2.908 |
| byte scan, no hit | 0.323 | 0.026 | 0.209 |
| prefilter, "unsupported", 25 hits | 0.360 | 0.062 | 0.317 |

## Appendix E. Details

- **Grammar and formatting:** none new; `Simd[u8, 16]` is a type application.
- **Typing:** `Simd`, `Mask` std-only known types; `Lane` has exactly ten implementations, all in std.
- **Patterns, derives, closures:** none; `Simd` and `Mask` are `Copy`.
- **Ownership and the inliner:** a value type, no counts; every
  operation inlines.
- **Soundness:** no undefined behavior; every operation has a reference
  body and a property test against it.
- **Diagnostics:** one, a package implementing `Lane` (`sealed-trait-implementation`, reused); question 7 (b) would add one.
- **Spec:** a new stdlib-tier chapter for `std.simd` and two language-tier rules,
  the known types and `Lane`'s closed impls; conformance in three modes.
- **Determinism:** no relaxed SIMD; float NaN payloads as scalar floats.
- **Worst case:** legalization linear in operations times pieces; a body
  with no `Vector` op costs a flag test.
- **Rollback:** each stage deletes nothing until stage 6; stage 6 is one
  commit per scan, revertible alone.

**Stages, each about one to two hours, each with its test.**

1. `Simd`, `Mask`, `Lane` as known types; layout `BackendRepr::Vector`.
   Test: `hd check` of [simd/](simd/) against real std; layout sizes.
2. TIR `Vector` tag, `VecOp`, verifier, wire, printer. Test: TIR fixtures
   for each op group.
3. `std.simd` reference bodies; property tests of every op on random
   lanes. Test: results equal the reference with SIMD lowering off.
4. `simd_legalize` with the Wasm table; Wasm lowering of each `VecOp`.
   Test: WAT fixtures for the probe table's Wasm column; web gzip gate.
5. Use cases in std: hex, base64, adler32 (`lib/std/encoding`,
   `lib/std/hash.hd`). Test: existing vectors; bench gate at the speedups
   above, ±10%.
6. The #428 scans in hd; delete `scan.rs` and its helper, emit and wire
   cases. Test: bench byte gate and speed equal to today, one scan per
   commit.
7. Regex prefilter on `set_lanes`. Test: `regex` suite and its bench.

## Questions For The Owner

**1. The lane count.** `Simd[T, N]` costs two language rules: `Simd` and
`Mask` are std-only compiler-known value types, and `Lane` has exactly the
ten primitive implementations. Any `N` is allowed, so no range rule;
`to_bitmask` exists only where impls for `N` of 16 and 32 give it. Ten
closed types (`I8x16` to `F64x2`) cost no rule but repeat 44 methods ten
times and stop at 128 bits. **Recommendation:** `Simd[T, N]`.

```text
fn sum[N < const usize](v: Simd[u32, N]) -> u32: v.reduce_sum()   # generic over width
```

**2. The width model.** (a) `N` fixed in the source, split or padded per
target (Zig, Rust, LLVM). (b) A target-natural width, Mojo's
`simdwidthof[T]()` or C#'s `Vector<T>`: types then differ per target, but
TIR and cache keys are target-free today. (c) Scalable vectors (SVE, RISC-V
V, Highway): sizeless values that no struct or list may hold.
**Recommendation:** (a); a later loop API can map to (c) without changing
`Simd`.

```text
let v: Simd[u8, 32] = Simd::load(&bytes, at)   # one ymm on AVX2, two v128 on Wasm
```

**3. Width-changing operations.** `u8x16` to two `i16x8` needs `N / 2` in a
type, which stage 1 forbids (`types.generic.const.no-symbolic-arithmetic`).
(a) Concrete impls for the 128-bit shapes now, generic later. (b) Wait for
stage 2. Adler-32 is 2.0x faster with `cast` only and 3.7x with `dot`.
**Recommendation:** (a).

```text
let (low, high) = v.widen()                 # impl Simd[u8, 16]
weighted = weighted + low.dot(w_hi) + high.dot(w_lo)
```

**4. Overflow in lanes.** (a) Wrap, as Rust's `std::simd`. (b) Panic in a
debug build, as hd scalars and Zig do; Zig's probe adds `i8x16.lt_u`,
`v128.any_true` and a branch to each add. Byte tricks rely on wrapping, as
base64's `+ offsets` does. **Recommendation:** (a), with `saturating_*`
beside it.

```text
ascii := index + offsets.swizzle(range)     # 62 + 237 wraps to 43, '+'
```

**5. Shuffle indices.** (a) A vector value; out of range gives zero;
constant indices fold to `i8x16.shuffle`. (b) Compile-time only, as Zig's
`@shuffle` and Rust's `simd_swizzle!`, which needs stage 2's const value
parameters. **Recommendation:** (a): safe now, and (b) can come as an
error when stage 2 lands.

```text
w := bytes.swizzle(Bytes16::from_list([2, 1, 0, 0, 5, 4, 3, 3, 8, 7, 6, 6, 11, 10, 9, 9]))
```

**6. Native CPU features.** (a) One baseline per build, chosen by the
application. (b) Function multiversioning with runtime detection: Rust's
`#[target_feature]` plus `is_x86_feature_detected!`, or Highway's dynamic
dispatch. **Recommendation:** (a); (b) once a native backend exists and a
measured kernel needs it.

```sh
hd build --target x86_64-v3    # hypothetical: AVX2 baseline; the same source builds for x86_64 (SSE2)
```

**7. `bitcast` between sizes.** (a) Defined: bytes past the shorter are
zero. (b) An error where both sizes are closed, a second compile-time
check. **Recommendation:** (a), weakly; (b) is more explicit, at one more
rule.

```text
idx := w.bitcast::[u8, 16]()    # u32 x 4 to u8 x 16: same 16 bytes
```

**8. Std's scans.** (a) Move `bytes_index`, `bytes_index_set`,
`bytes_index_pair`, `bytes_mismatch` and `utf8_valid_len` into std hd code
on `Simd`, deleting `scan.rs`. The gate is equal speed on the bench
corpus. (b) Keep the compiler helpers beside `Simd`. **Recommendation:**
(a); a scan that misses the gate stays a helper and names its gap.

```text
# (a) deletes the `@intrinsic` line of lib/std/rt/bytes.hd; this body replaces the byte loop.
pub fn bytes_index(text: string, from: usize, byte: u8) -> usize:
    index_of_byte(text, from, byte)
```
