# Fixed-size arrays

Proposal, 2026-12-15 · standard library and aggregate layout · awaiting approval ([#3057](https://github.com/HerringtonDarkholme/hd-lang/issues/3057))

## Proposal

Store a known number of elements directly in their enclosing value.
Give any library the same storage primitive. The optimizer sees a product
of equal fields and needs no knowledge of the name `Array`.

This is the proposed literal form of [#3053](https://github.com/HerringtonDarkholme/hd-lang/issues/3053)
for a contiguous vector. The shape and stride travel with the header.

```hd
struct RankOne:
    data: List[f64]
    dims: Array[usize, 1]
    steps: Array[i64, 1]
    start: usize

fn plus_one(source: &RankOne) -> RankOne:
    RankOne {
        data: [for value in &source.data => *value + 1.0],
        dims: source.dims,
        steps: [1i64],
        start: 0,
    }
```

The [signature package](array/src/array.hd) and [examples](array/src/examples.hd)
use today's language. Its empty stub explicitly forbids copying, so it can
check borrowing without promising that an empty value models the layout.
The checked version uses `from_fn` for both fields. Exact literals and
conditional copying need implementation.
From `docs/future-work/array`, run `hd check` and `hd fmt --check`.

## Questions for the owner

1. How should libraries request fixed storage? Approve a general repeated product with checked projections.
2. How should a literal build it? Use the expected fixed type and require exactly N explicit elements.
3. When can an array be copied implicitly? Follow the element's Copy bound, even at length zero.

## Where the size matters

| Task | Today | With a fixed extent |
| --- | --- | --- |
| Return a vector header | Allocate fresh shape and stride lists or hand-write scalar fields | Keep both words inline and share rank-generic code |
| Accept a batch of four owned jobs | Every consumer checks a list length | Check once at the boundary. On failure return the original list |
| Read a subrange | A list span needs a list owner | Borrow the selected array region with its owner's lifetime |

Rank selected at runtime still needs dynamic storage. The proposal changes
no existing literal, List API, conversion or copy rule for existing types.

## Construction and access

| Public type | Responsibility |
| --- | --- |
| `Array[T, N]` | Own N initialized elements. Length belongs to the type |
| `ArrayView[T, 'a]` | Borrow a contiguous range, erasing N |
| `ArrayIter[T, 'a]` | Yield ordered shared references with an exact remaining length |

The one compiler addition is a repeated product in the type and layout
layer. Store one such product as the private field of Array. Its type
descriptor holds one element type and one extent. It supplies the extent,
indexed initialization, checked shared and exclusive projections, and
consuming traversal. Those operations need owner approval. A fixed vector
or a cryptographic block can use them without importing Array. Keep safe
construction in std and expose no uninitialized element.

Allow a transparent single-field wrapper to opt into exact literals by
providing a constructor from the complete product. The expected type fixes T and N. Check arity before evaluating
elements. Evaluate once, left to right, directly into the destination.
A spread of unknown length needs explicit conversion. Unconstrained
literals still produce List. As in [Rust’s from_fn](https://doc.rust-lang.org/std/array/fn.from_fn.html),
`from_fn` calls the initializer once per index in ascending order. Preserve the initialized prefix for cleanup if construction exits
early. At N = 0 call no initializer and form no element address.

`from_list` checks length before moving anything. On success consume the
iterator into successive slots. `into_list` reserves once and moves in
order. Neither path requires Clone. A view carries a loan, offset and
length. Slicing validates endpoints before addition. Indexed assignment
requires an exclusive loan and drops the replaced element once.
`get` returns None on a miss. Indexing uses the existing bounds panic.
A proven in-range constant index lowers to a field offset.

Use the usual element bounds for Eq, Hash, Debug, Clone and JSON.
Compare in order with early exit, hash length then elements, print a
bracketed sequence and encode a JSON array. Decode exactly N entries,
reject missing or extra entries, and release every constructed element on
error. A containing struct derives through these ordinary implementations.

## Cost

Under the Design Cost Order the highest-cost change is an exact-length
typing rule for an existing literal. The repeated product also needs a
compiler-known layout and initialization operation. No new syntax is
needed. Lower to ordinary aggregates, checked offsets and loops before
optimization. No optimizer pass names Array or the repeated product.

Let S be the aligned element stride. These are implementation targets.

| Component | Work or space |
| --- | --- |
| Source | Add one storage form, construction and projection lowering, and a std module. Remove no APIs |
| Checking | One interned descriptor per distinct type and extent. O(1) layout arithmetic per new closed type after element layout, O(k) to check k written elements |
| Storage | Checked N × S bytes with element alignment. No length word, backing allocation or container reference count |
| Access | One unsigned bounds comparison and scaled offset. O(1) views. The normal optimizer can remove proven checks |
| Transfer | Up to N × S bytes per materialized copy or move. Clone and drop also pay the sum of element costs. Borrow large arrays |
| Wasm | Keep construction and destruction as counted loops for large N. Code size then depends on the element operation, independent of N |
| Web compiler | Measure compressed before and after against the 2 MB cap. No compiler change is included in this proposal |

## A. Stress test

[ndarray's header](https://github.com/rust-ndarray/ndarray/blob/53df84ade302c5d4d49b91aa6e4a18d252d26cc2/src/lib.rs#L1325)
stores dimensions and strides side by side. Its
[dimension abstraction](https://github.com/rust-ndarray/ndarray/blob/53df84ade302c5d4d49b91aa6e4a18d252d26cc2/src/dimension/dimension_trait.rs#L64)
also allows dynamic rank. A transpose of a 3 × 2 row-major matrix can
reuse the data by swapping the two pairs of header fields.

```hd
let dims: Array[usize, 2] = [3, 2]
let steps: Array[i64, 2] = [2, 1]
let transposed_dims: Array[usize, 2] = [dims[1], dims[0]]
let transposed_steps: Array[i64, 2] = [steps[1], steps[0]]
```

The original coordinate (2, 1) and the transposed coordinate (1, 2)
both map to offset 5. A reversed axis needs a signed stride and a shifted
origin. Rank zero has one scalar, while an axis of length zero has no
elements. The caller still checks shape multiplication for overflow.

For rank one, compare the header above with the scalar `Vec1` in #3053.
The ceiling for dimensions and strides together is **zero extra allocations,
zero retains and zero releases**. Count the numeric data separately.
This ceiling follows from the two primitive fields. Timing remains unmeasured. The old experiment
predates unique lists.

A batch of jobs owning lists exposes a different cost. Moving the batch
invalidates the source. If construction fails at slot 2, clean up slots 0
and 1 only. A borrowed batch view blocks moves for the duration of the loan.

## B. Prior art

These examples illustrate the linked language references.

### Rust

```rust
fn fixed_shape() {
    let dims: [usize; 2] = [3, 4];
    let strides: [isize; 2] = [4, 1];
    let mut independent = dims;
    independent[0] = 5;
    let view: &[usize] = &dims;
    assert_eq!((view[0], independent[0], strides[1]), (3, 5, 1));
}
```

[Rust arrays](https://doc.rust-lang.org/reference/types/array.html) supply
the [contiguous layout](https://doc.rust-lang.org/reference/type-layout.html#array-layout)
and [conditional Copy](https://doc.rust-lang.org/std/primitive.array.html) model.

### Swift

```swift
func fixedShape() {
    var dims: InlineArray<2, Int> = [3, 4]
    let strides: InlineArray<2, Int> = [4, 1]
    dims[0] = 5
    precondition(dims.count == 2)
    precondition(dims[0] * strides[0] == 20)
}
```

[SE-0453](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0453-vector.md)
shows how indexed initialization can support noncopyable elements and clean
up a partial result. Use its exact-length literal check.

### Zig

```zig
const std = @import("std");
test "fixed shape and borrowed view" {
    var dims = [_]usize{ 3, 4 };
    const strides = [_]isize{ 4, 1 };
    dims[0] = 5;
    const view: []const usize = &dims;
    try std.testing.expectEqual(@as(usize, 2), view.len);
    try std.testing.expectEqual(@as(usize, 5), view[0]);
    try std.testing.expectEqual(@as(isize, 1), strides[1]);
}
```

[Zig arrays](https://ziglang.org/documentation/master/#Arrays) keep their
extent while [slices](https://ziglang.org/documentation/master/#Slices)
erase it. Keep that separation. Exposing uninitialized storage would let
a caller read an owned element before its lifetime begins.

### Go

```go
func fixedShape() {
    a := [2]int{3, 4}
    b := a
    b[0] = 5
    view := a[:]
    view[1] = 6
    if a[0] != 3 || b[0] != 5 || a[1] != 6 {
        panic("array copy or slice alias changed")
    }
}
```

[Go array values](https://go.dev/ref/spec#Array_types) contain their elements.
[Go slices](https://go.dev/ref/spec#Slice_types) alias storage. hd's loans
prevent a mutable alias from invalidating an outstanding shared view.

## C. Alternatives

- **N generated fields** make the compiler allocate metadata proportional to the declared extent even for one dynamic read.
- **A counted buffer** requires allocation and lifetime bookkeeping even for two scalar words.
- **Default-only arrays** exclude owned elements with no default and initialize slots twice.

## D. Today in hd

[Const parameters](../../spec/lang/04-type-system.md#r-types.generic.const.parameter)
can identify distinct types. N cannot be read as a runtime variable.
Obtain the length from the storage descriptor instead.
[Literal builders](../../spec/lang/05-expressions.md#r-expr.list.builder)
must construct Self before their first push. Even a single owned job
with no Default makes that invalid for a fully initialized array.
[Span](../../lib/std/collections/span.hd) stores a reference to a List.
An array therefore needs a view independent of List ownership.

## E. Implementation details

Each step is a separate first-hour checkpoint after approval.

1. Intern a repeated product keyed by element and extent. Check size overflow before layout. Test zero, huge and nested extents without expanding N fields.
2. Type exact literals at use sites. Reuse the grammar and formatter. Diagnose length mismatches with expected and actual counts. Check that untyped literals and existing builders keep their meaning.
3. Lower initialization and projection before ordinary ownership analysis. Test early exit, captured loans, replacement and drop on both engines. Preserve ordinary struct patterns and module visibility.
4. Implement the borrowed API and conversions. Test empty and end slices, constant and dynamic indices, and failure returning the original jobs.
5. Add trait implementations and derive, JSON and conformance cases. Measure header counts, large-copy code size and compressed compiler size before enabling the feature. Keep the proposal isolated until the measurements pass.
