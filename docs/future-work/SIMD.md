# SIMD, The hd Way

Status: proposal, 2026-11-30, revised the same day for three external
reviews and a second pass over the first revision;
domain: `std.simd` (stdlib tier), plus two std-only compiler-known types,
sealed lane traits and one TIR operation family (language tier and
compiler); **accepted by the owner, 2026-11-30**, every question as recommended (see Owner Decisions). It answers #875's 2026-11-28 direction and the
2026-11-30 order, including the owner's note that the design "may also need
to handle future native backend". Records under review:
[Const Generic Parameters](../../spec/lang/04-type-system.md#const-generic-parameters),
[Sealed Traits](../../spec/lang/09-traits.md#sealed-traits),
[Intrinsic Methods](../../spec/lang/09-traits.md#intrinsic-methods),
[Standard Library Primitives](../../spec/std/README.md#standard-library-primitives),
[CONST_VALUES.md](CONST_VALUES.md), [BACKEND_NEUTRAL_TIR.md](BACKEND_NEUTRAL_TIR.md).


## Owner Decisions

Owner, 2026-11-30: "Approve all", every question as recommended. Before that, the
owner set two rules: SIMD stores write a `UniqList` ("use UniqList so you don't
need to handle CoW"), and the SIMD design has no copy-on-write concept at all
("i basically don't want CoW concept mixed with Simd").

1. `Simd[T, N]` and `Mask[T, N]` on the const generics already built.
2. `N` is fixed in the source: a power of two from 1 to 64, the same on every target.
3. `widen`, `sum_pairs` and `dot_pairs` only for 128-bit shapes for now.
4. Integer lanes wrap.
5. `swizzle_dyn` / `shuffle_dyn` now; a constant-index form later, under its own name.
6. One CPU baseline per native build, with no runtime dispatch yet.
7. A `bitcast` between different total sizes is the error `simd-bitcast-size`.
8. std's scans move to `Simd` and `scan.rs` is deleted, gated on hd's own benchmarks.
9. The x86 default baseline is x86-64-v2.
10. Float `simd_min`/`simd_max` follow the symmetric scalar rule, with `-0.0` below `0.0`.
11. `UniqList::into_list` copies once for now; no buffer-layout change.
12. `from_list(List)` stays, as a constructor for constant literals.

Implementation follows the stages in this document, integer lanes first.

## The Proposal

- **One generic vector type.** `std.simd` gains `Simd[T, N]` and
  `Mask[T, N]`, on the const generics already built (stage 1, #1110):
  Rust's `std::simd` and Zig's `@Vector(N, T)`. `N` is a power of two from
  1 to 64, as Rust's `SupportedLaneCount`, and is the same on every target.
- **Integer lanes first.** Floats come second, with rules that give the
  same results on every target, written down now.
- **Ordinary operators plus named operations.** `+ - * / & | ^ ~ << >>` work
  lane-wise, and unary `-` on signed and float lanes. Compares, `splat`, `reduce_*`, `swizzle_dyn`
  and `select` use Rust's names; `lookup16` is the byte-table lookup that
  hex, base64, UTF-8 and byte sets need.
- **Memory is a `UniqList` or a string.** Loads and stores take a
  `UniqList`; loads also read a string. Moving data in from a `List` is the
  collection API's job, with two proposed additions.
- **Defined everywhere.** A small set of operations are intrinsics with an
  hd reference body; the rest is hd over them. A shared TIR pass makes hd's
  semantics explicit for each target; backends only lower and split.
- **Std goes first.** The #428 scans move from `crates/hd_wasm/src/scan.rs`
  into std hd code on `Simd`, each gated on hd benchmarks, and the 951-line
  helper file goes.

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
the lowering asked here is `cmeq`, `shrn`, `rbit`, `clz`. The full API is
std's [`std.simd`](../../lib/std/simd.hd) (stage 1), used by the checked
package [simd/](simd/); run `hd check` and `hd fmt --check` in that folder.

## Answers To Review

Three external reviews, pasted by the owner on 2026-11-30, gave the points
below (PR #2516's comments): 1–11 from the first, 12–23 from the second,
24–33 from a second pass over the revision, and 34–47 from the third, of
da04236. All are taken, under the owner's 2026-11-30 rule that SIMD memory
operations take a `UniqList` or a string and nothing else.

| # | Point | What changed | Where |
| --- | --- | --- | --- |
| 1 | `N` a power of two, 1 to 64 | `simd-lane-count` otherwise; `Simd[i32, 24]` and `Simd[u8, 4096]` are now errors | [Types](#how-it-works), Q1, Appendix A |
| 2 | Integer lanes first; exact float rules | Floats are stage two, with reduction order, NaN and ±0, no FMA or reassociation, saturating casts | [Floats](#floats-stage-two), Q10 |
| 3 | Cross-lane operations under splitting | One semantic expansion per operation; lowering per backend | [Splitting](#cross-lane-operations-under-splitting) |
| 4 | `store` and copy-on-write | Owner, 2026-11-30: SIMD has no copy-on-write anywhere. Loads and stores take a `UniqList`, loads also read a string, and no SIMD operation takes a `List` | [Memory](#memory-and-safety) |
| 5 | Sealed `IntLane` / `FloatLane` | Bit operations, shifts and saturation need `IntLane` | [Types](#how-it-works), simd.hd |
| 6 | `bitcast` equal width, little-endian | Lane `i` at byte `i * size_of(T)` on every target | [Memory](#memory-and-safety), Q7 |
| 7 | Overflow-safe bounds check | `at <= len && N <= len - at` | [Memory](#memory-and-safety) |
| 8 | Memory layout apart from registers | Size, alignment and placement fixed for both types | [Layout](#memory-layout) |
| 9 | Minimal intrinsic vocabulary | 28 vector operations plus lane-wise `Prim` (rows 24, 25); `from_fn`, `load_or`, `shuffle_dyn`, `store_select` and others are hd | [Vocabulary](#the-intrinsic-vocabulary) |
| 10 | `/`, unary `-`, `dot_pairs`, partial store | Added; `dot` renamed; the partial store is `store_select` | simd.hd, `scale_down` |
| 11 | Gate on hd end-to-end benchmarks | Short and long inputs; early, late and absent matches | [Stages](#appendix-e-details), Q8 |
| 12 | `lookup16`; price the full-width swizzle | Added and probed; `swizzle_dyn` above 16 bytes priced per target | [Vocabulary](#the-intrinsic-vocabulary), Appendix D |
| 13 | x86 native baseline | x86-64-v2 or later, so `pshufb` is there | [Targets](#targets-and-features), Q9 |
| 14 | Q5: dynamic forms now | `swizzle_dyn`, `shuffle_dyn` now; a constant form later, under its own name | Q5 |
| 15 | Q7: a size mismatch is an error | `simd-bitcast-size`, at instantiation when sizes are symbolic | Q7 |
| 16 | Q8: the two hardest scans | `bytes_index_set` and `utf8_valid_len` ported and checked; gate includes short strings | Appendix A, Q8 |
| 17 | Legalize table with hd's semantics | Shift masking, unsigned compares, float min/max, casts: each fix-up probed and priced | [Fix-ups](#what-a-target-lacks) |
| 18 | Float `reduce_sum` order | The halves tree, `-0.0` in padded lanes | [Floats](#floats-stage-two) |
| 19 | Padding | Largest native pieces; pad only below the smallest native width | [Widths](#widths-and-padding) |
| 20 | `cast` stated | Integers truncate or extend; float to integer saturates, NaN gives 0 | simd.hd `cast` |
| 21 | Gates against hd's scalar code | Stages 5 and 6 compare with the hd code they replace | [Stages](#appendix-e-details) |
| 22 | `bytes_at` public | Proposed `string::byte_at`; `find_all` uses it | simd.hd `byte_at` |
| 23 | `swap_words`; `to_bitmask` | The example is `mix_words` with a true comment; `to_bitmask` for every `N` | examples.hd, simd.hd |
| 24 | `count`, `set_lanes` called cheap on NEON | Both are `VecOp`s now. `count`: `neg`, `addv`, a move, 3 after the compare (LLVM's form: 22). `set_lanes`: `shrn`, a move, an `and`, 3; then `ctz >> 2` per lane | [Masks](#memory-and-safety), Appendix D |
| 25 | `reverse`, `interleave` relied on folding | Each is a `VecOp` whose indices the backend makes from `N`; `shuffle_fixed` is gone, so no std body depends on a fold | [Vocabulary](#the-intrinsic-vocabulary) |
| 26 | Q10 misdescribed the scalar rule | Scalar `min`/`max` are symmetric; `simd_min`/`simd_max` follow them, with `-0.0` below `0.0`, which the scalar rule leaves open; Q10 proposes that order for both | [Floats](#floats-stage-two), Q10 |
| 27 | `reduce_min` and NaN position | Independent of position: `[1, 2, 3, NaN]` and `[NaN, 1, 2, 3]` both give 1 | [Floats](#floats-stage-two) |
| 28 | Re-price the x86 fix-up | Probed: 6 on x86-64-v2, v3 and v4; 5 on Wasm and NEON | [Fix-ups](#what-a-target-lacks) |
| 29 | Unary `-` on unsigned lanes | `Neg` needs the sealed `SignedLane` (`i8` to `i64`, `f32`, `f64`), as `expr.arith.unary-minus` | simd.hd |
| 30 | `swizzle_dyn` on lanes wider than `u8` | Lane indices become byte indices, clamped to `N` first so out of range stays zero: 4 more per piece | [Splitting](#cross-lane-operations-under-splitting), [Fix-ups](#what-a-target-lacks) |
| 31 | `cast_mask` between widths | Sign-extend or signed pack, one instruction per result piece; none in AVX-512 `k` registers | [Splitting](#cross-lane-operations-under-splitting), Appendix D |
| 32 | Pad identities for min and max | `T::MAX` and `T::MIN` for integers; NaN for floats, since `+inf` would turn an all-NaN minimum into `+inf` | [Widths](#widths-and-padding) |
| 33 | Three nits | The 384-bit sentence replaced; `hex_encode` stores full blocks; Appendix B says Zig has no dynamic shuffle | [Widths](#widths-and-padding), examples.hd |
| 34 | `UniqList` conversions copy | Proposed `UniqList::filled` and a consuming `into_list`; a zero-copy `into_list` needs the room to carry the list prefix (question 11) | [Collection additions](#collection-additions) |
| 35 | Loads from `UniqList` | Owner, 2026-11-30: loads and stores take `UniqList` only; every `List` load is gone; `brighten_in_place` added; `Span[T, 'a]` noted as a later source | [Memory](#memory-and-safety), examples.hd |
| 36 | Inactive lanes | One invariant, and a rule for each operation that could break it; `Simd[i32, 2]` division never tests a pad lane | [Widths](#widths-and-padding) |
| 37 | NaN bits | Arithmetic NaNs follow the scalar rule; operations that move bits keep them exactly | [Floats](#floats-stage-two) |
| 38 | Legalization by operation, type and shape | `simd_legalize` is the semantic part; physical splitting is the backend's: Wasm splits, LLVM keeps wide vectors | [Fix-ups](#what-a-target-lacks) |
| 39 | No blanket inlining | Intrinsics lower directly; small wrappers inline; large bodies follow the inliner | Appendix E |
| 40 | `dot_pairs` overflow | Wraps: four lanes of -32768 give -2147483648 | simd.hd |
| 41 | `widen` from `u8` to `i16` | Name kept: every byte value fits `i16`, so no sign is chosen | simd.hd |
| 42 | `from_list` body | Written: a length check, then a lane loop | simd.hd |
| 43 | Integer `/` on negatives | Truncates toward zero: `-7 / 2` is `-3` | [Memory](#memory-and-safety) |
| 44 | `to_bitmask` cost | Priced per 128 bits and per split width on every target | [Splitting](#cross-lane-operations-under-splitting), Appendix D |
| 45 | `Eq`, `Debug`, `Hash` | `Eq` (every lane) and `Debug` now; `Hash` and serialization deferred | simd.hd, Appendix E |
| 46 | Overflow-safe loop bounds | `size - at >= 16` throughout | examples.hd |
| 47 | Tests | Eleven named cases, and reference bodies against independent scalar oracles | [Stages](#appendix-e-details) |

## Open Questions

Argued with options and examples in
[Questions For The Owner](#questions-for-the-owner).

1. Lane count: `Simd[T, N]` on stage 1 const generics, `N` a power of two up to 64. **Recommended.**
2. Width model: `N` fixed in the source and split or padded per target; no target-natural width and no scalable vectors yet. **Recommended.**
3. Width-changing operations (`widen`, `sum_pairs`, `dot_pairs`) for the 128-bit shapes now; the generic forms wait for symbolic const arithmetic. **Recommended.**
4. Integer lanes wrap on overflow, as Rust's `std::simd`; no debug check. **Recommended.**
5. Shuffles: `swizzle_dyn`, `shuffle_dyn` and `lookup16` now, always dynamic; a constant-index form later under its own name. **Recommended.**
6. Native targets: one CPU baseline per build, no runtime dispatch yet. **Recommended.**
7. `bitcast` between different sizes is an error. **Recommended.**
8. Move the #428 scans into std on `Simd` and delete `scan.rs`, each gated on hd benchmarks, short strings included. **Recommended.**
9. x86-64 native baseline: x86-64-v2. **Recommended.** (new)
10. Float `simd_min` and `simd_max`: the scalar rule lane by lane, with `-0.0` below `0.0`, and the scalar rule narrowed to that order too. **Recommended.** (new)
11. Collection additions `UniqList::filled` and a zero-copy `into_list`, with 16 bytes more per `UniqList` room. **Recommended.** (new)

## Problems It Solves

Measured on Rust nightly 1.99 (`std::simd`) compiled to wasm32, scalar
without `simd128` against SIMD with it, on a 1 MiB text corpus. Each figure
is the best of seven V8 runs on an Apple M3 Max (method in
[Appendix D](#appendix-d-today-in-hd)). These are Rust figures that show
what to expect; the stage gates measure hd code.

| Use | Today in hd | With `Simd` | Speedup, V8 | Speedup, wasmtime |
| --- | --- | --- | --- | --- |
| Byte scan (`find`, JSON, `lines`) | Rust helper in `scan.rs`, linked by the compiler | std hd code, same instructions | 12.4x over a byte loop | 23.7x |
| Regex literal prefilter | `bytes_index_pair` helper | first and last byte at 16 offsets per step | 5.8x | 9.5x |
| Hex encode | byte loop and table | two `lookup16` and `interleave` per 16 bytes | 9.5x | 18x |
| Base64 encode | 3-to-4 byte loop | 12 bytes to 16 per step | 2.9x | 1.5x |
| Adler-32 | 4-way unrolled loop | `sum_pairs` and `dot_pairs` per 16 bytes | 3.7x (2.0x with `cast` only) | 4.4x |
| DEFLATE match, 258 bytes | 8 bytes per step (SWAR) | 16 bytes per step | 1.6x over SWAR | 1.8x |
| DEFLATE match, real text | 8 bytes per step | 16 bytes per step | **0.89x, slower** | 0.8x |

Two findings change plans. The byte scans are already SIMD through the
compiler; moving them to std removes Rust code without losing speed. The
DEFLATE match finder sees 148,798 matches averaging 6.4 bytes on text, so
16-byte steps lose to 8-byte ones: `deflate.hd` keeps its SWAR loop.

## How It Works

**Types.** `Simd[T, N]` holds `N` lanes of `T`. `N` is 1, 2, 4, 8, 16, 32
or 64; any other count is `simd-lane-count`, reported where the count
becomes known: at the type, or at the instantiation of generic code. The
cap is Rust's, and it keeps a shuffle index in a `u8`, a mask in a `u64`,
and code size linear in a small bound. `T` is a `Lane`, sealed, with two
sealed parts: `IntLane` (`i8` to `u64`) and `FloatLane` (`f32`, `f64`). Bit
operations, shifts and saturating arithmetic exist for `IntLane` only. A
third sealed trait, `SignedLane` (`i8` to `i64`, `f32`, `f64`), bounds unary
`-`, which unsigned scalars refuse too
([`expr.arith.unary-minus`](../../spec/lang/05-expressions.md#r-expr.arith.unary-minus)).
`Mask[T, N]` is one `bool` per lane. Both are values, copied like a number,
and std-only compiler-known types. Both implement `Eq`, every lane equal,
and `Debug`; `Hash` and serialization wait for a use.

| Group | Operations |
| --- | --- |
| Make | `splat`, `from_fn`, `from_list` (a constant literal becomes a vector constant), `lanes` |
| Memory | `load`, `load_or`, `store`, `store_select` on a `UniqList`; `load_str`, `load_str_or` for a string's bytes |
| Lane-wise | `+ - * /`, `simd_min`, `simd_max`, `cast[U]`; unary `-` for `SignedLane`; for `IntLane`: `& \| ^ ~ << >>`, `saturating_add`, `saturating_sub` |
| Compare | `simd_eq`, `simd_ne`, `simd_lt`, `simd_le`, `simd_gt`, `simd_ge`, giving a `Mask` |
| Across lanes | `reduce_sum`, `reduce_min`, `reduce_max`, `reverse`, `interleave`, `lookup16`, `swizzle_dyn`, `shuffle_dyn`, `bitcast` |
| Mask | `any`, `all`, `count`, `first_set`, `set_lanes`, `test`, `select`, `first_n`, `cast_mask`, `& \| ~`, `to_bitmask` |
| 128-bit shapes | `widen`, `sum_pairs`, `dot_pairs` (question 3) |

### Memory Layout

The memory form is one rule for every target; the register form is the
backend's. TIR, layout and cache keys stay target-free.

| | `Simd[T, N]` | `Mask[T, N]` |
| --- | --- | --- |
| Bytes | lane `i` at byte `i * size_of(T)`, little-endian | as `Simd` of the signed integer of `T`'s width; each lane 0 or all ones |
| Size | `N * size_of(T)`: 1 to 512 bytes, no padding inside | the same |
| Alignment | the smaller of the size and 16 | the same |
| In a struct, list, capture or `async` frame | an ordinary field of that size and alignment | the same |
| Register form | one or more `v128`, `xmm`/`ymm`/`zmm` or NEON `q` registers | the same, or `k` registers on AVX-512 |

Alignment stops at 16: Wasm's `v128.load` and x86's `vmovdqu` take any
address, and a `List[Simd[u8, 64]]` needs no 64-byte padding. Rust aligns
`Simd<u8, 64>` to 64; hd trades the rare cache-line split for a layout that
does not depend on the target. A mask in a `k` register moves to and from
its memory form in one instruction each way (`vpmovm2b`, `vpmovb2m`;
probe). No operation writes any other bit pattern into a mask.

### Memory And Safety

No operation has undefined behavior.

- **Bounds.** `load`, `load_str` and `store` check
  `at <= len && N <= len - at` once per vector, which cannot overflow, and
  panic `index-out-of-bounds`. `load_or`, `load_str_or` and `store_select`
  never panic, `at = usize::MAX` included. `lane(i)` and `test(i)` check
  `i < N`; the check folds away for a constant `i`.
- **Memory is a `UniqList` or a string** (owner, 2026-11-30). `load` and
  `load_or` take `&UniqList[T]`; `store` and `store_select` take
  `&mut UniqList[T]`; `load_str` and `load_str_or` read a string. A
  `UniqList` has one owner
  ([`std-collections.uniq-list.type`](../../spec/std/collections.md#r-std-collections.uniq-list.type))
  and a string never changes, so a load or a store is the bounds check and
  one vector access at the element address. `store(self, items, at)` is the
  element stores `items[at + i] = self.lane(i)` as one write.
  `store_select(self, items, at, enable)` writes the enabled lanes that
  fall inside the list. One `UniqList` can be read and written in place
  (`brighten_in_place`). No SIMD memory operation takes a `List`; only the
  constructor `from_list` takes one, mostly a literal of constants. A
  kernel handed a `List` converts it once, before any SIMD call, with the
  collection API
  ([Collection Additions](#collection-additions)). A borrowed
  `Span[T, 'a]` (`std.collections`, from `list.span()`) could later be the
  one load source for every contiguous collection; this design does not
  adopt it.
- **Shifts.** A count is taken modulo the lane width, as Rust masks it. A
  scalar shift in a debug build panics `invalid-shift` instead
  ([`types.arith.shift-count.debug`](../../spec/lang/04-type-system.md#r-types.arith.shift-count.debug));
  lanes follow question 4.
- **Division.** Integer `/` truncates toward zero, as scalar `/`: `-7 / 2`
  and `7 / -2` are both `-3`. It panics `integer-division-by-zero` when a
  live lane of the divisor is zero; `MIN / -1` wraps.
- **Indices.** A `lookup16`, `swizzle_dyn` or `shuffle_dyn` index past the
  table gives a zero lane, as Wasm's `i8x16.swizzle` and NEON's `tbl` do.
- **`bitcast`.** Source and result have the same total size, else
  `simd-bitcast-size` (question 7). Bytes keep their places, so lane order
  is little-endian on every target.

**Tails.** Three forms, all defined. A scalar loop; `load_or` with a fill
that cannot match, and `store_select` for the writes; or the last `N` items
loaded again, with `Mask::first_n` removing lanes already seen, as
`scan.rs` does. A masked load is one instruction only on AVX-512; on Wasm
the probe shows sixteen `v128.load8_lane`. So `load_or` is one full load
when `N` items remain and a lane copy once at the end.

**Portable masks.** A mask-to-bits is one instruction per 128 bits on Wasm
and x86, and five after the compare on NEON (`and`, three `addp`, a move).
The mask operations a loop calls most are their own `VecOp`s and skip it on
NEON (probes): `first_set` is `shrn` to a 4-bit-per-lane word, a move,
`rbit`, `clz` and a shift, 5; `count` negates the lanes to 0 or 1 and adds
them with `addv`, 3 with the move (LLVM's form of
`to_bitmask().count_ones()` is 22); `set_lanes` is `shrn`, a move and an
`and` with `0x8888…`, 3, then `ctz >> 2` per true lane. `any` and `all` are
`umaxv` and `uminv`. `to_bitmask` exists for every `N`, priced in its doc
line; bits from `N` up are zero.

### Widths And Padding

`N` is fixed in the source; hd never picks it per target. A vector of
`N * bits` is split into the target's largest native pieces. `N` and the
lane sizes are powers of two, so the pieces are equal: `Simd[u8, 64]` is
two `ymm` on AVX2 and four `v128` on Wasm. Padding happens only below the
smallest native width: `Simd[u8, 4]` is one `v128` with 12 dead lanes.
`Simd[u8, 32]` is one `vpaddb ymm` on AVX2 and two `i8x16.add` on Wasm,
SSE2 and NEON (probes). On SVE hardware, fixed vectors lower to NEON: the
probe with `+sve` emits the NEON code unchanged.

**Inactive lanes.** A dead lane never contributes to an observable value,
a panic, a memory access or an effect. Each operation that could break
this has a rule:

| Operation | Dead lanes |
| --- | --- |
| Integer `/` | Only live lanes divide. Scalarized, it never visits a dead lane; a vector divide gets 1 in the divisor's dead lanes. `Simd[i32, 2] / Simd[i32, 2]` on Wasm panics only for a zero in lane 0 or 1 |
| `load`, `load_or`, `load_str`, `store`, `store_select` | Only the live bytes move: `Simd[u8, 4]` is `v128.load32_zero` and `v128.store32_lane` |
| `cast` | Float to integer saturates and never traps; x86's floating-point status flags are not observable in hd |
| `swizzle_dyn`, `shuffle_dyn` | An index of `N` or more gives zero, never a dead lane: on a padded vector, indices from `N` to 15 are first raised past 15 (`i8x16.gt_u`, `v128.or`: 2) |
| Reductions | The tree over the live lanes. Where a target reduces a whole register at once (NEON's `addv`, `uminv`), dead lanes hold the identity: 0 for `+`, `T::MAX` for integer min, `T::MIN` for integer max, `-0.0` for float `+`, NaN for float min and max |
| `any`, `all`, `first_set`, `count`, `set_lanes`, `to_bitmask` | Live lanes only: dead lanes are false, or true for `all`; bits from `N` up are zero |

Float min and max pad with NaN, not `±inf`. Under the scalar rule one NaN
gives the other input, so a NaN pad leaves every live lane as it is, while
`+inf` would turn an all-NaN minimum into `+inf`. Dead lanes sit above the
live ones and the tree folds upper halves into lower, so a pad is always
the `other` operand, and an all-NaN result keeps a live lane's bits.

### Cross-Lane Operations Under Splitting

When a target holds `Simd[T, N]` as `P` pieces of `K` lanes, `N = P * K`,
each cross-lane operation means the expansion below. The Wasm backend
splits by it, with one shared helper that any backend without its own
legalizer uses. LLVM gets the whole vector and legalizes it itself; what
LLVM would not keep, the reduction order and zero for an out-of-range
index, is already explicit in TIR ([What A Target Lacks](#what-a-target-lacks)).

| Operation | Expansion over pieces | Piece operations |
| --- | --- | --- |
| `lookup16` | piece `j` of the result is `lookup16(table, indices piece j)` | `P` |
| `swizzle_dyn` | piece `j` is the `or` over source pieces `s` of the piece swizzle by `indices - s * K`; an index outside piece `s` gives zero | `P * P` swizzles, `P * P` subtracts, `P * (P - 1)` ors |
| `swizzle_dyn`, lanes wider than `u8` | before each piece swizzle, lane indices become byte indices: clamped to `K` (`umin`), times `size_of(T)` (a shift), spread to each byte of the lane (a constant byte shuffle), plus `0, 1, …, size_of(T) - 1`. A clamped index lands at byte 16 or more, so out of range stays zero | 4 more per piece swizzle (probe, `u32 x 4`) |
| `shuffle_dyn` | `swizzle_dyn` over the `2P` pieces of both inputs | `2 * P * P` swizzles |
| `reverse`, `interleave` | `VecOp`s with indices made from `N`: `reverse` piece `j` is the reversed piece `P - 1 - j`; `interleave` piece `j` zips piece `j / 2` of both inputs | `P` to `2P` fixed shuffles |
| `reduce_sum`, `reduce_min`, `reduce_max` | the halves tree: first `log2 P` steps combine whole pieces, `j` with `j + P / 2`; then the tree inside one piece | `P - 1` lane-wise ops, then `log2 K` steps |
| `any`, `all` | `or` (or `and`) of the pieces, then one `any` (`all`) | `P - 1` plus one |
| `to_bitmask`, `first_set` | piece `j`'s bits shifted left by `j * K` and combined; then `ctz` for `first_set`. On NEON the `and` and `addp` tree combines the pieces before the one move | `P` bitmasks, `P - 1` shifts and ors; NEON: 5, 6, 9 for 16, 32, 64 byte lanes |
| `count` | the pieces' masks added lane-wise (each lane 0 or -1, so 64 lanes cannot overflow a byte), then the one-piece form; elsewhere each piece's bitmask, combined, then `popcnt` | `P - 1` adds, then 3 on NEON, 2 elsewhere |
| `set_lanes` | one piece: NEON's `shrn` word; more: `to_bitmask`'s form, `shift` 0 | as `to_bitmask` |
| `bitcast` | pieces split at the same byte offsets, so each piece is cast alone | none |
| `cast` to a narrower lane | source pieces narrowed and packed pairwise | `P` packs |
| `cast_mask` | twice the lane width: each piece sign-extended into two (`extend_*_s`, `pmovsx`, `sshll`); half: two pieces into one by a signed pack, exact since lanes are 0 or -1 (`narrow_*_s`, `packss*`, `uzp1`); 64 to 32 bits is a shuffle on Wasm and x86 | one per result piece per step; none with masks in AVX-512 `k` registers, one bit per lane at every width |

The halves tree is the reference body's order too, so a float reduction
gives the same result split or whole. `swizzle_dyn` grows as `P * P`, which is
why `lookup16`, with its 16-byte table, is the lookup kernels use.

### The Intrinsic Vocabulary

An intrinsic is one TIR operation with an hd reference body, a lane loop.
Everything else in `std.simd` is hd over the intrinsics, and ships as the
body written in [simd.hd](../../lib/std/simd.hd).

| Kind | Operations |
| --- | --- |
| `Vector` tag with no body: the memory form itself | `splat`, `lane`, `with_lane` |
| Lane-wise, the existing `Prim` tag on vector operands | `+ - * /`, unary `-` (signed lanes), `& \| ^ ~ << >>`, six compares, `simd_min`, `simd_max`, `saturating_add`, `saturating_sub`, `cast`, `select`, mask `& \| ~` |
| `Vector` tag, 25 more `VecOp`s | `load`, `load_str`, `store`, constant vectors, `lookup16`, `swizzle_dyn`, `reverse`, `interleave`, `bitcast`, `reduce_sum`, `reduce_min`, `reduce_max`, `any`, `all`, `first_set`, `to_bitmask`, `count`, `set_lanes`, `first_n`, mask `splat`, `test`, `cast_mask`, `sum_pairs` (two shapes), `widen`, `dot_pairs`; `lanes` is a constant |
| hd over those | `from_fn`, `from_list` of a runtime list, `load_or`, `load_str_or`, `store_select`, `shuffle_dyn`, `MaskLanes::next` |

**Where the fallback bottoms out.** Every reference body uses `from_fn`,
`lane` and scalar operations; `from_fn` is `splat` and `with_lane`. Those
three have no body: they are the memory form, a store or a load of one lane
at byte `i * size_of(T)`. A target with no vector unit runs each operation
as its lane loop over that form, which is what a Wasm build without
`simd128` would run.

`first_set`, `count` and `set_lanes` are intrinsics, not hd over
`to_bitmask`: on NEON they cost 5, 3 and 3 after the compare, against 7 for
`to_bitmask().trailing_zeros()` and 22 for LLVM's
`to_bitmask().count_ones()` (probes). `set_lanes` returns a `MaskLanes`,
one bit per true lane every `2 ** shift` bits, which hd's `next` walks with
`ctz >> shift`. `reverse` and `interleave` are intrinsics so that no std
body relies on folding constant indices: the backend makes their indices
from `N`, and nothing can fall back to a dynamic shuffle. That makes 28
vector operations; the second pass's count of 27 did not include
`set_lanes`.

### What A Target Lacks

One TIR pass, `simd_legalize`, runs in the
[`Lowered`](BACKEND_NEUTRAL_TIR.md) phase. It is the semantic
legalization: after it, every vector operation means the same on every
target, with hd's rules explicit: wrapping, the division panic on live
lanes, shift masking, saturating casts, zero for an out-of-range index, the
min and max rule, and the reduction tree. Its per-target table is keyed by
operation, element type and shape, not by register width alone. A row
names the legal operand shapes, any permutation domain, and the strategy:
one instruction, a fixed fix-up priced below, or scalarizing. AVX2's
`vpshufb`, for one, shuffles each 128-bit half alone, so a 32-byte
`swizzle_dyn` there is two domains and a blend. A shape with no row is
scalarized: `u32` division becomes four scalar divisions on every target
(probes). A Wasm build without `simd128` is the same table with no rows.

Physical legalization is the backend's. The Wasm backend splits wide
vectors into `v128` pieces by the expansion above. The LLVM backend passes
`<32 x i8>` through, and LLVM legalizes it for the CPU. Neither decides a
semantic question, and the backend never sees an operation it lacks.

| Semantics | Wasm | x86 | NEON |
| --- | --- | --- | --- |
| Shift count modulo width, `u8` | native (`i8x16.shl` masks) | `and`, `psllw`, then a byte mask: 7 on v3, 9 on SSE2 | `and`, `dup`, `ushl`: 3 (4 for `>>`) |
| Shift count modulo width, `u32` | native | `and`, `movd`, `pslld`: 3 | 3 |
| Constant count, `u8 >> 4` | native | `psrlw`, `pand`: 2 | `ushr`: 1 |
| Unsigned `u8` `<` | `i8x16.lt_u` | SSE2 and v2: `pmaxub`, `pcmpeqb`, invert: 4; AVX-512: `vpcmpltub` | `cmhi` |
| Unsigned `u32` `<` | `i32x4.lt_u` | SSE2: two `pxor`, `pcmpgtd`: 3 | `cmhi` |
| Unsigned `u64` `<` | none: two `v128.xor` with the sign bit, `i64x2.lt_s`: 3 | SSE2: 10; v2: two `pxor`, `pcmpgtq`: 3 | `cmhi` |
| `lookup16`, index past 15 gives 0 | `i8x16.swizzle` | v2+: `paddusb` 0x70, `pshufb`: 2; 1 when the index is `x >> 4` or `x & 15` | `tbl` |
| Integer narrowing `cast`, `u16` to `u8` | two `v128.and`, `narrow_u`: 3 | 3 on SSE2 and AVX2; `vpmovwb` on AVX-512 | `uzp1` |
| Float `simd_min`, `simd_max` (question 10) | `min`, two `ne`, two `bitselect`: 5 | `cmpunordps`, `blendvps`, `minps`, `cmpeqps`, `andps`, `orps`: 6 on v2, v3 and v4 | `fminnm`, two `fcmeq`, `bif`, `bit`: 5 |
| `swizzle_dyn` index, `u32` lanes | `min_u`, `shl`, `shuffle`, `or`: 4 | v3, v4: `pminub`, `psllw`, `pshufb`, `paddb` (the `paddusb` folds into its constant): 4 | `umin`, `shl`, `tbl`, `orr`: 4 |
| `count`, 16 lanes | `bitmask`, `popcnt`: 2 | `pmovmskb` (v4: `kmovw`), `popcnt`: 2 | `neg`, `addv`, move: 3 |
| `cast_mask`, `u8` to `u16` lanes | two `extend_*_s`: 2 | two `pmovsxbw`; v3: one `ymm`: 1 | `sshll`, `sshll2`: 2 |
| `cast_mask`, `u16` to `u8` lanes | `narrow_i16x8_s`: 1 | `packsswb`: 1; v4: `vpmovwb` | `uzp1`: 1 |
| Float to `i32`, saturating | `trunc_sat_f32x4_s` | `cvttps2dq`, `cmpleps`, `xorps`, `cmpordps`, `andps`: 5 (LLVM's own: 34 scalar) | `fcvtzs` |

The `lookup16` fix-up folds when the index's defining operation bounds it
below 16, a check of one TIR operation. For LLVM the table lists every row
whose semantics an LLVM instruction has as native, and the fix-ups go in as
IR: LLVM's oversized shift is poison, so the `and` is explicit there too.

**The TIR.** A lane-wise operation is the existing `Prim` tag on
vector-typed operands. Everything else is one new tag, `Vector`, whose
`Meta` word names a closed `VecOp` (28). Each backend maps one `VecOp` to
an instruction or a fixed short sequence; no backend decides.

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
| `lookup16` | `i8x16.swizzle` | `tbl` (aarch64), `pshufb` after `paddusb` (x86) |
| `reverse`, `interleave` | `i8x16.shuffle`, indices made from `N` | `shufflevector`, indices made from `N` |
| `count` | `i8x16.bitmask`, `i32.popcnt` | `ctpop` of the mask bits; aarch64: `neg`, `addv`, pinned, since LLVM rewrites the pair into its 22-instruction form (probe) |
| `Prim.add[u8 x 32]` | the Wasm backend splits: two `i8x16.add` | `add <32 x i8>`; LLVM legalizes |

### Targets And Features

Wasm builds assume `simd128`, as `scan.rs` already does: every engine hd
runs on has it. Relaxed SIMD is out: its results vary by engine. A native
build picks one CPU baseline, as a hypothetical
`hd build --target x86_64-v3` would; a package cannot ask for one. The x86
default is x86-64-v2 (question 9): SSE2 has no byte shuffle, and
`lookup16` falls to a 212-instruction lane loop there (probe), which would
make hex and base64 slower than scalar code. v2 adds SSSE3's `pshufb`,
SSE4.1's blends and SSE4.2's `pcmpgtq`; RHEL 9 already requires it.
Runtime dispatch waits (question 6).

### Floats (Stage Two)

Integer lanes ship first. Float lanes follow with these rules, which give
the same results on Wasm, x86 and NEON; each fix-up is in the table above.

- **Arithmetic.** `+ - * /` are IEEE 754 operations, each rounded once to
  nearest, ties to even. No implicit FMA: `a * b + c` is two roundings,
  and neither hd's optimizer nor the LLVM backend (no `contract` or
  `reassoc` flags) fuses or reorders them. Subnormals are kept on every
  target. Unary `-` flips the sign bit.
- **Min and max.** Lane `i` of `simd_min` follows the scalar rule
  ([`std-num.float-minmax.nan`](../../spec/std/num.md#r-std-num.float-minmax.nan)):
  if exactly one lane is NaN, the result is the other, unchanged; two NaN
  lanes give `self`'s. The scalar rule lets equal inputs return either,
  signed zeros included
  ([`std-num.float-minmax.equal`](../../spec/std/num.md#r-std-num.float-minmax.equal)).
  `simd_min` fixes that: `-0.0` is below `0.0` in either order, and
  `simd_max` gives `0.0`. This is IEEE 754-2019 `minimumNumber` and
  `maximumNumber`; question 10 proposes the same order for scalar `min`
  and `max`.
- **Reductions.** `reduce_sum` adds as the halves tree: each step adds the
  upper half of the lanes to the lower half. A padded lane holds `-0.0`,
  the exact additive identity. `reduce_min` and `reduce_max` use the same
  tree with the `simd_min` rule, which is symmetric, so a NaN lane never
  wins, wherever it is; the result is NaN only when every lane is. For
  `f32 x 4` the probe's tree is 4 instructions on x86-64-v2 and 3 on NEON;
  left to right is 5 on both.

```text
nan := f32(0.0) / 0.0
Simd::[f32, 4]::from_list([1.0, 2.0, 3.0, nan]).reduce_min()   # min(1, 3), min(2, NaN): 1, 2; then 1
Simd::[f32, 4]::from_list([nan, 1.0, 2.0, 3.0]).reduce_min()   # min(NaN, 2), min(1, 3): 2, 1; then 1
```

- **Casts.** Float to integer truncates toward zero and saturates; NaN
  gives 0. Integer to float, and `f64` to `f32`, round to nearest, ties to
  even. Integer to integer keeps the low bits or extends by the source
  type.
- **NaN bits.** Arithmetic follows the scalar rule: `+ - * /` give a NaN
  as the IEEE 754 operation does
  ([`expr.float.basic`](../../spec/lang/05-expressions.md#r-expr.float.basic)),
  and its payload is not fixed; Wasm itself leaves it open. Hashing,
  serialization and `Display` see one canonical NaN
  ([`types.display.nan-canonical`](../../spec/lang/04-type-system.md#r-types.display.nan-canonical)).
  Operations that move bits keep them exactly: `bitcast`, `select`,
  `lane`, `with_lane`, `reverse`, `interleave`, `lookup16`, the swizzles,
  loads, stores, and `simd_min` and `simd_max`, which return an input.

**The scalar fallback.** Each intrinsic's reference body defines the
result. Tests compare the vector lowering with it, and it with an
independent scalar oracle. Compiled without
`simd128`, `std::simd` code runs at 0.4x to 1.5x the speed of hand-written
scalar code (Appendix D).

**The hd way.** Capability: none; it is pure compute. Cost: zero when
unused; no helper is linked and `simd_legalize` skips bodies with no
`Vector` operation. Names follow Rust's `std::simd`, with `first_n` from
Highway, `widen` and `sum_pairs` from Wasm, `dot_pairs` for Wasm's `dot`,
and `set_lanes` and `lookup16` new.

### Collection Additions

SIMD memory is a `UniqList`; getting data into one and out again is the
collection API's job. The examples use two proposed `std.collections`
methods; the package's [uniq.hd](simd/src/uniq.hd) has them as free
functions with today's bodies.

| Method | Does | Today |
| --- | --- | --- |
| `UniqList::[T]::filled(count, value)` | `count` copies of `value` in new storage: one allocation, one `memory.fill` for bytes | a filled `List`, then `from_list`: two allocations and a copy ([`std-collections.uniq-list.conversion`](../../spec/std/collections.md#r-std-collections.uniq-list.conversion)) |
| `into_list(self) -> List[T]` | hands the room to a `List`, no element copied | `to_list()` copies every element |

Today's layouts do not allow a zero-copy `into_list`. A list's value is
the address of a counted buffer whose payload holds the capacity, the
length and a reserved word, then the elements from byte 16
([§23.7](../../crates/hd_wasm/DESIGN.md#237-strings-and-collection-buffers)).
A `UniqList` room has the 8-byte block header and then element 0 (`room`
in `lib/std/rt/memory.hd`). The hand-over needs the room to keep those 16
bytes in front of element 0: 16 bytes more per `UniqList` buffer. Then
`into_list` writes the capacity, the length and the header's descriptor
word as a list buffer's (its release glue for `T`, §23.4) and returns the
address, in constant time (question 11). Until then `into_list` moves
the elements with one copy of their bytes at the end of a kernel (owner,
2026-12-01). A kernel that returns a string needs no copy from
the list: `string::from_utf8` takes the `List[u8]` buffer over.

## Cost

| Component | Lines | Per-run cost |
| --- | --- | --- |
| `Simd`, `Mask` known types, lane count; memory layout and `BackendRepr::Vector` | +220 Rust | none |
| TIR `Vector` tag, 28 `VecOp`s, verifier, wire, printer | +270 Rust | linear in operations |
| `simd_legalize` in `Lowered`: tables, fix-ups, splitting expansion | +480 Rust | bodies with a `Vector` op only; linear in operations times pieces, `P * P` for `swizzle_dyn` with `P <= 32` |
| Wasm lowering of `VecOp` | +330 Rust | one table lookup per op |
| `std.simd` reference bodies and hd-over-intrinsic bodies | +500 hd | compiled when used |
| #428 scans in std hd code | +350 hd, −100 hd reference bodies | |
| `scan.rs`, its helpers, emit and wire cases | −1,070 Rust | |
| `UniqList::filled`, `into_list`, the room's list prefix | +40 hd, +10 Rust | constant per call; 16 bytes per `UniqList` room |
| **Net** | **+240 Rust, +790 hd** | Growth-OK needed |

Web compiler gzip: estimated +12 KB against the 2 MB cap, measured at stage
4. A vector program's Wasm grows only by the instructions it uses. Two
checker gaps the package hit: `a * Simd::splat(g)` does not infer the right
operand (`cannot-infer-type`); write `Bytes16::splat(g)`. And
`Self::lanes()` inside `impl[T < Lane, N < const usize] Simd[T, N]` reports
`private-member` on a `pub` method of the same impl, as `Self::a()` does in
a plain `impl Baz`; the package writes `Simd::[T, N]::lanes()`.

## Appendix A. Stress Test

Code from std and well-known libraries, rewritten in the package's
[examples.hd](simd/src/examples.hd); `hd check` passes on all of it.

| Case | What happened | What the design does |
| --- | --- | --- |
| `memchr` (Rust `memchr` crate, std `bytes_index`) | Fits; the overlap tail needs `Mask::first_n` | `first_n` added (Highway's `FirstN`) |
| simdjson-style escape scan | Needs `<`, two `==` and `\|` per 16 bytes | Fits; `needs_escape` |
| std `bytes_index_set` (JSON's escape set, any 256-bit set) | A 32-byte bit table: byte `b >> 3`, bit `b & 7` | `index_in_set`: three `lookup16`, the table built by `bitcast` of two `u64` lanes; strings under 16 bytes take one masked step |
| std `utf8_valid_len` (simdjson's Keiser–Lemire check) | Needs the three bytes before each block and three nibble tables | `utf8_valid_len`: 64-byte ASCII steps, three `lookup16` per block, the bytes before it loaded again overlapping (no constant shuffle), std's decoder from the last character start |
| base64 (Muła and Lemire) | Needs a byte shuffle, a `u32` reinterpretation and a table lookup | `lookup16` twice, `bitcast` of equal size; questions 5, 7 |
| Hex encode | Two table lookups, an interleave and a tail | `lookup16`; full blocks `store`, the tail is the same step with `load_or` and `store_select`; output built by `filled`, handed over by `into_list` |
| Brighten pixels in place | Load and store the same buffer | `brighten_in_place` on `&mut UniqList[u8]`: `load` and `store` on one list |
| zlib `adler32` | `cast` alone gives 2.0x; Wasm's `dot` gives 3.7x | 128-bit-shape `widen`, `sum_pairs`, `dot_pairs`; question 3 |
| Go `compress/flate` `matchLen` | SIMD slower on real matches | Keep SWAR; measured, not guessed |
| Rust `regex` literal prefilter | Candidates are many lanes per step | `set_lanes` iterates them: on NEON `shrn` and an `and`, 3 after the compare |
| 24 hourly readings | `Simd[i32, 24]` is `simd-lane-count` | `Simd[i32, 32]::load_or` with the largest `i32` as fill |
| `Simd[u8, 4096]` | `simd-lane-count`; was 256 Wasm adds per `+` | A loop over `Simd[u8, 64]` |
| `a * Simd::splat(g)`, `Self::lanes()` | `cannot-infer-type`; `private-member`, even in a plain `impl Baz` | Write the type; two checker gaps, not filed yet |
| Rust `swizzle_dyn` on wasm32 | 273 instructions: Rust picks its form when std is built, without `simd128` | hd picks per target in `simd_legalize`, never in a library `cfg` |
| Swift `SIMD16` `replacing(with:where:)` | A lane loop through the stack; `any()` calls a generic `min` | Operations are intrinsics with fixed lowerings, not generic library code |
| A mask turned into bits on NEON | Five instructions after the compare, against one on x86 | `first_set`, `count`, `set_lanes` skip the bitmask: 5, 3, 3 |
| `load_or` on a short tail | 16 lane loads on Wasm and NEON | Full load when `N` remain, one copy at the end |

The two ported scans were checked against references before they went into
hd: a Rust mirror of each, line for line with `lookup16` as a lane loop,
agreed with `str::from_utf8`'s `valid_up_to` and with a byte-by-byte set
test on 300,000 random inputs of 0 to 400 bytes, a quarter of them holding
malformed sequences.

## Appendix B. Prior Art

**Zig `@Vector`.** Built-in type, ordinary operators, builtins for the rest;
shuffle masks are compile-time. hd takes the operators. Zig has no dynamic
byte shuffle, so Zig code cannot write `lookup16`.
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
`simd_*` compare names, wrapping arithmetic, masked shifts, at most 64
lanes (`SupportedLaneCount`), `swizzle_dyn` beside the constant
`simd_swizzle!`. hd takes the shape, the names, the lane cap and the
dynamic/constant split; it picks lowerings in the compiler, and fixes float
`min`, reduction order and `bitcast` order, which Rust leaves to the
target. [core::simd](https://doc.rust-lang.org/std/simd/index.html),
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

**simdjson.** UTF-8 validation by three 16-entry nibble tables per block
(Keiser and Lemire, 2021), and byte classes by two; on every target it
targets, the lookup is `pshufb`, `tbl` or `i8x16.swizzle`. hd names that
lookup `lookup16`. [simdjson](https://github.com/simdjson/simdjson)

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
- **Any `N`.** The first draft allowed it. A 4096-lane vector is 256 Wasm
  adds per `+`, a mask no longer fits a word, and a shuffle index no longer
  fits a byte. The 64 cap costs a loop where a longer vector was wanted.
- **Auto-vectorization only.** No user API; the compiler finds loops. hd's
  optimizer has no vectorizer. LLVM's left the probe's byte-scan loop
  scalar under `simd128` (0.331 ms against 0.323 without). It can come
  later beside `Simd`.
- **Keep compiler helpers per kernel (#428's approach).** Each kernel is
  Rust in `hd_wasm`; a native backend would need each again. Rejected by
  the backend-neutral TIR rule.
- **Expose Wasm's instruction set (MoonBit, `core::arch`).** Untyped `v128`
  values and Wasm names do not port to NEON or AVX.
- **Masks held as bits in memory.** One bit per lane is AVX-512's register
  form. On Wasm, SSE and NEON every spill would pay a `to_bitmask`, 5
  instructions per 128 bits on NEON; full-width lanes cost AVX-512 one
  instruction.

## Appendix D. Today In hd

- Std scans: `bytes_index`, `bytes_index_set`, `bytes_index_pair`,
  `bytes_mismatch`, `utf8_valid_len` in
  [spec/std/README.md](../../spec/std/README.md#standard-library-primitives),
  each with an hd reference body; `hd_wasm` links a `simd128` helper
  (`crates/hd_wasm/src/scan.rs`, 951 lines; closed #428). Earlier probe
  (2026-10-17): 22x on V8 for a 1 MiB scan, in [CONST_VALUES.md](CONST_VALUES.md).
- `bytes_at` is in `std.rt`, which only std may use (`std-only-use`). The
  examples use a stand-in for the proposed public `string::byte_at`.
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
| `u8x32` add | 2 `i8x16.add` | 2 `paddb` | 1 `vpaddb ymm` | 1 `vpaddb ymm` | 2 `add.16b` |
| `u8` multiply | `extmul_low`, `extmul_high`, `shuffle` | 4 unpacks, 2 `pmullw`, 2 `pand`, `packuswb` | 6, one `vpmullw ymm` | 4, ending `vpmovwb` | `mul.16b` |
| `u32` divide | 4 scalar `i32.div_u` | 4 scalar | 4 scalar | 4 scalar | 4 scalar |
| masked tail load | 16 `v128.load8_lane`, 223 in all | a branch per lane | a branch per lane | 9 in all (`vmovdqu8 {k1}{z}`) | a branch per lane |
| tail of a counting loop | vector loop, scalar rest unrolled by 4 | same shape | same | same | same |

Without `simd128` Zig scalarizes `@Vector` (compare-to-bits: 111
instructions). Swift's `&+` is `add.16b`; its `replacing` is a stack loop.

**Probes for the revision, 2026-11-30.** Rust 1.99 nightly, `std::simd`
for hd's semantics written out (masked shifts, the `min` rule, the halves
tree, `cast`) and `core::arch` for the lookups; wasm32 `+simd128`,
x86-64 v1 to v4 (v4 with `+avx512vbmi`), `apple-m1`; `--emit asm`.
Counts are instructions besides argument loads, stores and `ret`; a
constant's load is not counted.

| Operation | Wasm `simd128` | x86 SSE2 (v1) | x86-64-v2 | AVX2 (v3) | AVX-512 (v4) | NEON |
| --- | --- | --- | --- | --- | --- | --- |
| `lookup16`, 16 lanes | `i8x16.swizzle` | none: lane loop, 212 | `paddusb`, `pshufb` | same, VEX | same | `tbl` |
| `lookup16`, index `& 15` | `i8x16.swizzle` | lane loop | `pshufb` | same | same | `tbl` |
| `lookup16`, 32 lanes | 2 `i8x16.swizzle` | lane loop | 2 + 2 | `vpaddusb`, `vpshufb ymm` (table: one `vbroadcasti128`) | same | 2 `tbl` |
| `swizzle_dyn`, 32 bytes | 8: per half, `add`, 2 `swizzle`, `or` | lane loop | lane loop | 5, plus 2 `vpermq` per table | VBMI: `vpcmpltub`, `vpermb {z}`: 2 | 2 `tbl` with a two-register table |
| `u8x16 << s`, count masked | `i8x16.shl` | 9 | 8 | 7 | 7 | `and`, `dup`, `ushl` |
| `u32x4 << s`, count masked | `i32x4.shl` | `and`, `movd`, `pslld` | same | same | same | `and`, `dup`, `ushl` |
| `u8x16` `<` | `i8x16.lt_u` | `pmaxub`, `pcmpeqb`, `pcmpeqd`, `pxor` | same | same, VEX | `vpcmpltub` to `k`, `vpmovm2b` | `cmhi` |
| `u32x4` `<` | `i32x4.lt_u` | 2 `pxor`, `pcmpgtd` | 4 (`pmaxud` form) | 4 | `vpcmpltud` | `cmhi` |
| `u64x2` `<` | LLVM scalarizes, 14; 3 by hand | 10 | 2 `pxor`, `pcmpgtq` | 3 | `vpcmpltuq` | `cmhi` |
| `f32x4` min, `other`-first body (first revision, replaced) | 4 | 8 | 6 (`blendvps`) | 5 | 5 (`k` masks) | 4 |
| `f32x4` min, Rust's `simd_min` | 36, scalar | 8 | 5 | 3 | 3 | 3 `fminnm` |
| `f32x4` sum, halves tree | 2 `shuffle`, 2 `add`, extract | 6 | 4 | 4 | 4 | `dup`, `fadd`, `faddp` |
| `f32x4` sum, left to right | 4 extracts, 3 `f32.add` | 8 | 5 | a load, 3 dependent `vaddss` | same | 5 |
| `f32x16` sum, halves tree | 3 `f32x4.add`, then as above | 9 | 8 | 7 | 7 | 3 `fadd`, then as above |
| `f32x4` to `i32x4`, saturating | `i32x4.trunc_sat_f32x4_s` | LLVM: 39 in all, scalar; by hand 5 | LLVM: 34 | LLVM: 34; by hand 5 | same | `fcvtzs` |
| `u16x16` to `u8x16`, truncating | 2 `v128.and`, `narrow_u` | 2 `pand`, `packuswb` | same | `vpand`, `vextracti128`, `vpackuswb` | `vpmovwb` | `uzp1` |

**Probes for the second pass, 2026-11-30.** The same tools and targets;
NEON forms that LLVM rewrites (`count`, the `addp` tree) are pinned with
inline `asm!` to count the lowering hd asks for. Counts start after the
compare.

| Operation | Wasm `simd128` | x86-64-v2 | AVX2 (v3) | AVX-512 (v4) | NEON |
| --- | --- | --- | --- | --- | --- |
| `count`, `u8 x 16` | `bitmask`, `popcnt`: 2 | `pmovmskb`, `popcnt`: 2 | same | `kmovw`, `popcnt`: 2 | `neg`, `addv`, `fmov`: 3; LLVM's own form: 22 |
| `count`, `u8 x 32` / `x 64` | | | | | masks added, then as 16: 4 / 6 |
| `set_lanes` word, 16 lanes | `bitmask`: 1 | `pmovmskb`: 1 | same | `kmovw`: 1 | `shrn`, `fmov`, `and`: 3; per lane `rbit`, `clz`, shift, `sub`, `and` |
| `first_set`, 16 lanes | `bitmask`, `ctz` | `pmovmskb`, `tzcnt` | same | `kmovw`, `tzcnt` | `shrn`, `fmov`, `rbit`, `clz`, `lsr`: 5 |
| `to_bitmask`, 16 / 32 / 64 byte lanes | 1 / 4 / 12 by the expansion; LLVM scalarizes 32 lanes: 234 | 1 / 4 / 10 | 1 / 1 / 4 | 1 / 1 / 1 (`kmov`) | `and`, `addp` tree: 5 / 6 / 9; LLVM's form: 5 / 15 / 31 |
| `swizzle_dyn`, `u32 x 4` | `min_u`, `shl`, `shuffle`, `or`, `swizzle`: 5 | LLVM's `punpck` form: 7 | `vpminub`, `vpsllw`, two `vpshufb`, `vpaddb`: 5 | same | `umin`, `shl`, two `tbl`, `orr`: 5 |
| `f32x4` min, symmetric rule, `-0.0` below `0.0` | `min`, two `ne`, two `bitselect`: 5 | 6 (`blendvps`) | 6 | 6 (`k1`, `vpternlogq`) | `fminnm`, two `fcmeq`, `bif`, `bit`: 5 |
| `f32x4` max, the same rule | 5 | 6 | 6 | 6 | 5 |
| `cast_mask` `u8` to `u16`, 16 lanes | two `extend_*_s` | two `pmovsxbw` | one `vpmovsxbw ymm` | same | `sshll`, `sshll2` |
| `cast_mask` `u8` to `u32`, 16 lanes | LLVM: 11 with shuffles; by hand 6 | four `pmovsxbd` | two | one `zmm` | six `sshll` |
| `cast_mask` `u16` to `u8`, 16 lanes | LLVM: two `and`, `narrow_u`; signed narrow alone: 1 | LLVM: two `pand`, `packuswb`; `packsswb` alone: 1 | 4 | `vpmovwb`: 1 | `uzp1`: 1 |
| `cast_mask` `u64` to `u8`, 16 lanes | LLVM: 15; by hand 7 | LLVM: 15 | LLVM: 12 | two `vpmovqb`, an unpack: 3 | seven `uzp1` |

LLVM does not know a mask lane is 0 or all ones, so its narrowing masks
first and packs unsigned; a signed pack alone is exact for masks.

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
- **Typing:** `Simd`, `Mask` std-only known types; `Lane`, `IntLane`,
  `FloatLane` and `SignedLane` join [Sealed Traits](../../spec/lang/09-traits.md#sealed-traits);
  `N` checked against the seven counts once it is known.
- **Patterns, derives, closures:** none; `Simd` and `Mask` are `Copy`,
  `Eq` (every lane equal; a NaN lane is unequal) and `Debug` (as a list).
  `Hash` and serialization are deferred until a use needs them.
- **Ownership and the inliner:** a value type, no counts. An intrinsic
  lowers directly to its `VecOp`, never a call. Small hd bodies over the
  intrinsics (`load_or`, `shuffle_dyn`, `MaskLanes::next`) are inline
  candidates. Large fallback bodies follow the inliner's usual limits: a
  scalarized `Simd[u64, 64]` division is 64 scalar divisions, and a split
  `swizzle_dyn` there is 1,024 piece swizzles, too much to copy into every
  caller.
- **Soundness:** no undefined behavior; every intrinsic has a reference
  body, tested against its lowering and against an independent scalar
  oracle written apart from it.
- **Diagnostics:** `simd-lane-count` and `simd-bitcast-size`, both new and
  both reported at the type or at the instantiation; a package implementing
  a lane trait is `sealed-trait-implementation`, reused.
- **Spec:** a new stdlib-tier chapter for `std.simd`, four language-tier
  rules (the known types, the lane count, the memory layout and the sealed
  lane traits), and the two `UniqList` methods in
  [collections.md](../../spec/std/collections.md); conformance in three
  modes.
- **Determinism:** no relaxed SIMD. Every operation gives the same value on
  every target. Arithmetic NaN payloads are open, as for scalar floats;
  operations that move bits keep them ([Floats](#floats-stage-two)).
- **Worst case:** legalization linear in operations times pieces, `P * P`
  for `swizzle_dyn` (at most 32 pieces, `Simd[u64, 64]` on a 128-bit
  target: 1,024 piece swizzles); a body with no `Vector` op costs a flag test.
- **Rollback:** each stage deletes nothing until stage 6; stage 6 is one
  commit per scan, revertible alone.

**Stages, each about one to two hours, each with its test.** Integer lanes
in stages 1 to 7; floats in stage 8. Order (owner, 2026-12-01, features
before perf): 1 to 5, then 8, then the Mandelbrot acceptance port (#875),
then 6 and 7. Built: stages 1 to 5 and 8, and the Mandelbrot port. Stage 6 is concluded: `utf8_valid_len` moved to hd, and four scans stay Rust helpers until compile-time evaluation (#875, 2026-12-01). Stage 7 (the packed-pair regex prefilter) is built (lane 392).

1. `Simd`, `Mask`, the sealed lane traits as known types; the lane count;
   the memory layout and `BackendRepr::Vector`. Test: `hd check` of
   [simd/](simd/) against real std; layout sizes and alignments in a struct,
   a list, a capture and an `async` frame.
2. TIR `Vector` tag, `VecOp`, verifier, wire, printer. Test: TIR fixtures
   for each op group.
3. `std.simd` reference bodies; property tests of every op on random
   lanes. Test: results equal the reference with SIMD lowering off, and
   the reference equals an independent scalar oracle; `store` and
   `store_select` into a `UniqList` at every offset and tail. Named cases:
   `Simd[i32, 2]` division with a zero only in a dead lane, which must not
   panic; `Simd[u8, 1]` `shuffle_dyn` and `interleave`; `Simd[u8, 64]`
   `shuffle_dyn` over all 256 index values; every operation on
   `Simd[u64, 64]`; `bitcast` round trips at every size pair; `store`,
   `store_select` and `load_or` at `at = usize::MAX`; a mask with only lane
   63 set through `to_bitmask`, `first_set`, `count` and `set_lanes`;
   `dot_pairs` with every lane -32768.
4. `simd_legalize` with the Wasm table and its fix-ups, and the splitting
   expansion; Wasm lowering of each `VecOp`. Test: WAT fixtures for the
   probe tables' Wasm columns, each `N` from 1 to 64; every shuffle in an
   unoptimized build too; web gzip gate.
5. Use cases in std: hex, base64, adler32 (`lib/std/encoding`,
   `lib/std/hash.hd`). Test: existing vectors; bench gate against the hd
   scalar code each replaces, on inputs under 16 bytes and on the 1 MiB
   corpus: not slower on the short ones, faster on the long.
6. The #428 scans in hd; delete `scan.rs` and its helper, emit and wire
   cases. Test: hd end-to-end benches against today's helper, on short
   strings (mostly under 16 bytes) and the corpus, with early, late and
   absent matches: speed equal or better, and the bench byte gate; one scan
   per commit, `bytes_index_set` and `utf8_valid_len` first;
   `utf8_valid_len` with an error at every block boundary.
7. Regex prefilter on `set_lanes`. Test: `regex` suite and its bench.
8. Float lanes: `FloatLane`'s impls open, with the float rows of the
   legalize table. Test: property tests against the scalar float methods,
   NaN, `-0.0`, subnormal and overflow lanes included; `reduce_min` and
   `reduce_max` over mixed `-0.0` and `0.0` lanes.

## Questions For The Owner

**1. The lane count.** `Simd[T, N]` costs three language rules: `Simd` and
`Mask` are std-only compiler-known value types; the lane traits are sealed;
and `N` is a power of two from 1 to 64, as Rust's `SupportedLaneCount`.
Stage 1 cannot write that bound, so `simd-lane-count` is reported once `N`
is known: at the type, or at the generic code's instantiation. Ten closed
types (`I8x16` to `F64x2`) cost no rule but repeat 44 methods ten times and
stop at 128 bits. **Recommendation:** `Simd[T, N]`.

```text
fn sum[N < const usize](v: Simd[u32, N]) -> u32: v.reduce_sum()   # generic over width
let bad: Simd[i32, 24] = Simd::splat(0)                          # error: simd-lane-count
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
stage 2. Adler-32 is 2.0x faster with `cast` only and 3.7x with
`dot_pairs`. **Recommendation:** (a).

```text
let (low, high) = v.widen()                 # impl Simd[u8, 16]
weighted = weighted + low.dot_pairs(w_hi) + high.dot_pairs(w_lo)
```

**4. Overflow in lanes.** (a) Wrap, as Rust's `std::simd`. (b) Panic in a
debug build, as hd scalars and Zig do; Zig's probe adds `i8x16.lt_u`,
`v128.any_true` and a branch to each add. Byte tricks rely on wrapping, as
base64's `+ offsets` does. **Recommendation:** (a), with `saturating_*`
beside it.

```text
ascii := index + lookup16(offsets, range)     # 62 + 237 wraps to 43, '+'
```

**5. Shuffle indices.** (a) Dynamic forms only, now: `swizzle_dyn`,
`shuffle_dyn`, and `lookup16` for a 16-byte table. Each always lowers to
the dynamic instruction, so its cost does not depend on whether the
optimizer proves the indices constant. A constant-index form comes later
under its own name, when const value parameters let indices be checked at
compile time (Rust's `simd_swizzle!` beside `swizzle_dyn`). (b) One
`swizzle` that folds constant indices into a fixed shuffle, as the first
draft had: the name would change meaning when (b)'s checked form arrives,
and a missed fold is a silent slowdown. **Recommendation:** (a).

```text
w := lookup16(bytes, Bytes16::from_list([2, 1, 0, 0, 5, 4, 3, 3, 8, 7, 6, 6, 11, 10, 9, 9]))
```

**6. Native CPU features.** (a) One baseline per build, chosen by the
application. (b) Function multiversioning with runtime detection: Rust's
`#[target_feature]` plus `is_x86_feature_detected!`, or Highway's dynamic
dispatch. **Recommendation:** (a); (b) once a native backend exists and a
measured kernel needs it.

```sh
hd build --target x86_64-v3    # hypothetical: AVX2 baseline; the default is x86_64-v2
```

**7. `bitcast` between sizes.** (a) Defined: bytes past the shorter are
zero. (b) An error, `simd-bitcast-size`, reported once both sizes are
known, at instantiation in generic code. (a) hides a wrong lane count as
zeros; no stress case wanted it. **Recommendation:** (b).

```text
idx := w.bitcast::[u8, 16]()    # u32 x 4 to u8 x 16: same 16 bytes
bad := w.bitcast::[u8, 8]()     # error: simd-bitcast-size, 16 bytes to 8
```

**8. Std's scans.** (a) Move `bytes_index`, `bytes_index_set`,
`bytes_index_pair`, `bytes_mismatch` and `utf8_valid_len` into std hd code
on `Simd`, deleting `scan.rs`. The two hardest are ported and checked in
the examples. Each moves only when hd end-to-end benchmarks pass against
today's helper: short strings (most under 16 bytes) and the 1 MiB corpus,
with early, late and absent matches. (b) Keep the compiler helpers beside
`Simd`. **Recommendation:** (a); a scan that misses the gate stays a helper
and names its gap.

```text
# (a) deletes the `@intrinsic` line of lib/std/rt/bytes.hd; this body replaces the byte loop.
pub fn bytes_index_set(text: string, from: usize, w0: u64, w1: u64, w2: u64, w3: u64) -> usize:
    index_in_set(text, from, w0, w1, w2, w3)
```

**9. The x86 native baseline (new).** SSE2 has no byte shuffle: `lookup16`
is a 212-instruction lane loop there, so hex, base64, UTF-8 and byte sets
would run slower than scalar. (a) Default to x86-64-v2 (SSSE3 to SSE4.2,
`popcnt`); `lookup16` is `paddusb` and `pshufb`. RHEL 9 already requires
v2. (b) Default to SSE2, and each `lookup16` kernel carries a gate that
picks a scalar body there. (c) Default to v3 (AVX2). **Recommendation:**
(a): one baseline and no per-kernel gates; v3 stays one flag away.

```sh
hd build --target x86_64       # x86-64-v2: pshufb, pcmpgtq, blendvps
```

**10. Float min and max (new; stage two).** Scalar `min` and `max` are
symmetric: if exactly one input is NaN, the result is the other
(`std-num.float-minmax.nan`), and two NaNs give NaN. Equal inputs may give
either, `-0.0` and `0.0` included (`std-num.float-minmax.equal`); today's
body returns `other`. (a) `simd_min` follows the scalar rule lane by lane
and fixes the zeros: `-0.0` is below `0.0` in either order, and `simd_max`
gives `0.0`. That is IEEE 754-2019 `minimumNumber`: 5 instructions on Wasm
and NEON, 6 on x86-64-v2 to v4 (probe). `std-num.float-minmax.equal`
narrows to the same order, so `simd_min` and `min` agree on every input;
the scalar body becomes `f32.min` behind two NaN tests, one instruction
more than today's four on Wasm. (b) As (a), with the zeros left open as in
the scalar rule: x86 saves `cmpeqps`, `andps` and `orps`, and the sign of
a zero result then differs by target. (c) IEEE 754-2019 `minimum`: NaN
wins; one instruction on Wasm (`f32x4.min`) and NEON (`fmin`), but
`simd_min` and scalar `min` would disagree on NaN. **Recommendation:**
(a): one name, one behaviour, on every target.

```text
low := readings.simd_min(limit)   # lane i: readings.lane(i).min(limit.lane(i)); min(-0.0, 0.0) is -0.0
```

**11. Collection additions (new).** The examples build their output in a
`UniqList` and hand it on as a `List` or a string. (a) Add
`UniqList::filled` and a consuming `into_list`, and give a `UniqList` room
the list buffer's 16-byte prefix, so `into_list` copies nothing: 16 bytes
more per `UniqList` buffer. (b) The two methods, with `into_list` copying
as `to_list` does: no layout change, one copy per kernel output.
**Recommendation:** (a); hex and base64 then write their output once.

```text
let mut out = UniqList::[u8]::filled(size * 2, 0)
string::from_utf8(out.into_list())    # no byte copied
```
