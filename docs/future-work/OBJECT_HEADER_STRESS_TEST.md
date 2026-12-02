# Object Header Redesign: Stress Test

Status: design review, 2026-12-01, revised after a first review the same
day; changes no decision, design record, spec text, or compiler code.
**Nothing here was run: every cost is read from the code, and no
variant can be chosen until the measurements in
[Measurements Needed](#measurements-needed) exist.** Under test: the
type-record header proposed in chat on 2026-12-01 (no design record yet),
against the header of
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
- [Measurements Needed](#measurements-needed)
- [Changes After Review](#changes-after-review)
- [Parse Log](#parse-log)

## Surface Being Tested

Every variant but V4 keeps an 8-byte header at the slot's start and the
payload at slot + 8. They differ in the second word and in where the
displaced state goes.

| Variant | Second word, low bits to high | Displaced state |
| --- | --- | --- |
| V0, today | glue slot + 1 : 16, shared loans : 5, exclusive : 1, color : 2, frame : 1, class : 5, BUFFERED, CYCLIC | none |
| V1, as proposed | record index : 27, CYCLIC, BUFFERED, EXCL, SHARED, INFLATED | glue, class and frame to a type record; scan shapes replace glues; colors to a side bitmap; a second shared loan inflates |
| V1a, minimal record | record index : 25, CYCLIC, BUFFERED, color : 2, EXCL, SHARED : 2 | glue slot, class and frame flag to the record; nothing else changes |
| V2, wide glue | glue slot + 1 : 24, color : 2, frame : 1, EXCL, SHARED : 2, BUFFERED, CYCLIC | class to the glue or the page table; a third shared loan spills |
| V3, escape | V0's word; glue value `0xFFFF` says "the full slot is in a trailer word" | the glue slot of objects past the direct range |
| V4, wide header | 16 bytes: count, state word, descriptor address, a spare word | nothing; a control for the others |

V1a separates the cost of the record from the four other changes V1
bundles (scan shapes, a side mark bitmap, loan inflation, and a class
moved out). Its record is the **allocation descriptor**: one per
(layout, kind), holding a full 32-bit glue slot, the fixed class, the
frame flag, and optionally a pointer to type metadata.

Bit accounting for the address-based variants: V1's 27-bit index is the
record address >> 5, so records are 32-byte aligned. V1a keeps 7 flag
bits, so its index is the address >> 7 and records are 128-byte aligned;
P7 prices that and a base-relative alternative.

V3's layout, which the first version left unspecified:

| Object | Words after the payload |
| --- | --- |
| ordinary | none |
| escaped glue | the glue slot, at block end − 4 |
| candidate-indexed (threaded builds only) | the candidate index, at block end − 4 |
| both | the glue slot at block end − 4, the candidate index at block end − 8 |

Assumptions the cases use:

- Counts stay 32-bit and non-atomic: no counted object is reachable from
  two threads (`lib/std/rt/crossing.hd`, `module.marker.send.counts`).
- V2's 24-bit field is bounded on V8 by the engine: a table stops at
  10,000,000 entries (`kV8MaxWasmTableSize`, src/wasm/wasm-limits.h) and
  a module at 1,000,000 defined functions; wasmparser has the same numbers
  (crates/wasmparser/src/limits.rs). Both are below 2^24. That bound is
  the engine's, not hd's (P4).
- V3 stores slot + 1, as V0 does, so with `0xFFFF` reserved its direct
  range is slots 0 to 65,533.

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
  *Friction*: works, with an extra load on a hot path, extra bytes, or a
  limit set by something other than the field. *Breaks*: a link-time
  assert, a panic, or a cap some program reaches.
- **Counting.** A "load" is a Wasm memory load on the named path, counted
  by reading `lib/std/rt/alloc.hd`, `lib/std/rt/cycle.hd` and
  `crates/hd_wasm/src/rt.rs` (`release_ref`, `release_drain`,
  `free_loaded_object`, `new_helper`, `new_object`). A load count is not
  a cost: a cached static load, an indirect call and a page-table lookup
  differ, and only the measurements can rank them.
- **Limits.** No case was run, at any size. The first version blamed a
  failed build. It was a compiler panic, a runtime `assert!` ("resolver
  must supply the structure record", `crates/hd_structure/src/lib.rs:985`),
  from a stale local binary. A binary rebuilt from 472b51fe1a runs the
  `bench/runtime` programs, so nothing blocks the measurements but the
  variants' prototypes. The cases name application-scale sizes but do not
  generate them. Parsing checks syntax only; no block was type-checked.
- **Prior art.** A source-cited survey of 17 runtimes' headers, read on
  2026-12-01, backs [Comparison With Other Runtimes](#comparison-with-other-runtimes).

## Summary

| # | Case | Library shape | V0 | V1 | V1a | V2 | V3 | V4 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | small fixed nodes | binary-trees (Benchmarks Game) | works | friction | friction | friction | works | friction |
| 2 | mutable boxed enum tree | serde_json `Value` | works | friction | friction | works | works | works |
| 3 | thousands of generated types | prost messages | breaks | works | works | friction | friction | works |
| 4 | many suspending instances | tonic or axum services | breaks | works | works | friction | friction | works |
| 5 | long REPL session | IPython, evcxr | breaks | works | works | friction | friction | works |
| 6 | closure-heavy iterator chains | itertools | works | works | works | works | works | friction |
| 7 | nested loans on one object | `RefCell` borrows | breaks | breaks | breaks | breaks | breaks | breaks |
| 8 | a cycle of objects | `Rc<RefCell>` ring, petgraph | works | friction | friction | works | works | friction |
| 9 | byte buffers | bytes, ripgrep | works | works | works | works | works | works |
| 10 | scoped threads | rayon, `std::thread::scope` | works | works | works | works | works | works |
| 11 | checked leak report | ASan, Valgrind | works | works | works | works | works | works |
| 12 | trait-object plugins | `Box<dyn Trait>` | works | works | works | works | works | works |
| 13 | static objects and cells | `&'static str`, `static` | works | works | works | works | works | works |
| 14 | a later memory64 or native target | LLVM backend | works | friction | friction | friction | works | works |

V0 breaks on three cases through the 16-bit glue field. Each other
variant removes that failure, at a different price, and none is free:

- **V1a** pays one dependent descriptor load per final release and per
  collector visit, and must trade descriptor alignment against an
  address window (P7).
- **V2** only moves the limit, to an engine's; alone it does not meet
  #1536.
- **V3** must decide escaped allocation sizes at link and order two
  trailers.
- **V4** adds 16 bytes to about half of the small payload sizes.

Case 7 breaks in every variant, through a bug in today's loan check
(P2): it ignores the spill map. V0 reaches it only at 31 loans; the
narrower loan fields of V1, V1a and V2 reach it at 2 or 3. Whatever the
header, that check needs fixing first. V1 as proposed is dominated by
V1a: its other four changes cost more than they return. No variant is favored until the measurements exist. Among
the encodings with no cap, V1a and V3 are the candidates worth measuring,
with V4 as the control.

## Cases

### Case 1: Small Fixed Nodes

The shape of binary-trees from the Benchmarks Game: millions of
8-byte-payload nodes, built and freed in waves.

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

**Paths.** The free is the hot path: `release_drain` loads the
descriptor, decodes the glue, calls it (directly, as one of up to eight
`drain_glues`), and `free_loaded_object` frees by the class in the same
loaded word.

| Variant | Final release and free | Block |
| --- | --- | --- |
| V0, V3 | 1 load, glue call, class from the loaded word | 16 bytes |
| V1 | 1 load, 1 dependent record load, shape loop or glue call | 16 bytes |
| V1a | 1 load, 1 dependent record load, glue call, class from the record | 16 bytes |
| V2 | 1 load, glue call, class from a class-specific glue or 1 page-table load | 16 bytes |
| V4 | 1 load, 1 dependent descriptor load, glue call | 32 bytes |

**What breaks.** Nothing fails. V1 and V1a add a dependent load per node.
V2 has no class bits: either every glue is specialized by size class,
which adds glues, or the free reads the page table. V4 doubles each
node, from 16 to 32 bytes. **Verdict:** V0, V3 work; V1, V1a, V2, V4
friction.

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
`lean_object.m_tag`), which works because their constructors are
immutable. hd's `*v = Value.Null` changes the variant in place. V1 and
V1a keep a glue here and pay the record load. A 16-byte payload takes 32
bytes under both header sizes, so V4 costs nothing. **Verdict:** V0, V2,
V3, V4 work; V1, V1a friction.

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

**Paths.** Each distinct leaf layout with counted parts gets a
`DropParts` glue, and checked builds add an alias slot per (glue, kind)
pair. Their sum must fit 16 bits: `assert!(glue_top <= GLUE, ...)` in
`crates/hd_wasm/src/module.rs`. Glue slots are numbered at link
(`Ins::Glue` placeholders), after emission has chosen every allocation's
size and helper (`new_helper`).

**What breaks.** V0 fails the link past 65,535 slots. V1, V1a and V4 have
no numbered field. V2 holds until an engine's table cap, which a native
target does not have. V3 works, but an escaped glue makes its objects 4
bytes larger, and which glues escape is known only at link. Link must
then change sizes and helpers emission already chose. **Verdict:** V0
breaks; V1, V1a, V4 work; V2, V3 friction.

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
construction: the instance's own part, or for a host call a `HostPoll`
helper keyed by the call's shape (`task.rs`).

**What breaks.** This is the owner's case: V0 breaks with enough
instances. V1 and V1a work and could also hold poll and cancel in the
record, saving 8 bytes per frame for one more load per poll. V4 works;
frames are large, so its 8 bytes rarely change a class. V2 holds to an
engine's limit. V3 escapes the later instances' frames, with Case 3's
link-time sizing. **Verdict:** V0 breaks; V1, V1a, V4 work; V2, V3
friction.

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
(#1536). V1 and V1a work if each extension segment is aligned to their
record alignment. V4 works. V2 holds on V8, where `table.grow` fails at
10,000,000 first; on wasmtime only the test engine sets a limit
(`table_elements(1 << 17)`,
`crates/hd_run_wasmtime/src/test_engine/engine.rs:100`). Under V3 the
same input's allocation sizes depend on how long the session has run.
**Verdict:** V0 breaks; V1, V1a, V4 work; V2, V3 friction.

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

**Paths.** A closure object holds its code slot and its captures. A
captured `string` is an interior address (§23.7), released through the
page table; a captured `*T` is a payload start. A scan shape would need
both kinds of reference, unlike Koka's one.

**What breaks.** Nothing under the 8-byte variants. Under V4 a closure
with one 4-byte capture has an 8-byte payload, so its block grows from
16 to 32 bytes. **Verdict:** V0 to V3 work; V4 friction.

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
pointer (ownership.md, "Own loans"; `borrow_check`, `emit/borrow.rs`).
Here `own` is 2 inside the inner loop, if elision does not remove the
loans. A shared loan past the inline maximum goes to the spill map and
leaves the inline count full (`rt:loan_share`); the check never reads
the map.

**What breaks.** When the inline count is full, it can equal `own` while
another holder's loan sits in the map, and the write goes through: a
missed `borrow-conflict` (P2). V0 and V3 reach that at 31 loans, V4 at its
own field's maximum. V1a and V2 reach it at 3: a caller holding one loan
across a call whose callee nests three. V1 inflates at 2, so the same
check fails there sooner. With P2 fixed, V0, V3 and V4 work, and V1, V1a
and V2 pay the slow path (P9). **Verdict:** breaks in every variant until
P2 is fixed.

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

**Paths.** Mark and scan read and write the two color bits of every
visited object, at a fixed offset in the descriptor. Only threaded builds
reserve a 4-byte candidate-index trailer
(`new_helper`: `match (fixed, m.threads && cyclic)`), and finding it
needs the block's size from allocator metadata (`cycle.hd` `slot`:
`block + block_bytes(block) - 4`).

**What breaks.** V1 moves colors to a side bitmap of heap size / 16 bits,
allocated when a collection starts, so a collection can grow memory. The
trailer is no free home either: single-threaded builds would gain 4 bytes
per cycle-capable object, and every visit a metadata lookup. Every other
variant keeps colors inline. V1a and V4 still pay a descriptor load per
visit: `takes_part` (`cycle.hd`) tests the frame flag, which they move to
the descriptor, and the trace dispatches the glue through it (P3).
**Verdict:** V1, V1a, V4 friction; V0, V2, V3 work.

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
page table, and a `u8` buffer has no glue. No variant changes that; V4's
8 bytes are small against a buffer. A count-only 4-byte header (Go's
noscan spans) would save 4 bytes per buffer but needs its own span kind.
**Verdict:** works in every variant.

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
A cross-heap free goes through the page registry (§23.6, Threads). V3's
two trailers must survive `unregister`, which reads the candidate index.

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

**What breaks.** Nothing. A V1, V1a or V4 descriptor per (layout, kind)
carries the kind itself, so the alias slots go, and it can point at type
metadata for a name. V2 and V3 keep the aliases, which use V3's direct
range faster, so checked builds escape sooner (P5). **Verdict:** works in
every variant.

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
data reads its own descriptor. A vtable is per (type, trait), so no
allocation descriptor replaces it. **Verdict:** works in every variant.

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
Link places a static object's second word in every variant.
**Verdict:** works in every variant.

### Case 14: A Later Memory64 Or Native Target

No new code: Case 1's block on a target with 64-bit addresses.

**Paths.** V1 and V1a encode `(record - base) >> shift`, as HotSpot
encodes its narrow klass (`compressedKlass.hpp`): every record must sit
in one 4 GiB window from a base. V2's glue slot indexes a function table,
whose bound on a native target is no engine's. V3 and V4 carry the full
slot or address.

**What breaks.** Nothing fails, but V1 and V1a keep a limit (the record
window) and V2 loses its bound. **Verdict:** V0, V3, V4 work; V1, V1a,
V2 friction.

## Comparison With Other Runtimes

Sources: each runtime's own repository, read 2026-12-01; file names are
given per row. "Cap" means a fixed-width type identifier.

| Runtime | Header (64 / 32-bit) | Type identity and cap | Rare state moved out | Closest hd variant |
| --- | --- | --- | --- | --- |
| Lean 4 (`lean.h`) | 8 / 8: count 32, size 16, field count 8, tag 8 | none in header; tag is the constructor | none; counts saturate | V1's scan shapes |
| Koka (`kklib.h`, `refcount.c`) | 8 / 8: scan size 8, field index 8, tag 16, count 32 | none; tag is the constructor | scan size 255 escapes to field 0 | V3's escape |
| Embedded Swift (`HeapObject.h`) | 16 / 8: metadata pointer, one count word | full pointer, no cap | none | V1a |
| Swift (`RefCount.h`) | 16 / 8: metadata pointer, inline counts and flags | full pointer, no cap | counts to a side table on first weak reference or overflow | V1's loan inflation |
| ObjC non-pointer isa (`isa.h`) | 8 / 4 | 15-bit class index on 32-bit | count carry to a side table; past the 15-bit cap a raw isa pointer | V3 |
| CPython (`object.h`) | 16 / 8: count, type pointer | full pointer, no cap | GC links in a pre-header, for GC types only | V1a; the pre-header matches hd's threaded trailer |
| OCaml 5 (`mlvalues.h`) | 8 / 4: size, color 2, tag 8 | tag is a shape, not a type | none | V1's scan shapes |
| GHC (`Closures.h`) | one info pointer | full pointer, no cap | marks in block descriptors | V1a |
| Go (`mbitmap.go`, `mheap.go`) | 0; a type word only for some objects over 512 bytes | type pointer for scanning only | marks in per-span bitmaps; size in the span class | noscan spans |
| V8 (`map.h`) | one map word, 4 bytes compressed | map pointer, no cap | marks in a per-page bitmap | V1a |
| .NET (`syncblk.h`) | 16 / 8: sync word, MethodTable pointer | full pointer, no cap | lock or hash inflates to a sync block | V4 |
| HotSpot compact (`markWord.hpp`) | 8: klass 22, hash 31, age, lock 2 | shifted klass address; the class space bounds it | lock stack, then a monitor | V1a |
| HotSpot default (`oop.hpp`) | 12: mark word, 32-bit narrow klass | narrow klass in a class space | as above | V4 |
| Dart (`raw_object.h`) | 8 / 4: GC bits, size 4, class id 20 | 20-bit class id; `FATAL("Too many classes")` past it | hash to a side table on 32-bit | V0 (a hard cap) |
| Julia (`julia.h`) | 8 / 4 before the object: type pointer with GC bits in its low bits | full pointer, no cap | none | V1a (tag bits in an aligned address) |
| Nim ORC (`arc.nim`, `orc.nim`) | 16 / 8: count with color bits, root index | none in header; from the static type | none | hd's threaded cycle trailer |
| Roc (`utils.zig`) | 8 / 4: one count word | none | none | count-only header |
| Rust `Rc` (`rc.rs`) | 16 / 8: strong, weak | none; static drop glue | none | — |

Three findings bear on the variants:

- **No production runtime caps a type id below its platform's limit
  without failing.** Dart fails at 2^20, and ObjC falls back to a raw
  pointer. HotSpot, Swift, CPython, Julia and V8 use an address. V2
  borrows an engine's limit instead, which a native target lacks.
- **Scan shapes in the header come with immutable constructors.** Koka,
  Lean and OCaml describe objects by shape because each constructor is
  its own object with uniform fields. hd's boxes are mutable places with
  unboxed, mixed fields (Cases 2 and 6).
- **Side mark bitmaps follow concurrent marking.** .NET marks in the
  header for blocking collections and in a side array for background ones
  (`mark_phase.cpp`). hd's collector is synchronous.

## Problems, Ranked

IDs were renumbered by rank in the second revision.

| Rank | ID | Problem | Severity | Cases |
| --- | --- | --- | --- | --- |
| 1 | P1 | the 16-bit glue field caps programs | breaks, at link or in a session | 3, 4, 5 |
| 2 | P2 | the loan check ignores the spill map | unsound: a missed `borrow-conflict`; latent in V0 at 31 loans | 7 |
| 3 | P3 | a descriptor load on every final release and collector visit | silent slowdown | 1, 2, 8 |
| 4 | P4 | V2's bound is an engine's | moves the limit; none on native | 3, 4, 5, 14 |
| 5 | P5 | V3's escape is decided at link, after emission chose sizes | link and REPL complexity | 3, 4, 5, 11 |
| 6 | P6 | where the size class comes from at free | an extra load or more glues | 1 |
| 7 | P7 | a compressed descriptor address: alignment, window and static bytes | static data, or a limit | 3, 5, 14 |
| 8 | P8 | a 16-byte header doubles small blocks | memory | 1, 6 |
| 9 | P9 | narrow inline loan counts put nested loans on the slow path | silent slowdown | 7 |
| 10 | P10 | scan shapes miss boxed enums and need two reference kinds | falls back to glue | 2, 6 |
| 11 | P11 | V1's side mark bitmap allocates during a collection | memory growth | 8 |
| 12 | P12 | three identities: allocation descriptor, glue, type | design choice | 11, 12 |

### P1: The 16-Bit Glue Field

**Effect.** Cases 3, 4 and 5 fail. Generated types, suspending instances
and REPL inputs each add glues or table slots, at application sizes. This
is the problem the redesign exists for.

**Candidates.**

1. Should the second word name an allocation descriptor by its aligned
   address (V1a), as HotSpot, Swift and Julia name a class?
2. Should the 16-bit field keep an escape value whose full slot sits in a
   trailer word (V3), as ObjC's indexed isa falls back to a pointer?
3. Should the header grow to 16 bytes with a full descriptor address
   (V4), as HotSpot's default and .NET's headers do?

### P2: The Loan Check Ignores The Spill Map

**Effect.** A shared loan past the inline maximum goes to the spill map
and leaves the inline count full (`rt:loan_share`, `rt.rs`). The check
before a read or write through `*T` compares the inline state with the
function's own loans and never reads the map (`borrow_check`,
`emit/borrow.rs`). Two failures follow:

| Failure | How | Today (V0) | Spill at 3 (V1a, V2) |
| --- | --- | --- | --- |
| missed conflict | another holder's loan is in the map; the inline count equals `own` | 31 own loans | a caller's one loan, then 3 own loans in the callee |
| spurious panic | `own` grows by `LOAN_SHARED` past the field, into the exclusive bit | 32 own loans | 4 own loans |

V0's case needs 31 loans and is unlikely; the narrower fields make it
ordinary. The missed conflict is a soundness bug: a write goes through
while another holder's reference is live. This is today's code, so it
needs its own issue whatever the header decision.

**Candidates.**

1. Should the check read the spill map whenever `own` can reach the
   inline maximum, emitted only where it can, since `own` is usually a
   constant?
2. Should a spilled object set a flag that sends every check through the
   slow path?
3. Should `own` saturate at the inline maximum, with its excess kept in
   a second local, so the comparison never overflows into the exclusive
   bit?

### P3: A Descriptor Load On Every Final Release And Collector Visit

**Effect.** V1, V1a and V4 read the descriptor after the header on every
final release (Cases 1 and 2). The collector reads it too: `takes_part`
(`cycle.hd`) tests the frame flag on every visit, and a trace dispatches
the glue (Case 8). The first proposal claimed a saved load; there is
none, because an acyclic release already reads only the count
(`release_acyclic`). The descriptor is static and hot, so the load may be
cheap; only measurement says.

**Candidates.**

1. Should V1a be adopted only if the final-release and collection
   benchmarks show the load within an agreed bound?
2. Should frequent kinds (frames, buffers) keep their glue inline and
   only the rest go through the descriptor?

### P4: An Engine's Bound In Place Of A Field Cap

**Effect.** V2 widens the field to 24 bits. V8 stops a table at
10,000,000 entries, below 2^24, but that is V8's limit. wasmtime grows a
table as far as its embedder allows, and a native target has no such
engine. V2 alone moves the limit and does not meet #1536.

**Candidates.**

1. Should V2 be dropped as a standalone design?
2. Should V2 survive only as V3's fast path: 24 direct bits plus the
   escape?

### P5: V3's Escape Is Decided At Link

**Effect.** Emission chooses each allocation's size and helper
(`new_helper`), and link numbers the glues (`Ins::Glue`, `module.rs`).
An escaped glue's objects need 4 more bytes, so link must rewrite sizes
and helpers. In a REPL session the same input escapes or not by the
inherited table length (Case 5). Checked builds' alias slots use the
direct range faster, so they escape sooner (Case 11). A variable-size
object's trailer is found through the page table, and threaded builds
order it against the candidate index.

**Candidates.**

1. Should link pick the allocation helper by a relocated constant, so
   emission stays session-independent?
2. Should buffers' glues (`DropElems`, `DropEntries`) be numbered first,
   so variable-size objects never escape?
3. Should V3 wait until P1's other candidates are measured?

### P6: Where The Size Class Comes From

**Effect.** V0 decodes the class from the descriptor it already loaded
(`free_loaded_object`). V2 has no room for it. A `DropParts` glue is keyed
by all its layout's leaves, so it usually fixes one size, but objects
with no glue share "none" across sizes. V1a and V4 read the class from
the descriptor record.

**Candidates.**

1. Should V2 reserve the lowest glue values as "no glue, class k"?
2. Should the free read the page table, as Go and pymalloc do?

### P7: A Compressed Descriptor Address

**Effect.** V1a keeps 7 flag bits, so an absolute address needs
128-byte alignment. A descriptor holds 12 to 20 bytes, so 100,000 of them
(the measurement table's size) take 12.8 MB of static data instead of
about 2 MB, and link has no step that packs other data into the gaps.
A base-relative index, `(record - base) >> 5`, needs only 32-byte
alignment but covers a 1 GiB window. REPL segments are heap-allocated
(`Global::SessionData`), so they would have to land inside it. On
memory64 any window bounds descriptor bytes, as HotSpot's class space
bounds classes.

**Candidates.**

1. Should descriptors use absolute 128-byte-aligned addresses, with link
   learning to pack static data into the gaps?
2. Should they be base-relative at 32-byte alignment, with a reserved
   region that REPL segments allocate descriptors from?
3. Does a descriptor window count as a cap under the owner's rule, and if
   so, should memory64 use V4's full address?

### P8: A 16-Byte Header Doubles Small Blocks

**Effect.** Small blocks, up to 128 bytes, round to 16. Eight more
header bytes add 16 when the payload's size mod 16 is 1 to 8, and
nothing otherwise. binary-trees' node (8 bytes of payload) and a
one-capture closure go from 16 to 32 bytes; a 76-byte payload stays at
96.

**Candidates.**

1. Should V4 be built only as the measured control, not as a candidate?
2. Should V4 be a candidate if the measured memory growth on real
   programs stays under an agreed bound?

### P9: Narrow Inline Loan Counts

**Effect.** Once P2's check reads the spill map, a narrow inline count
is a cost, not a hole. V1 inflates at two loans and V1a and V2 spill at
three, so Case 7's inner loop, and any deeper nesting, takes the slow
path on every access through the pointer. V0 and V3 spill at 31.

**Candidates.**

1. Should the inline shared count keep 2 bits and spill at 3 (V1a, V2)?
2. Should it keep today's 5 bits and spill at 31 (V0, V3)?
3. Should the measured loan depths of real programs choose the width?

### P10: Scan Shapes Miss Boxed Enums

**Effect.** In Case 2 a box's references move with its variant, and in
Case 6 a captured `string` is an interior address. A flat shape covers
neither. Scan shapes are independent of the header; V1a leaves them out.

**Candidates.**

1. Should scan shapes become a separate proposal, measured on how many
   frees they would cover?
2. Should shapes carry a tag offset and one leaf map per variant?

### P11: Colors In A Side Bitmap

**Effect.** In Case 8 the side bitmap is heap size / 16 bits, allocated
when a collection starts. The threaded trailer is no alternative: it
exists only in threaded builds and needs a metadata lookup to find.

**Candidates.**

1. Should colors stay inline, as every variant but V1 keeps them?

### P12: Three Identities

**Effect.** An allocation descriptor (layout and kind), a release glue
(destruction) and type metadata (`TypeId`, §15.2) have different
equalities. Many descriptors may share one glue, and a descriptor may
point at type metadata. Merging them loses glue sharing or names.

**Candidates.**

1. Should descriptors be per (layout, kind), each pointing at a shared
   glue, with type metadata only in checked builds?
2. Should descriptors also point at the `TypeId` record in every build?

## Measurements Needed

None has run yet; each needs the variants' prototypes. Each runs on all
three V8 tiers and on wasmtime, at the sizes given, never on toy programs
(#1536). Each variant needs a prototype behind a build constant for these
to compare. P2 needs no measurement: a stage case with another holder's
loan and a full inline count shows it.

| Workload | Size | Measures | Decides |
| --- | --- | --- | --- |
| distinct release glues, generated | 100,000 layouts | link time, module size, static data | P1, P5, P7 |
| suspending instances, generated | 100,000 instances | link, frame bytes, poll time | P1, P3 |
| REPL session | inputs until 1,000,000 table slots | per-input link time, table and static growth | P1, P4, P5, P7 |
| small fixed objects | 10^7 to 10^8 nodes | allocation and final-release throughput, peak memory | P3, P6, P8 |
| nested loans on one object | depths 0 to 32 | slow-path frequency and cost | P9 |
| cyclic graphs | 10^6 nodes | collection time and peak memory, per visit | P3, P11 |
| many live layouts | 10,000 descriptors in use | descriptor cache misses on free and trace | P3, P7 |
| copy-on-write containers | the `bench/runtime` list and map programs | release frequency, allocator behavior | P3, P6 |

## Changes After Review

Two reviews of PR #2548 on 2026-12-01 found these errors. Each was
checked against the code before the revision that fixed it. Problem IDs
below are the current ones.

| Round | Finding | Correction |
| --- | --- | --- |
| 1 | V1 bundled four changes with the record | added V1a, the record alone |
| 1 | the cycle trailer was said to exist for every cycle-capable object | it exists only with threads (`new_helper`), found through `block_bytes`; P11 no longer proposes it |
| 1 | V2 was said to remove the cap | it moves the limit to an engine's; P4 |
| 1 | V2's class recovery was called free | P6 |
| 1 | V3's layout was unspecified | layout table added; link-time sizing found (P5); direct range is slots 0 to 65,533 |
| 1 | one identity was assumed for record, glue and type | P12 names three |
| 1 | memory64 was marked as working for V1 | friction; P7 |
| 1 | the 8-byte header was assumed | V4 added as the control; P8 |
| 1 | the summary favored V2 from read costs | no variant is favored before measurement |
| 2 | a full inline loan count was priced as a slow path | the check ignores the spill map, a soundness bug in today's code; P2, Case 7 breaks |
| 2 | V1a's and V4's descriptor load was counted on release only | the collector pays it per visit; P3, Case 8 |
| 2 | V1a's 128-byte alignment was assumed packable | P7 prices it against a base-relative window |
| 2 | host-call frames, checked aliases under V3, problem order, the build failure | Case 4, Case 11, P5 and Method corrected; IDs renumbered by rank |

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
