# SIMD

Status: standard library specification draft.

This chapter defines `std.simd`: `Simd[T, N]`, `N` lanes of `T` operated
on together, and `Mask[T, N]`, one `bool` per lane, with the traits that
name their lane types. The types themselves, their lane count and their
memory form are language rules ([SIMD Types](../lang/04-type-system.md#simd-types)).
The operations are specified here as each one lands
([SIMD.md](../../docs/future-work/SIMD.md), "Stages").

## Vector Types

`std.simd` declares the two vector types and the four lane traits:

```text
use std.simd.{IntLane, Simd}

fn total[T < IntLane, N < const usize](v: Simd[T, N]) -> T:
    v.reduce_sum()
```

1. r[std-simd.items] `std.simd` declares the types `Simd` and `Mask`, and the traits `Lane`, `IntLane`, `FloatLane` and `SignedLane`.
2. r[std-simd.types] `Simd[T < Lane, N < const usize]` and `Mask[T < Lane, N < const usize]` are the vector types of [`types.simd.known`](../lang/04-type-system.md#r-types.simd.known).
3. r[std-simd.lanes.sealed] The four lane traits are sealed, and only `std.simd` implements them ([`trait.sealed.lane`](../lang/09-traits.md#r-trait.sealed.lane)). Error: `sealed-trait-implementation`.

### Lane Traits

| Rule | Trait | Implemented for | Bounds |
| --- | --- | --- | --- |
| r[std-simd.lane] Lane | `Lane < Num` | the integer types except `usize`, `f32` and `f64` | every vector's lane type |
| r[std-simd.int-lane] IntLane | `IntLane < Lane` | `i8` to `i64` and `u8` to `u64` | bit operations, shifts and saturating arithmetic |
| r[std-simd.float-lane] FloatLane | `FloatLane < Lane` | `f32` and `f64` | the float operations |
| r[std-simd.signed-lane] SignedLane | `SignedLane < Lane` | `i8` to `i64`, `f32` and `f64` | unary `-`, as [`expr.arith.unary-minus`](../lang/05-expressions.md#r-expr.arith.unary-minus) |

See also: [SIMD Types](../lang/04-type-system.md#simd-types),
[Sealed Traits](../lang/09-traits.md#sealed-traits).
