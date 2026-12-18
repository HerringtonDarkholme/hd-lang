# Fixed-size arrays

Proposal, 2026-12-17 · standard library and aggregate layout · awaiting approval ([#3057](https://github.com/HerringtonDarkholme/hd-lang/issues/3057))

## Proposal

Write the elements once. The expected type decides whether the literal
builds a list or stores a fixed number of elements inline. Write just
`Array` on a local to infer both the element type and the count.

```hd
# hypothetical syntax
values := [1, 2, 3]                  # List[usize]
let a: Array = [1, 2, 3]             # Array[i32, 3]
let bins: Array[usize, 8] = Array::filled(0)  # eight zeros

struct Pixel:
    rgb: Array[u8, 3]

fn pixel(rgb: Array[u8, 3]) -> Pixel:
    Pixel { rgb: rgb }

red := Pixel { rgb: [255, 0, 0] }
green := pixel([0, 255, 0])

fn blue_channels() -> Array[u8, 3]:
    [0, 0, 255]

fn identity() -> Array[Array[f64, 3], 3]:
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]

bad := pixel([255, 0])  # array-length-mismatch: expected 3 elements, found 2
```

The parameter gives each channel its `u8` type. The matrix result gives
each row its own expected type. A short row gets the diagnostic on that
row. A missing row gets it on the outer literal.

## Questions for the owner

1. How should libraries request fixed storage? Approve a general repeated product with checked projections.
2. How should callers supply the size? Infer it from literal arity or the expected result of a static call.
3. Which integer default should bare `Array` use? The requested `i32` differs from hd’s [usual `usize` default](../../spec/lang/04-type-system.md#r-types.literal.local.default) for unsigned literals.
4. When can an array be copied implicitly? Follow the element's Copy bound, even at length zero.

## Where the size matters

In [#3053](https://github.com/HerringtonDarkholme/hd-lang/issues/3053)
each rank-one header allocates two lists to hold two numbers. The field
types below carry the extent. A caller can supply a literal or compute
each element by index.

```hd
struct RankOne:
    data: List[f64]
    dims: Array[usize, 1]
    steps: Array[i64, 1]
    start: usize

fn rank_one(data: List[f64]) -> RankOne:
    count := data.len()
    RankOne { data: data, dims: Array::from_fn(fn(i): count), steps: Array::filled(1), start: 0 }

fn accept_batch(jobs: List[Job]) -> Result[Array[Job, 4], List[Job]]:
    Array::from_list(jobs)
```

The batch conversion checks the list length once. Failure returns every
job. Success guarantees four. Existing list literals and builders keep
their behavior.

The [signatures](array/src/array.hd) and [examples](array/src/examples.hd)
check with `hd check` and `hd fmt --check` in `docs/future-work/array`.
All three static calls type-check today. The empty stub forbids copying.
Examples marked `# hypothetical syntax` need literal support.

## Construction and access

| Public type | Responsibility |
| --- | --- |
| `Array[T, N]` | Own N initialized elements. Length belongs to the type |
| `ArrayView[T, 'a]` | Borrow a contiguous range, erasing N |
| `ArrayIter[T, 'a]` | Yield ordered shared references with an exact remaining length |

Give Array one private repeated product field. Its descriptor holds an
element type and extent. Libraries can reuse the same indexed initialization,
checked shared and exclusive projections, and consuming traversal for any
fixed vector. These operations need approval. Only fully initialized values
leave the constructor.

**Literal construction.** A single-field wrapper opts in by accepting a
complete repeated product. With a bare wrapper annotation on a local,
count the elements for N and join their types for T. The proposed bare
annotation defaults otherwise unconstrained integer elements to `i32`.
A specified element type always wins.
An empty literal needs an element type, so write `let empty: Array[u8, 0] = []`.
A fixed expected type supplies both parameters. Check arity before
evaluation, then initialize in order, once per element. A spread with
unknown length needs explicit conversion.

**One extension to static call inference.** Match the declared result of
a generic associated function against the expected type, including nested
arguments. Use the same type and const variables as for the call inputs.
In `accept_batch`, matching the success type inside `Result` fixes N to 4.
For `dims`, the field fixes T to `usize` and N to 1 before the closure is checked.
Document this existing checker behavior by extending [const inference](../../spec/lang/04-type-system.md#r-types.generic.const.infer-argument-type)
and its [unsolved case](../../spec/lang/04-type-system.md#r-types.generic.const.infer-unsolved)
to consider both sources. Conflicting constraints are errors.
A runtime value never determines N. With no expected extent,
`bins := Array::filled(0)` still reports `cannot-infer-type`.

**Repeated values.** `filled` evaluates its argument once even at N = 0
and requires Copy. Use `from_fn` for independent owned values. It calls
the initializer once per index in ascending order and skips it at zero.
On early exit release just the initialized prefix.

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

Exact literals and static inference reuse the grammar. Choosing a different
integer default for bare fixed literals adds a semantic exception. Lower repeated storage to ordinary aggregates, checked
offsets and loops. The optimizer needs no knowledge of Array.

Let S be the aligned element stride. These are implementation targets.

| Component | Work or space |
| --- | --- |
| Source | Add one storage form, construction and projection lowering, and a std module. Remove no APIs |
| Checking | One interned descriptor per distinct type and extent. O(1) layout arithmetic per new closed type after element layout, O(k) to check k written elements. Match each expected result once in the existing call inference pass, linear in the matched type structure |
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
# hypothetical syntax
let dims: Array[usize, 2] = [3, 2]
let steps: Array[i64, 2] = [2, 1]
let transposed_dims: Array[usize, 2] = [dims[1], dims[0]]
let transposed_steps: Array[i64, 2] = [steps[1], steps[0]]
```

The original coordinate (2, 1) and the transposed coordinate (1, 2)
both map to offset 5. A reversed axis needs a signed stride and a shifted
origin. Rank zero has one scalar, while an axis of length zero has no
elements. The caller still checks shape multiplication for overflow.

For rank one, compare [plus_one](array/src/examples.hd) with the scalar `Vec1` in #3053.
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
    let strides: [isize; 2] = std::array::from_fn(|i| if i == 0 { 4 } else { 1 });
    let bins = [0usize; 8];
    assert_eq!(bins.len(), 8);
    let mut independent = dims;
    independent[0] = 5;
    let view: &[usize] = &dims;
    assert_eq!((view[0], independent[0], strides[1]), (3, 5, 1));
}
```

[Rust arrays](https://doc.rust-lang.org/reference/types/array.html) supply
the [contiguous layout](https://doc.rust-lang.org/reference/type-layout.html#array-layout)
and [conditional Copy](https://doc.rust-lang.org/std/primitive.array.html) model.
[`from_fn`](https://doc.rust-lang.org/std/array/fn.from_fn.html) takes its
length from the result here. hd uses `filled` for the common Copy case of
[Rust repetition](https://doc.rust-lang.org/reference/expressions/array-expr.html#array-expressions)
and keeps the existing literal grammar.

### Swift

```swift
func fixedShape() {
    var dims: InlineArray = [3, 4]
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
2. Infer exact literals and pin the existing static call inference with tests. Test nested results and missing or contradictory extents. Reuse the grammar and formatter. Diagnose length mismatches with expected and actual counts. Check that untyped literals and existing builders keep their meaning.
3. Lower initialization and projection before ordinary ownership analysis. Test early exit, captured loans, replacement and drop on both engines. Preserve ordinary struct patterns and module visibility.
4. Implement the borrowed API and conversions. Test empty and end slices, constant and dynamic indices, and failure returning the original jobs.
5. Add trait implementations and derive, JSON and conformance cases. Measure header counts, large-copy code size and compressed compiler size before enabling the feature. Keep the proposal isolated until the measurements pass.
