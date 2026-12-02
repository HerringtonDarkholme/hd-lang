# Object Header Redesign: Stress Test

Status: design review, 2026-12-01; changes no decision, design record,
spec text, or compiler code. Under test: the type-record header proposed
in chat on 2026-12-01 (no design record yet), against the header of
[crates/hd_wasm/DESIGN.md §23.4](../../crates/hd_wasm/DESIGN.md#234-counted-objects),
the page table and allocator (§23.5, §23.6), the cycle collector (§23.28),
suspension frames (§23.21), checked builds (§23.24), and pointer loans in
[docs/compiler/ownership.md](../compiler/ownership.md#pointer-loans-model-a).
The owner's constraint, from #1536 and chat: no numbered field may carry
a cap ("we dont even need to count, large suspending function instances
will break").

## Contents

- [Surface Being Tested](#surface-being-tested)
- [Method](#method)
- [Summary](#summary)
- [Cases](#cases)
- [Comparison With Other Runtimes](#comparison-with-other-runtimes)
- [Problems, Ranked](#problems-ranked)
- [Parse Log](#parse-log)

## Surface Being Tested

Every counted object keeps an 8-byte header at its slot's start and its
payload at slot + 8. The variants differ only in the second word and in
where the displaced state goes.

| Variant | Second word | Displaced state |
| --- | --- | --- |
| V0, today | glue slot + 1 : 16, shared loans : 5, exclusive : 1, color : 2, frame : 1, class : 5, BUFFERED, CYCLIC | none |
| V1, the proposal | type-record index : 27 (record address >> 5), CYCLIC, BUFFERED, EXCL, SHARED, INFLATED | glue, scan shape, class, frame facts to a static type record; colors to a side bitmap; a second shared loan inflates to the side table |
| V2, wide glue | glue slot + 1 : 24, color : 2, frame : 1, EXCL, SHARED : 2, BUFFERED, CYCLIC | class to the glue or the page table; a third shared loan spills, as the 32nd does today |
| V3, escape | V0's word, but glue value `0xFFFF` means "the full slot is in a trailer word" | the glue slot of objects past the 16-bit range, to a 4-byte trailer |

Assumptions the cases use:

- Counts stay 32-bit and non-atomic: no counted object is reachable from
  two threads (`lib/std/rt/crossing.hd`, `module.marker.send.counts`).
- V1's records are per layout, 32-byte aligned, in static data or a REPL
  extension's static segment. Their contents are a kind, a glue slot or
  scan shape, the fixed class, frame facts, and a checked-mode name.
- V1's scan shape lists the reference leaves at fixed offsets, so the
  drain releases them without a glue call.
- V2's 24-bit field is bounded by the engines: V8 caps a table at
  10,000,000 entries (`kV8MaxWasmTableSize`, src/wasm/wasm-limits.h) and a
  module at 1,000,000 defined functions; wasmparser has the same numbers
  (`MAX_WASM_FUNCTIONS`, `MAX_WASM_TABLE_ENTRIES`, crates/wasmparser/src/limits.rs).
  Both are below 2^24 = 16,777,216.

## Method

- **Case selection.** Fourteen workloads, each the shape of a well-known
  library or program, cover every header field and every path that reads
  one: allocation, retain, release, final release, free, loans, the
  collector, frames, checked builds, the REPL, threads and static data.
  The library shapes are approximations, not ports.
- **What is judged.** For each case and variant: the header reads and
  writes on its hot paths, the bytes per object, and whether any input
  size makes it fail.
- **Verdicts.** *Works*: no regression against V0 and no cap reached.
  *Friction*: works, with an extra load on a hot path or extra bytes.
  *Breaks*: a link-time assert, a panic, or a cap some program reaches.
- **Counting.** A "load" is a Wasm memory load on the named path, counted
  by reading `lib/std/rt/alloc.hd`, `lib/std/rt/cycle.hd` and
  `crates/hd_wasm/src/rt.rs` (`release_ref`, `release_drain`,
  `free_loaded_object`, `new_object`).
- **Limits.** No case was run: the local `hd` build failed on 2026-12-01
  ("resolver must supply the structure record",
  `crates/hd_structure/src/lib.rs:985`). Every cost is read from code, not
  measured. Parsing checks syntax only; no block was type-checked.
- **Prior art.** A source-cited survey of 20 runtimes' headers, read on
  2026-12-01, backs [Comparison With Other Runtimes](#comparison-with-other-runtimes).

## Summary

| # | Case | Library shape | V0 | V1 | V2 | V3 | Element at fault |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | small fixed nodes | binary-trees (Benchmarks Game) | works | friction | works | works | V1: record load per free |
| 2 | mutable boxed enum tree | serde_json `Value` | works | friction | works | works | V1: no scan shape, record load |
| 3 | thousands of generated types | prost messages | breaks | works | works | works | V0: 16-bit glue |
| 4 | many suspending instances | tonic or axum services | breaks | works | works | friction | V0: 16-bit glue; V3: trailer bytes |
| 5 | long REPL session | IPython, evcxr | breaks | works | friction | works | V0: inherited table; V2: wasmtime growth |
| 6 | closure-heavy iterator chains | itertools | works | works | works | works | none |
| 7 | nested loans on one object | `RefCell` borrows | works | friction | works | works | V1: inflation at two |
| 8 | a cycle of objects | `Rc<RefCell>` ring, petgraph | works | friction | works | works | V1: bitmap allocated mid-collection |
| 9 | byte buffers | bytes, ripgrep | works | works | works | works | none |
| 10 | scoped threads | rayon, `std::thread::scope` | works | works | works | works | none |
| 11 | checked leak report | ASan, Valgrind | works | works | works | works | none (V1 better) |
| 12 | trait-object plugins | `Box<dyn Trait>` | works | works | works | works | none |
| 13 | static objects and cells | `&'static str`, `static` | works | works | works | works | none |
| 14 | a later memory64 or native target | LLVM backend | works | works | works | works | none |

V0 breaks on three cases, all through the 16-bit glue field. Every
variant fixes those three. V1 fixes them at a price the proposal did not
state: one dependent load on every final release, and three changes
(loan inflation, a side mark bitmap, scan shapes) that cost more than
they return. Its claimed hot-path gain does not exist for most programs,
because an acyclic program's release already reads one word. V2 fixes the
cap with the smallest change, if the owner accepts an engine limit as no
cap. V3 is the most local change. The evidence favors V2, or V2 with V3's
escape for engines with no table limit (labeled as such; the owner
decides).

## Cases

### Case 1: Small Fixed Nodes

The shape of binary-trees from the Benchmarks Game: millions of
16-byte-payload nodes, built and freed in waves.

```rust
struct Node { left: Option<Box<Node>>, right: Option<Box<Node>> }
```

```text
struct Node:
    left: (*Node)?
    right: (*Node)?

fn make(depth: i32) -> *Node:
    if depth == 0:
        return box(Node { left: .None, right: .None })
    box(Node { left: .Some(make(depth - 1)), right: .Some(make(depth - 1)) })

fn check(node: (*Node)?) -> i32:
    match node:
        .Some(n) => 1 + check(n.left) + check(n.right)
        .None => 0
```

**Paths.** A node is allocated once, retained rarely, and freed once. The
free is the hot path: `release_drain` loads the descriptor, decodes the
glue, calls it (directly, as one of up to eight `drain_glues`), and frees
by the class in the same word.

| Variant | Final release and free |
| --- | --- |
| V0 | 1 load (descriptor), glue call, class from the loaded word |
| V1 | 1 load (header), 1 dependent load (record), shape loop or glue call, class from the record |
| V2 | 1 load, glue call, class from the glue's constant or 1 page-table load |
| V3 | as V0 |

**What breaks.** Nothing fails. V1 adds one dependent load per node freed.
A scan shape removes the glue call, which may pay for it; nothing has
measured either. **Verdict:** V0, V2, V3 work; V1 friction.

### Case 2: A Mutable Boxed Enum Tree

The shape of serde_json's `Value`: a recursive enum whose variants hold
references at different offsets, changed in place.

```rust
enum Value { Null, Number(f64), String(String), Array(Vec<Value>), Object(Map<String, Value>) }
```

```text
enum Value:
    Null
    Number(value: f64)
    Text(value: string)
    Array(items: List[*Value])
    Object(fields: Map[string, *Value])

fn reset(v: *mut Value) -> void:
    *v = Value.Null
```

**Paths.** The box holds the whole enum (§23.3, "Recursive enums use the
ordinary inline enum layout"). `Number`'s `f64` and `Text`'s address share
an offset, so which word is a reference depends on the tag.

**What breaks.** V1's scan shape cannot describe the box: references move
with the variant. Koka and Lean avoid this by allocating one object per
constructor with the tag in the header (`kk_header_t.tag`,
`lean_object.m_tag`). That works because their constructors are
immutable. hd's `*v = Value.Null` changes the variant in place, so a
per-variant record would go stale. The box falls back to a glue, and pays
V1's record load with no shape to offset it. **Verdict:** V0, V2, V3
work; V1 friction.

### Case 3: Thousands Of Generated Types

The shape of prost's generated messages for a large API surface, such as
the Google APIs crates, with thousands of message types.

```rust
#[derive(prost::Message)]
pub struct GetUserResponse { #[prost(string, tag = "1")] pub name: String, /* ... */ }
```

```text
struct GetUserRequest:
    id: i64
    fields: List[string]

struct GetUserResponse:
    name: string
    roles: List[string]
    manager: (*GetUserResponse)?
```

**Paths.** Each distinct counted-leaf layout gets a `DropParts` glue, and
checked builds add an alias slot per (glue, kind) pair. Their sum must fit
16 bits: `assert!(glue_top <= GLUE, ...)` in
`crates/hd_wasm/src/module.rs`.

**What breaks.** V0 fails the link once the glues and aliases pass
65,535. V1 has no numbered field: a record index covers 4 GiB at 32-byte
alignment. V2's 24 bits outrun the engines' own table cap. V3 escapes
past 65,535 at 4 trailer bytes per object of the escaped glues.
**Verdict:** V0 breaks; V1, V2, V3 work.

### Case 4: Many Suspending Instances

The shape of a tonic or axum service: hundreds of `async fn` handlers,
each monomorphized into several instances.

```rust
async fn get_user(Path(id): Path<u64>) -> Json<User> { /* ... */ }
```

```text
fn fetch_user!(id: i64) -> string $ Http:
    $.use(Http).get!("/users/${id}")

fn fetch_order!(id: i64) -> string $ Http:
    $.use(Http).get!("/orders/${id}")
```

**Paths.** Every suspending instance has its own frame glue,
`Sym::Part(key, Part::Drop)` (`crates/hd_wasm/src/task.rs`), so frame
glues grow with instances, not layouts. The frame payload also stores its
poll and cancel slots (`F_POLL`, `F_CANCEL`); each is written once, at
construction, with the instance's own part.

**What breaks.** This is the owner's case: V0 breaks with enough
instances. V1 works and could also hold poll and cancel in the record,
saving 8 bytes per frame for one more load per poll. V2 works. V3 works
but every escaped frame grows 4 bytes, which can move it up a size class.
**Verdict:** V0 breaks; V1, V2 work; V3 friction.

### Case 5: A Long REPL Session

The shape of a long IPython or evcxr session: each input links an
extension module onto the session's table and heap.

```text
struct Row:
    key: string
    value: i64

rows := [box(Row { key: "a", value: +1 })]
```

**Paths.** An extension's glue numbering starts at the inherited table
length (`table_start = previous.map_or(0, |p| p.table_len)`), so the
16-bit field counts every slot of every earlier input. The Node host
grows one shared table (`host/session.ts`, `table.grow`). An extension's
static data lives in an allocated segment whose base it imports
(`Global::SessionData`).

**What breaks.** V0 panics once the session's table passes 65,535 slots
(#1536). V1 works if each extension segment is 32-byte aligned. V2 works
on V8, where `table.grow` fails at 10,000,000 before the field fills; on
wasmtime only the test engine sets a limit (`table_elements(1 << 17)`,
`crates/hd_run_wasmtime/src/test_engine/engine.rs:100`), so V2 needs an
explicit limit or an escape there. V3 works. **Verdict:** V0 breaks; V1,
V3 work; V2 friction.

### Case 6: Closure-Heavy Iterator Chains

The shape of itertools pipelines: many small closure objects, each
literal with its own descriptor (§23.8).

```rust
docs.iter().map(|d| d.title.clone()).collect::<Vec<_>>()
```

```text
struct Doc:
    title: string
    words: List[string]

fn titles(docs: List[*Doc]) -> List[string]:
    docs.iter().map(fn(d): d.title).collect()
```

**Paths.** Closure environments are small structs, so V1's scan shapes
apply. A captured `string` is an interior address (§23.7), released
through the page table, while a captured `*T` is a payload start. A shape
therefore needs two reference kinds, not Koka's one.

**What breaks.** Nothing. Closure count adds to Case 3's glue count, so
only V0 meets the cap, and only with Case 3's sizes. **Verdict:** works
in every variant.

### Case 7: Nested Loans On One Object

The shape of nested `RefCell` borrows: two shared loans on one object,
then a write through the same pointer.

```rust
let t = team.borrow();
for name in t.names.iter() { for tag in t.tags.iter() { /* ... */ } }
```

```text
struct Team:
    names: List[string]
    tags: List[string]
    edits: i32

fn tally(t: *mut Team) -> void:
    for name in &t.names:
        for tag in &t.tags:
            if name == tag:
                t.edits += 1
```

**Paths.** A write through `*T` checks `load(o-4) & M != own`, where
`own` is the number of loans the function itself holds through that
pointer (ownership.md, "Own loans"). Here `own` is 2 inside the inner
loop, if elision does not remove the loans.

**What breaks.** Under V1 the second shared loan inflates, so the inline
state no longer equals `own`. Every `t.edits += 1` takes the slow path
and a side-table lookup. V0 keeps counts to 31 inline; V2 keeps 0 to 2
inline and spills at 3, as V0 spills at 31. **Verdict:** V0, V2, V3
work; V1 friction.

### Case 8: A Cycle Of Objects

The shape of an `Rc<RefCell>` ring or a petgraph graph of shared nodes.

```rust
let a = Rc::new(RefCell::new(Peer { name: "a".into(), next: None }));
```

```text
struct Peer:
    name: string
    next: (*mut Peer)?

fn ring() -> *mut Peer:
    a := box(Peer { name: "a", next: .None })
    b := box(Peer { name: "b", next: .Some(a) })
    a.next = .Some(b)
    a
```

**Paths.** A cycle-capable object already reserves a 4-byte trailer for
its candidate index (`rt:new/cycle`, `lib/std/rt/cycle.hd` `slot`,
after Nim ORC's `rootIdx`). Mark and scan read and write the two color
bits of every visited object.

**What breaks.** V1 moves colors to a side bitmap, which a collection
must allocate at heap size / 16 bits. That allocation can grow memory in
the middle of a collection, which today's collector never does. The
trailer has room instead: a candidate index needs at most 30 bits, since
2^30 four-byte entries exceed wasm32 memory. **Verdict:** V0, V2, V3
work; V1 friction.

### Case 9: Byte Buffers

The shape of ripgrep's read buffers or `bytes::BytesMut`.

```text
fn count_lines(data: List[u8]) -> usize:
    let total: usize = 0
    for b in data:
        if b == 10:
            total += 1
    total
```

**Paths.** A buffer has a variable size, so it already frees through the
page table, and a `u8` buffer has no glue. No variant changes either.
A count-only 4-byte header (Go's noscan spans) would save 4 bytes per
buffer but needs its own span kind. **Verdict:** works in every variant.

### Case 10: Scoped Threads

The shape of `std::thread::scope` or rayon's `join`.

```text
use std.thread.{Scope, scope}

fn lengths(words: List[string]) -> usize:
    scope(fn(s: &mut Scope) -> usize:
        mine := words
        left := s.spawn(fn() -> usize: mine.len())
        left.join()
    )
```

**Paths.** A `Send` crossing makes each counted buffer unique before it
crosses (`std.rt.crossing`), so no header is ever written by two threads.
A cross-heap free goes through the page registry (§23.6, Threads).

**What breaks.** Nothing, in any variant: no field becomes shared state.
**Verdict:** works in every variant.

### Case 11: A Checked Leak Report

The shape of ASan's or Valgrind's leak report: name the leaked object's
kind and type.

```text
struct Doc:
    title: string
    words: List[string]

fn titles(docs: List[*Doc]) -> List[string]:
    docs.iter().map(fn(d): d.title).collect()
```

**Paths.** Checked builds give each (glue, kind) pair its own table slot
so the host can tell objects, closures, cells, frames, nodes, buffers and
headers apart (§23.24). Those slots count against V0's 16 bits.

**What breaks.** Nothing. V1's record can carry the kind and a name, which
removes the alias slots and names types a shared glue cannot. V2 and V3
keep the aliases. **Verdict:** works in every variant; V1 reports more.

### Case 12: Trait-Object Plugins

The shape of `Vec<Box<dyn Plugin>>`.

```text
trait Plugin:
    fn run(&self, input: string) -> string

struct Upper:
    calls: i32

impl Plugin for Upper:
    fn run(&self, input: string) -> string: input.to_upper()

fn apply(p: *dyn Plugin, input: string) -> string:
    p.run(input)
```

**Paths.** The vtable travels in the fat value (§23.8), and releasing the
data reads its own descriptor. A vtable is per (type, trait), so V1's
per-layout record cannot replace it. **Verdict:** works in every variant.

### Case 13: Static Objects And Cells

The shape of a `&'static str` literal or a `static` table.

```text
GREETING := "hello"

fn greet() -> string:
    GREETING
```

**Paths.** A static object has count 0 and lives below the heap; a
static cell has only a count word, plus a descriptor word if a closure
shares it (ownership.md, "Header"). Each variant keeps count 0 as
immortal, as Roc (`REFCOUNT_STATIC_DATA`) and Lean (`m_rc == 0`) do.
V1 needs a record index in a static object's second word, which link
already places. **Verdict:** works in every variant.

### Case 14: A Later Memory64 Or Native Target

No new code: Case 1's block on a target with 64-bit addresses.

**Paths.** V1's index is `(record - base) >> 5`, as HotSpot encodes its
narrow klass (`compressedKlass.hpp`): records must sit in one 4 GiB window
from a base. V2's glue slot is a table index, independent of address
width; a native backend would use the same index into a function table.
**Verdict:** works in every variant.

## Comparison With Other Runtimes

Sources: each runtime's own repository, read 2026-12-01; file names are
given per row. "Cap" means a fixed-width type identifier.

| Runtime | Header (64 / 32-bit) | Type identity and cap | Rare state moved out | Closest hd variant |
| --- | --- | --- | --- | --- |
| Lean 4 (`lean.h`) | 8 / 8: count 32, size 16, field count 8, tag 8 | none in header; tag is the constructor | none; counts saturate | V1's scan shapes |
| Koka (`kklib.h`, `refcount.c`) | 8 / 8: scan size 8, field index 8, tag 16, count 32 | none; tag is the constructor | scan size 255 escapes to field 0 | V3's escape |
| Embedded Swift (`HeapObject.h`) | 16 / 8: metadata pointer, one count word | full pointer, no cap | none | V1 |
| Swift (`RefCount.h`) | 16 / 8: metadata pointer, inline counts and flags | full pointer, no cap | counts to a side table on first weak reference or overflow | V1's loan inflation |
| ObjC non-pointer isa (`isa.h`) | 8 / 4 | 15-bit class index on 32-bit | count carry to a side table; past the 15-bit cap a raw isa pointer | V3 |
| CPython (`object.h`) | 16 / 8: count, type pointer | full pointer, no cap | GC links in a pre-header, for GC types only | V1; the pre-header matches hd's trailer |
| OCaml 5 (`mlvalues.h`) | 8 / 4: size, color 2, tag 8 | tag is a shape, not a type | none | V1's scan shapes |
| GHC (`Closures.h`) | one info pointer | full pointer, no cap | marks in block descriptors | V1 |
| Go (`mbitmap.go`, `mheap.go`) | 0; a type word only for some objects over 512 bytes | type pointer for scanning only | marks in per-span bitmaps; size in the span class | noscan spans |
| V8 (`map.h`) | one map word, 4 bytes compressed | map pointer, no cap | marks in a per-page bitmap | V1 |
| .NET (`syncblk.h`) | 16 / 8: sync word, MethodTable pointer | full pointer, no cap | lock or hash inflates to a sync block | V1's loan inflation |
| HotSpot compact (`markWord.hpp`) | 8: klass 22, hash 31, age, lock 2 | shifted klass address; the class space, not a count, bounds it | lock stack, then a monitor | V1 |
| Dart (`raw_object.h`) | 8 / 4: GC bits, size 4, class id 20 | 20-bit class id; `FATAL("Too many classes")` past it | hash to a side table on 32-bit | V0 (a hard cap) |
| Julia (`julia.h`) | 8 / 4 before the object: type pointer with GC bits in its low bits | full pointer, no cap | none | V1 (tag bits in an aligned address) |
| Nim ORC (`arc.nim`, `orc.nim`) | 16 / 8: count with color bits, root index | none in header; from the static type | none | hd's cycle trailer |
| Roc (`utils.zig`) | 8 / 4: one count word | none | none | count-only header |
| Rust `Rc` (`rc.rs`) | 16 / 8: strong, weak | none; static drop glue | none | — |

Three findings bear on the variants:

- **No production runtime caps a type id below its platform's own limit
  without failing.** Dart fails at 2^20; ObjC falls back to a pointer;
  HotSpot, Swift, CPython, Julia and V8 use an address. V2 relies on the
  engine's table cap being lower than the field.
- **Scan shapes in the header come with immutable constructors.** Koka,
  Lean and OCaml describe objects by shape because each constructor is
  its own object with uniform fields. hd's boxes are mutable places with
  unboxed, mixed fields (Cases 2 and 6).
- **Side mark bitmaps follow concurrent marking.** .NET marks in the
  header for blocking collections and in a side array for background ones
  (`mark_phase.cpp`). hd's collector is synchronous, and already has a
  per-object trailer.

## Problems, Ranked

| Rank | ID | Problem | Severity | Cases |
| --- | --- | --- | --- | --- |
| 1 | P1 | the 16-bit glue field caps programs | breaks, at link or in a session | 3, 4, 5 |
| 2 | P2 | V1 adds a dependent load to every final release, and its hot-path gain is absent | silent slowdown | 1, 2 |
| 3 | P3 | V1's loan inflation slows nested own loans | silent slowdown | 7 |
| 4 | P4 | V1's scan shapes miss boxed enums and need two reference kinds | silent, falls back to glue | 2, 6 |
| 5 | P5 | V1's side mark bitmap allocates during a collection | rare, visible as memory growth | 8 |
| 6 | P6 | V2's bound is an engine's, and wasmtime has none by default | breaks only on unbounded wasmtime | 5 |
| 7 | P7 | V1's record identity: per layout or per type | design choice | 11, 12 |

### P1: The 16-Bit Glue Field

**Effect.** Cases 3, 4 and 5 fail. Generated types, suspending instances
and REPL inputs each add glues or table slots, and none of them is a toy
size. This is the problem the redesign exists for.

**Candidates.**

1. Should the second word name a static type record by its aligned
   address (V1), as HotSpot, Swift and Julia do?
2. Should the glue field widen to 24 bits (V2), bounded by the engines'
   table and function caps?
3. Should the 16-bit field keep an escape value whose full slot sits in a
   trailer word (V3), as ObjC's indexed isa falls back to a pointer?

### P2: V1's Record Load On Every Final Release

**Effect.** The proposal claimed one load instead of two on the release
path. An acyclic program already reads only the count (`release_acyclic`);
only cycle-capable programs read the second word, from the same cache
line. V1 adds a dependent load from the record on every final release,
in Cases 1 and 2. A scan shape may offset it where one applies; nothing
was measured.

**Candidates.**

1. Should the record also hold the scan shape, so most final releases
   trade the load for a removed glue call, measured before adoption?
2. Should the second word hold the glue slot itself (V2), keeping a final
   release at one load?

### P3: Loan Inflation At Two Shared Loans

**Effect.** In Case 7 each write through `*T` compares the inline state
with the function's own loan count. With two own loans, V1's state reads
"inflated" and every write takes the side-table path.

**Candidates.**

1. Should the inline shared count keep 2 bits and spill at 3 (V2)?
2. Should it keep today's 5 bits and spill at 31 (V0, V3)?

### P4: Scan Shapes Miss Boxed Enums

**Effect.** In Case 2 a box's references move with its variant, and in
Case 6 a captured `string` is an interior address. A flat shape covers
neither, so those objects keep a glue and pay V1's record load anyway.

**Candidates.**

1. Should shapes cover only structs with fixed reference offsets, with
   every other layout keeping its glue?
2. Should shapes carry a tag offset and one leaf map per variant?
3. Should scan shapes wait for a measurement of how many frees they
   would cover?

### P5: Colors In A Side Bitmap

**Effect.** In Case 8 the side bitmap is heap size / 16 bits, allocated
when a collection starts, and can grow memory mid-collection. Every
cycle-capable object already has a 4-byte trailer whose index needs at
most 30 bits.

**Candidates.**

1. Should colors move into the cycle trailer's top 2 bits?
2. Should they stay in the header, as in V0 and V2?

### P6: An Engine's Bound In Place Of A Field Cap

**Effect.** V2 is safe on V8, whose tables stop at 10,000,000 entries.
wasmtime grows a table as far as its embedder allows, and only hd's test
engine sets `table_elements(1 << 17)`. A long session on an unlimited
wasmtime would reach 2^24 slots before any engine error.

**Candidates.**

1. Should every hd embedding set the JS API's 10,000,000-entry table
   limit, so the field is never the first limit?
2. Should V2 also keep V3's escape value for the top glue value?
3. Does an engine-set limit count as a cap under the owner's rule?

### P7: Record Identity

**Effect.** V1's record per layout keeps sharing but names no type, so a
checked report still cannot name one (Case 11). A record per type names
types, but costs about 32 bytes of static data per type and loses glue
sharing. Vtables stay per (type, trait) either way (Case 12).

**Candidates.**

1. Should records be per layout, with checked builds adding a name table?
2. Should records be per type, and also answer `TypeId`?

## Parse Log

Every `text` block was parsed with `scripts/hd-conformance.sh parse` on
2026-12-01. No block uses syntax outside the chapters.

| Block | Case | Result |
| --- | --- | --- |
| 1 | Case 1, `Node` | parses |
| 2 | Case 2, `Value` | parses |
| 3 | Case 3, generated messages | parses |
| 4 | Case 4, suspending fetches | parses |
| 5 | Case 5, REPL input | parses |
| 6 | Case 6, iterator closure | parses |
| 7 | Case 7, nested loans | parses |
| 8 | Case 8, ring | parses |
| 9 | Case 9, byte buffer | parses |
| 10 | Case 10, scoped thread | parses |
| 11 | Case 11, reuses Case 6's block | parses |
| 12 | Case 12, plugin | parses |
| 13 | Case 13, static string | parses |

A first draft of Case 1 used `if let .Some(l) = node.left:`, which the
parser rejected ("expected an expression, found 'let'"); hd has no
`if let`, and the block now uses `match`.
