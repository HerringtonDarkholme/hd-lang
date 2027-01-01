# Wasm Emission And Runtime

The compiler has one code generator, `selfhost/src/emit`. It emits scalar
Wasm functions over an exchange memory and a reference-counted heap.
Node, browsers and hd's own engine execute this same representation; there is
no backend selector. A REPL session is a base module
and one extension module per later input
(`selfhost/src/link/session.hd`) that imports the earlier modules'
initialized storage; a rebuild replays recorded host results.

## 15. Shared Module Contracts

### 15.1 Layout

Values flatten to scalar locals; aggregate memory layouts follow §23.3.

### 15.2 References

The checker records reference reads, writes and identity in TIR. Emission
uses addresses described in §23.20.

### 15.3 Recursive Types

Layout walks recursive groups iteratively. Reference edges are addresses;
value edges contribute inline scalar leaves.

### 15.4 Globals And Module Initialization

`hd.init` runs initializers in dependency order; `hd.poll` drives the root.
A top-level binding whose initializer is a constant expression is
constant-initialized (`module.init.constant`). The checker evaluates it
with the const evaluator a const generic argument uses: literals,
arithmetic and names of `:=` bindings, for an integer, `bool` or `char`,
where overflow and division by zero are compile errors. The value goes
in the init body's `const_inits`, and the binding's statement computes and
stores nothing. The backend makes the value the Wasm global's
initializer; a binding in a static slot gets it at the start of its
module cycle's first init, so a cycle-mate's statement that runs first
reads it (a program's first init takes all of them; a test's unit, one
cycle, its own). A REPL build's first init takes those of every init it
runs, the runtime's too, since a cycle-mate may allocate before the
allocator's init; a binding an earlier build made keeps its value,
though a later input's init carries its row. A checked teardown gives a written binding its value back for a
test's re-init, except a runtime module's, whose bindings the count audit
reads. A constant-initialized binding no function writes folds into its
reads, and no statement of a module cycle waits on one.
The other constants are values of a statement that stores a whole binding, which
no other code writes and no reference refers to: a string, a number with a
fraction, a struct, tuple or enum of constants, a conversion, or another such
binding (`pkg.tir.init_values`). Collection finds them on the TIR and the
program's file holds their words, so every function reads the constant, and the
init's TIR loses the store before any code is made, as LLVM's `GlobalOpt` does
for a global stored once. A session keeps the stores, as a later input may write.
An init is left out when its call then does nothing. A binding that only code the
link leaves out writes, as the collector's in a program without a cycle, is read
as the value its global starts with (`pkg.link.inits`).
Tests export numbered entry points. REPL histories export `hd.init.N` and
`hd.poll.N` for each input. Programs use two memories: the heap, including
frame storage (§23.29), and the exchange buffer. Linked REPL modules share
them and the frame-pointer globals.

The std-only `path_is_windows` helper reads the host dialect lazily.
Its guest global encodes unread, POSIX and Windows as 0, 1 and 2.
Only the unread branch calls `hd:rt.path_is_windows`; every call costs O(1),
with one host query per instance and no allocation, scan or recursion.
Unreached code links neither the helper, import nor global.
This follows Rust's [immutable target configuration](https://doc.rust-lang.org/reference/conditional-compilation.html)
and [initialize-once model](https://doc.rust-lang.org/std/sync/struct.OnceLock.html),
but delays selection until runtime because the Wasm guest is portable.
The cache is an instance-local Wasm global, not a cross-thread Rust cell.
Native hosts use `cfg!(windows)`; JS uses its existing platform separator.
Neither reads Env or Sys. Session journals record the first import reply
through their ordinary scalar-call path.

### 15.5 Panic Sites And Backtraces

A panic preserves its category, message and source sites across engines.
The module maps function indices and call offsets to TIR source anchors.

### 15.6 Tiny Programs

Unreachable functions and helpers do not enter the final module.

### 15.7 Emission

Collection supplies concrete bodies and call targets; emission writes
symbolic scalar functions; linking assigns function and table indices.
Emission expands its own suspension markers: no stored or linked body
holds one. The link's cleanup phases are `selfhost/src/wasm_opt/module.hd`
(§23.45).

### 15.8 Deterministic Bytes

Instances, helpers, imports and static data have deterministic content order.

### 15.9 The Line Table

`hd.lines` maps each function's anchored call byte offsets to TIR instruction
numbers. `hd.names` preserves source names in release builds.

A row stands for the calls after it up to the next row, so each call
inside a branch arm, and the first call after a control instruction,
writes its own anchor: an arm the optimizer folds away takes only its own
calls' rows. An instruction the ownership passes add before a statement
takes the anchor of an instruction at its source position, in that
statement's inlined frame (`selfhost/src/tir/splice.hd`), so a check it emits
names that statement's line; one at a block's end keeps none.

## 14. Suspension Lowering

### 14.1 Functions Per Suspending Body

A cold constructor creates a frame. Body, poll, cancel and release glue
operate on that frame's linear-memory address.

### 14.2 The State Machine

Pending points save live values and a program counter; resumption reloads them.

### 14.3 Lazy Frame Materialization

A body need not materialize a saved frame until it actually waits.

### 14.4 Wakers And The Entry Driver

The host drives pending roots through poll and wake entry points.

Runtime-created ownership points down the active task graph; waiter links
back toward enclosing work are weak. User values may still create cycles
through explicit references, captures or providers (§23.28).

| Link | Ownership | Lifetime |
| --- | --- | --- |
| root driver -> root frame | owned count | released when ready or cancelled |
| frame -> active child/cleanup, saved arguments/captures/providers/context | owned counts | stable saved slots are released on exit/drop |
| all frame -> results and waker nodes | owned counts | frame owns these until completion/cancellation; its caller's list holds the children, lent for the frame's life |
| race frame -> kept winner | owned count | its caller's list holds the tasks, lent for the frame's life; result stays until cleanup settles |
| using/cancel wrapper -> cleanup child and saved values | owned counts | a shared cleanup can outlive an individual awaiter |
| current Waker global -> active enclosing node | borrowed address | the active polling frame owns it; restored after the child poll |
| node/host registration -> waiter edge head; edge -> next edge | owned storage | release storage on completion, abort or node drop |
| waiter edge -> enclosing node | weak slot + generation | resolve through registry before reading the target |
| registry row -> node | weak address | cleared before node release drops edge storage |

A node is still 12 payload bytes: edge head at 0, registry slot at 4,
ready bits at 8. A waiter edge is 16 bytes: slot, generation, owned next
edge, bits. Registry rows are 12 raw bytes: address, generation, free-list
index. Reusing a slot changes its generation. At `u32::MAX` the slot is
retired, never wrapped. A stale target is ignored, or its edge storage is
reused when registering another waiter; distinct live awaiters stay in
the list. Only edge-list storage owns a count, never its target.

The registry stays valid throughout teardown and collection. Checked
shutdown frees it afterward, before allocation audit. In normal runs its
reusable slots track peak concurrent nodes, plus any exhausted slots.
The linker derives the waker feature from reachable helpers, including
cached functions. A module with no node constructor links no registry or
waiter traversal; ordinary host completions still use their own handle
generations and wake table. `selfhost/tests/tasks.test.ts` runs
random tasks under random schedules, whose slots are reused.

**Wait cells.** std's channels wait on a wake that hd code sends, not a
host (`req.combinator.wait-cell`). Three compiler intrinsics give std one
cell and its frame. `task_wait_cell` makes a counted 8-byte cell: the head
of its waiter edges, then an epoch. Its glue releases the edges.
`task_wait_frame(cell)` makes a cold frame that holds the cell as its
child and keeps the cell's epoch at `F_SAVED`. Its poll is Ready once the
epoch has moved on. Otherwise it links the enclosing waker to the cell
with `WakeLink`, as a host leaf links to its wake-table row, and stays
Pending. Its cancel is `PendingCancel`. `task_wait_signal(cell)` raises
the epoch, runs `WakeNotify` over the edges, releases and unlinks them
(a waiter still pending links again), and sets `Rewake`, as a host cancel
does. So the root driver polls again with no host event. The cells use no
wake-table row, so host handles and the host's deadlock report are
untouched: a root whose only waits are on cells is a deadlock. The
channel's queue and its checks are hd code. No wake is lost between a
check and the wait, because nothing runs between them
(`req.schedule.yield-points`), and a signal in between moves the epoch
the frame compares.

**Idle hook.** std's `ManualClock` moves its virtual time only when every
task waits (`std-time.manual.sleep.idle`). `task_idle_hook(hook)` installs
one std function value, `fn() -> void`, its closure object's address, in the
`Global::IdleHook` global; std passes a top-level function, whose static object has no count. Where a
driver would wait for the host, it runs the hook through `IdleWake`: the
root driver when its root is Pending with no `Rewake`, and `block_on`
through `IdleBlock`, which replaces its call of the host's `block`. The
hook advances every clock with a pending sleep and signals the wait cells
of the sleeps that are due, which sets `Rewake`; the driver then polls
again with no host event and takes no host completion. A hook that readied
nothing leaves `Rewake` clear, and the driver waits for the host. Advancing
needs no task to run, so a `block_on` nested in a task advances a clock
that an outer, blocked task also sleeps on. A module that reaches no
`task_idle_hook` links none of this: `IdleBlock` is the host's `block`
alone.

### 14.5 `join!` And `race!`

Generated task frames own their children and retain the results they need.

### 14.6 Cancellation And `defer`

Cancellation runs each point's cancel block, which the ownership passes
write in TIR (`selfhost/src/own/scopes.hd`): the releases the point needs,
the cleanup suites around it, then a cancelled return.

### 14.7 Hook Points

Task entry points carry the host's current execution context.

### 14.8 Deadlock Detection

A pending root with no host operation that can wake it reports deadlock.

### 14.9 `block_on`

The synchronous driver polls a suspension to completion in allowed contexts.

## 23. Linear-Memory Layout

Objects live in Wasm linear memory and are freed by reference counting,
with a cycle collector for the types that can form a cycle. Every
aggregate is a value stored inline; sharing comes only from references,
which are plain addresses. The runtime (allocator, release, collector) is
ordinary hd in std over a few memory intrinsics; the backend emits only
what the spec names as intrinsic or what only it can build.

### 23.1 Where The Pieces Live

| Piece | Where |
| --- | --- |
| this design | `docs/compiler/wasm.md` §23 |
| the backend up to units: layouts and emission from TIR | `selfhost/src/emit` (§23.44) |
| what a link decides about a body, written into its copy as TIR | `selfhost/src/evidence` (§23.26) and `selfhost/src/memory`, run by `selfhost/src/emit/linked.hd` |
| the linker: units in, one module out | `selfhost/src/link` (§23.45) |
| the optimizer, one step of the link | `selfhost/src/wasm_opt`: a pass `opt::x` below is its `x.hd` |
| `selfhost/src/emit/layout.hd`, `layout::x` below | a type's linear layout: its values, size, alignment and field offsets (§23.3), its loads, stores and discriminant tests. `selfhost/src/layout/shown.hd` answers the driver's questions about one |
| `selfhost/src/emit/type_counts.hd` | how a value of a type counts: nothing, one address, or a shim whose key is its shape's, with a test for the variants that count nothing. It names no Wasm, so that another backend shares it; `emit/count.hd` writes the Wasm of a count |
| `selfhost/src/tables` | the tables of one program, as one job makes them for its link: vtables, the host's providers, boundary types and the packages' contracts (§23.8, §23.23) |
| `selfhost/src/emit` | one instance's TIR body to one Wasm function, in hd (§23.44) |
| `selfhost/src/link/{program,units,keys,batch}.hd` | one call links a program: which units the store has, which are emitted again, and in what parts (§23.41) |
| `selfhost/src/emit/rt` | the functions the link generates, each `rt:name` below: the entry wrapper, panic stubs, the exchange-buffer copies (`rt:memory_copy` and `rt:memory_fill` are Wasm's alone: native code calls C's `memmove` and `memset`), the host provider stubs, object headers, iterative release glue, and each count shim's code |
| `selfhost/src/low/{runtime,blocks,wasm}.hd` | the runtime's functions in the low-level IR: the builder that `emit/rt` writes them with, which is that of ordinary functions (`low/build.hd`) and a unit's names, and Wasm of them for a target that is not native: blocks nested by dominance (Ramsey, ICFP 2022) and values left on the stack where one read takes them (LLVM's `WebAssemblyRegStackify`) |
| `selfhost/src/emit/rt/{frame,state,task,waits,wake}.hd` | frame constructors, waker nodes, polling and cancellation kernels (§23.21) |
| `selfhost/src/link/host.hd` + `crates/hd_driver/src/host/` | the link host over `DriverHost`: `BlobArena`, `CacheStore`, `OP_PAR_MAP` emit batches, and persistent `OP_POOL_*` workers |
| `crates/hd_driver/src/wasm` | the module as the compiler sees it: its features, what a REPL session keeps of it, its origins and its count audit |
| code generation | `selfhost/src/emit` is the sole code generator; commands have no backend-selection flag |
| conformance | both tiers build every case with the linear backend; `HD_CONFORMANCE_CHECKED=1` builds them in checked mode |
| memory intrinsics: load, store, grow, copy, fill | the privileged std module `std.rt.memory`: plain hd declarations whose bodies are `@intrinsic` |
| the allocator | hd in `std.rt.alloc`, over `std.rt.memory` |
| counts | `retain` and `release` in `std.rt.alloc`, called by emitted code, with release glue that `emit/rt/glue.hd` generates per layout |
| lists and maps | hd in `std.collections` over `std.rt.memory`'s `Buffer`; the emitter has no list or map code, and `emit/rt` only the per-run map seed (§23.17) |
| closures and `dyn` | `selfhost/src/emit/closure.hd` and `cell.hd` for environments, cells and calls of function values, `dyn_value.hd` there for trait values, `selfhost/src/tables/slots.hd` for their vtables (§23.19) |
| references, cleanup scopes, releases at last use | `selfhost/src/emit/place.hd` for references as addresses, the ownership passes' `Drop`s for each value's and local's last use (§23.20) |
| host codecs | `emit/rt/boundary.hd`: each boundary type's encoder and decoder over the exchange buffer, and the host method slots that call them (§23.23). `low`'s `Exchange` is an address in that buffer, which only a load, a store or a copy takes, as LLVM keeps the pointers of an address space apart |
| checked mode | `std.rt.checked`, the counts and the allocator with their checks, and the entry wrapper's audit at its end, with checked allocation/count auditing enabled (§23.24) |
| iterative release | `release_ref` of `emit/rt/object.hd`: nested releases enqueue through `ReleaseHead`; the outer release hands its block to `rt:release_drain`, which runs it and then the queue. The drain calls the glue of up to eight recursive types (those allocated with `CYCLIC`; `choices.hd`) directly when a block's descriptor names it, so V8 can inline it, and any other glue through the table |
| the cycle collector | hd in `std.rt.cycle`, called by emitted code, which runs each object's release glue as its trace (§23.28) |
| shared loans past 31 | hd in `std.rt.loan`, called by emitted code at a full inline count; its init runs with the runtime's |

`std.rt` modules are privileged: only std modules may import them, so the
runtime can change its representation without breaking a program.

### 23.2 Memories And The Address Space

| Memory | Holds | Exported as |
| --- | --- | --- |
| 0 | static data, the frame region, the page table, every counted object | not exported: the host reads and writes only `hd.x` (§23.23) |
| 1 | the exchange buffer (crates/hd_host/DESIGN.md §17.3) | `hd.x` |

- **Why two memories.** The exchange buffer grows from address 0 as the
  host's results need, so it cannot share a memory with a heap that must
  never move. A second memory (Wasm multi-memory, on by default in V8
  and `native`) keeps the host contract unchanged, so both hosts run the same
  compiled module: the module's own codecs move values between its
  layouts and the buffer's bytes (§23.23). A string crosses with one
  `memory.copy` from memory 0 to memory 1. The heap is memory 0 because
  every load and store names its memory, and memory 0's needs no index
  byte: the Wasm is about 2% smaller, and V8's optimizing compiler takes
  less time over it.
- **Addresses** are `usize`, unsigned: `i32` on wasm32, `i64` on wasm64
  (`Val::pointer(target)`). Address 0 is
  null: `.None` of `Option[&T]`. The first 16 bytes are never used.
- **Static data** starts at address 16 in page 0: string literals, the
  one empty string, immortal constants, vtables and type descriptors,
  all placed by link in one active data segment. Its pages are marked
  static in the page table, so a count update through an address in them
  does nothing. Code names it by data symbol and offset until encoding
  (`lay_out` of `selfhost/src/link/data.hd`), which places the toolchain's data, then the
  dependencies', the vtables and the root package's, each by alignment
  then first request: an edit moves only its own package's later data.
- **Pages** are Wasm's 64 KiB pages. The heap grows with `memory.grow`
  on memory 0 and never shrinks: a program's footprint is its high-water
  mark.

### 23.3 Values

A layout is a list of Wasm values in locals, parameters and results, and
a size, an alignment and field offsets in memory. One representation per
type in every position; aggregate values are inline in memory. A struct,
tuple or enum of more than 16 scalars is a **block**: its one Wasm value
is the address of its bytes. An enum of 16 bytes or fewer is none, though
its variants' fields may count more.

| hd value | In locals and results | In memory |
| --- | --- | --- |
| integers, `bool`, `char`, floats | the scalar | packed: 1 byte for `bool`, `i8`, `u8`; 2 for 16-bit integers; 4 or 8 otherwise, aligned to its size |
| struct, tuple | its fields' values, flattened, in declaration order (Wasm multi-value) | its fields inline, ordered as rustc's `univariant` orders them (largest alignment group first), each at its alignment; the struct aligned to its widest field |
| enum | one Wasm value per distinct leaf of its variants, shared where two variants have the same leaf at the same offset (`layout::Flat`) | rustc's `layout_of_enum`: each payload as one struct at one offset, and of two layouts the smaller (on a tie, the one with more free niche values, else the tagged one): the tagged one, whose tag is the smallest integer that counts the inhabited variants widened to the payloads' smallest first-field alignment, small fields after it; or the niche-filled one, where the largest variant has no tag and the others are values of its largest niche, each placed before or after that niche (`layout::Enc`) |
| enum of one present variant | that variant's struct; an absent variant (uninhabited, all fields zero-sized) takes neither a discriminant nor space | that variant's struct |
| `T?` | as an enum of `.None` and `.Some(T)`: of a reference `T` its address, null for `.None` | as an enum |
| `string` | `(address, length)`: two `i32` | 8 bytes |
| `&T`, `&mut T` | the address of the `T`, possibly inside an object (§23.5); of a trait value, that trait value (§23.20) | 4 bytes; 8 for a trait value |
| a compiler-supplied data type | the address of a counted object holding the fields | 4 bytes |
| `List[T]`, `Map[K, V]` | std structs, laid out as any struct (§23.7) | their fields' |
| closure | the payload address of a closure object `[count][descriptor][code][captures...]`, never 0; a capture-free one's is a static object with count 0 | 4 bytes |
| trait value reference (`&dyn Tr`, `&mut dyn Tr`, `*dyn Tr`, `*mut dyn Tr`) | `(data, vtable)`: the referent's address and a static vtable's (§23.8) | 8 bytes |
| suspension | the address of a counted frame owned by its task | 4 bytes |
| `void`, `()`, `never` | none | 0 bytes |

Recursive enums use the ordinary inline enum layout. Their recursive links are
explicit references; no enum value is boxed implicitly (`data.enum.recursive`,
`data.enum.no-recursion`, `data.enum.no-boxing`).

- **Struct values inline.** A struct value is inline, so a field
  write is one store. A program declares no `data` type; only a
  compiler-supplied data type is still a counted object with identity.
- **Blocks.** A type of more than `INDIRECT` (16) leaves, wider than one
  `v128`, is one leaf, the whole of its bytes (`Mem.gathered`), as rustc
  gives an aggregate `BackendRepr::Memory` and the emitter an
  `OperandValue::Ref`; a type that holds a block is itself one. Its fields
  keep their offsets (rustc's `FieldsShape::Arbitrary`), and code reaches
  a part by the part's own layout, never by listing the leaves above it.
  So a layout costs O(its own fields), and a chain that doubles its value
  at each of `k` steps costs O(k) layouts and O(k) code, whatever its
  2^k bytes. Where rustc's threshold is two scalars, hd's is 16: Wasm has
  as many locals as it needs, and an engine keeps them in registers.
- **No bound but the language's.** In linear memory a wide value costs
  only its moves, as in Go and C#: one `memory.copy` for a block.
  `types.limit.value-size` is the one limit. A signature too wide for
  Wasm values passes through the shadow stack (§23.29).
- **Niches** (`layout::Niche`, §23.14). A
  `bool`'s valid values are 0 and 1, a `char`'s 0 to `0x10FFFF`, a tag's
  its inhabited variants', and an address's every value but 0 (a thin
  reference, a boxed cell, a list's or a map's buffer, a string's bytes,
  a trait value's vtable; a function value's code slot and environment,
  a frame and a context have none). An enum spends the free values
  upward from the valid range's end: `char?`'s `.None` is `0x110000`,
  `bool??`'s are 2 and 3, `(*T)?`'s is null. A struct's niche is its
  fields' largest, which `univariant` puts at an edge. A variant's test
  (`layout::Is`) is one compare of the cell holding the tag or niche, or
  a range compare for the untagged variant beside several niche values;
  construction writes the variant's tag or niche value
  (`layout::variant_steps`). Zeros are a valid value of every type, but
  for a niche type not always the first variant. A part moved out of an
  enum's payload whose zeros would read as another variant writes its
  niche cell back to a value of the variant it left: the static empty
  buffer's address for a counted cell, which no count changes, else the
  last value of the valid range (`selfhost/src/emit/value.hd`).
- **Type-only.** Every rule reads the type's definition and the
  definitions its fields name, never a use, so a laid-out instance is
  valid in every program that reaches it.

### 23.4 Counted Objects

Every counted object is one allocator slot (§23.6), and its header is at
the slot's start:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 4 | the count: 32-bit, non-atomic, with no overflow check on wasm32 |
| 4 | 4 | the descriptor word: bits 0 to 15 the release glue's function-table slot plus one (0 for none), or with bit 15 set an owned-address mask (§23.43), bits 16 to 21 the borrow state (bits 16 to 20 the shared loan count, bit 21 an exclusive loan; [docs/compiler/ownership.md](ownership.md#the-mechanism-in-detail)), or the kind of a string's buffer (§23.15), which no loan ever holds, bits 22 and 23 the collector's color (§23.28) and bit 24 its frame flag, bits 25 to 29 the allocator class; bit 30 set while the object is a cycle candidate, bit 31 when its type is cycle-capable (§23.28) |
| 8 | the payload's size | the payload: the fields, or a buffer's header and elements |

- A reference to a whole object is the payload's address, slot + 8, so
  its fields read at constant offsets with no lookup; the header is at
  `address - 8`.
- **The descriptor word** identifies shared release glue, not a nominal
  type record. Its low 16 bits are the glue's table slot plus one.
  Release glues take the function table's first slots (§23.8), so the
  field bounds only the count of distinct glues and their checked
  aliases: at most 65,535, which the link asserts. A session
  extension's glues follow the table it inherits, so there the inherited
  length counts too. A layout whose counted parts are all known
  addresses keeps no glue: the field holds their mask (§23.43). Six bits
  are the borrow state, three the
  collector's state, five carry an allocator class, and the top two are
  collector flags. Every update of one field is a read-modify-write that
  keeps the others. Every block is header plus payload, so a
  cycle-capable type's object takes the same class as any other.
  The allocator supplies the block size. An interior reference finds its
  block through the page table, then runs that block's glue. Types with
  identical layouts may share the descriptor and have no stored type name.
- **Immortal objects.** A literal or constant object lives in static
  data, below the heap, with a count word of 0. `retain` and `release`
  (std.rt.alloc) leave an address below the heap alone, and
  `retain_known` and `release_known` leave a zero count alone, so no count
  ever changes it and it is never freed. As its count is never 1, a write
  that needs the only reference copies it first.
- **Release glue** is one function per type layout, shared by types with
  the same layout, iterative for a recursive type; trace glue exists only for cycle-capable types.

### 23.5 Interior Addresses And The Page Table

A reference is one `i32` address, which may point at a field or an
element. Reading through it
needs only the address; a count update finds the object's slot through
the page table:

1. `page = address >> 16`, `entry = page_table[page]`.
2. A class span: resolve a later page to the first page, then
   `slot = span_start + ((address - span_start) / size) * size`.
   Division uses `ceil(2^48 / size)` and a 48-bit shift. Offsets below
   2^18 give an error below 2^-30, less than the minimum remainder gap
   2^-15; the product fits in 64 bits.
3. A large run: the entry names the run's first page, whose start is the
   slot.
4. A static or free page: no count; static pages are immortal, and a live
   reference never points into a free page.

The page table is an array in memory 0 whose base and length are allocator
globals. Upward from its base come 256 words (1024 bytes) that hold each class's first
span with room, its ready blocks (§23.6), and the sizes and reciprocals of
the classes, and then one entry per heap page, a word. Downward from it comes
one record of four words (16 bytes) per heap page, which holds a class span's
state (§23.6), so a page itself holds blocks alone. An interior address reads
the entry, and a free whose class is known the record. The table starts at
one page (3,225 heap pages, 201 MiB) and moves to a larger run when the heap
outgrows it.

| Entry, top 2 bits | Low 30 bits | Page |
| --- | --- | --- |
| `00` | 0; 1 to 3 for a free page that is kept for some blocks (§23.6) | free: in the page pool, or never allocated |
| `01` | the size class, 1 to 43; 0 for a static page | the first page of a class span, or static data |
| `10` | the run's page count | the first page of a large run |
| `11` | the span or run's first page; bit 29 is set for a large run | a later page of a class span or large run |

### 23.6 The Allocator's Geometry

The allocator is hd in `std.rt.alloc`, the refcount study's §6
`sc` grown into a real allocator:

- **Size classes**, 43 of them, sizes in bytes including the header: 12
  to 40 in steps of 4, 48 to 128 in steps of 8, then 160, 208, 256, 320,
  400, 512 and so on to 32768, about 25% apart. A block starts at a multiple
  of 8 when its class's size is one, and of 4 else. A value aligned to 8 has a
  size that is a multiple of 8, and so has its block. On Wasm64 every size is
  rounded up to a multiple of 8. No object stores its
  size: the page table identifies the class.
- **Spans of one class.** Classes through 2048 bytes use one page;
  medium classes use four pages, keeping unused tail space at or below 12.5%.
  The span's record in the page table (§23.5) holds its class, its free
  list, the next and previous pages of its class's list, and its counts: the
  blocks made so far, and the live blocks less one, in one word, so that the
  sign of the word alone tells a free that the span is empty or was full. A
  freed slot goes on its own span's free list at once.
- **New blocks by 4 KiB.** When a small class's head has no free block,
  `refill` makes all the blocks that start in the same 4 KiB as the next one,
  and they become the class's ready blocks. The system gives memory by 4 KiB
  or more, so this touches no page that one block would not.
  `rt:alloc_class`, the inline allocation of an object of a known size, makes
  the next block alone instead: its address does not wait for a load from the
  block before it.
- **The list of a class** holds its spans with room, and its first one, the
  head, serves every allocation. A head that fills leaves the list, marked
  full, and its next free puts it back behind the head. So a free changes the
  block and one record, and the blocks of a page are given out together,
  whatever the order they were freed in, as with mimalloc's free list per
  page. The head of a small class hands over its whole free list at once, as
  the class's ready blocks, which its live count includes from there. So an
  allocation pops one and leaves the record alone, and blocks freed meanwhile
  gather in the record for the next time. A medium class has no ready blocks,
  so that its empty spans return to the pool. A span whose last block goes returns to the page pool
  at that free. A small class keeps its head even when it is empty: the
  head's live count is one too high, so that the free needs no test for it.
- **Lots.** Class spans take their pages from lots of 16 pages, so that
  they do not cut up the room that large runs could grow into. A free page of
  a lot says whether it was ever used. A class's second and later spans go on
  pages that were used before, whose memory the process already has. Its first
  span goes on a page never used, if there is one, because such a class may
  need only the first few KiB of it. Lots whose pages are all free go back to
  the pool when a large run finds no room. Threads that share a heap use no
  lots.
- **Large blocks** (over 32 KiB) are runs of whole pages, first fit from
  the pool's runs, coalesced with free neighbors on free; every page of a
  run points at its first (§23.5). Search skips occupied prefixes after
  growth. A failed search caches the end of a prefix with no fitting run;
  requests at least that large reuse it until any page returns to the pool.
  Smaller requests retain access to earlier holes. Table relocation also
  invalidates the proof, since it frees the old table's pages. When no run
  fits, one that starts in the free pages at the heap's end adds only what it
  lacks.
- **Growth in place.** The growth of a list, a map, a byte buffer or a
  text over 32 KiB first asks `extended`: the run takes the free pages behind
  it, and the last run the heap's next ones. So a large list that doubles is
  not copied, and holds no second run while it grows. A run that cannot grow
  where it is moves once, to where many free pages follow, or to the heap's
  end, where up to half of the allowed room stays free for it. That room costs
  address space only, as nothing touches it: all of it together is at most the
  heap's used pages and 16 MiB. A heap that can grow no more gives those pages
  to any block. Threads that share a heap keep no such room.
- **What the optimizer knows of it.** `extended` has the decorator
  `@allocator(.Extend)`: it changes no memory that the program can see, and
  its answer says whether the caller's buffer now has the capacity. So a loop
  that reads one list and pushes to another keeps its cursors (§23.17).
- **Threads** (`module.rt.thread.alloc`). The allocator's state is
  runtime storage, so each thread's instance has a heap of its own over
  the pages it grew, with no lock on any path. A registry, made by the
  first allocation, records each page's owning heap (a `u16` per page)
  and one record per heap. A block freed from another heap goes on that
  heap's list, a lock-free push, and the owner gives the list back before
  it takes a page (`drain`). `block_of` and `block_bytes` read another
  heap's blocks through its published table, whose old copies a move
  leaves in place. A thread's heap retires when its work returns, and the
  next thread to start adopts it. Every such branch is under the build
  constant `threads_reachable()`, so a program that starts no thread
  builds to the same code and data.
- **No zeroing.** Every object is initialized by its constructor before
  anything reads it, and only the collector scans, and only initialized
  objects.
- **Reachable code only.** A program links only the allocator functions
  its code reaches. When none of them writes
  the allocator's bindings, its init does nothing, and `hd.init` leaves
  it out (§15.4).

### 23.7 Strings, Lists And Maps

- **Strings** are views `(address, length)` of valid UTF-8 inside a
  counted byte buffer, or inside static data for a literal. A slice is a
  new view with no allocation; it counts the buffer through the page
  table only when stored. **Every empty string
  is one static value**: its address is one fixed static location and its
  length 0, never counted, so a view one past a buffer's end can never
  reach the next object's count. Slicing to length zero yields it.
- **Lists and maps** are std structs, laid out as any struct (§23.14):
  `List[T]` is a `Buffer[T]` and a length, `Map[K, V]` a `Buffer` of
  slots, its counts and its seed (`lib/std/collections`). A `Buffer` is
  a raw room: the address of one block that `std.rt.room` allocates
  with a count of 1 and no release glue, and its capacity, which
  `std.rt.memory` reads and writes; the collection's `Drop` drops its
  elements and frees the block. Neither is counted or copied: binding, passing or storing one
  moves it, and `.clone()` copies (§23.17).

### 23.8 Closures, `dyn` And Vtables

- **The function table.** Every function called indirectly (a vtable
  slot, a closure's code, release and trace glue) has an entry in one
  Wasm table, filled by an active element segment; a call is
  `call_indirect` through the entry's index. Release glues come first,
  in the order the bodies name them, so the descriptor word's 16-bit glue
  field (§23.4) holds any glue's slot; vtables, closures and cold helpers
  follow, with no limit but Wasm's. In a native program the table lies at a
  fixed offset from the heap, eight bytes an entry, and a call through it
  loads the code's address and compares neither the index nor the type: only
  the link gives an index out, by the type of what holds it (`TYPED` in
  `selfhost/src/low/program.hd`). A checked build, a REPL session and a Wasm
  file that the native engine runs keep both comparisons.
- **A closure** is one address: a counted closure object holding its
  code's table slot at offset 0 and the captures inline after it, or the
  code's static object (count 0) when nothing is captured; each closure
  literal's object layout has its own descriptor, whose
  release and trace know the captures. A closure whose value never
  outlives its maker's frame (a
  `ClosureToFn` whose evidence says so, an `EnvOf` in the frame in the link's
  copy; `pkg.own.frame` rule 8)
  is the same object in a slot of that frame, with count and descriptor
  words zero. The link's copy states no count of it
  (`selfhost/src/memory/lent.hd`), and a callee's count skips it as a static
  object's; its captures are stored with no count, and the ownership
  passes keep the captured locals alive over every use of it (as Swift's `partial_apply [on_stack]`).
- **A `dyn Trait` value** is `(data, vtable)`. The data is always one
  counted address (the value itself, or a box of it, §23.19), so dropping
  a `dyn` releases its data with no knowledge of the type: the release
  and, later, the trace are the data's own descriptor's (§23.4). A
  vtable is a static record of the method slots in the trait's declared
  order, then each direct supertrait's vtable address. A closed program
  keeps a slot only for a method some call through a trait value names
  (`Collected.slots`, docs/compiler/back-half.md §13.5), for host
  providers and handles too; a REPL session keeps every slot. `Inspectable`'s
  `runtime_type` slot answers the type's identity (§15.2's `TypeId`).
- **Providers** are trait values, passed as `(data, vtable)` pairs in key
  order (docs/compiler/back-half.md §13.18).

### 23.9 Globals, The Entry Wrapper And The Host

- **Module storage** (top-level bindings) is one Wasm global per Wasm
  value of the binding's layout, set by its group's init function (§15.4).
- **Runtime state** (the panic flag, the woken flag, the
  forbidden-context counter) are `i32` globals; the wake table and the
  candidate buffer are counted buffers in memory 0.
- **Exports and imports** are `hd.init`, `hd.poll`, `hd.wake`,
  `hd.x` (memory 1), `hd.cancel` for a scenario, and the `hd:rt`,
  `hd:prim` and capability imports of crates/hd_host/DESIGN.md
  §17.2.
- **Panics** call a stub that writes the report through `hd:rt` and
  traps (§15.5); a message literal is copied straight from static data to
  the exchange buffer.
- **Sections.** `hd.lines`, `hd.positions` and `name`
  (§15.5, §15.9) map panic frames to source locations.

### 23.10 Runtime Component Boundaries

The implementation units are listed in §23.1. Conformance fixtures live
in `spec/conformance/`, with runtime-unit fixtures in
`crates/hd_driver/tests/std_rt/`. The root `KNOWN_FAILURES.tsv` records
issue-backed exceptions; there is no per-backend rollout pass list.

### 23.11 Scalar Instruction Emission

- **Values in locals.** Each TIR instruction's value gets fresh Wasm
  locals of its layout, a TIR local owns the locals of its own, and a
  constant is an immediate. Wasm's structured control does the rest: a
  `Match` is one block per arm around its decision tree, whose `ToArm`
  branches out to its arm.
- **Integer code** follows §13.15 of
  docs/compiler/back-half.md: the same checks, the same wrapping in a
  release build, the same panic messages. Which of these an operation
  does is in its TIR word (docs/compiler/tir.md, invariant 19).

### 23.12 Memory Intrinsics And Runtime Tests

- **`std.rt.memory`.** spec/lang/10-modules.md "Memory Intrinsics": plain
  hd declarations in `lib/std/rt/memory.hd` whose bodies are
  `@intrinsic`, with the `mem_` keys of `selfhost/src/resolve/intrinsics.hd`.
  The linear backend lowers each to one instruction on memory 0: a
  little-endian load or store at any address, `memory.size`,
  `memory.grow` with its `-1` read as `.None`, `memory.copy`, which
  allows overlap, and `memory.fill`. Only std can reach one.
- **Typed memory.** spec/lang/10-modules.md "Typed Memory": `Ptr[T]` is
  a plain struct of one address, and a `T` at it is laid out as a list
  element of `T` is (`layout::mem`). `size_of` is that layout's size and
  `offset` one multiply and add (`Em::ptr`). `read` and `write` reach the
  emitter as a `Read` and a `Store` of the place `[ptr %p]`: a read loads the leaves, and a `move` keeps the
  count they held; a store writes its value as an element store does
  (`store_src`) and releases nothing. `as_ref` and
  `as_mut` are the pointer's address (`Em::ptr_ref`), a short loan's
  origin when its holders allow (§23.20). A `Buffer[T]` is an ordinary
  struct of an address and a capacity, hd over these (`std.rt.memory`):
  its room starts with an 8-byte header reserved for a bytes-to-string
  transfer: a count word of 1 and a descriptor word of 0, then its values.
  While the buffer owns the room, neither it nor an element reference
  changes that count word (`std.rt.memory::room`).
  `Drop` and `grow` call `free_room` with the room's byte size, which
  returns the raw block through `free_sized`: straight to its page up to
  2048 bytes, else by what the page table says of it; no reference-count
  decrement controls that free.
  The collector's `hold_room` defers it while tracing (§23.28).
  Reference dependencies keep the owner live (§23.20).
  A string's bytes are its address, and a new string is a `Str` block,
  or the static empty string for no bytes.
- **Hooks only.** A type whose values hold no counted address but
  implement `std.rt.Drop` (a `List` of scalars) is still counted
  (`layout::counted`), so the ownership passes and the parameter
  convention treat it as owned and released, and its release shim runs
  the hook in place, where the value lives (`pkg.layout.shims`,
  as Rust's `drop_in_place`). A reference to such a value is never
  promoted to its value (`layout::holds_drop`, §23.40), since that would
  bind it twice.
- **Runtime modules are std's.** The resolver (`resolve/use_roots.hd`) refuses a use of
  `std.rt` or a module under it from any package but std, as
  `std-only-use` (`module.rt.std-only.error`).
- **The unit `std.rt`.** `lib/std/rt/`'s modules see only `std.core`'s
  prelude row (`module.rt.core-prelude`), and root std modules may use
  them. The entry glue `std.rt.entry` (the
  virtual `rt/entry/mod.hd`) and the checked runtime (`rt/checked/`,
  `rt/checked_report/`) use root modules, so each is a unit of its own
  above the root. The driver reaches `std.rt.entry` and the allocator's
  unit for every program, whatever the program uses; emitted code calls
  the runtime by name.
- **Test programs.** Tests export `hd.test.init(N)`, module `N`'s
  inits, and `hd.test(N, ctx)`, case `N`'s entry poll with the suspension
  protocol (§23.21). The inits come in units, one per module cycle, each
  named once, in run order (the runtime's first, then the global ready
  order). Static data holds the unit graph: each module's root units and
  each unit's direct dependencies. A unit's dependencies have lower
  numbers, so `hd.test.init(N)` marks the module's roots, then each
  marked unit's dependencies by a descending sweep over a byte per unit
  in static memory, and runs the marked units in ascending order through
  the unit dispatch: a call costs O(units + edges), the module is linear
  in modules plus uses, and no chain of modules nests a call.
  `hd.test(N, ctx)` and the unit dispatch each go by a `br_table`, so an instance's
  exports, which every instantiate builds, are constant in the case count.
  Over more than 256 arms (`selfhost/src/emit/rt/entry.hd`) a dispatch is a tree of
  functions of at most 256 arms each, as LLVM splits a large switch into
  a tree of tables: a level picks its part by a shift and passes it the
  rest by a mask. An engine's optimizing compile of one function is
  superlinear in its arms; the tree costs a case one call per level.
- **The hd tests.** `crates/hd_driver/tests/std_rt/` holds std's own hd
  tests of its runtime modules. The conformance runner adds each file to
  std's sources and runs its cases on the linear backend, on the engines
  of its mode (`selfhost/src/conformance/std_tests.hd`). It runs the
  `tests:` block of each other module of std the same way.

### 23.13 Allocator Integration

- **`std.rt.alloc`.** `lib/std/rt/alloc.hd` is the allocator of §23.5 and
  §23.6 in hd over `std.rt.memory`: `alloc(size)`, `free(address)`,
  `block_of(address)`, the page-table lookup of an interior address, and
  `block_size(size)`. Its module bindings track the page table, heap limits
  and free-page search state. The first `alloc` grows a page for the table and
  marks every page before it static.
- **Pages it does not own.** The heap can grow under it through `grow`.
  Each time it grows, it marks pages grown since as static and never
  hands them out.
- **Runs.** A run is taken first fit from the lowest page that may be
  free, by scanning the table for free entries; a freed run's entries
  become free, so neighbors coalesce with no merge step. The scan costs time proportional to the pages before the first fit.
- **Division.** The class-size division is the reciprocal table of
  §23.5; see §23.30.
- **Tests.** `crates/hd_driver/tests/std_rt/alloc_tests.hd` exercises
  allocation, free, reuse, interior lookup, large-run coalescing, and
  pages another part of the program grew, on both engines.

### 23.14 Inline Aggregate Layouts

Aggregate layouts come from `selfhost/src/emit/layout.hd` (§23.3); `selfhost/src/emit/value.hd`
lowers their instructions.

- **One walk, two forms.** `layout::mem` gives a type's values as leaves,
  in the order its locals hold them, each with its offset and width in
  memory, and its size and alignment. Locals and memory never disagree, so
  moving a value between them is one load or store per leaf. A block
  (§23.3) is one leaf: a load gives its address and a store copies its
  bytes.
- **Blocks in a body** (`emit/indirect.hd`). The bytes at a block's address
  stay as they are for as long as the value is read. Two passes over the
  link's copy of the body say where they are, so a backend only translates.
  `memory/homes.hd` gives each local of a block type a storage row: a home,
  a slot of the function's frame; for a parameter that the body only reads,
  its caller's memory (rustc's `LocalRef::Place`); or the place that the
  local only names a part of. `memory/reads.hd` marks each `Read` that names
  the bytes where they lie, since nothing can write them before its last use
  (rustc's `OperandValue::Ref`); any other copies them once to the frame.
  `memory/verify.hd` checks both in a build that verifies its code: no
  statement writes the bytes of a marked read before a use of it. A
  literal, a branch or a call whose value heads for a place writes it there
  (destination-passing style, as in GHC and MLIR), so a nest of literals
  writes each byte once: `memory/built.hd` gives each such value a row that
  names the place, which is the function's result, a local, bytes of its
  own or a part of another such value, and says whether all of a literal's
  bytes are known. The emitter folds the parts' offsets and copies a known
  literal from static data. The verifier checks that each way through a
  branch or a scope fills the place. A direct call takes the address its
  result goes to, as `sret` does. Code is constant for each value, field
  and call.
- **Structs and tuples** are their fields' values: a literal pushes them,
  a field read picks some, and a copy-update rebuilds the value from the
  source's values and the replacements. The checker writes a struct's
  field as a copy-update of the place (§15.2), so nothing stores into a
  struct value.
- **Enum layout.** hd lays an enum out as rustc's `layout_of_enum` does on
  wasm32. (1) Struct and payload fields are ordered as `univariant`
  orders them: largest alignment first, the largest niche at an edge.
  (2) The only address niche is 0, Rust's rule, on every target; unused
  addresses below `STATIC_BASE` are not a niche. (3) Niche values always
  extend the valid range upward from its end: no prefer-zero, no -1, no
  `bool` exception. Sizes match rustc; some niche values differ (`char?`'s
  `None` is `0x110000`, where rustc 1.97 uses -1). (4) Locals hold one value per leaf, the rule below.
- **Enums**. In memory, the
  tag, then each variant's payload as one struct at one offset
  (`layout::Flat`), as rustc lays out a tagged enum: a `&` or `&mut` to a
  payload field is the enum's address plus the field's offset. In locals,
  one Wasm value per distinct leaf of every variant, never two leaves in one value: a `u8?` is two values, as Rust's scalar
  pair. Variants share a value where they have the same leaf at the same
  offset. A value the taken variant does not use holds the bytes that
  variant puts there, as a load from memory gives it
  (`layout::variant_steps`), so the values store in any order with no branch
  on the tag, and a store writes only those whose bytes no wider one holds
  (`outermost`), as LLVM copies an enum by its widest scalars. Every counted
  address is a whole value.
- **Decisions come made.** The last pass over a body, `lowering`, writes
  each decision as the backend translates it, one instruction at a time
  (`selfhost/src/opt/decisions.hd`), as rustc lowers a match to one
  `SwitchInt` before codegen. A chain of `SwitchTag`s on one value is one
  switch that names each variant once, a match that only picks a constant
  is a tag map, and a chain or run of `==` tests of one integer that a
  table serves is a `SwitchInt` (`selfhost/src/opt/equal_chains.hd`). A
  side column says what one instruction cannot: the string tests that share
  what they read (`Body.text_tests`). A three-way comparison that is only
  tested is plain comparisons long before that
  (`selfhost/src/opt/three_way.hd`, `docs/compiler/optimizer.md` §1).
- **Matches on enums.** A `SwitchTag` branches once on the tag: two targets that
  only go to arms are one `br_if`. A single window of fewer than four
  entries uses direct comparisons for its non-default entries, following
  LLVM's default minimum jump-table size. The index is evaluated once.
  Larger decisions keep the `br_table`. A match through `&` on a whole enum read only
  to decide and bind parts loads the tag once and each arm's fields where
  the arm binds them, not every value first. Which
  values every use only decides on or reaches a part of is a per-body
  fact (`Facts::part_only`), one pass over the operands. Such a read whose
  enum stays as it is meanwhile is marked in the link's copy of the body
  (`READ_BY_TAG`, `memory/reads.hd`).
- **Matches that only pick a constant** (`selfhost/src/opt/tag_map.hd`).
  A value match whose arms are each a constant integer, decided by one
  such switch, computes its value from the tag with no branch, as LLVM's
  `SimplifyCFG` folds a switch feeding a phi of constants: one value is
  the constant; two are a `select` on one variant's test or a bit of a
  mask of the tags; more are `c + tag * d` or a shift of a 64-bit bitmap
  of the tags' values. A match of more values than that keeps its
  `br_table`.
- **Nested matches on one cell** (rustc's `SwitchInt` of a `Discriminant`).
  An enum and the enums nested in its untagged payload share the niche cell,
  so in the link's copy of a body the decision's `SwitchTag`s on them are one
  `SwitchInt` of that cell (`selfhost/src/memory/shared_cell.hd`). Values
  whose code is the same (a value switch's constant `else`s) are its default.
  The emitter (`selfhost/src/emit/decide.hd`) writes a `br_table` on `cell - min`, as
  LLVM lowers a dense switch to a jump table, where it is no larger than
  a compare chain; else the chain, the target most values select last.
  The three entries for `i32??` on value 0, `[Some(None), Some(Some x),
  None]`, use direct tests by the same minimum-size rule. Like rustc, hd
  lowers `a < b` on `Ordering?` to one compare. Through `&`,
  a payload enum is read in place too and reuses the loaded cell.

### 23.15 String Emission And Host Primitives

String operations are emitted by `selfhost/src/emit/text.hd` and runtime helpers
(§23.7).

- **Three kinds of view.** A literal's bytes are static data. A built
  string's bytes are a string buffer, `rt:str`: an 8-byte header, which
  reference counting uses, then the bytes; the view's address is the
  payload's. A string made from a `List[u8]` takes over the list's room,
  which has a string buffer's shape (§23.17). Every empty string is the one static empty value, address
  `EMPTY` (the first static address) and length 0: an interpolation or a
  concatenation with no bytes, an empty slice and an empty host result all
  give it, so no empty buffer is ever allocated.
- **Continuations.** Bytes never change and a view has its own length, so
  two strings may share a buffer when one starts with the other. `a + b`
  asks `text_after` (`lib/std/rt/tail.hd`) for a string that starts with
  the bytes of `a`: when `a` ends where the buffer's shown bytes end and
  the rest fits its room, that is `a`'s own address with one count more,
  whoever else holds `a`; else the bytes are copied to a new buffer. A
  buffer's kind is in its descriptor word: one from a continuation is
  `JOINED` and exactly as long as its string, and a continuation of a
  `JOINED` or `ROOMY` string makes a `ROOMY` one of twice its length, with
  two address words before the bytes, the end of the shown ones and the
  end of the room. So `a + b` alone wastes nothing, and a string built
  piece by piece copies each byte a constant number of times in any form
  and wherever it is held: an element, a map value, an argument or a
  fold's accumulator. A second continuation of one string finds its room
  taken and copies. SpiderMonkey's extensible strings and Go's `append`
  share buffers in this way. Cost: one page-table lookup a concatenation,
  and none for a left string of up to 32 bytes, which is copied at once.
  Counts are not atomic; a string that crosses to another task's thread
  while shared is copied, so no two threads continue one buffer.
- **Kernels.** A concatenation (`+`, the emitter's `concat` in
  `selfhost/src/emit/text.hd`) sums its parts' lengths and copies each part
  with `memory.copy` behind the first, which `text_after` places; one part
  is itself. An interpolation that starts with a string does the same
  through `StringBuilder.value_after`. After a literal, both allocate once
  and copy every part. `s[i]` and `bytes_at` check the index and load a byte.
  `bytes_slice` checks `start <= end <= len` and makes a view of the same
  bytes, with no copy (`module.string.slice.shared`). `cmp`, `partial_cmp`
  and `<` compare bytes in order, a prefix first (std's `string_order`,
  `lib/std/cmp.hd`). Integer
  text is written backward into a 20-byte string buffer and is its tail.
  `char_scalar`, `char_from_scalar` and the float bit casts are inline.
- **Scans.** `bytes_index`, `bytes_index_pair`, `bytes_index_set` and
  `bytes_mismatch` call the functions of those names in `lib/std/rt/scan.hd`,
  which are hd over `std.simd`, so each backend compiles the same source. A
  scan compares 16 bytes a step while 16 remain, then the view's last 16 with
  the lanes before the start shifted out; a view under 16 bytes goes byte by
  byte, or in overlapping words for `bytes_mismatch`. No load leaves the
  view. A set looks each byte up in its 32-byte bit table: with one swizzle
  when it holds ASCII alone, else with two. `rt:str_eq` (equal lengths, then
  no mismatch before the end) and std's `string_order` (the bytes at the
  mismatch decide, else the lengths) use `bytes_mismatch`. A release loop of any
  source over bytes or numbers is run by vectors on TIR ([optimizer.md](optimizer.md)).
- **Host primitives.** Float text, `to_fixed`, `lower`, `upper`, float
  parsing and the snapshot hook are `hd:prim` imports. A string argument goes into the exchange buffer at 0, its
  length the parameter; a string result comes back there in the host
  codec, its LEB128 length then its bytes, and the import answers the
  encoding's length, so the bytes are what follows the prefix. One
  primitive takes at most one string, since the buffer holds one.

### 23.16 Counted Values And Cleanup

The ownership passes (`selfhost/src/own`, docs/compiler/tir-v2.md, "The
ownership passes") decide every count of a body; `selfhost/src/emit/own.hd` lowers
their decisions and decides none itself. A count of one address is a
count call; any other count calls its type's retain or release shim, a
lowered TIR body per type (`pkg.layout.shims`, as rustc's
`drop_glue::<T>`), which counts the type's own fields and calls the
shims of the parts that have their own. A block's shim takes its address
and counts its parts where they lie. The optimizer drops a count of an
address in static data, which has no count, but keeps one of a block
there (`Of.Place`), whose parts may have some. A heap object's release glue
(`emit/rt/glue.hd`) releases its payload the same way.

- **Runtime roots.** The driver collects the runtime functions and runs
  their initializers before allocation. Linking retains only reachable
  code. `rt:new` initializes the counted header and payload (§23.4).
- **The header.** The count and descriptor word follow §23.4. Release
  glue is shared by layout; allocator and collector flags occupy the
  remaining descriptor bits.
- **Counts through any address.** `retain` and `release` find the block
  through the page table (§23.5), so a string's view and a slice count
  their buffer, and static data, which is in no block, is never counted:
  literals and the empty string need no check.
  An address below the heap's first page (null, or static data, which
  precedes every page the allocator takes) returns before the lookup.
  `release` hands back the block at its last count; `rt:release_ref` then
  calls the descriptor's glue on the payload and frees the block. A
  block whose descriptor names no glue (a string's bytes, a box of
  numbers) is freed in `rt:release_ref` itself, with no drain call; in
  an acyclic module a known address's count is inline there too, with
  no call of std's `release_known`.
- **Which values count.** `layout::counted` says whether counting a
  value of a type does anything: a counted address in it, through inline
  structs, tuples and enum payloads, or a `Drop` hook. Its shims retain
  or release those parts. Closure environments, owning trait values and
  suspension frames follow the same ownership model.
- **Every body is the passes' output.** The driver runs the passes over
  each body, the ones collection generates included (a function
  reference's call body, `pkg.mono.program.adapter_call_body`, among them); the
  backend runs none. A body with a `use` read, which no pass decided, is
  refused as unsupported.
- **Reads, drops, stores.** A `Read` copies (a count of its own), moves
  (the place's count, and zeros left in what it read) or borrows (no
  count) as its mode says. A `Drop` releases a value or a local and
  zeroes it, so a later drop of it releases nothing. A value moves into
  the one use that consumes it (`Body::takes`, `take` in `pkg.emit.own`), which zeroes it once read (`Em::settle`). A `Store`
  takes its new value (moved in, or counted) before it releases the old
  one.
- **One exit.** A function that holds a counted value runs its body in a
  block: a return stores its result, with a count for the caller, and
  branches out; after the block, the function releases its sub-body's
  exit set (`Body::exit_drops`), the locals that may still hold a value
  there. A place never stored, or already dropped, holds zeros, which
  release as nothing.
- **Glue for what the generic body cannot see.** Emission still adds
  counts where the lowering or the instance differs from what the passes
  saw: a list push and a map store move their value in, as a
  `Store` does (the passes count them as consumers); an `@intrinsic` call
  is lowered in place and lends every argument, so the passes pass them
  lent (`passes` in selfhost/src/program/calls.hd); a parameter its caller lends takes one on entry
  when the body owns it (its sub-body's exit set lists it), while one the
  borrow pass left unowned takes none, and an instance that receives it
  owned (a type parameter's) releases it by its stated exit `Release`
  (`pkg.own.counts`); and a cancelled suspension point, an edge the
  TIR does not have, runs its cancel block (`Body::cancel`: the
  `Release` of each value it holds, then the cleanup suites around the
  point and a cancelled `Return`) in its cancellation branch.
- **Moves of parts, taking references, borrows.** A `move` read of a
  part takes the part laid out in its root's locals (`Em::part_slots`:
  struct, tuple and newtype fields and enum payload fields), whose locals
  a `Drop` of that part releases and zeroes too (`Em::own_drop`). A
  part at no such place at this instance, such as an open value's part,
  is read as a copy; the move pass then keeps the
  root's whole `Drop`, which releases it. A `Ref` that takes its local's
  count (move's rule 4) is the cell's address with that count, and zeroes
  the local; where the reference is no cell's address (a trait value's)
  it counts as any reference and the local is
  released after it. A `borrow` read of any place takes no count
  (`Body.lent_values` lists it) and lowers as a copy's
  read would. A local
  a borrow is stored into (a binding local) holds no count:
  `selfhost/src/memory/lent.hd` takes out what its stores count and release.
- **What the emitter still decides.** Three choices read the instance's
  layout in the emitter:
  - *A type parameter's value parameter* is owned by the passes
    (`passes` in selfhost/src/program/calls.hd): an instance that makes it a value moves the argument
    in at its last use; a direct call to one that makes it a reference
    lends the argument in TIR (`passes` reads the instance's type), so
    its own `Drop` releases it. A trait call at a closed receiver is read
    the same way: its impl's instance, the base's for a derived newtype
    impl, or a trait value's slot. An instance's body names every callee's instance
    (invariant 24), so the summaries decide alone. Collection puts once
    how each call passes each argument and what each instance receives
    lent on the call (`CallTarget.lends` of `selfhost/src/mono/program.hd`)
    and the instance, as Swift SIL fixes `@owned` and `@guaranteed`
    on each apply operand before IRGen: emission reads only those.
    The link takes back what that costs where it can, in its own copy of
    the body (`selfhost/src/memory/borrows.hd`): a
    function parameter an instance receives borrowed, which the body never
    stores, addresses or captures, and whose every read of all of it lends
    or is an argument a direct callee borrows at this instance too, takes
    no count on entry and none at those reads (`hash_of(a)` for `a: &T`,
    or `notify(c)` forwarding `c: C` at `C = &Channel`): the reads become
    `borrow` reads, and the parameter's drops go.
  - *The last part of a value* (`R_LAST_PART`): elaboration opens the
    `Drop` of a value whose other counted parts moves took before it in
    its block into the drop of the one part left (docs/compiler/tir-v2.md,
    "Partial moves"). That drop tests no variant on the way and ends the
    value. A drop with more left is one call of the whole value's glue,
    the taken parts being zero.
  - *A lent reference* (`REF_LENT`, `[*$p .f]` into what a lent
    parameter refers to) joins `Em::loans`: it takes no count where the
    referent is physical.
- **Places rooted at the local** (docs/compiler/tir-v2.md, "Places";
  docs/compiler/tir.md, "Places rooted at the local"). The checker names a place from its local through every step
  (`Read [*$0 [%5] .x]`, `Store [$0 [%1]] v`, `Read [*$0 .grid [%1] [%2]]`),
  not each base read into a value first. A place rooted at a local with
  an element or a variant
  among its steps, or a dereference after its first step
  (`Em::rooted_at`), goes through one walk
  (`selfhost/src/emit/place.hd`) from the local's value. A place rooted at a top-level
  binding takes it too when it has a step other than a field, or is read
  through fields, starting at the binding's static slot or at its Wasm
  globals read into locals; a store into or a reference to a binding's
  fields keeps the old lowering. A field picks its part (in
  locals, or an offset in memory), a variant its inline payload field,
  a dereference of a data
  value the object's field. No lowering writes an element step, so the
  walk reports one as an internal error: a collection element
  is the referent of an `Index` or `IndexMut` call's result. A dereference
  of a thin reference goes on at its referent's address, and a field or
  payload step adds its offset. A `Read` then loads only the leaves the place
  names (copy or borrow as its mode says; a `move` reaches the walk only
  for a part at no place of its root's locals, read as a copy); a
  `Store` stores them, counting the new value before releasing the old;
  a `Ref` is the address of the last element's slot or the last
  dereference's referent, then the fields after it, as a `Ref` of that
  head lowers. A place that ends with a
  dereference of a reference followed by fields only reads, writes or
  addresses the referent as `[*%r .x]` does (`Em::read_part`). So `bodies[i].x` loads one
  field (§23.31's "Read the selected field" is the meaning of the place).
- **Bounded memory.** `crates/hd_driver/tests/std_rt/count_tests.hd`
  repeatedly builds strings, chains of nodes and enum payloads, checking
  that the heap stays bounded.

### 23.17 Lists And Maps

`List` and `Map` are ordinary std types (§23.7), so no emitter or
runtime code knows them; their operations are hd in
`lib/std/collections` over `std.rt.memory`.

- **Building.** The checker writes every literal, comprehension, tuple
  rest and variadic tail as `FromListLiteral` or `FromMapLiteral`
  calls (`selfhost/src/check/literals.hd`), and a host decoder
  builds a sequence through `FromListLiteral.literal_extend_run`, whose
  `List` impl takes a whole decoded room into an empty list with no
  copy (`std.rt.room_of_run`).
- **Strings over lists.** `string_from_bytes` moves the list's buffer
  into the string (`take_text`); `string_to_bytes` is one list of the
  string's length and one copy (`append_text`). `StringBuilder` is the
  same pair over a `List[u8]`.
- **Task lists.** `join!` and `race!` over a list keep the list and lend
  it to the frame with the tasks' address and count (`&mut tasks, base,
  len`); the borrow keeps the list alive and unmoved for the frame's life
  (`ref.dep.call`), and the frame polls the tasks in place and holds no
  count (§23.21). An `all` frame's results are one std room that
  `all_list!` adopts as a list.
- **The map seed.** `map_hash_seed` is `std.rt.text.map_seed`: the host's
  recorded `hd:rt.hash_seed` mixed with a per-run counter, so a replay, which supplies the same run seed, iterates maps in the same order (`std-hash.map.foldhash-fast`).
- **Cold calls.** The panics that format a string (`rt:panic_str`,
  `rt:panic_with`), the exchange buffer's growth failure in `rt:to_buf`,
  and the collector's `collect` before an allocation and `visit` in a
  release (§23.28) are called through the function table
  (`Func::cold_helper`), not with `call`. V8 inlines no `call_indirect`
  by default, and without call feedback (`--no-liftoff`) it inlines
  small direct callees by size, so a direct call of a cold path would
  spend the caller's inlining budget. A table slot costs a few bytes
  per call site.

### 23.19 Closure And Trait Values

`selfhost/src/memory/environments.hd` writes each closure's environment in the
link's copy of a body: its fields, how each is filled, where it lies, and what
the closure's code reads of it at its entry (docs/compiler/tir.md, `EnvNew`).
`selfhost/src/emit/closure.hd` translates that, and calls of function values. Trait values use `dyn_value.hd` there, and the
link asks for their vtables in one job (`selfhost/src/tables/slots.hd`, §23.8).

- **Function values.** The address of a closure object whose offset 0
  holds the code instance's function-table slot; a capture-free value is
  the code's one static object (`fn_object` of `emit/code.hd`), count 0. A code
  instance takes the object first, then its parameters, then the
  providers of its type's row in key order, so a call of a value pushes
  them, loads the code at offset 0 and makes one `call_indirect`, or a direct
  call when collection knows the closure (`KnownClosure`). A function
  reference (`double` as a value) is an adapter instance that ignores its
  environment and calls its target (`selfhost/src/low/adapter.hd`).
- **Environments.** One counted object per closure value, holding each
  capture inline: an immutable capture's
  value, with a count of its own, or a shared local's cell address. Its
  descriptor's glue releases the captures, so each closure literal's
  layout has its own release, as §23.8 says. A closure copied counts its
  environment once more; the environment goes at its last copy.
- **Cells.** A local that a closure shares (`CaptureMode::Shared`, one
  assigned after it is captured) lives in a cell: a counted object
  holding its value, whose address is the local's one Wasm value. The
  local's declaration makes the cell (a new one per loop iteration, so
  closures made in a loop each see their own, `flow.for.binding.fresh`);
  every later store writes the cell, counting the new value before it
  releases the old; a read copies the value out with a count. A shared
  `mut` parameter moves into a cell on entry. A capture reached before
  its declaration (a recursive reassignable local function's own name)
  makes a cell of zeros, which the declaration fills.
- **Immutable self-recursion.** A recursive `:=` local function's own
  binding is not an environment field. Its code reconstructs that value
  from its current function-table slot and hidden environment parameter.
  Entry liveness owns that value like a copied capture; a suspending cold
  constructor saves it in the initial frame. A nested closure copies the
  reconstructed value. Thus value-only captures form no cell/environment
  back-link. A reassignable `let` keeps its shared cell, as does explicit
  address-taking of the binding, whose address must remain stable.
- **Trait value references.** The four written forms above are `(data,
  vtable)` pairs. Their data word refers to the concrete object; erasure
  preserves its place (`trait.dyn.reference-contents`). Copying a counted
  reference retains its owner; a local reference borrows it. The vtable
  is static data: one function-table slot per declared method, then the
  addresses of direct supertraits' vtables. Each slot adapts the address
  to its method's receiver ABI and calls that instance. Widening loads
  the supertrait table along its path and preserves the data address.
- **Reference payloads.** `RefToTraitValue` preserves the source reference's
  address as the data word. A value receiver reads its ABI parts through
  that address (`SlotRecv::ReadThrough`); a reference receiver takes the
  address itself. `RefAsProvider` and `ProviderAsRef` preserve the provider's
  data/vtable pair, so repeated `$.use(K)` lookups identify the same
  provider (`req.ref.same-place`).
- **Inspection.** `TypeId` holds one canonical descriptor address,
  `Ptr[TypeInfo]`; the static descriptor contains the key and printable
  name, with no owned string counts. `TypeId::of`, a concrete value's
  `runtime_type` and the vtable's `runtime_type` slot return that address
  without allocation. Equality and hashing use descriptor identity within
  the compiled program; the address is not a cross-build identity.

  Recovery compares the recorded descriptor with the target's and
  returns a reference to the original place on a match
  (`trait.downcast.reference-identity`).
- **Identity.** `is` compares the places references identify (§23.20).
  A trait value reference carries that address in its data word;
  widening preserves it (`ref.identity.same-place`).
- **Providers.** `$.with(K=v):` evaluates `v` before entering its trailing
  block (`req.with.evaluated`). The block binds that provider to `K`;
  calls receive the nearest binding (`req.with.nearest`). Leaving the
  block restores the enclosing provider binding.
- **Iterators.** Collection cursors are std structs with no closure:
  `into_iter` moves the collection into its cursor, and `iter` or `&xs`
  borrows it (§23.17).
- **Bounded memory.** `crates/hd_driver/tests/std_rt/closure_tests.hd`
  calls function references and closures, shares a local between a scope
  and its closures, dispatches through counted and widened trait references,
  and makes closures and trait references in a loop, checking that the heap
  does not grow after a warm-up.

### 23.20 Reference Addresses

References are addresses; cleanup scopes and element
references keep their backing storage live, as described below.
TIR has no `Pin` instruction; collection buffers' reserved word stays 0.

- **References as addresses**. The checker names each
  reference's place in the TIR (`Ref` of a place: a local, a top-level
  binding, a place through another reference, or a
  list element, then a struct field path; `docs/compiler/tir-v2.md`)
  and each read, write and identity through one (a `Read` or `Store` of
  a place through it, `RefIdentity`), with no closure form.
  Local `&T` and `&mut T` and counted `*T` and `*mut T` use
  `TyData::Ref`. Their thin layout is one address (`layout::Kind::Ref`,
  `selfhost/src/emit/place.hd`), as in §23.5:
  - a local some reference refers to lives in a cell, made by the
    `Box` where its scope starts (`own::storage::boxes`), and
    the reference is the cell's payload address plus the field path's
    offset, so `&mut x` in a loop over a local declared outside it
    allocates nothing;
  - a top-level binding some reference refers to lives in a static slot
    of its layout instead of Wasm globals (`pkg.mono.bindings.slots`), whose
    address no count changes. A read of one that no code writes and that
    starts with a constant of one value is that constant, as is a read of any
    binding without a slot that has a constant for good (`Link.constants`), as LLVM's `GlobalOpt` reads one: before, one
    `xs.contains(&NONE)` made each read of `NONE` a load;
  - a local in a structure handle's body (kind `Handle`), which runs once
    per instance, lives in a static cell: a zero count word, then the
    value, which the program never releases (`Em::static_cell`), so a
    `Field`, `Variant`, `Members` or `Key` value is one static address;
  - a place through a reference is that address plus the path's offset;
  - a list element is its address in the buffer (below).
  A read loads the target's values from the address and a write stores
  them, moving in a value the store consumes and counting any other,
  before it releases the old. A struct field
  assignment through a reference is one `Store [*r .f]` of that field,
  without rebuilding its parent.
  The source reference evaluates once before the RHS. A compound assignment
  reads the old field before its RHS; both kinds store after the RHS,
  preserving changes it makes to neighboring fields through aliases. A
  page-table lookup can find an object's header from an interior address
  (§23.5); a local reference borrows its backing storage without retaining
  it, as described below ("References count nothing"). `is` compares
  addresses, and `identity_of` is no base, the address as the serial and
  no key. A reference to a trait value is that trait value, the data
  address and the vtable, as Rust's `&dyn Tr` is: `RefDyn`'s other block
  makes it, `&mut held` of a trait value is the trait value in `held`,
  and a provider installed behind a reference is that trait value
  (`RefAsProvider`). A local copy that a closure captured is a place in its
  environment, or in the task's frame that a suspending closure runs over,
  which holds its bytes beside the registers that hold its count: a local
  reference to one names those bytes, a counted one a new object holding a
  copy, and `&mut` to one stays refused. A suspending body's parameter a reference
  refers to has its cell from the start: the cold constructor makes it when
  a frame holds the arguments, the prologue when the body starts with none.
- **References count nothing** (model A,
  [docs/compiler/ownership.md](ownership.md#references-count-nothing), spec
  `ref.count.pointer`, `ref.count.local`, `ref.count.new-object`). A
  thin local reference is a plain address, which counts nothing: every
  enum payload sits at one offset, so a
  field or payload step only adds its offset. None owns what it names: a
  new object that a default argument refers to belongs to a local of the caller
  (`selfhost/src/tir/omitted.hd`). The ownership
  passes still track a reference as counted, so its `Drop`s stay, and keep
  what it points into alive until its last use (`selfhost/src/own/frame.hd`,
  rules 4 and 5). Its end is a `Drop` where the reference may own an
  object, and a `LoanEnd`, which only ends its loans, where its origin
  rules that out (`selfhost/src/own/loan_ends.hd`). A `&dyn` reference counts
  nothing either: the trait value it is made of borrows its
  source, whether a local reference converts (`RefToTraitValue`), a
  `&dyn` widens (`Supertrait`, whose read through the source borrows) or
  `$.use` lends the caller-held provider (`pkg.own.shape.dyn_view`,
  `provider_view`). A `*dyn` call result that one borrows is held by a local
  of its own type, which releases it.
- **Reference dependencies.** A local reference's place determines which
  backing storage must stay live, without taking a count. A list or map
  element reference is the result of `Index.index` or
  `IndexMut.index_mut`, which borrows its collection, so the borrow
  keeps the collection live; no buffer pin or owner word participates.
  A reference into a slot needs none because a slot is static (§23.38); one
  into a cell because the passes keep a cell local alive over every use of
  what may point into it (`selfhost/src/own/frame.hd`, the origin rule, and
  in a suspending body the frame holding the cell). Such a reference is a
  local reference (`&T`), which counts nothing; a count of a slot's
  address does nothing, as its count word
  is zero. A reference through a parameter's referent keeps the lent
  rule (`REF_LENT`): the caller keeps that referent alive for the
  call, and a result that holds one is counted where it is returned.
  **New objects.** A copy of a local no cell holds
  (`ref.expr.allocate`) is a new object whose one count the reference
  holds; it takes no other count, and its `Drop` frees it.
- **Cells made where their scope starts**. Each
  cell is made by a `Box` statement (`own::storage::boxes`) in the
  innermost block holding its local's declaration and every use, right
  before the first statement there that holds one, as Swift's SILGen
  emits `alloc_box` at the `var` after an early return; a parameter's
  stands at its sub-body's root and lowers in the prologue (a suspending
  body's in its cold constructor); a shared capture's arrives in the
  environment. The local's row names the kind (heap, frame slot or
  static, as `memory/by_value.hd` leaves it), so every use reads the local with no
  test (`Em::cell_of`), and the declaration only fills the payload. A
  `Box` in a loop ends the last round's box, or the value in a slot, when
  its declaration overwrites it. When a return, break, continue or await
  may run between the `Box` and the declaration (a match binding's other
  arms, `box_word::ZERO`), a payload a release reads starts clear, so
  that exit releases nothing.
  After known-null removes empty drops, `own::drop_flags` marks a slot
  with no remaining drop, exit, overwrite or capture as `L_UNREAD_SLOT`.
  If it stays a slot through storage settlement, only the value follows
  its header. No cleanup can observe the empty payload after a move.
  A slot initializes its count and borrow words where its `Box` makes it.
  A cell's value is followed by a drop flag for each path of it that owns
  something (`Slots` in `emit/cell.hd`). A slot that no closure shares has
  one only where a flag statement of its function names a part of it, as
  rustc's elaboration gives a flag only to a moved path: elsewhere the value
  is whole or gone. Then the slot has no flag, or the root's alone where its
  `Box` or its declaration may leave it unfilled, and its release is that of
  the value in place. The local's storage row says which flags there are
  (`selfhost/src/memory/flags.hd`), once a link knows which rows stay.
- **A reference at its local's last access**. `&x`, the
  address of cell local `x`'s cell with no field path, takes the local's
  count of the cell where move's rule 4 marks it (`Ref take`,
  `REF_TAKES`, docs/compiler/tir-v2.md, "Move"): the reference is
  stored as owned and the local is zeroed, and the pass deleted the
  local's `Drop`. Where the reference is no cell's address at this
  instance (a trait value's), it takes a count of
  its own and the local is released after it. The pass keeps the count
  for a cell a closure shares, every cell of a suspending sub-body (its
  frame saves the local, and a resume enters blocks in the middle), and
  `&x.field`, the cell's address plus the field's offset. `&Node { ... }`, which the checker binds to a hidden local, makes
  its node with no count change (`allocation/new-reference`);
  `hd_driver/tests/cases/counts/reference-*` hold the boundaries.
- **Cleanup scopes** reach the emitter already lowered: the first
  ownership pass (`selfhost/src/own/scopes.hd`) turns a `Scope` with
  suites into blocks. Its body's end runs a copy of each suite registered
  so far, last in, first out, and each way out breaks to a chain shared
  per target and registered count, whose end runs the suites and takes
  the jump. A suite copy's wrapper `Scope` has a `NONE` suites word
  (`Body::is_suite`): the emitter
  runs one that does not suspend as a forbidden context, and shields the
  suspension points of one that does (`using!`'s `dispose!`, §23.21).
- **Releases at last use.** A reference is released after its last use,
  not at the end of its block (§6.3 rule 5), so a counted value never
  waits for the function's exit (§23.16). Insertion places the `Drop`s
  (docs/compiler/tir-v2.md, "Insertion" rules 2 to 4): a value's after the
  statement of its home block that holds its last use, a local's after
  the statement of the innermost block holding all its accesses that
  holds the last one, and before each jump the drops of what it leaves
  that may still hold a count, up to the innermost cleanup scope it
  crosses, whose suites may still read the scope's locals. The emitter
  lowers each `Drop` where it stands.
- **Element references.** An element reference is a reference result
  of `Index.index` or `IndexMut.index_mut`, std code over its buffer, and
  counts nothing; the borrow it comes from keeps its collection alive
  and unchanged (`ref.elem.access.*`).
- **Short loans.** A reference from a `ptr_ref` intrinsic whose every
  holder ends before anything could write or drop what it points into
  lives on that object's own count (`selfhost/src/memory/short.hd`): it takes no count, and
  `selfhost/src/memory/lent.hd` takes out those that the body states.
  Its holders are the values and locals it flows into: a variant
  around it, a block tail its owner takes, a `break` value, a local
  stored once from it, a read of a part that is the reference again.
  Each use of a holder lends, and one `Drop` in the origin's loop ends
  the loan. No statement between them stores outside a local off the
  collection's path, drops or moves that path, takes a `&mut`, calls a
  function that may write, or jumps out.
  A loan that a `match` on a holder only decides with (every other use of a holder
  is before the match or in its decision, and no binding holds a
  borrow) ends with the decision: only the statements up to the match
  and the decision are checked, so an arm may write the collection or
  return, and each holder `Drop` in the origin's loop ends it
  (`Map.insert`'s probe). Other references keep their normal
  ownership and lifetime handling.
- **Pointer loans and borrow-state checks** (model A of
  [docs/compiler/ownership.md](ownership.md#pointer-loans-model-a)).
  `selfhost/src/emit/loan.hd` translates the rows that
  `selfhost/src/own/pointer/enforce.hd` decides
  ([What A Backend Reads](ownership.md#what-a-backend-reads)). A
  reference a binding, struct, tuple or option holds takes a shared loan
  on each `*T` object its place crosses and, on the last, a shared one for
  `&` or an exclusive one for `&mut`: the store into the holder adds them
  to the objects' states (§23.4) and keeps each header address in a local,
  and the holder's release, after its last use, subtracts them. A copy of a
  holder takes its own loans on the same objects; a move passes them over.
  Before a `Store`, a `&mut` `Ref` or any other `Ref` or
  `Read` of a place, each `*T` dereference on the place tests the state of
  the object it reaches, `load(o - 4)`: the last one with the whole state's
  mask for a write or a `&mut`, else with the exclusive bit, and every
  earlier one, which is only read to reach the next, with the exclusive
  bit. The masked state must equal the function's own loans taken through
  the same pointer (the place's root local and the steps to the pointer),
  which a local per pointer sums, and 0 through any other. A difference
  panics `borrow-conflict`. Only a type some loan may hold is tested
  (`selfhost/src/mono/loans.hd`); a place that crosses no `*T` emits nothing, and a
  pointer argument is no access. A call's argument takes a loan from its
  evaluation until the call returns: a `Ref` that crosses a `*T`, and a
  `*T` the callee's parameter takes as a `&T` or `&mut T` (its whole
  object). A `&mut self` receiver's loan is shared until the call begins,
  when a check that only the function's own loans hold its object makes
  it exclusive; a closure argument takes over the loans of the holders it
  captures for the call.

  A dependent result keeps its argument loans in the caller. For loans
  taken inside the callee, follow Rust's [Ref::map](https://doc.rust-lang.org/src/core/cell.rs.html#1677-1682)
  by transferring the guard with the result. hd keeps the guard implicit
  so the reference still has its ordinary layout. The return carries one
  extra i32 in the instance's `LoanResult` global, consumed and cleared by
  the caller's result begin. Zero means no guard. No guard code is emitted
  when link-time elision keeps no transferred loans.

  Each newly transferred crossing allocates an eight-byte payload plus
  the ordinary object header. One word is the aligned descriptor address
  with its low bit marking exclusive access. The other links a circular
  list. Combining or forwarding chains takes constant time per chain,
  with no copy. At last use or cancellation, the caller breaks the circle
  and iteratively decrements the state and releases each node once,
  O(crossings) time and O(1) auxiliary space. The source keeps the objects
  alive. A suspending body's frame saves the
  loans' locals, so a loan held across a suspension stays held while the
  task waits; an abandoned task ends its loans as it unwinds, and the
  release glue of a frame dropped while it waits ends those still held.
  No hd program reaches that glue: every driver in std cancels a
  started child before it drops it (`req.discard.started`), and the
  cancel unwinds. It serves a host that drops a started suspension
  (`req.discard.dropped`); the collector's trace skips it (`marking()`).
  A place rooted at a read through a `*T`, as a loop over `&mut list`
  makes, crosses that read's dereferences too (`READ_STEP`), and a
  binding a `match` makes from a call's result holds the result's loans.
  A variable a closure shares is an object too: its cell's descriptor
  word (a heap cell's, or the zero header word of a frame slot or a
  static cell) holds the loans of references into it, and a place
  rooted at it, or at a read of it, crosses the cell first
  (`ROOT_STEP`). So is a top-level binding that a reference reaches
  and a place writes: `pkg.mono.bindings` puts its
  static slot after a zero header (every binding of a REPL session, as a
  later input may write it), so an access from any function checks the
  loans in its descriptor. A binding no reference reaches stays a Wasm
  global and costs nothing.
  A closure checks an access through a `*T` it captured against its
  creator's own loans through it (E.2): a TIR pass gives each pointer
  local that a closure captures, and that its creator takes a loan
  through, an `i32` counter local (`pkg.own.share_counters`);
  each capturing closure captures it shared, so it lives in a cell, and
  the loan statements name it.
  A `*dyn` or `*mut dyn` receiver lends the object at the pointer's data
  address; its loan is decided per type over the types the program
  converts to the trait (`pkg.mono.loans`, class-hierarchy analysis).
  A shared loan's begin and end test the count inline; at 31 they call
  `loan_share` and `loan_unshare` of `lib/std/rt/loan.hd`, runtime items
  (`Runtime::loan`), which add to the object's entry in a spill map
  instead, leaving the count at 31, and take from it first: an
  open-addressed table keyed by the descriptor's address, in a raw block
  `std.rt.alloc` gives on first use, doubled at three quarters full and
  freed when its last entry goes.
  An own count that may reach 31 or hold two exclusive loans is a wide
  `i64`; through it the exclusive bit is a flag the first own exclusive
  loan sets and the last clears, and a write's check reads
  `loan_shared` at a full count.
  The creator and its closures change the cell together (each change
  adds to it, each check reads it); a suspending closure's frame holds
  a count of it across suspensions.
  **Elision** (`selfhost/src/own/pointer`, in every build) has two parts,
  as LLVM's ThinLTO has: the job that owns a body finds what its pointers
  access and lend, and leaves that in the body's own columns
  (`Body.pointers`), so it is found beside the other bodies and stored with
  them; collection then decides over the whole program from those columns
  alone (`selfhost/src/mono/loans.hd`) and tells the link which loans are
  kept, which types they hold and which bindings need an address
  (`selfhost/src/mono/loans.hd`). Emission reads what an access crosses from the body.
  Each instance's
  accesses through a `*T`, by object type, with its callees', make a
  summary; a call of a function or trait value and a suspension access
  everything. A loan is kept only when its
  live range (a holder's whole function, a call loan's instructions up to
  its call and the callee) may write its type through a `*T`, or for an
  exclusive one read it, and something in the program does; the loan's own
  instruction is left out. A type no kept loan holds gets no check.
- **Bounded memory.** `crates/hd_driver/tests/std_rt/ref_tests.hd` writes
  through references to locals and elements, checks that backing storage
  stays live through a reference's last use, and takes references to
  locals and elements in a loop, checking that the heap does not grow after a warm-up.
- **Host providers behind references.** A key whose trait has a `&self`
  or `&mut self` method, as `Console` has since `write!` takes
  `&mut self`, gets its host provider behind a reference (`req.ref.host.reference-values`):
  the entry's poll builds the host trait value, no data beside the
  vtable of host stubs, and calls the driver's `std.rt.host_provider`
  instance at `dyn K`, whose result it installs as the provider. So
  `println` reaches the host through a `&mut dyn Console`. The reference is the host trait
  value itself (a reference to a trait value has that representation), and
  `host_provider` allocates nothing. A bridged key (`Http`, `HttpServer`;
  `BRIDGES` of `selfhost/src/host_abi/table.hd`) gets its std adapter instead, which
  wraps the wire provider in a new object. The entry owns that object
  and releases it once the root's call returns: a plain root has ended,
  and a suspending root's frame holds its own count (§23.21). A script's
  later inits get and release their own.

### 23.21 Suspension Frames And Wakers

Suspending code uses §14's state machine, waker, entry driver
and cancellation (spec/lang/11-requirements-and-suspension.md, Cancellation) over
counted frames in memory 0 (`selfhost/src/emit/susp.hd`, `emit/rt/task.hd`).

- **The frame.** A frame is a counted object. Its payload starts with
  the task prefix: the poll slot (`F_POLL`, a table slot), the cancel
  slot (`F_CANCEL`), the state (`F_STATE`), the flags (`F_FLAGS`:
  `ACTIVE`, `DONE`, `CANCELLED`, `UNWINDING`, `ABANDONED`, and `EXITED`
  once the body has left) and the child (`F_CHILD`). Stable addressable
  cells follow the prefix. A separate typed scalar region follows them,
  with offsets assigned once from the body's virtual locals. Constructor
  parameters, captures, providers, drop demands and what the linked body says
  that a point keeps (`Body.suspends`) select the resident values. Their ordinary accesses become frame
  loads and stores; suspension points write only child/state metadata. No
  state serializes or restores a live-value row.

  A fresh direct invocation uses provisional scalar storage on the existing
  memory-0 local stack. Its reservation base never changes; a separate active
  base selects provisional or persistent storage. One shared `FrameEnsure`
  helper allocates lazily, bulk-copies the scalar region once, and switches
  the active base. Addressable cells still use `own_frame` and never move.
  Their allocation before the move uses the same path. Provider/context
  counts are acquired once on handoff, not once per point. A cold or resumed
  invocation uses heap slots directly; zero poll arguments cannot overwrite
  constructor values. A body with no suspension point keeps ordinary locals
  and restores only its one cold-entry argument/capture set.

  This follows rustc's coroutine saved-local-to-field remapping, while
  retaining hd's lazy materialization. Construction and rewriting visit the
  body and its slot layout once. Balanced segment dispatch uses code
  proportional to structural segments, not every descendant state per list.
  Before global zero-fact analysis, the existing live-range coalescer reuses
  invocation-only temporaries across disjoint segments; otherwise those
  declarations make the fact universe grow with the number of points.
  This cleanup uses the existing range/sweep algorithm (§23.22), not a
  new interference matrix. Its work is included in the combined width/depth
  regression alongside planning, slot accesses and dispatch construction.
- **The parts.** The instance's own function
  is the cold constructor and the body, poll and cancel are its parts
  (`Part`). The frame's release glue is a fourth part. The constructor, poll,
  cancel and glue are written once for both backends, in the lower form
  (`selfhost/src/low/beside.hd`), over the one layout of what a frame holds
  before its body starts (`low/held.hd`): its arguments, captures, drop flags
  and row, and the objects its reference parameters name. The glue of a frame
  whose body never started releases those, by the cancel block of the body's
  root (rustc's `coroutine_drop`). A body that waits ends what it owns when it
  leaves or is cancelled, so the glue then has what it borrows from the frame, the
  providers and the child. The
  body is `(frame, args..., providers...) -> (results..., frame)`. A frame
  of 0 starts fresh, and the frame is made at the first Pending (§14.3).
  The cold constructor stores its arguments and providers in a fresh
  frame at state 0. Named suspending functions and methods receive the
  count of each by-value parameter their selected representation owns.
  Local reference parameters (`&T` and `&mut T`) borrow; counted reference
  parameters (`*T` and `*mut T`) receive their reference owner. Direct cold calls,
  fresh awaits, vtable slots and fused `block_on` use the selected mode.
  The caller supplies a copy if its argument cannot move. A resumed
  await skips that copy and reloads the saved owner. Function-value
  adapters forward the ownership their target needs. A dynamic slot
  lends its erased receiver payload through its existing adapter.
  Function values borrow Copy inputs and every reference input, including
  counted references, for plain code and cold constructors/fresh entries. This common
  convention preserves input variance through nested containers without
  wrapping their elements. Thin-reference counts held by value in a tuple,
  struct or optional member remain borrowed, since variance may make that
  member counted on one side and local on the other
  (`Types.input_mode` of `pkg.program.types`). A noncopy aggregate
  still transfers its native ownership and other owned counts;
  `pkg.memory.inputs` states the count of the borrowed references apart
  (`Retain … references`). Other inputs keep type-selected ownership.
  A cold constructor or fresh entry acquires borrowed inputs'
  counts before keeping them; polling reuses those saved owners.
  A cold frame counts the object of each thin
  local reference its parameters hold by value, a tuple member's too.
  A frame retains its providers, since the scope that installed them
  may end before the frame does.
- **Completed at once**. A bang instance whose points
  are all bang calls of instances that complete at once completes at
  once itself (`selfhost/src/mono/whole.hd`, the greatest fixed point over
  the bang-call edges; `pkg.mono.whole.Whole.ready`). A bang call of one is
  no suspension point: the caller calls its body's fresh path with frame
  0 and drops the 0 it hands back (`Em::await_ready`), so a caller whose
  points are all such calls has no state and no frame either. Its other
  parts stay for a cold call or a cold vtable slot, and unreferenced
  they are dropped. rustc 1.97 builds a coroutine for an `async fn`
  with no `.await` and its caller keeps a state for the await (MIR);
  only LLVM's inliner removes them at -O3. swiftc 6.4 splits such an
  `async` function at its executor hop at -Onone and -O alike.
- **Lent frames**. When the frame counts such objects, the
  instance has a second constructor, `Part::Lent` (`NAME.lent`), built by
  the same code without those counts. A cold call whose frame only an
  `AwaitValue` or `AwaitAll` of the caller's root takes, and whose every
  reference-holding argument is a `Ref` of a root local, calls it
  (`pkg.own.lent`, `REF_LENT`). Insertion counts each such await as an
  access of the local, so the local drops after it. A cancellation at the
  await cancels and drops the child in the point's unwind, before the
  exit drops the local. A frame dropped unawaited never ran, and its glue
  reads no referent. A frame in a list (`race!`), one stored elsewhere,
  returned or passed on, keeps the counting constructor. Unreferenced,
  the part is dropped with the other unreachable code.
- **What a point keeps.** `selfhost/src/memory/suspend` decides on the link's
  copy of a body which values and locals some path writes before a point that
  may wait and reads after it, as rustc's coroutine transform does on MIR. The
  answer is a column of the body (`Body.suspends`), which no stage stores. A
  build that verifies its code checks it by a second liveness that walks from
  the function's end (`check.hd`): each point has one state and one cancel
  block, and no path reads after a point what its function does not keep.
- **The state machine.** States are numbered in structural order, so a
  subtree's states are contiguous (`points.number`). A block whose
  statements hold states is entered by one `br_table` on `pc`. An `if`,
  `match`, `switch`, `guard` or `&&`/`||` that holds the resumed state
  takes the branch that holds it, whatever its condition was. A direct
  `g!()` steps `g`'s body with the saved child. A stored suspension, a
  trait-value bang call or a suspending function value is polled through
  its poll slot.
- **Suspending function values.** A suspending closure's code and a
  function reference's adapter are cold constructors. They return the
  frame that the call's `Suspend[T]` holds. The constructor copies
  the captures from the environment into the frame, with a count of
  each. A function-reference adapter bridges the function value's selected
  argument convention to the target declaration's convention: it copies a
  borrowed Copy value or reference when the target consumes its owner, and releases an
  owned value after calling a target that lends it. A generic declaration
  may lend an open parameter even when the value takes an owning argument. Weakening a suspending function
  value to an ordinary constructor preserves its argument convention. The
  body runs over the resulting frame. Function-value calls pass the
  context selected from the callee type's row (§23.26). An
  open row forwards the caller's context with nearer `$.with` providers
  in front, as docs/compiler/back-half.md §12.4 describes.
- **Cancellation.** Each point's cancellation branch cancels the child
  (`rt:cancel_child`), waits while the child unwinds, then runs the
  point's cancel block (`Body::cancel`: its releases, the cleanup suites
  around it and a cancelled `Return`, written in TIR by
  `pkg.own.scopes`). A cancelled body leaves by one shared exit. The frame's cancel marks a cold frame,
  or steps a started one with `UNWINDING` set. `CancelEnter` and
  `CancelLeave` bracket a cancel for `req.abandon.carry`.
  `task_cleanup_frame`, `task_pending_frame` and `task_abandon` are
  runtime helpers, as in §14.6.
- **Waiting suites.** A point in a `using!` binding's `dispose!` copy
  is shielded: it has no cancellation branch. Under `abandon()`, or when
  the awaited child was cancelled elsewhere, it kills the child instead
  of waiting. A frame cancelled while such a suite waited takes the
  scope's cancel exit once the suite completes
  (`flow.using.async.cancel.shielded`).
- **`join!` and `race!`.** `join!` keeps a done mask, each child's result
  and a counted waker node in the save area. Its first poll visits every
  child; later polls visit only unfinished children whose ready bit is
  set. While a child is polled, host leaves register its node and
  bit. A host completion sets that bit and follows the node's enclosing
  links, so nested `join!` points wake the appropriate outer child.
  Shared cancellation cleanups keep every distinct live waiter, merging
  bits for the same node generation. Registrations compare full host
  handle generations; waiter targets separately use the weak node slots
  of §14.4. Completion/abort releases edge storage, without retaining or
  releasing enclosing target nodes. A stale wake never reads a freed node. Completing or cancelling a `join!` releases
  its node, and frame drop/trace glue handles a node saved while pending.
  Dev builds export the `i32` global `hd.all_polls`: 30 separately woken
  children take exactly 60 child polls. `race!` is §14.5's frame over the
  list (`emit/rt/combine.hd`). The results of done children are released by the
  cancellation branch and by the release glue.
- **The waker and the entry driver.** `hd.wake(n)` marks completed host
  handles in a growable wake table (`WakeTab`). A host leaf frame (the
  handle at `F_SAVED`, then its arguments) takes its handle's mark. The
  root driver (`root_poll` of `emit/rt/task.hd`) keeps the root frame and its owner in
  globals. It panics for a competing driver, a reentrant poll and a poll
  after completion. It continues a cancelled root's cleanup and answers
  -1 while Pending. A cancelled root answers -2, or -3 when its cleanup
  was cut short. The module exports `hd.cancel` and `hd.abandon` for a
  `main!` that suspends. `block_on` drives with the same checks. It
  hands the outer driver a rewake after an abandon, and after taking host
  completions, which may belong to the outer driver's tasks.
- **Scenarios.** `Entry.Scenario` is `main`'s entry with
  `hd.scenario.cleanup`. Its held call answers every poll Pending, and
  flags the frame active for `reentrant-poll`. A direct step of the held
  call builds the frame through the cold constructor. A runtime profile's
  own host trait gets a vtable of imports from `hd:<Trait>`. Only methods
  with no arguments and a `void` result are built (`Gate.wait!`).
- **Bounded memory.** `crates/hd_driver/tests/std_rt/task_tests.hd` makes
  cold frames, `join!`, `race!`, `cancel!` and `block_on` frames in a
  loop, and checks that the heap does not grow after a warm-up.

### 23.22 Code Size: The Local Cleanup And The Allocator

The allocator is `lib/std/rt/alloc.hd`.

- **The local cleanup.** Emission gives every TIR value a fresh local, and
  checks every integer operation. Before encoding, `opt::locals` rewrites
  each function by rules that keep what every path computes:
  - a set and get of a local used once is the value left on the stack,
    and another adjacent set and get is a `local.tee`;
  - a store to a local nothing reads is a `drop`;
  - a copy of a local, a global or a constant moves to its one read in
    the same straight-line run;
  - a `while` test's `if … else br`, and an `if` holding only a `br`, is
    a `br_if`;
  - an `if` whose arms each end by setting one local, read once right
    after it, is a typed `if`;
  - a typed `if` that computes `&&` or `||` only for a branch or an `if`
    to test is a chain of branches, with no join of its arms to test;
  - two values computed into locals only to be pushed in order stay on
    the stack;
  - constants fold: a zero test of a nonzero constant, `== 0`, a
    power-of-two multiply, divide or remainder, and a constant added to
    a load or store address, which becomes its offset;
  - unused locals are not declared;
  - a release of zero, a redundant store of zero, and an `if` with no
    `else` on a local that forward facts prove zero on every path go;
  - a `local.set` or `local.tee` that no path reads before the next
    write goes;
  - a value set into a local and read after a straight-line run that
    leaves the stack as it found it stays on the stack under the run;
  - once the rules are done, locals of one type that are never live at
    once share one local (`opt::coalesce`);
  - a `drop` takes back the instruction that pushed its value when that
    instruction has no other effect, also when it stands earlier in the
    straight-line run, under values sets took off since, as a struct
    read's unread leaves do; a local whose last read goes so takes its
    sets with it (`opt::buried`);
  - a count whose operands are all constants, or held in a local only
    constants are written to, or received by a closed-world function at
    only constant call sites, goes (`opt::static_values`,
    `static_counts`);
  - a run of sets of the exit's values followed by a branch to a block
    whose end only reads them back and returns is a `return`
    (`opt::exits`);
  - a `br 0` straight before the `end` or `else` it would fall through
    to, and a void `if`'s empty `else`, go, then any void block no
    branch targets (`opt::blocks`, once before the last local cleanup
    and once at the end).
  The numbered list in the module doc of `selfhost/src/wasm_opt/mod.hd` is the full rule set.
- **Arithmetic in `std.rt`.** The runtime modules' integer arithmetic
  wraps, as the release profile's does (`types.arith.release`): their
  values stay in range by construction, and only std may use them
  (`module.rt.std-only`). An unsigned quotient or remainder needs only
  the zero check, and none for a nonzero literal divisor.
- **The allocator's source.** `class_bytes` computes the size classes
  instead of matching on them. A new span's record is zeroed with
  `fill`. The wake table grows and
  frees through the std allocator, so a program that counts links no
  bump allocator as well.
- **Literals.** A string literal is a view into static data (§23.7), so
  it is never counted: `block_of` finds no block on a static page, and
  retain and release change nothing. A program that allocates nothing
  links no allocator: a `main` that only computes and panics with a
  literal is 656 bytes.
- **Remaining allocation.** hello links the allocator. Its literal is
  not the reason, nor the `&mut dyn Console` that `println` reaches the
  Console through, which is the host trait value itself (references are
  addresses, §23.20). The host call's frame is a counted
  object (§23.21), and `"$value"` builds a counted string. The counting
  code both need links `retain`, `release` and `free`. Making hello link nothing would take formatting into the exchange buffer.

### 23.23 Host Value Codecs

Host value codecs implement the ABI table, test-runner traits, host
handles and runtime-profile traits, so programs that use `fs`, `process`,
`host`, `sys`, `net`, `http`, `time` and `random` run on this backend
(`emit/rt/boundary.hd`).

- **One wire format, generated in the module.** The host contract stays
  crates/hd_host/DESIGN.md §17: the exchange buffer is the memory exported as
  `hd.x`, and every structured argument and result crosses in it in the
  §17.4 encoding. This backend generates the encoders and decoders over
  its own layouts, so `host/*.ts` and the native host share one
  exchange-buffer contract, and the
  ordinary boundary methods never read the heap (memory 0). Checked
  reports inspect its exported counters separately (§23.24). Host codecs
  never read the heap's layouts: that would need the host to know each
  type's offsets and slot sharing (§23.3) and to allocate counted
  objects for its results, which means calling back into the module
  during an import (§17.3 forbids nested calls); it would also tie the
  host to this backend's layouts.
- **Boundary types.** `selfhost/src/tables/boundary.hd` describes a checked
  type as an `LTy` from its linear layout: scalars, strings, records, enums,
  sequences and maps. A block (§23.3) is an `LTy::Placed`: its size and its
  parts, each at its offset, which the codecs read and write where they
  lie, so a codec costs O(its own fields). Records cross as their fields in order; enums
  cross as a variant index followed by that variant's payload fields.
  The enum codec reads its tagged or niche-filled `layout::Flat`.
  A sequence (`LTy::Seq`, `module.boundary.sequence`) is any type with
  `AsSpan` out of hd and `FromListLiteral` into it, as `List`: its count,
  then its elements, or its bytes for `u8`. A map (`LTy::Table`,
  `module.boundary.map-traits`) crosses as its entry count, then each
  entry's key and value in its cursor's order.

  Recursive data types name one encoder and one decoder; recursive
  occurrences call that same pair. Counted references `*T` and `*mut T`
  cross as their referent's tree, with a new object for each decoded
  occurrence (`module.boundary.tree`, `module.boundary.sharing`). An
  encoder detects a counted-reference cycle on its current path and
  reports `boundary-cycle` (`module.boundary.cycle`).

  Public-field structs and enum payloads cross structurally
  (`module.boundary.public`). At a profile boundary, private-field types
  use the collected `std.encoding.Serialize` instance when leaving hd and
  `std.encoding.Deserialize` when entering, crossing as that codec's string.
  Newtypes use their field's representation; only a lone `string`
  argument crosses as its bytes alone.

  The checker rejects unsafe signatures with `boundary-not-safe`
  (`module.boundary.not-safe.error`). Functions, suspensions, provider
  contexts, local data references and non-handle trait values cannot
  cross; `never` is allowed only as the whole method result. A host
  handle crosses only from the host, with its method vtable.
- **Encoders** are `rt:enc` helpers, `(off, values...) -> off'`, one per
  `LTy`, each growing the buffer (`rt:fit`) before it writes. A string
  and a `u8` sequence are one `memory.copy` from the heap to the
  buffer; any other sequence's elements are loaded at their offsets
  from `span_base()`, `span_len()` of them. A map's encoder walks its
  `&C` cursor. A value
  is borrowed during ordinary encoding; a private-field codec receives
  an owned copy, retaining the value's counted references.
- **Decoders** are `rt:dec` helpers, `(off) -> (values..., off')`. They
  check every LEB128 byte and length against the buffer's size, a
  variant index against the variant count, and a narrow integer against
  its range (`host-contract`). A string of bytes is a new string buffer
  filled by one `memory.copy` from the buffer, and no bytes is the one
  static empty string (§23.7). A sequence decodes its elements into a
  std room (one `memory.copy` for `u8`), makes the room a run and
  builds the collection with `literal_with_capacity` and one
  `literal_extend_run`, which for a `List` takes the room over with no
  copy (§23.17). A map decodes each entry into `literal_insert`. Every value a decoder returns arrives with
  its count, as a call's result does (§23.16).
- **Host calls that never wait** (`Helper::HostCall`): the structured
  arguments are encoded one after another from offset 0, the scalars are
  the import's parameters, then the length; a scalar result is the
  import's result, a structured one is decoded from offset 0.
- **Host leaves** (`Helper::HostCold`, `HostPoll`): the cold frame keeps
  the arguments as one record after the handle (`LEAF_ARGS`), each with a
  count of its own; its glue releases them. The first poll encodes them for `.start`. Any result
  but an enum of tags decodes from offset 0 after `.start` or `.finish`;
  `Result[void, E]` with a payload-free `E` keeps the two-byte read, so
  hello's code is unchanged.
- **Host handles.** A handle is a trait value whose data is a counted
  box of its number and whose vtable's slots (`Helper::HandleSlot`) load
  the number and call the inner host call or leaf with it first; a
  supertrait's vtable, as `Disposable`'s, follows the slots (§23.8). A
  `&mut dyn TcpStream` result calls the `std.rt.host_provider` instance
  collection recorded (`handle_ref`), which returns the trait value
  itself, and releases the box's first count. A handle never crosses to
  the host. A profile's own handle trait is imported from `hd:<Trait>`
  by method name, as `disposed-file`'s `FileHandle`.
- **Runtime profiles.** Every argument and result of a profile trait's
  method crosses in the buffer, so a `u8` result of 300 is the
  `host-contract` panic (`module.profile.host-result.contract-panic`)
  and a NaN, an infinity or `-0.0` keeps its bits.
- **Checked by** the tests of `selfhost/src/emit/rt`, which builds
  a host call and a handle's leaf over a record of every kind of boundary
  type and validates the module, and by the runtime fixtures of the
  profiles, the property and snapshot runners, `Random.fill` and
  `ConsoleInput.read_line` in `spec/conformance/cases.tsv`. Programs over the
  real `fs`, `process`, `env`, `args`, `sys`, `clock`, `random`, `net`
  (loopback TCP and UDP) and `http` (a local server) hosts print the
  same output on both engines.

### 23.24 Checked Builds

Checked builds audit the backend's allocation and reference counting.
`Packages::checked` selects it internally;
`HD_CONFORMANCE_CHECKED=1` selects it in conformance runs. A normal build
is unchanged.

- **The checked runtime.** The driver roots `std.rt.checked`
  (`lib/std/rt/checked/mod.hd`) in place of `std.rt.alloc`'s counts, so
  emitted code calls its `allocate`, `free`, `retain` and `release` by
  key, as it calls the plain ones (§23.16). Optional host-side reporting
  also adds the descriptor metadata described below.
- **Poison, and a quarantine.** A new block is filled with `0xa5`
  bytes, so a read before its constructor's store finds no zeros. A
  freed block is filled with `0xde` bytes and joins a FIFO quarantine, as
  AddressSanitizer's allocator does, so a stale reference reads poison,
  never a newer object. A free of an address that is not a block's
  start, or of a poisoned block, fails.
- **The quarantine's budget.** Once the quarantine holds more bytes than
  the live blocks do, at least 1 MiB, its oldest block leaves it. The
  live bytes are one exact count for the whole program, as the held
  blocks are: in a program with threads, an atomic word of the
  allocator's registry, since one thread may free what another
  allocated. A free that would take the count below 0 fails. Its
  poison is checked first, so a write through a stale reference fails
  there, naming the block and the offset. Then the block goes back to
  `std.rt.alloc`. A checked heap so stays within about twice its live bytes. Cost: O(1) per free, plus one scan of each block that
  leaves.
- **No storage of its own.** The FIFO is linked through each queued
  block's last word, so a free never allocates: a free may run where an
  allocation may not, as in a thread's last steps. Each instance keeps its
  own quarantine. A thread drains its own before its heap retires
  (`drain_quarantine`, from `rt:thread_start`), so no block stays out of
  reach when the thread ends.
- **After it leaves.** A block back in the allocator keeps its poisoned
  descriptor word until it is reused, and no counted object's descriptor
  word is poison, so a count change through it still fails. Once the block
  is reused, a stale reference reaches the new object, as under
  AddressSanitizer. The exit audit checks the poison of every block still
  in the quarantine.
- **Counts audited.** `retain` and `release` fail on a block whose count
  word is poison, a freed object, or 0 or fresh, a block with no count.
- **No copied buffers.** A `std.rt.memory.Buffer` is not copyable and
  has no count; the copy verifier (`pkg.own.uncopied`) keeps the
  ownership passes from copying one in every build.
- **Leaks at the end.** `std.rt.checked` counts the blocks given and not
  freed. The entry's poll (`Helper::CheckedPoll`) audits once it answers
  anything but Pending. It frees the wake table, which is the runtime's
  own, and releases and zeroes every top-level binding's counted
  references (`Helper.Teardown`, from the link's `Linker.stored`, which the
  units fill). Then no block may be live. A test case's instance serves the
  next case, so the poll then runs every module's init again, but
  `std.rt`'s: the next case starts from the bindings a fresh instance
  has, as `flow.panic.isolation` describes. A scenario's host reads its
  bindings through `hd.scenario.cleanup` after the root ends, so a
  scenario has no audit.
- **The leak report** names the lowest live block: its address, count,
  descriptor word and size, found by scanning the heap, since a freed
  block holds poison (past its first word once the allocator has it back)
  and an unwritten one fresh bytes or zeros.
- **Failures** panic `count-audit` with what failed, the block's address
  or the number of blocks leaked. It is not a stable panic category
  (`flow.panic.known-categories`): only a bug of this backend or its
  runtime can reach it.
- **The collector** (§23.28) runs after the teardown and before the
  audit, so a cycle the bindings held is freed first.
- **Collected-cycle totals.** The CLI enables the `checked-report`
  Cargo feature of the driver and backend. In checked builds only,
  `CycleFree` calls `std.rt.checked_report.collected`, which increments a
  raw `u64` array by descriptor ID. `cycle.freeing_cycles()` distinguishes
  actual white-block frees from the initial zero-count sweep. The ordinary
  collector algorithm is unchanged. The array grows by doubling and holds
  no counted links; like collector work arrays, its raw storage is outside
  the leak audit.
- **Host-side kinds.** A checked descriptor gets a distinct table slot for
  each release-glue/kind pair, pointing at the same release function.
  Closures, shared local cells, frames, waker/all/race nodes, list/map
  buffers and headers stay distinct even when their layouts share glue.
  Reference roots represent objects, not capture cells. Other user values
  fall back to objects because shared layout glue retains no nominal name.
  The `hd.cycles` custom section is version byte 1 followed by records
  `(descriptor ID: little-endian u32, kind: u8)`, where kinds 0 through 6
  mean object, closure, cell, frame, node, buffer and header. Descriptor IDs
  are table slots plus one. The host reads the counter array through
  `hd.cycles.pointer` and `hd.cycles.length` and the exported `hd.heap`,
  aggregates it using that metadata, and prints one `cycles freed:` line
  on stderr when a drive ends. No kind names or formatting code enter the
  guest. Totals are cumulative within an instance; fresh instances start
  at zero. Invalid report metadata is ignored by both hosts.
- **The feature boundary.** Without `checked-report`, compiler-side
  descriptor aliases, metadata and report exports are absent. The web
  embedding excludes both checked runtime source modules, since the
  playground compiles only unchecked programs. Unchecked modules preserve
  their existing descriptors and bytes even with the CLI feature enabled.
  A checked build links the report only when it asks
  (`Packages::report`: the conformance runner and the CLI's
  checked builds do); one that does not, as the count budgets' `count_ops`,
  emits the bytes a compiler without the feature emits, so CI takes every
  tool from its one test build.
- **The sweep.** `HD_CONFORMANCE_CHECKED=1` builds every
  case of the conformance runner in checked mode, so each must pass with
  its counts audited.
  `crates/hd_driver/tests/std_rt/checked_tests.hd` tests the runtime's
  poison, its reuse rule and its counts.

### 23.25 Count Elision

The ownership passes decide which counts a body elides
(docs/compiler/tir-v2.md, "The ownership passes"); the emitter lowers
their decisions and decides none (§23.16). The backend keeps the parameter convention, which `passes`
in selfhost/src/program/calls.hd reads, and the counts of the code it generates.

- **Parameters by their type** (`layout::Pass`). A plain function, one
  that does not suspend, takes a value parameter `T` as its own copy:
  the argument arrives with a count of each counted reference in it, and
  the callee releases it as it releases any place it owns. A `&T`
  parameter is borrowed: the caller keeps the argument alive for the
  call, and neither side counts it. A borrowed parameter the body owns
  (its exit set lists it: the body writes it, or a cell holds it) is
  retained on entry and owned from then on, which the body's entry
  statement says (`Retain root Entry local $p`). Only the parameter's type
  decides, so every caller and the callee agree without reading each
  other's bodies (§4.3's header rule). A caller reads the types from the
  callee instance's own parameter locals, which
  the callee itself counts by. Cold constructors follow the selected
  convention above: they acquire borrowed inputs' counts or receive transferred
  owners. Fresh entries use that same convention.
- **Function-value inputs.** Copy values and references arrive borrowed;
  noncopy values transfer their native ownership, but for the thin
  references they hold by value, whose counts stay with the caller, as
  reference variance requires.
  `pkg.program.types` answers both once per type, for the passes and for
  the emitter (`Answers.input` of `pkg.emit.layout`).
  An owning declaration adapter or closure entry acquires its own count.
  Unknown calls retain their conservative write and frame-escape effects.
  This uses the same lifetime distinction as [Swift SIL's guaranteed
  arguments](https://github.com/swiftlang/swift/blob/main/docs/SIL/SIL.md):
  the caller keeps the input alive, and an owned use requires its own copy.
- **Callers.** A direct call, a default argument's call and a call of a
  function value give each owned argument its count: by a move when the
  call consumes the argument, else by one retain.
  Function-value tuple spreads follow the common input ABI: Copy inputs
  borrow, and noncopy inputs transfer native ownership. The link's copy of
  the body ends what the caller still owns right after the call: a `Drop` of
  an argument, of a member, or of the references in one (`pkg.memory.inputs`).
  Function-reference adapters bridge
  the common borrowed inputs to their declaration's ownership, copying only
  what that target owns.
  A synchronous dynamic call hands in a native value that
  holds an inline `Drop` implementation the same way: retaining its
  counted fields cannot copy its Drop ownership. Its vtable slot
  (`Helper::DynSlot`, `DynRead`) forwards that value unchanged and
  releases it, including its hooks, after a target that only borrows it.
  Other native arguments and the receiver stay lent, as host stubs
  expect; the slot counts what its target owns of those. Other generated
  code lends what it passes: the boundary's encoders and `host_provider` count
  a copy of each argument the target owns (`emit/rt/boundary.hd`); a boundary
  decoder hands its fresh string's count to the codec.
- **Moves.** The move pass moves a value's count into its one consumer
  and a local's into its last read (docs/compiler/tir-v2.md, "Move",
  rules 1 to 4). The emitter zeroes a moved place once its consumer has
  read it (`Em::settle`), so the one exit, which releases the exit set,
  releases it as nothing. Construction consumes its parts: a part that moves gives its count, any other
  takes one.
- **Borrows.** The borrow pass lends a read where the place's own count
  keeps the value alive over the read's span: an immutable read, a loop
  element of the checker's private snapshot, a reference parameter's
  read (§23.31) and a local's read over its span (§23.36). A borrowed
  read takes no count, and its drops release nothing (`Em::loans`).
  Parameter and capture loan queries share one lazy immutable-body local-use
  census across collected sub-bodies and specializations; a transient body
  grouping assigns stable instance-indexed cells before emission. Synthesized
  call bodies use private cells. Capture uses are indexed by sub-body too,
  so sibling captures query only their own uses. Each call's borrowed arguments
  are indexed once per emitted specialization.
  Work is linear in instructions, locals, operands, referenced captures,
  exit rows, place words and flattened argument slots, without input-depth recursion.
  Bodies without eligible borrowed inputs or captures build no census.
- **Balanced pairs.** A part's read moves where no path touches the part
  again, so no copy and drop of it stand as a pair.
- **Counts.** `std.rt.checked` totals retains and releases; a checked
  entry exports them as `hd.retained` and `hd.released`.
- **Checked by** `crates/hd_driver/tests/std_rt/count_tests.hd`, whose
  cases pass strings through owned and borrowed parameters into a
  struct in a loop, check that the heap does not grow, and check that an
  argument used again after a call keeps its value; and the `counts`
  baselines under `crates/hd_driver/tests/cases/counts/`.

### 23.26 Requirement Rows And Context Values

The backend lowers requirement rows with row parameters, function values
whose row changes and `$.Context` values, after docs/compiler/back-half.md
§12.4. Which value each call passes is decided on TIR, once per linked body:
`selfhost/src/evidence/arguments.hd` rewrites the link's copy so that
providers are ordinary values, as Koka passes evidence and GHC dictionaries.
`selfhost/src/emit/provider.hd` translates the result.

- **Providers as values.** A function's hidden parameters are its `Given`s,
  and a call lists what it passes (`Providers.Passed`), in the order of its
  callee's row. `$.with` becomes a plain `Scope`, `$.use` a read of the
  provider's value, and a context is a value too: `ContextMake` builds one,
  `ContextFind` looks a key up in one and `ContextEntry` reads the entry of
  a key that the context's type lists. The retain and the release of a
  context stand in the body, and a context made for the next call is built
  as that call pushes it, so a resumed call builds none.
  `selfhost/src/evidence/verify.hd` checks in a verifying link that each call
  passes its callee's row and ends exactly the context made for it. The pass
  is linear in the body: a scope's keys go on a stack per key, and a lookup
  reads its top.

- **A context** is a counted runtime buffer whose elements are
  16-byte entries: a key id (`i64`, the first 64 bits of the key's
  content hash) and a provider, the trait value's data and
  vtable. Each entry holds a count of its provider's data, so the
  buffer's release glue is the list glue's (`emit/rt/context.hd`). The empty
  context is 0. `rt:ctx_find` looks a key id up and takes the first
  entry that has it; `rt:ctx_new(n, base)` makes a context of `n`
  entries for the caller to fill, followed by the entries of `base`,
  which take counts of their own.
- **One callable ABI.** A closure's code and a function reference's
  adapter take the environment, their parameters, then one context,
  whatever the value's row. The code looks its own row's keys up on
  entry, after a suspending body has reloaded its locals; a row that
  lists an open row keeps the context for the keys it does not name. A
  caller passes a context of the value's row, built from its providers
  in scope, so row subsumption (`fn $ A` to `fn $ A + B`) is no
  instruction. An empty row passes 0, and a row that is only the
  caller's open row passes the caller's context unchanged. The iterator
  step codes take the context too and ignore it.
- **Known small row callbacks.** Before ownership, the existing inliner
  may copy a row wrapper, its lexical `With` and a known callback into the
  caller. Provider reads then use that scope's direct provider
  locals, so no callable context is built or searched. This is ordinary
  bounded inlining, without another entry shape or per-row specialization.
  Copies that would construct contexts or suspend retain their ordinary
  boundaries and context ownership.
- **Row parameters.** An instance of an item with row parameters is
  compiled once with each row parameter the open row (`selfhost/src/mono/rows.hd`).
  It takes one provider per key its row lists itself, then the context
  of its row parameters' keys. A key no provider in scope covers is read
  from that context. A caller builds the context from the keys of its
  row arguments, in front of its own context when an argument lists its
  open row, with the keys of its open `$.with` scopes in front too, so
  the nearer provider wins (`req.with.nearest.row-parameter`).
- **Counts.** A caller releases a context it built once the call has
  returned. A callee borrows the context, as it borrows its providers;
  a suspending callee's frame takes a count of it, as of its providers,
  since the call's scope may end first.
- **Context values.** `$.Context[$ R]` is one counted address of a
  context whose entries are in key order (`req.context.order`).
  `ContextNew` builds it from the last pair that binds each key, a trait
  value or an entry of a spread context. A selected direct provider
  transfers its operand's count when ownership gives it one consumer.
  Borrowed sources and spread entries take copies. A shadowed direct
  operand releases the count it transferred to the constructor, using
  its stated operand packet. A spread in `$.with` reads each entry as a
  value borrowed from the context.
- **Dynamic calls.** A vtable slot of a method whose row lists a key or
  names a row parameter of its trait, or that has row parameters, takes
  one context last: the caller cannot know the implementation's row,
  which may list fewer keys. Every trait value of the trait shares that
  shape, so `dyn Disposable[$()]` passes 0 and a row-polymorphic body
  passes its context on for `dyn Runnable[$ R]`. The slot looks up the
  implementation's own keys and passes the context on when the target
  has row parameters; a host handle's slot ignores it. A method with row parameters of its own has
  no slot.

### 23.28 The Cycle Collector

The backend reclaims reference cycles by synchronous trial deletion
(Bacon and Rajan, ECOOP 2001). The collector is hd in
`std.rt.cycle` (`lib/std/rt/cycle.hd`); the backend adds what only it can
build (`Helper::Collect`, `CycleTrace`, `CycleRelease`,
`CycleFree` and `Opaque`, and `pkg.layout.cycles`, the per-type analysis).

- **What takes part.** An object whose type can be on a cycle, which
  the backend decides when it emits the allocation (`pkg.layout.cycles`)
  and records as bit 31 (`CYCLIC`) of the descriptor word
  (§23.4). Strings and other objects without glue hold nothing and never
  take part. A frame is tagged (`Helper::Opaque`, from
  `new_zeroed` of `emit/rt/frame.hd`) so the collector checks its task flags. While
  `ACTIVE` or `RUNNING` is set, its saved slots may be stale: what it
  holds counts as held from outside, and its candidate stays buffered
  until an idle collection. An idle frame participates like any other object.
- **A type that unfolds without end**, as `struct N[T]: next: *N[List[T]]`
  does, counts as able to be on a cycle. The declarations alone decide it
  (`pkg.layout.cycles`, ECMA-335 §II.9.2's test of recursive generics),
  so an answer never depends on which type was asked first.
- **The collector's state** is three bits of the descriptor word
  (§23.4): bits 22 and 23 are the color (black, gray, white) and bit 24
  marks a frame. `rt:new` writes the descriptor whole, so a new object is
  black and no frame with no store of its own, and its block holds only the header and the payload. Only a collection and `opaque` change them, and no
  release or free reads them; the glue mask leaves them out.
- **Candidates.** Std's `release` (`std.rt.alloc`'s and
  `std.rt.checked`'s) buffers a `CYCLIC` object when it leaves a count
  above zero (`suspect`). Bit 30 of the descriptor word (`BUFFERED`) says
  whether the object is in the buffer, which makes it purple outside a
  collection, so `suspect` returns at once for one already there. The
  release of any other object is the decrement alone. A retain does not
  blacken a purple object: a needless candidate costs a walk, not
  correctness.
- **A candidate's last count**. Its last release runs its glue at
  once, as any object's does, but the collector frees its block: std's
  `free` asks `keep`, which leaves a `BUFFERED` block in the buffer with a
  count of 0, and the next collection frees it before it marks anything
  (Bacon and Rajan's release of a buffered object). The buffer is
  therefore a plain list of addresses that only a collection removes
  from, and no object records its place in it. `free` takes counted objects
  only (`BUFFERED` is a header bit); the wake table, a raw block, goes
  to the free without the collector test.
- **Buffers are part of their holder**. A `std.rt.memory.Buffer`
  is a field of its holder, and its room is no object. A trace runs the
  holder's glue, whose `std.rt.Drop` calls run in every pass
  (`module.rt.drop.trace`): a `List`'s drop reads each element out
  and drops it, so its references reach `visit` as the holder's own.
  The buffer's own drop asks `hold_room`: while a trace marks or scans
  it keeps the room, and while it frees white objects it lists the room,
  which `collect` frees after the references to objects that do not
  take part are released, since one of those can be a reference into
  the room. `cycle_tests.hd` drops 200,000 rings of boxes linked through
  `List`s and checks the heap, and `uniq-list-cycle-collected` runs
  under checked mode's leak audit.
- **Tracing is the release glue.** `CycleTrace` runs the descriptor's
  glue on the payload with the `Tracing` global set, and `rt:release_ref`
  hands each reference to the collector's `visit` instead of counting it
  while it is set. So no type needs trace glue of its own: every glue
  releases its references through `rt:release_ref` and does nothing else.
  Outside a collection a release reads the global and never calls
  `visit`. Frame glue walks the saved ownership slots:
  moved and dead places are zeroed before a point saves its locals to the
  frame's save area (`susp::save_area`), and each `join!`
  result is guarded by its done bit. `EXITED` skips released body slots;
  providers and the child retain their separate ownership. The suspension
  plan selects the resume state; these saved zeros encode that state's
  live ownership, so tracing and final release cannot disagree.
- **Running frames.** `guard` of `emit/rt/frame.hd` sets `RUNNING` around body,
  helper poll and helper cancel execution, restoring its previous bit on
  every return. Direct resumed calls go straight to `Part::Body`, so the
  body itself is guarded, including a fresh body's materialized frame.
  This bit is separate from `ACTIVE`, preserving the suspension protocol's
  reentrancy checks. A collection never runs user code and therefore cannot
  change a frame's running state during its three walks.
- **A collection** (`collect(trace, release, free)`, called with three
  function values whose code is `CycleTrace`, `CycleRelease` and
  `CycleFree`) marks gray from each purple candidate, taking one count off
  each object a gray one references; scans, so a gray object with a count
  left, which something outside holds, and all it reaches turn black and
  get their counts back, while the rest turn white; then walks the white
  objects from the candidates. Each walk keeps an explicit work list, so
  a long ring needs no deep stack. The white objects are freed only once
  the walk is done, and then a white object's references to objects that
  do not take part are released as usual, which may free more and make
  new candidates for the next collection.
- **When.** `rt:new` collects first when std's `due` says the buffer holds
  at least the threshold's live candidates (those with a count): 10,000 at first, halved back
  toward 10,000 after a collection that frees at least half of what it
  marked gray, doubled after one that frees less. An allocation is never reached from release glue, so a
  collection never interrupts one. The entry's poll (`Helper::CollectPoll`)
  asks `due` too when it answers that the entry waits: a collection walks
  all that its candidates reach, so one at every wait cost a server its
  live heap a request. It first takes over the candidates that ended
  workers left. When the entry ends it collects whatever `due` says.
  Checked mode's poll collects after the teardown releases the
  bindings and before the leak audit, so a handle leaked inside a cycle
  is still reported. `due` also answers, with any candidate at all, once
  the pages in use are twice what the last collection for that reason left
  and 4 MiB at least, as Go's collector has it by default: one dropped
  ring can hold any amount of memory. Each such collection sets that limit
  anew, even when it left less than the old one, so as much as is live is
  allocated before the next. And it answers when at least 64 candidates have
  no count left and they are at least half the buffer; that collection
  only frees them (a sweep). A sweep walks the buffer once, so waiting
  for as many dead candidates as live ones makes each cost a bounded
  share, and the blocks waiting for it number no more than the live
  candidates, or 64. An allocation of a known size class asks `due` only
  on its slow path, when its class's head page is full or missing: a
  collection only becomes due as candidates keep blocks that nothing
  frees, so their class's pages fill and the next page waits for it.
  That delays a due collection by at most a page of each class, and the
  heap never grows by a page while one is due.
- **Memory.** The buffer grows with the live candidates and the dead
  ones a sweep waits for, at most as many again. The
  buffer, the work list and the lists of white and released objects are
  blocks of `std.rt.alloc`, which checked mode does not count as live.
  
- **Checked by** the conformance runtime cases in checked mode
  (`HD_CONFORMANCE_CHECKED`, run in CI), which audit every count at
  exit, including the eight cycles of §23.24 (`deep-equal-rings`, `deep-equal-visits-shared`,
  `local-closure-calls-own-name`, `local-function-recurses`,
  `named-local-functions`, `named-local-suspending-function`,
  `recursive-local-closure`, `reference-cycles-are-ordinary-data`). The conformance case
  `dropped-cycles-are-reclaimed` drops 50,000 rings and 20,000 recursive
  local closures; `crates/hd_driver/tests/std_rt/cycle_tests.hd` drops 200,000 of each and checks the heap.
- **Immutable recursive closures.** The std runtime tests also
  drop 200,000 recursive `:=` functions, with and without value captures,
  and check that `pending()` is unchanged. Their environments contain no
  self-binding cell; no collection is needed to reclaim them (§23.19).
- **Frame cycles.** `dropped-suspension-cycles` drops cold frames
  retaining arguments and closure captures, then resumes a nested direct
  call through a pending host write and collects while saved strings are
  stale. Checked mode audits the final heap on both engines.
  `std_rt/cycle_tests.hd` drops 400,000 argument/capture frame cycles and
  checks reuse in the normal allocator; checked mode quarantines freed
  blocks and checks their counts instead.
- **Cycle capability**.
  An object can be on a cycle only if what it holds reaches, through
  counted references, a value that can hold the object again.
  `cycle::object` (a list's header and buffers, a map's table, a data
  object) and `cycle::holding` (a closure's
  environment, a local's cell, an open value's box, an iterator's
  environment, which only open values hold) walk the types that the
  object's contents hold, through tuples, options, structs, value enums,
  list and map elements, data fields and explicit enum reference links.
  The object takes
  part when the walk meets a reference to a type whose existing objects
  the program may write (a write through it can add a back edge, and
  the type graph cannot say what it reaches), or an open value (a
  function value, a trait value, a context, a suspension, or a type the
  walk does not know). A reference to a type nothing writes is followed
  into its referent's contents instead. Which types may be written is a
  whole-program fact: a closed-world release build reads it from
  collection (`selfhost/src/mono/whole.hd`), and every other build treats every reference
  as writable. A type is written when a body names a mutable reference to it,
  but for one that is weakened to a shared reference where it is made and used
  nowhere else, as `box(v)` is where a `*T` is asked for
  (`unwritten` of `selfhost/src/mono/links.hd`): a tree that only such boxes
  build takes no part. A path through values alone is acyclic, even
  when it revisits its own type. Construction holds older values; a write
  first copies a shared collection buffer or value cell. That copy keeps
  the old object's edges unchanged, so the write cannot close a cycle
  through value edges. The visited-type set therefore ends a repeated
  value path without making it capable.
  A closure literal's environment is decided from its actual captures:
  a shared captured cell or a captured reference keeps it capable; copied
  or moved values use the same value walk. A type with an ordinary `fn`
  field remains open and capable. A suspending body's frame, a child's or a race's frame
  with glue always takes part. A host call's leaf frame takes part as `holding` says
  of its arguments' types.
- **Coverage.** `crates/hd_driver/tests/std_rt/cycle_tests.hd` checks that
  sharing and dropping value-only lists and closures creates no cycle
  candidate, while a dropped ring of references does.
- **No collector when nothing takes part**. The driver roots
  both sets of the runtime's frees and releases: with collector hooks
  (`free`, `release`, `release_known`) and without (`std.rt.alloc`'s
  `free_block`, `release_acyclic`, `release_known_acyclic`;
  `std.rt.checked`'s `free_acyclic`, `release_acyclic`,
  `release_known_acyclic`). `link/choices.hd` looks through what the exports
  reach for a descriptor with the flag `CYCLIC` (`any_cyclic`). When there is
  none, it points the runtime at the releases without hooks, and builds every
  helper again. `rt:new` then
  never collects, `rt:release_ref` has no
  `Tracing` check, and neither the entry's poll nor checked mode's
  shutdown collects. The init of `std.rt.cycle` is skipped too, unless
  code still calls the collector directly, as std's own tests do.
  The collector's functions are still rooted, since
  collection runs before any allocation is emitted; only the link drops
  them. The stage cases `crates/hd_driver/tests/cases/linked-functions/a-program-*-collector.hd` check that a program of lists and
  closures links no `std.rt.cycle` and calls `release_acyclic`, while a
  ring of references links the collector.

### 23.29 Wide Signatures And The Shadow Stack

A value of more than 16 scalars is one address (§23.3), but a function of
many smaller parameters, each its flattened fields, may still have a
thousand Wasm ones. V8 refuses a function type of more than
1000 parameters or 1000 results at instantiation, and wasmparser, which
`hd_engine` validates with, has the same limits. `link/wide.hd` lowers such
signatures before encoding, as clang's and Rust's wasm32 `byval` and
`sret` do:

- **The bound** is 64 Wasm values (`WIDTH` of `link/wide.hd`). Any bound under 1000
  is correct; 64 keeps every ordinary signature as Wasm values and moves
  only rare wide ones. The
  parameters and the results are bounded apart.
- **Wide parameters** become one `i32`: the address of a frame that holds
  each argument in order: 8-byte scalar slots and naturally aligned
  16-byte vector slots. The callee loads every slot into a local
  before anything else runs, so a suspending callee keeps its arguments in its own frame (§23.21) from then on.
- **Wide results** become none, and the function takes the frame's
  address as its last parameter. It stores each result in the frame's
  slots just before each `return` and at its end. Arguments and results
  share the slots, since the callee reads every argument before it
  writes a result.
- **The caller** reserves the frame below the stack pointer
  (`Global::Stack`), stores the arguments, calls, loads the results and
  moves the pointer back. Vector frames align downward to 16 bytes and
  save the incoming pointer for exact restoration, following LLVM's
  [`WebAssemblyFrameLowering`](https://github.com/llvm/llvm-project/blob/main/llvm/lib/Target/WebAssembly/WebAssemblyFrameLowering.cpp)
  base-pointer handling for stricter alignment. Scalar-only offsets and
  reservation instructions stay unchanged. A function under the bound
  never touches the stack pointer.
- **Uniform.** The pass rewrites every function, `call` and
  `call_indirect` of a wide signature by the signature alone, so
  instances, closures, adapters, vtable slots, suspension
  parts and runtime helpers that take a whole value (retain and release
  glue, codecs, copies) agree without knowing of it. A wide import or
  export is a compiler bug: the host calls those by their Wasm signature.
- **Counts.** The moves copy bits: a value's counts move through the
  frame as through Wasm values, and the frame is never allocated or
  counted, so a checked build audits the same counts.
- **The stack** is a downward region in memory 0 between static data and
  the heap start. `Global::Stack` and `Global::StackLimit` delimit it;
  the allocator cannot consume its pages. Its 128 pages are 8 MiB, Rust's main-thread stack; each thread's region is as large
  (`std/rt/thread.hd` `FRAMES`). Every reservation compares its size against `top - limit`
  before subtraction and reports `stack-exhausted` on failure. A frame
  larger than the entire region folds to that same panic at execution.
  References, value blocks, wide calls and local slots share this address
  space.
- **Wide bodies** put their locals in a zeroed shadow frame after
  signature and call lowering: a body of more locals than the engines
  accept (`selfhost/src/link/wide.hd`, V8's and wasmparser's 50,000). Every other
  body keeps Wasm locals, wide values included, as clang and rustc keep
  a wasm32 function's scalars in locals: a frame makes each local access
  a memory access and zeroes the frame at each entry.
  The rewrite includes scratch storage, so copies cannot recreate the
  local-count limit. One scratch local per Wasm value type, a branch
  selector, the frame address and a saved pointer for vector alignment
  suffice; unused declarations are removed afterward.
- **Exits** restore the frame on fallthrough, explicit return and a branch
  to the function label, including conditional and table branches. Calls
  reserve their argument/result frames below this frame. A resumed
  suspension restores its saved values into its fresh shadow frame.
- **Projection** reads only a sole field consumer at the original
  plain local read (`Read [$l]`) or whole `Read [*r]` position; a read through a reference
  with a field path, `Read [*r .f]`, loads only that field by itself,
  and a match over it borrows it as such a consumer does. It retains
  the selected field before the original owner may die, without copying
  or retaining other fields.

### 23.30 Known Block Starts

The backend avoids finding an object's block when its representation
already supplies the payload start, eight bytes after its header.
Interior pointers keep the page-table path: string slices, local
references, and open trait values that no counted reference holds.

- **Known counts.** The runtime's `retain_known` and `release_known`
  entries use `address - 8`. Null and static zero-count objects stay
  uncounted. Final releases use the existing allocation-free release
  worklist. Both release paths visit only while `Tracing` is set, buffer
  only `CYCLIC` objects; a `BUFFERED` block's free waits for the collector. Collection
  header copies inherit their original cycle eligibility. The emitter uses
  this path for cells, nominal heap objects, closure environments,
  suspension and collection headers, and collection buffers.
- **Known starts.** `pkg.own.starts` marks the counts of strings and trait
  values that the body itself allocated. They take this path too, though
  their type admits an interior address. The type of a `*dyn T` admits
  none, so its counts need no such mark.
- **Known leaves in shims.** A count shim marks each counted address
  whose type proves a payload start as known
  (`Address` of `pkg.layout.shims`), so the shims of struct
  and enum values, list element and map entry glue count those leaves
  through the known path. A string's bytes, a local reference and an open
  value stay unknown, counted through the page table. 
- **Counted references**. Every counted reference refers
  to a whole object (`ref.box.object`), and each reference type keeps its
  kind, `TyData::Ref { counted, .. }`, through every stage to this
  backend, whose `layout::kind` reads it as `Kind::Ref { whole }`. A thin
  counted reference is null or a payload start in every build, so it
  counts through the known path. So does the data address of a `*dyn T` or
  `*mut dyn T`: a counted reference became it, or a new object, a frame
  object with its zero count word, or null for a type with no values, as
  the pointer in a Rust `Rc<dyn T>` is one to the start of its allocation.
  A local reference may point
  inside an object (a field, an element), so a local `&T` value keeps
  the page-table path. The checker keeps a counted reference whole
  (`selfhost/src/check`):
  - it makes a counted `Ref` only for a whole object: a local's or a
    value's own storage (a cell, or a frame slot with its zero count
    word, §23.38) or what a counted reference refers to; a place inside
    an object, such as a call receiver's field, is a local reference;
  - a counted value stored in a local reference's local, or given as a
    block's value, takes the local type, since a lend changes nothing at
    run time;
  - an implementation on a reference type covers only its declared kind
    (`ref.type.kind-impl`), as its head, signatures and bodies write it.
- **Checked proofs.** Checked mode verifies that every claimed payload
  start agrees with `block_of`, then performs the existing audited count
  update. An incorrect proof fails even when the ordinary count would
  have found the enclosing block. `RefLayout` carries the same proof into
  generated reads and writes through references.
- **Class tables.** Two 20-entry memory tables give each class's size
  and `ceil(2^32 / size)`. The allocator initializes them in its own
  metadata prefix, beside the class heads. Growing the page table copies
  that prefix, and neither table needs a counted allocation. A small-page
  offset is below `2^16`; multiplying it by the reciprocal and shifting
  right 32 gives the exact quotient for every class. No variable division
  remains in that lookup. The allocator fixture checks every offset in
  all 20 classes against integer division.
- **Physical references.** Every reference is a physical address:
  a field or payload projection adds its offset, and a
  reference's identity is its address.
- **Counts as instructions** (`Ins::Count`). Emission writes
  each retain and release as one instruction until the optimizer is done
  with it, as Swift SIL keeps `strong_retain` and `strong_release`
  through its ARC optimizer. It names its runtime function, how many
  operands it takes, whether it retains, and what its operand is: any
  address, a known payload start, one this body made (`Of::Fresh`), or
  a value counted by a shim with no `Drop` hook. Every count pass reads
  that form, not the callee's symbol. The end of the rules segment makes
  each count the call of its runtime function; a dev link does so
  before its own steps. One predicate says which functions keep plain
  counts and their pairs: helpers, shims and cell glue.
- **One effect table** (`opt::facts`). Every rule asks one
  table what an instruction does: its pops and pushes, the locals,
  globals and memory it reads and writes, whether it may trap or calls,
  and its control, as Binaryen's `EffectAnalyzer` and Cranelift's opcode
  flags do. One named policy stands in it: a load or store never traps, since
  emitted code only reads what it holds or checked.
- **One operand index** (`opt::operands`). A forward scan of a
  body records, per position, where the operand on top starts and
  whether a stretch keeps the stack level (`Starts`); another records
  which instruction pushed each value (`Producers`). This is how the
  block-structure index records where each label goes. Block
  conditions, chained branches, rule 13's single use and every value's
  producer are lookups in them, and a rule scans only what it asks. Each
  query keeps the bound its backward walk had, 128 instructions, so
  code is unchanged.
- **Counts on constants** (`static_counts` of `opt::static_values`). A count
  whose every operand is a constant goes at link, in every pipeline. A
  constant address is null or static data, which no runtime counts:
  `retain` returns below `heap`, and the known path skips a count of 0.
  An operand is constant when a constant push makes it, through tees, or
  when it is read from a local that only such values are written to. A
  local proven only from itself, such as a loop counter, does not
  qualify. A string literal or a capture-free closure then takes no
  count. On json this removes 17 calls and 334 bytes, among them
  `Record.structure handle`'s retain of its static record.
- **A test before each count call** (`opt::count_tests`, every target and
  pipeline). A retain or release in a compiled body first tests what its
  call would answer: a known payload start, null and the header's count, and
  on a release `Tracing` too, since a gray object's count can reach 0 in a
  mark. An interior address must be at least the immutable initial heap
  base rounded down to 4 KiB, which AArch64 compares as one shifted
  immediate. Null, static data and stack slots lie below it and have no
  count; the helper checks any address in the last partial page itself.
  An extension imports that floor or, when absent, skips only null.
  The runtime's own helpers keep plain calls:
  their fields mostly hold real counts, so the test costs more than it saves. It runs after `static_counts`, which sees the untested counts, and before `coalesce`. A
  checked build reports what it skips (`hd.skipped`).
- **Inline fast paths** (`inline_counts` of `opt::counts`), in an
  optimized build. Every `RetainKnown` and `ReleaseKnown` call becomes
  inline code over `address - 8`. A retain
  adds one unless the address is null or the count is 0 (static data). A
  release takes one off when the count is above 1, the object is not
  `CYCLIC` and `Tracing` is clear. Otherwise it calls `ReleaseKnown`,
  which handles the last count, a cycle-capable object's `suspect`, and
  `visit` while the collector traces. That call is also made for a count
  of 0 while tracing, since a gray object's count can reach 0 in a mark.
  An acyclic module (§23.28) drops both collector tests. Interior and
  dynamically typed addresses keep their calls, and checked mode keeps every count a
  call so that its runtime audits them.
- **Direct retain calls** (`selfhost/src/link/leaves.hd`). The
  retain helpers `rt:retain_known` and `rt:retain_any`
  only forward to std's `retain_known` and `retain`. They stay distinct
  symbols through the link's count passes, which read them. After those
  passes, a non-checked link calls std directly, so no retain pays a
  forwarding call: `native` runs one call per retain fewer in the
  runtime's own helpers, and V8 inlines one level fewer. A checked build
  keeps the helpers for its audit, and a REPL session for its later
  inputs. 
- **Leaf calls inlined at the link** (`selfhost/src/link/leaves.hd`). A
  callee of no locals whose body is one constant or global read per
  result, and reads no parameter, costs no more than its call, so every
  call of it becomes the drop of its arguments and its body, as LLVM's
  inline cost always inlines such a callee; a leaf that is a count
  operation keeps its calls, the count views' sites. A forwarder, a
  count shim or cell glue of no locals that passes its parameters in
  order to leaves that give nothing and then to one last call, is a
  call of that last callee, as Binaryen always copies such a trivial
  function. Only the compiler's glue forwards, since a source
  function's frame is a line of a panic's backtrace; a leaf neither
  calls nor traps, so it is never on the stack at a panic. A forwarder's call
  moves only where both callees are the same count operation, so the
  count views read the same sites, and never past a runtime helper.
  After the link's passes a `Drop` hook with nothing to do, such as
  `List[f64]`'s, is such a leaf, its value's release shim a forwarder,
  and `rt.cycle.hold_room` a constant. A function marked
  `@inline(.Never)` or `@cold` keeps its calls (`annot.inline.never`).
   The TIR inliner runs before the backend writes its helpers'
  calls into std (`std.rt.alloc.metadata` from `rt:alloc_class` and the
  free fast paths), and of those calls the engine `native` replaces only the
  ones of its smallest functions (`selfhost/src/qbe/uses.hd`), so the others
  would otherwise stay calls. The caller takes over the leaf's static
  data references, which keep alive the data a folded address names (a
  debug build asserts that no reference is lost). A REPL session keeps
  the calls for its later inputs. 
- **Tiny functions copied at the link** (`selfhost/src/link/tiny.hd`).
  An optimized build then copies each function of at most 8 instructions
  and no loop wherever it is called, as Binaryen's `alwaysInlineMaxSize`
  does: glue, the runtime's own and the program's alike. The TIR inliner
  cannot, as it sees neither the emitter's glue nor what a count or a
  wide signature becomes. Callees go first, and a function counts at its
  size once its own calls are copies, so a call becomes at most 8
  instructions however deep the chain, and a cycle keeps the call that
  closes it. A call in a copy takes the callee's anchor as an inlined
  frame (`hd.inlined`, §15.9), so a panic's trace reads as if the call
  were there; a function whose calls stand for more than 8 frames is not
  copied. A function that ends in a trap and one marked
  `@inline(.Never)` or `@cold` keep their calls. For a tool that lists
  counts, the copy of a function that does its caller's count is that
  count, and any other brings the counts of its own, at the call
  (`noted`), so the bytes are the same with and without a tool. A limit
  of 8 adds 0.2% to the compiler's front stage and at most 0.2% to any
  benchmark program. 10 adds up to 1% to a small program that builds
  strings, 16 adds 7.6% to the front stage as it puts the empty test of
  `Buffer.drop` at every drop, and neither runs measurably faster.
  Copying only the test that a larger function starts with, LLVM's
  `PartialInlining`, took off 4% of the compiler's calls and 0.3 to 2% of
  its time, by the order of the functions: too little for its 250 lines.

  A dev build makes the same copies, by what a function costs instead of
  its length, since no pass has cleaned its code: a constant, a move
  between locals, a bracket and an arm that ends in a trap cost nothing
  in machine code, as LLVM's `InlineCost` has free instructions. One that
  costs at most 8, has no loop and has at most 64 instructions is small
  (`wasm_opt/ends.hd`, `is_small`). The emitter runs the local rules on
  those alone (`emit/clean.hd`, `small`), so the store keeps what each
  caller gets, and a link pays for no pass. It also decides there which
  are small: a stored function too large then stays a call, however small
  its folded code is. A packed function (§23.45) takes a copy as
  instructions that `patched` splices into its bytes. The link makes the
  jumps of unpacked functions before the copies, as packing has made
  them, so a build that shows its instructions to a tool has the bytes of
  one that does not. At a jump the copy returns; one that would itself
  jump stays a call, since its frame would stay. `hd test` of two of the compiler's own test files
  takes 35 to 42% less time. Limits of 12 and 20 ran no faster and took
  the machine-code compiler longer, and 5 ran 11% slower. A fixture of a dev build
  (`tests/cases`) and an audited build have no copies: each shows a
  function's own code.

### 23.31 Parameter And Projection Loans

The borrow pass lends a read through a `&T` or `&mut T` parameter from
the caller's ownership: the caller keeps the referent alive for the
call, so a read with no call that may write in its span takes no count
(docs/compiler/tir-v2.md, "Borrow", rule 3). What stays the backend's
is below.

- **Read the selected field.** A place reads only its field:
  `Read [*$0 .x]` and `Read [*$0 [%i] .x]` load that field's leaves
  (`Em::read_part`).
- **Exclusive copies** (exclusive mode). In release, a body whose read
  through a `&T` or `&mut T` parameter would borrow across a call that
  may write, were nothing else able to reach the referent for the call,
  gets its passes run a second time in exclusive mode
  (`sub_flags::EXCLUSIVE`): that read borrows unless the call receives
  the reference itself. Collection gives a direct or static trait call
  the copy (an instance of its own, keyed by `defaults::EXCLUSIVE`) when
  each relied-on argument is `&` or `&mut` of a part of a local no
  closure captures, or of what one of the caller's relied-on parameters
  refers to, with no other dereference, element or top-level binding,
  in a body with no suspension point (`pkg.mono.exclusive.exclusive_args`):
  exclusivity then lets nothing else write it during the call. A trait
  table's slot of a `&mut self` method runs the copy when the copy relies
  on its receiver alone and every dynamic call of the method passes a
  trait value behind a `*mut` that its caller loans exclusively for the
  call: the object's loan check then stops any other write
  (`Cx::exclusive_slots`). Every other call, a function value's
  included, runs the plain body, and no borrow flag is needed.
  A caller that hands its own parameter on to a relied-on position gets
  a copy too (`pkg.program.component`).
- **Checked by** fixtures covering invalidating alias calls, generic
  getter temporaries and early returns.

### 23.32 Element Field Stores And Constant Branches

The backend makes `bodies[i].vx = e`, on a list of value structs, one
store.

- **One field store.** A write into a field path of a list element
  (`xs[i].p.x = v`) is one `IndexMut.index_mut` call and one
  `Store [*%r .p .x] v` through the reference it returns, which stores
  only the field's values at their offsets. A field with counted references releases its
  old value after the new one is counted. Reads already load only the
  projected field (§23.31). A field of a local, a top-level binding
  or a referenced value is stored in place the same way
  (`selfhost/src/emit/place.hd`).
- **Constant branches** (after `opt::constants`).
  An `if` whose condition is an `i32` constant becomes a `block` of the
  arm that runs, which keeps every branch depth inside it, in the same
  linear walk that carries a literal a dominating write stored to a read
  of its local (`selfhost/src/wasm_opt/constant.hd`).
  For the `native` pipeline (`flags::DOUBLE_ADD`), the same walk writes
  a float times 2.0 of a local's value, on either side, as that value
  plus itself, as LLVM's `DAGCombiner` does: exact in IEEE 754 for every
  value, NaN included. V8's TurboFan already does it, and
  Liftoff runs the add slower.
- **No buffer cache.** Each access loads the list's header, buffer and
  length and checks the index; caching them in locals ran slower on V8.
- **Checked by** `lang/types/collection-values/list-element-places.hd`, which writes a
  string field and a nested struct field of an element, and
  `lang/types/collection-values/list-reads-see-every-change.hd`. The second reads lists
  after pushes, element writes, calls that change the list through a
  reference, and copies.

### 23.33 Instruction Origins For Development Views

The backend keeps source attribution outside the instruction stream.
With `Packages::instruction_origins`, a link gives the module bytes and an
off-band function map; else it gives the same bytes alone. Mapping adds no
instruction, anchor or Wasm section. The existing call-only `hd.lines`
anchors and panic reporting keep their behavior.

- **Origins.** An emitted body's parallel table names its TIR instruction
  at each instruction index. The item path identifies the source body;
  the driver or harness resolves its syntax node to a source span. A
  source-less generated helper has no item or origin. Frame setup and
  function exit use the body's scope origin, except the exit's releases:
  each uses where its place began, so a statement's excerpt shows the
  exit releases of what it bound. A TIR local's release uses its
  first positioned binding (a `Store` into the whole local), an
  instruction value's its own
  instruction; a parameter's stays at the body's. An early exit's
  releases use the scope they end, including an exit through several
  scopes. Last-use cleanup follows the statement containing that last
  use instead.
- **Rewrites.** Unchanged and moved instructions keep their own origins.
  A merge takes the first available origin among the instructions it
  combines. An expansion copies the replaced instruction's origin to
  every resulting instruction. Deleted code has no resulting entries.
  Constant propagation from another function keeps the read's use site.
  Each optimizer, wide-value and suspension rewrite maintains the table
  with its instruction changes; the metadata never affects matching.
- **Final offsets.** A mapped function records its pre-optimization origin
  table and each final encoded instruction's body-relative byte offset,
  including local declarations in that offset and the implicit final
  `end`. Zero-width call anchors have no encoded instruction entry. Raw
  compiler-generated helper bodies have no instruction-origin table.
  Mapping does not require dense anchors and cannot interrupt a peephole.
- **Names.** A mapped function also names what its code refers to
  by index, for the stage fixtures' `wat` view. Each Wasm local is named
  by its TIR local (`$N`; `$N.PATH` for each value of a local of several,
  where `layout::value_paths` gives a struct field by name, `$N.pos.x`,
  and any other value by its index, `$N.1`), by the role of a parameter that is no TIR local (`frame`,
  `env`, `ctx`, `providerN`, `providerN.vtable`, and `args`
  for a wide signature's frame address), or not at all for a temporary.
  Local renumbering (rule 10 of `wasm_opt/mod.hd`) and wide-signature lowering
  carry the names to the final indices. Each static data address a body
  pushes is listed with what it holds: bytes, a vtable's slot functions,
  or a name (`empty-object`, `empty-buffer`, `""`, a top-level binding's
  slot). Each global the body names comes with its binding's path, or
  the runtime's name for it. An instance lists its type arguments by
  their printed names (`FunctionOrigins::type_args`). The tables change
  no byte of the module.

### 23.34 Development Fixture Retention

`Entry.Fixture` gives the linker private instance roots. Every collected
instance defined in the case module is retained, including closure bodies,
named generic instantiations and generated suspension parts, even if a
constant branch or cross-function fold removes its last caller. Their
normal dependencies remain reachable by the ordinary helper walk.

These roots are separate from exports: fixture functions keep their
declared ABI, including wide signatures lowered through the shadow stack.
No executable entry, Termination conversion, host providers or callable
exports are synthesized. Ordinary builds still prune from their exports.
The driver exposes this only through the development `Goal::Fixture`
API, with sorted notes for generic definitions lacking an instantiation;
there is no CLI flag or language rule.

### 23.35 Layout And Count Development Views

The fixture driver exposes concrete struct declarations. It uses emission's `mem`, field parts, counted
walk and cycle analysis. Field names come from the declaration (`pkg.layout.shown.field_names`);
counted-leaf paths and count labels reuse `layout::value_paths`. Field paths are source names; nested offsets and
counted-leaf offsets are bytes from the value's base. Conditional leaves
mark enum/option payloads; the cycle bit uses `cycle::object` for that type.
Generic declarations without a concrete declared type are not layout roots.

Mapped functions also expose final count/free operations. Typed counting
sequences carry a type label in their source-map metadata. Internally,
extra origin tokens follow the body's real TIR instruction range and map
back to that instruction and label. Existing rewrites copy those opaque
tokens, so the view needs no new optimizer instruction or Wasm anchor.
Public pre-optimization and final maps always resolve back to real TIR
instructions; the tokens never enter Wasm or source-span consumers.

Only surviving count/free calls are reported. An inlined count fast path
and its fallback share one operation label, rather than appearing twice.
Direct runtime calls without a typed counting sequence use a runtime
object label (`block` or `counted reference`). Labels describe the counted
value's type, not dynamic invocation counts or whether a nullable/static
pointer takes the helper's no-op branch.

The stage cases (`selfhost/src/cases`) have exact `layout` and `counts`
views. Layout filters source declarations; counts filters final operations
with the source spans, excluding std/helper bodies and context outside the subject. Topic
files in `hd_driver/tests/stages` cover padding, nested/List fields,
conditional counted leaves, cycle capability, parameters, returns, loops,
field writes. A backend encoding regression covers direct frees. The WAT
view remains a separate topic/tool.

### 23.36 Span Loans

The borrow pass lends a local's read for the span in which its value is
used (docs/compiler/tir-v2.md, "Borrow", rules 1 to 4). The read takes
no count and its last use releases nothing; the local's own count keeps
the value alive.

- **The span.** The statements from the read to its value's last use,
  with every block they run.
- **The rule.** The read borrows when nothing in the span can drop or
  replace the local:
  1. Every use lends: no use needs a count of its own (an owned
     argument, a store, a return).
  2. No `Store`, `Drop`, `move` read or mutable `Ref` of an
     overlapping place stands in the span.
  3. No `Ref` starts from the local, no closure captures it, and it
     lives in no cell. Then no call, global or write through a
     reference reaches it; only the body's own instructions change it.
     A call that receives `&mut l` therefore keeps the read's count.
  4. The span holds no suspension point.
- **Why it is safe.** A jump out of the span leaves the read's remaining
  uses behind. A change of the local inside the span is a `Store` or a
  mutable `Ref` of its place, which rule 2 excludes.
- **Emission.** A borrowed read takes no count, and a local the
  passes store a borrow into holds none: `selfhost/src/memory/lent.hd`
  takes out what the body states of either.
- **Fixtures.** `hd_driver/tests/cases/counts/`: the element read and
  write of a local list, a method call on a local reference, a
  reference argument and a push to a list field take no count.
  `local-moved-inside-the-span` keeps the count, by rule 2. A list
  index whose argument replaces or lends the list mutably is a
  `conflicting-access` (`ref.elem.access.index`), so rules 2 and 3 have
  no index fixture.

### 23.37 Range Bounds

The backend removes the second comparison when a range advances: the
checker reuses the iteration's less-than result. A literal exclusive
range uses that one exit test and increments directly, since an entered
iteration is strictly below the endpoint. Dynamic and inclusive ranges
keep their endpoint handling, including the largest integer value.
Advancing still precedes the user body, preserving `continue`.

A list's element bounds check is std's: `Index.index` and
`IndexMut.index_mut` compare the index with the length and panic past
it, an ordinary branch.

### 23.38 Locals In The Frame

A local that a reference refers to lives in memory, since
the reference is its address (§23.20). A local reference never outlives its use: the checker
keeps every `&T` and `&mut T` from escaping
(spec/lang/13-values-and-references.md#local-references). So a local
that only local references lend lives in a slot of its function's
frame on the **local stack** instead.

- **The bit.** The checker erases the reference kind before TIR, so it
  records it in the `Ref`'s data word as `REF_LOCAL`: a `&T` or
  `&mut T` expression, and the address a call's `&self` or `&mut self`
  receiver takes. Nothing reads a callee's body: the bit comes from the
  declarations alone.
- **Which locals.** The ownership passes mark the **frame locals**
  (`selfhost/src/own/frame.hd`): a local of the function's root sub-body,
  a parameter too but not a capture, every `Ref` of whose storage is a
  local reference there, in a root with no suspension point. A parameter
  moves into its slot at entry, as it would into its cell,
  so the slot is its home for every later read and write. No value that may
  point into it (its origins, as the checker's
  `spec/lang/13-values-and-references.md#dependent-results` solve them)
  may be stored outside the body's locals, returned, awaited, captured or
  read by a cleanup suite. The passes count each use of such a value as a
  use of the local, so its `Drop` follows the last one: a bound
  reference's (`let r = &x`), a dependent call's source's and its
  result's. No such use lies outside the local's scope
  (`spec/lang/13-values-and-references.md#local-scope`), so the `Drop`
  stays in the local's block, and a loop's next iteration sees no
  reference into the last one's value. A frame local's count is never
  taken (`REF_TAKES`). Its `Ref`s carry `REF_FRAME`, and a
  local all of whose `Ref`s do lives in a slot.
  Every other local keeps its cell: a closure's capture, a
  local of a closure's body or a suspending one (but see suspending
  roots below), one a
  counted `*T` refers to, and one an escaping value may point into.
- **The slot** is the cell's layout with a zero count word before it, as
  a static object has, so `retain_known` and `release_known` do
  nothing there. The value is stored at the declaration, after the last
  value in the slot is released. The local's release releases the value,
  not the slot. A reference into a slot takes no count, and neither does
  one made through it to a part of its referent, a read of all of one, a
  block's value that only such references reach, or a local every store
  of which stores one: each is a local reference. A count of a slot's
  address would do nothing.
- **Getters.** The inliner copies a reference getter, a callee whose
  result holds a local reference and whose one reference parameter is
  its source (`selfhost/src/inline`, `takes_reference`). Its `self`
  binds a reference into the caller's slot, so `*user.age()` in a loop
  is a load through the slot's address.
- **The local stack** shares the checked frame region and pointer of
  §23.29. A function reserves its slots at entry and restores the pointer
  at every exit (`emit/frame.hd`). Slot headers have zero counts;
  page-table classification keeps references to frame storage uncounted.
  A single-use aggregate initializer can write directly into its slot
  when the declaration does not release an older payload. A borrowed
  descriptor retains its own layout and initialization path.
- **Suspending roots**. A root with a suspension point
  keeps its locals in its frame object, which outlives each await, so a
  local whose every `Ref` is a local reference that one `Await` takes as
  an argument, or one `Call` whose result is `void` or `bool`,
  lives in a slot of that object (`storage::framed_slots`), between the
  frame's header and its save area. Such a call never suspends its
  caller and returns nothing that points into the slot. The await calls a known
  body directly, which saves the reference uncounted in its own frame;
  the caller drops that child before its own locals' ends, on
  cancellation too. An await of a trait value's method builds a cold
  frame that counts the reference, which would count the caller's frame
  through the page table, so its locals keep their cells
  (`selfhost/src/memory/by_value.hd`). A body called directly runs with no
  frame until it suspends, so its first slot store makes the frame
  (`Em::own_frame`). The invocation owns that frame until a suspension or
  a cancellation hands it out, when the frame takes its count of the
  providers. A Ready exit hands the frame straight back to the allocator
  (`rt:free_frame`): nothing else counted it and its glue would release
  nothing, so the free takes no count, no drain and no glue. A frame's
  size is known when its constructor helper is built, so it takes its
  size class's allocation (`Helper::NewFixed`). Per run, that is one
  class allocation, which a first suspension makes anyway, in place of
  one cell per local.

### 23.39 Drive Slots

A bang method's vtable slot is its cold constructor
(§23.21). So a call awaited at once, such as `println`'s
`Console.write` through `&mut dyn Console`, made a frame even when the
host finishes the call at once. Such a call goes through a second slot
instead, the method's **drive slot**: the cold call and its first poll
in one (`Slots.drive` of `selfhost/src/emit/signed.hd`).

- **Awaited at once.** A bang call `x.m!(args)` of a trait value, a
  shielded one in a `using` suite too: it steps as a direct shielded
  await does. Or a cold call `x.m(args)` that
  `block_on` drives, either as its argument or through a local. The
  call is stored in the local, and `block_on` moves it out. Only drops
  of other values may run between (`drive::block_on_of`). Any other cold
  call, such as a suspension kept for `join!`, uses the cold slot. Only
  a method that is not generic, of a trait with no type arguments but
  rows (`AsyncDisposable[$ R]`), has a drive slot, so all of the trait's
  vtables have the same shape. In a closed program, a method that only
  drive slots call keeps a trapping normal slot (`Driven.only`).
- **The vtable.** Before any vtable is built, `drive::collect` reads
  every body for the methods that some call awaits at once. Each vtable
  of their trait gets their drive slots after its method slots, in
  method order (`built` in `selfhost/src/tables/slots.hd`). A program with no such call has
  no drive slot, and its module is unchanged.
- **The slot.** `(data, arguments) -> (frame, results)`. A result that is
  a block comes as its address, which the caller copies before anything
  else runs. Frame 0 means
  the call is done, and the results come with a count each. Otherwise
  the frame is Pending, the results are zero, and the caller holds the
  frame's count. A host provider's slot (`Helper::HostDrive`) calls
  `.start` itself. Only a call the host leaves pending gets the leaf
  frame that the cold slot would make. Its handle is stored and
  registered with the current waker, as the first poll leaves it. An hd
  provider's slot (`Helper::Drive`) calls the cold slot's function,
  polls the frame once, and releases it when it is done. That is the work and the allocations of the cold slot. An implementation that
  completes at once (§23.21) is driven by its body's fresh path
  (`Helper::DynSlot` with `body`): no frame is made. A trapping cold
  slot gets a trapping drive slot.
- **The caller.** At a bang point, a fresh start calls the drive slot.
  A Pending frame becomes the child and the task suspends as before; a
  resume polls the child. For `block_on`, the forbidden-context check
  moves to the cold call, ahead of the drive. The call's value is the
  frame, or 0. `block_on` waits only while the frame is Pending, and
  polls after each wait. Releasing 0 does nothing, so the local and its
  drops stay as they were.
- **Cost.** Each vtable of the trait gains one word per driven method,
  and the module one table entry and one function per drive slot. The
  host slot still links the leaf frame for a pending call, so the module
  does not shrink.
- **Hosts.** A host answers a may-wait call ready at its `.start` when
  it completed there. Console output never waits:
  `Console.write_sync` is one import that may block, so `println` makes
  no frame.
- **Yielding.** A ready drive continues at once, as a bang call of an
  hd provider that never waits does: the guest has no run queue to
  read, and due timers are known only to the host.

### 23.40 Promoted Arguments

LLVM's `argpromotion`. A `&T` parameter whose referent is
a small value the body only reads is passed by value. The caller passes
the value, not the address of a local, so the local needs no frame slot
(§23.38) or cell, and the callee loads nothing. The language and the
declared signatures do not change. A promoted call is release only, and
dev builds keep the address at a call; the inliner's by-value binding
(below) runs in every build. The optimized pipeline declares the step `ArgPromote`
(`selfhost/src/opt/steps.hd`), which a link reads as `F_ARG_PROMOTE`.

- **Which referents.** `promotable_referent` (`selfhost/src/layout/facts.hd`): a thin,
  read-only reference to a value held in locals with no counted leaf and
  one to four Wasm values. That is a number, `bool`, `char`, or a small
  struct, tuple or enum of them.
  A promoted copy also takes a referent with counted parts
  (`lent_referent`), such as a `string` or a small struct holding one,
  lent with no count: the caller's read of its local is a loan (no
  retain, and its `Drop` releases nothing), and the copy receives the
  parameter borrowed (`Own::lends` and the call's lends add the mark's
  mask), so it owns no count either. The copy's reads keep the modes the
  passes gave the reads through the reference, so a value it keeps,
  returns or passes on as owned is a copy with a count of its own.
  Such a loan needs its local alive over the call (`held_args`): a frame
  local (`REF_FRAME`), whose `Drop` follows the call, or a `Ref`
  that takes its local's count (`REF_TAKES`), as `make().size()`
  lends its temporary. The caller then moves the value out of the local
  into the argument, with no cell, and the `Ref`'s own `Drop`, after the
  call, releases it. Any other `Ref` keeps the address, as its local's
  `Drop` may come before the call.
- **Which parameters.** `read_only_params` (`selfhost/src/own/promote.hd`): every
  place rooted at the parameter is a `Read` through it (`[*$p .f]`) or a
  `Drop` of it. A read of all of it counts too when its value is only
  read through (`[*%v .f]`), dropped or matched, as `match self:` in a
  `&self` method reads the tag; the copy reads the referent
  there. A whole read of the reference (to store, return, compare
  with `is` or pass it on), a `Ref` through it, a `Store` through it, a
  capture and a suspension point each keep the address.
- **The copy.** Collection gives a direct or static trait call its
  callee's promoted copy at its type arguments
  (`selfhost/src/program/promoted.hd` makes it; `pkg.mono.cx.copied`, keyed
  by the mark `defaults::promoted(mask)`), when the target is the plain
  instance and each promoted argument is a read-only `Ref` of a part of a
  local no closure captures, used only by the call and its `Drop`s
  (`promotable_args`). Collection computes that
  candidate mask once; the callee returns a nonzero subset, so no caller
  recheck is needed. The job that owns a body also says which parameters it
  could take by value, so collection reads the bodies of the callees it copies
  alone. Thus one argument passed on
  from a reference keeps the others promoted. A call that may also run
  the callee's exclusive copy (§23.31) runs the promoted copy of
  that one, which borrows across calls what the plain body counts. The
  copy's parameter local has the referent's type, and its reads drop the
  dereference (`promote::promote`), so the copy's
  Wasm parameters are the referent's values (read from the copy). A trait value's call, a function value's adapter and
  every piece of glue (vtable slots, map key operations,
  host codecs) call the plain instance, which keeps the address; the link
  drops it when nothing calls it.
- **The caller.** Once a link knows its callees, a pass over its copy of the
  body (`selfhost/src/memory/by_value.hd`) finds each such argument: a `Ref`
  passed to a parameter the callee instance's mark
  (`defaults::promoted(mask)`) takes by value. It becomes a `Read` of its
  place, a `borrow`, or a `move` where the `Ref` took its local's count. A
  local that no other `Ref` lends loses its storage row, so it lives in Wasm
  locals. A plain function also reads the value for the primitive comparisons
  it lowers itself (`eq`, `cmp`, `partial_cmp` on a promotable referent),
  which load the referent anyway.
- **The inliner.** Every build copies an ordinary callee that takes
  references when each referent is one a promoted copy takes
  (`lent_referent`, counted parts allowed) and the copy only reads
  through it (`selfhost/src/inline`, `by_value`), at a call whose
  argument for each is a `Ref` as above (`promotable_args`). The copy is
  promoted, and the caller's `Ref` becomes a `Read` of its place
  (`pkg.inline.policy`), so the copy's parameter binds the
  value: no reference lives in a local, which keeps the reason such
  callees stay calls away. The inliner runs before the passes, so
  a counted referent's read is theirs to decide: a temporary's count
  moves into the copy, and a local that stays unchanged lends its value.
  `Display for i64.to_string(&self)` copies this way, and so does
  `build(n).len()` for a `len(&self)` on `string`. A dev build copies
  hinted `&self` readers as it copies hinted `self` ones. Once no
  capture, `Ref` or run-time loan of the caller's local is left, the
  copy clears its captured flags (`settle_captures` in `selfhost/src/tir/captures.hd`), so
  the passes and the list emitter treat it as a local only its
  instructions change.
  For a referent with counted parts the argument may also be a `Ref` of
  an element of a list a local holds, or of a place behind a reference
  (`inline_args`): `xs[i].len()`, `self.s.len()` in a `&self`
  method. The reference keeps the list or referent live through its
  lifetime dependency; the value read borrows. The copy reads the place
  once, at the `Ref`, where the callee would read through the reference at each use, so a
  place behind a reference needs the copy, and the caller from the `Ref`
  to the call, to write nothing the body does not own
  (`selfhost/src/own/writes.hd`, an intrinsic's declaration for a call: the
  inliner may run before the callees' summaries). A temporary such a
  copy binds (`Text(*self).size()`) forwards the borrow of the place it
  was read from to the copy's `self` (the forwarding locals of
  `selfhost/src/own/forwards.hd`), and `selfhost/src/memory/lent.hd` lists each with no count.

### 23.41 Stored Units

A dev link keeps each instance's emitted unit in the store and merges it
into a later link while its inputs are unchanged, as rustc reuses
a codegen unit's work product (`determine_cgu_reuse`) and wasm-ld merges
object files.

- A unit is one instance's emission on tables of its own
  (`selfhost/src/emit/unit.hd`): the functions it defined, its count shim
  requests, its table edits and its static data requests. Its symbol,
  global and signature tables hold every entry it names in first-use
  order, so nothing in it depends on the module or the run.
- The merge (`Linker.merge`, §23.45) runs in content order: it interns the
  unit's table entries, places its static data and applies its edits. Each
  function is renumbered once, where its code is read. An entry the module
  has keeps its id and the others are added in the unit's order, so a
  stored unit and a fresh one leave the module the same. Cost: one intern
  per table entry, one step per static request and per instruction.
- Stored form (`selfhost/src/emit/unit.hd`): first the few facts that the
  link needs before its merge (the count shims and vtables it asks for),
  then the tables and what each function is, and last
  each function's code with its length before it. The linker reads the
  tables without the code, as ThinLTO reads a module's summary without its
  bodies, and the driver only copies bytes. In a build that is not optimized
  the code of most functions is final Wasm with relocations (packed
  functions, §23.45). A type's form is
  a listing of its variants and fields, exhaustive in both directions, so
  a variant the listing lacks is a compile error. Types are rows of the program's type tables
  (`pkg.types.wire`), as a TIR body's are. A unit that names a recursive
  boundary codec or a package host interface, which the module numbers, is
  not stored; nor is one the merge emits again in order.
- Vtables: a unit holds none. It names the coercion that needs one, the
  payload's type, and how many symbols and count shims it had named by then
  (`TraitTable`). The link builds the table between those and the
  later ones, once per payload representation (`selfhost/src/tables`), so
  the module is byte for byte the one a single emission in order makes, and
  no unit is emitted twice for its vtables. rustc's codegen units and
  wasm-ld's comdats instead emit a copy each and let the linker keep one.
  The collected table's number is the link's, so no unit or key holds it.
  Cost: O(1) in the unit, and one table per representation in the link.
- Key (`selfhost/src/link/keys.hd`): the run's fingerprint (toolchain, pipeline, profile,
  settings; not the program's declarations), the few
  program-wide facts that any unit may read (threads, the runtime, the types
  whose objects the program writes), the instance's key and its content: its
  body without node indices (`pkg.tir.wire.tir_hash` / `OP_BLOB_HASH`), entry root, what
  it and its callees receive lent, and what collection found of it, which it
  hashes itself (`selfhost/src/mono/unit_facts.hd`): its call targets by
  stable names, the closures its types reach with what each captures, its
  loan rows, and its slot facts (`Collected.slot_facts`): the kept slots of each trait whose
  table layout its code reads and the final digest of each table it
  builds. A vtable keeps only the slots some trait-value call names,
  so a dyn call's slot index and a widening's parent
  offset depend on the whole program's calls.
- Decisions of the whole program: a unit's key holds what its own code reads
  of them, so the units of std that one program made serve the next, whose
  tests, loans and awaits are others. An instance's digest says whether it
  and each target it names complete at once or are coinductive flags; for
  each trait through whose values it calls, which methods the program drives
  or completes at once; and which of the types that its accesses and loans
  reach a loan may hold. The emitter gets the loan types from that list
  alone (`Inst.lent`), so it cannot read one that the key lacks. An init's digest
  holds the list of a test program's units. Cost: one hash per decision and
  one step per target, per trait an instance calls through and per loan. As
  rustc's `try_mark_green` stops at a query whose result is the same, not at
  the crate that asked.
- Engines: a module that only hd's own engine runs has functions in the
  low-level IR (`selfhost/src/emit/direct.hd`), so its units' keys say so. The
  units of every other module are the same for each engine.
- Bindings: a unit's key holds the place in static data and the constant of
  each top-level binding that its body names, by the paths of the body's
  wire form, and an init's holds all of them. So another value of a constant
  emits its readers and the inits, and another list the inits alone. The
  callers of a reader are not emitted again: what they read of it does not
  say the value. Cost: one hash per binding and one step per name.
- Declarations (`selfhost/src/program/declared.hd`): the
  content holds the declarations its emission can read, not one hash of
  every declaration, as rustc keys a query on its inputs' fingerprints.
  They are the non-std declarations its body names (the body wire
  form's path rows), its type arguments, its call targets' items,
  arguments and results, and its loan rows' types, each with its
  ancestors (a method's impl). Each is hashed deeply: a graph of the
  program's non-std items, each an item's record hash
  (with tables of its own, so names are paths)
  with an edge to every declaration it names and from every declaration
  an impl names to the impl (a type's `!Copy`, drop hook, associated
  types and trait impls), condensed by Tarjan's algorithm; a component's
  hash holds its members and the components it reaches. So adding a
  function no unit reaches emits none again, and a struct's new field
  emits every unit that reaches the struct. The modules divide among the
  link's threads, each of which reads its share's records, and one job
  joins them. Cost: one record read and written per non-std item and one
  visit per node and edge per link, and one probe per declaration a unit
  names.
- Reads: emission reaches another instance only by key, and the emitter
  lists each with the unit. A stored unit keeps each read
  instance's content and is reused only while each is unchanged, as
  `try_mark_green` checks a work product's dependencies.
- Summary reads: a release unit's emission reads its callees'
  release summaries through the environment (the
  return-loan layouts, `call_writes`, `param_fields`) and some checked
  bodies. The store records each such query with its answer, as
  `selfhost/src/program/red_green.hd` checks an owned component's
  (`selfhost/src/link/units.hd`, `selfhost/src/program/reads.hd`), and reuses a
  unit only while each answer is the same. What the emitter asks about a body's calls
  (`selfhost/src/emit/sites.hd`) it names in the answer, with each unit
  that is written from the body. A callee's row, which the units of many
  bodies share, records its own reads, which each unit that uses it takes
  in. Each unit emits
  under the link's closed-world mutation targets on whichever thread
  runs it, and the link's key holds them, so an edit that changes which
  types the program writes emits every unit again. Under the TIR
  verifier's policy each reused unit is emitted again and compared.
- A count shim of a type with a `Drop` hook names the type by its `canon`
  digest, not its number in the run's pool, so a stored unit's shim keys
  hold in a later build.

- Count shims are stored units too. A shim's key is the link's
  program-wide part, the shim's shape, and the asking type's `canon`
  digest with the declarations it names. Types of one shape share a
  shim, but its code belongs to the type that asked first, so the key is
  of that type: an edit that makes another type the first emits the shim
  again.
- A stored entry names the types its key already pins by position
  (`TableWriter.knowing` of `pkg.types.wire`), not by writing their rows
  again. rustc's on-disk cache does the same with a back reference
  (`encode_with_shorthand`). So a nest's entries cost one row per level.
- A body's loan facts are columns of its owned form (`Body.pointers`), so a
  stored body has them and only an edited one's are found again. The
  program's decisions over them are made at each collection.

Where hd does worse than mold and Zig: a link that may not patch the last one's
module (§23.45) reads the table of each unit again, merges it, follows each
relocation and writes the whole module. An optimized build never may.

### 23.42 Tail Calls

A release build lowers a call its function returns at once as
`return_call` or `return_call_indirect`, so a mutually
recursive pair, a dispatch loop or a chain of trait-object calls runs
1,000,000 deep in one frame on V8. It is an optimization, not a language
guarantee. A call of the function itself becomes a loop instead, also
when only wrapping adds take its result. Dev keeps every
frame, so a panic's backtrace stays whole.

- **The IR marks** (`pkg.own.tail`, `Body::tail_calls`): a `Call`
  or `CallValue` whose value is its sub-body's result with nothing run
  after it, no argument of which may point into a frame slot or frame
  cell, of its sub-body's result type, in a sub-body that never
  suspends. This is LLVM's `tail` marker (`TailCallElim`: no alloca of
  the caller escapes to the callee); a future LLVM backend would emit
  `musttail` where the Wasm one emits `return_call`. A call of the
  body's own function is marked too when its value reaches the result
  only through adds of a 32- or 64-bit integer that wrap (`+` in a
  release build, `int_wrapping_add` in any), each the value's only use,
  with only reads of locals and non-trapping integer operations between
  (rule 5).
- **Emission** flags the call's last `Ins::Call` or `Ins::CallIndirect`
  (`Site::tail`), of an instance or through the table, and clears every
  flag of a body whose frame holds a closure image, a drive buffer or
  locals kept in memory, which a call may read by address; a wide call
  (§23.29), whose arguments or results are in the frame, loses its
  flag. A trait-object slot's adapter (`Helper::DynSlot`) flags its call
  of the method in an optimized build.
- **The link's last step** (`opt::tail`, after the final `opt::blocks`)
  decides, as LLVM's `isInTailCallPosition` and Cranelift's
  `return_call` lowering do: a flagged call jumps where only `end`s, an
  `else` to its `end`, `br` to a block's end, results kept in locals and
  read back, restores of `Global::Stack`, `return` and the body's end
  follow it, and the callee's results are the caller's. The restores move
  before the jump; the code after it, which nothing reaches, goes. Every
  other flag clears. Running last, every earlier pass sees a plain call;
  Binaryen instead keeps `return_call` through its passes as a call that
  ends its block. Cost: two linear passes per body with a flag.
- **Loops** (`loop_back` of `opt::tail`, before the jumps): a
  flagged call of the function itself, followed by a run of adds and
  settled values (`local.get`, constants, integer arithmetic that cannot
  trap) and then a way out, becomes a jump to a `loop` around the body:
  tail recursion elimination with an accumulator, as LLVM's
  `TailRecursionElimination` (`accumulator.tr`) and Pion's `pir_tco`
  (`__tco_acc`) do. The run computes, before the parameters change, the
  sum it would add to the result; the jump adds it to a fresh
  accumulator, sets the parameters, hoists the way out's restores and
  branches back. Every `return` and the body's end then add the
  accumulator, so another flagged call there stays a call. Each turn
  starts by zeroing the locals the body may read before it sets them,
  as the function's entry did. A tree sum (`check(left) +
  check(right)`, `fib`) keeps the first call and loops the second.
  Wasm's `i32.add` and `i64.add` wrap, so the reassociation keeps every
  result, and nothing that runs can trap. Where LLVM rewrites in its IR,
  hd marks in TIR and rewrites the final Wasm, so the run's code and the
  frame's restores are final.
- **Engines**: V8 jumps. On `native` QBE makes the jump (`Jtail` in
  `vendor/qbe`, LLVM's sibling calls); a call with more arguments on the
  stack than its caller has stays a call, as making room would move the
  caller's return address.

### 23.43 Owned-Address Masks

A drained object of a plain struct of pointers ran its release glue
(`Helper::DropParts`) through the table, and the glue called
`rt:release_ref` once per field, which called std's `release_known`.
Without a mask, a node of two pointers costs one glue call, the count calls and one free call.

- **The mask** (`drop_mask` of `emit/rt/object.hd`). A glue whose every counted part is a
  known payload start or null (`*T`, `(*T)?`, a collection's buffer, a
  small struct of them) is one bit per payload word that holds such an
  address. At link (`mask_glues` of `selfhost/src/link/choices.hd`) each allocation that names the
  glue stores the mask in its descriptor's glue field, with bit 15
  (`MASKED`) set, in place of the glue's table slot. The glue then
  leaves the table and the module. These keep their glue: a string's
  address, which may point into its block; a sum whose counted fields
  depend on its tag; a `Drop` hook; a word past bit 14; a REPL session
  or extension; a checked build that reports allocation kinds. Kept
  glues still number up to 65,535: a link whose kept glues would reach
  bit 15 gives no mask.
- **The drain** (`rt:release_drain`) tests the field. For a mask it
  counts each address inline (`count_known`). Null and a static
  object's count of 0 release nothing. A count above 1 comes off, or in
  a module with cycle collection goes through `rt:release_ref`, which
  makes a cycle-capable object a candidate. A last count links the
  block onto the pending list through its count word, and the same loop
  pops it, so a structure of any depth drains in bounded native stack.
  Any other field runs its glue as before.
- **Recursive layouts.** A mask whose allocation is marked
  `Ins::DrainGlue`, at most `DRAIN_GLUES` of them (`Masks::unrolled`),
  is compared first and its addresses run unrolled at constant offsets;
  its objects free through the fixed class's inline fast path, so the
  loop makes no call per object. Other masks (`Masks::walked`) run a
  `ctz` loop over the bits.
- **Collection and checking.** The collector's trace (`rt:cycle_trace`)
  hands a mask's addresses to `visit` through `rt:release_ref`, as the
  glue did (`Masks::traced`). A checked build counts every address
  through `rt:release_ref`, so its audit sees the counts the glue made.
  The count audit reads the drain and the trace as release helpers, as
  it reads the glue: their releases are the dropped object's, already
  counted at its release site, not conservative sites of their own.
- **Reference.** Pion's runtime (`pion_destroy` over `pion_rc_mask`,
  `PION_FLAG_DROP_MASK` in the header's drop word): a mask of owned
  fields walked by one shared destroy, with no per-type drop code.
  Perceus' drop specialization (Reinking et al., PLDI 2021) and Lean 4's
  `lean_dec_ref` with `lean_del_core` do the same work with one
  specialized drop per type. A per-type drop costs more code for no speed.
- **Cost.** Per drained masked object: the descriptor load, one compare
  per unrolled mask before it, and per owned address a load, the count
  test and a store, with no call on the fast paths. The drain grows by
  one inline count per bit of each unrolled mask, one `ctz` loop when
  some mask is walked, and the inline free when some mask is unrolled.
  The link adds two passes over the reached bodies.

### 23.44 The Emit Stage

The emitter is written in hd (`selfhost/src/emit`, #3384). There is no
other: every unit of every link, a program's, a REPL session's, a test
build's, a mapped build's or a checked one's, is made by the `code` stage,
whose module `hd` loads from files (`hd_stages::StageDir`) and the web compiler
packs inside `page.wasm`. That
program holds the linker too: the two share the stored form of a unit, the
optimizer and the standard library, so one module is a sixth smaller than
two. A request's last byte says what it asks.
A link is one call of the stage (`pkg.program.program`), whose questions go
through the stage frame of `docs/compiler/syntax.md` §4.7
(`pkg.link.host`). It takes each unit the store holds, with the checks of
§23.41, then has the others emitted. A small link or one
thread emits them itself. A larger one makes two a thread, each to an
instance of its own, for runs of neighbours of about equal length: a unit
does not depend on what is asked with it. The count shims that the units ask
for go the same way. The threads make those alone, and what they ask for in
turn that the link lacks is one last request, so a nest of types is not one
request for each level. So a link makes no host call per
function, a rebuild sends what the edit reaches, and one whose units are all
stored emits nothing and starts no other instance.

- **The request** (`pkg.emit.request`) holds, of the asked instances, what the
  program's file has not: the build's settings, the bodies with their IDs as rows of the
  request's tables (`selfhost/src/tir/wire.hd`),
  what their calls do, and which constants an initializer writes. Beside them
  is the program's file (`pkg.mono.file`), as collection wrote it: its call
  targets and instances, each behind an index of where its rows start, then
  what a link reads of the whole program. The stage reads the rows of the
  asked instances, of the targets their calls name and of the types those
  name, and no others, as rustc reads a crate's metadata. The program's tables
  (`pkg.tables.program`) are made from the same file.
- **What the stage asks.** The emitter lays types out itself
  (`pkg.emit.layout`). The first time it reads a type's facts it computes
  them from the declarations (`pkg.emit.asking`), which it asks the compiler
  for as the other jobs do (`pkg.program.build`). A unit's
  key holds each declaration its types name (§23.41), so these reads need
  no record of their own. Each request asks afresh.
- **Signatures.** What a callee takes and gives (`request.hd`,
  `sign_callee`), the rows and key ids of function values and contexts, and
  the slot and the walks of a call through a trait value (`signed.hd`) come
  from the declarations too: the program names an instance by its
  declaration and its type arguments. One question takes the records of all
  the declarations that a request names, one says what the callees' own
  bodies count their parameters by, and one what each target receives lent,
  which is decided once a program's bodies are owned. Which methods
  the program's calls name, await or block on is in its file.
- **The answer** is the number of steps the emitter took, then a unit in
  its stored form (§23.41) per instance, or why it refused one. A step is
  one row, place, part, case or exit that a loop of the emitter visits, so
  the driver's work tests bound its cost by a count (`work::emission`) and
  not by time. `HD_WORK` counts the stage's units as `stage_units` and the
  store's as `units_reused`.
- **A refusal ends the build.** Nothing stands in for the stage. Either a
  type of the instance, or a closure's captures together, break a limit of
  the language (`types.limit.value-size`), and the error names it at the
  code that asked for the instance, or the refusal is a compiler bug and
  says so. The refusal names the type and the limit.
- **What a unit read.** A stored unit
  (§23.41) needs the instances and summaries its emission read. The
  emitter sees no instance but those `read_link` makes for it, so the
  stage lists for each unit the callees that its instance's calls name, whether
  its code reads them or not, and the `Drop` hooks that a shim calls.
  The driver records what it read of other bodies itself: one recording
  (`selfhost/src/link/units.hd`) for each callee whose body it told of and for what
  each body's calls do, which the unit takes in. A read set of what the emitter
  used would be as sound only while no use of a callee forgets to say so, and
  a missing read leaves a stale unit. rustc derives a
  query's dependencies the same way, from what the query asked of its
  context, not from what the query says it used. This may record a fact
  the unit did not use, such as a callee whose call is dead; the unit is
  then made again, never kept stale. A compiler that verifies its cache
  hits asks for each reused unit again and compares it.
- **Callees.** A callee is one row for each instance it is and each list of
  type arguments it is called at, by its key and those, and says of the
  instance itself whether its parameters transfer their count
  (`Inst.transfers`).
- **Suspending bodies** (`susp.hd`, `susp_end.hd`, `resident.hd`,
  `drive.hd`) are §23.21's state machine, frame and `block_on`. The functions
  beside a body come from `low/beside.hd` through `emit/direct.hd`. The
  frame's layout, its vtable slots and its symbols are what the kernels of
  `emit/rt/task.hd` read.
- **Count shims** (`shim.hd`) are units as well: the stage builds a shim's
  body from its type (`layout/shims.hd`), and answers with the shims that
  the asked ones ask for in turn, so a chain of types costs one question.
- **Values left on the stack.** Emission gives every value locals of its own,
  and most are read once, right after. In a dev unit one walk
  (`wasm_opt/stacked.hd`) takes out the writes and reads of the values that
  can wait on the stack for their read, as LLVM's `WebAssemblyRegStackify`
  does. An optimized unit has the local rules for that.
- **Shared locals.** A dev unit's functions share their locals here
  (`share.hd`), so the store keeps the shared form and a warm link does not
  pay for it again. An optimized build shares them after the link's passes.
- **Passes of one function** (`clean.hd`). An optimized unit's functions have
  the passes that read nothing else (`pkg.wasm_opt.alone`: folded constants
  and the local rules) where they are emitted, and the store keeps what
  those leave. A link runs them again on the functions that its own choices
  change (`Edits`, `wasm_opt/stored.hd`) and on no other. LLVM's ThinLTO
  splits its passes the same way: it simplifies a module before it writes
  the summary and the bitcode that every link starts from.
- **What an instance reads of other bodies**, such as whose loan its result
  carries, is in its unit's key.

The stage computes the range test of a checked operation with a constant
in saturating 64-bit arithmetic. That loses nothing against exact
arithmetic. Write the range of `x` as `[lo, hi]` before it is cut to
the type's `[min, max]`; the constant `c` is masked to the type, so
`min <= c <= max`.

| Operation | `lo` | `hi` | Beyond 64 bits |
| --- | --- | --- | --- |
| `x + c` | `min - c`, at most 0 | `max - c`, at least 0 | `lo` downward (unsigned) |
| `x - c` | `min + c`, at most -1, or `c` if unsigned | `max + c`, at least -1 | `lo` downward, `hi` upward |
| `c - x`, `-x` | `c - max`, at most 0 | `c - min`, at least 0 | `lo` downward, `hi` upward |
| `x * c` | a quotient of `min` or `max` | the other quotient | `hi` upward, `MIN / -1` only |

So `lo` saturates only at or below `min` and `hi` only at or above `max`,
and the cut that follows gives `min` or `max` either way. A type narrower
than 64 bits never saturates. A package test in
`selfhost/src/emit/arith.hd` checks each bound at the ends of `i64` and
`u64` against checked arithmetic.

This is rustc's split between code generation units and its linker, with
hd's stored unit as the object file. rustc's units go through an object
format that a linker resolves; hd's name their own tables and the merge
renumbers them.

### 23.45 The Linker

`selfhost/src/link` makes a program's module from its units, as wasm-ld
makes one from object files. It is part of the `code` stage (`selfhost/STAGES`),
loaded from files in `hd` and packed into `page.wasm` for the web compiler, and
is the only linker. The call that chose the units
(§23.44) gives it the `Input` of `input.hd` in place, and answers with the
module's bytes or an error. A tool that reads origins and a
REPL input also get each function's map and the session's new tables.

1. **Merge** (`linker.hd`). Every unit's table entries get the module's
   numbers, one a content. In an optimized build a function's code stays
   bytes (`wasm_opt/stored.hd`), with the unit's numbers beside it, until an
   instance of the optimizer or a reader of that function opens it; other
   builds read and renumber it here.
   Static data is one symbol a content (`data.hd`), at the largest alignment
   that a unit asks for. The entry's functions, the count shims and the
   runtime's helpers come from `emit/rt`, each written when a walk from the
   exports first reaches it.
2. **Whole-program choices** (`choices.hd`, `inits.hd`): whether anything is
   cancelled, whether the module needs the collector (§23.28), each
   descriptor's mask (§23.43), cold calls through the table, which bindings no
   code writes after all, and which inits do nothing.
3. **Optimize** (`wasm_opt/module.hd`) in an optimized build. A dev build's
   functions shared their locals when they were emitted. The passes that read one function run in parts, on
   several instances at once (below).
4. **Lower**: counts become calls, bulk operations helpers or loops
   (`bulk.hd`), signatures and frames past the engines' limits go through
   the shadow stack (`wide.hd`, §23.29), and a call that costs more than
   what it runs becomes that (`leaves.hd`, §23.30). Last, an optimized
   build copies the smallest functions into their callers (`tiny.hd`).
   For V8, each loop of a function that is entered only a few times then
   moves into a function of its own (`loops.hd`, below).
5. **Write** (`object.hd`, `fold.hd`, `write.hd`). Each function is encoded
   once, with a relocation for each number that is not settled. Identical
   ones fold after their callees, as with lld's `--icf=safe`; only functions
   that share a signature and a length are hashed. Functions,
   data and the name section are laid out, and every relocation written.
   In an optimized module of more than 256 KB, functions stand beside the
   callers that call them most (`place.hd`), as an engine lays out machine
   code in their order: a stage misses the first-level TLB 64% less.

- **Packed functions** (`emit/pack.hd`). In a build that is not optimized,
  the whole program changes nothing in most functions but the numbers of what
  they name. So the emitter does the last steps on such a function itself:
  counts, short copies and fills, calls of wide signatures and tail calls. Then
  it encodes it, and the unit holds the bytes and, apart from them, each
  instruction that names something with its place (`Func.packed`), as an
  object file holds a section and its relocations. The link's steps read only
  those instructions, and may put another one in place of one, which `patched`
  splices into the bytes when the function is written. A function stays
  instructions when a link reads it or may change more of it: a leaf, a module
  init, one whose own signature is wide, one that copies static data or a
  length known only when it runs, one with a call whose signature the request
  does not say, and one with a marked call that is no jump yet, since what a
  link drops after the call may make it one. Cost: a link takes a step for
  each name in a packed function, not for each instruction, and copies the
  bytes as blocks. After an edit of one body of the optimizer's stage, a module
  of 13.8 MB, the link takes 0.77 s in place of 1.10 s on one thread, and 0.76 s
  in place of 0.93 s on four.
- **Loops that V8 can go on with in better code** (`loops.hd`,
  `wasm_opt/reenter.hd`; the pipeline's `REENTER`). V8 has no on-stack
  replacement for Wasm: `TurboFan`'s code of a hot function runs from its next
  call on, and a call that runs stays in Liftoff's code. Inlining brings most
  of a small program into `main`, so 35 of the 103 benchmark programs never
  left Liftoff. A loop that no loop is around becomes a function that runs a
  number of iterations, its fuel, and returns, and its old function calls it
  again with twice as much and one more until it says which way out it took.
  `n` iterations take `log2 n` calls, and the loop reaches the better code
  within the time that it has run when this is ready. The fuel costs a
  decrement and a branch an iteration of the outermost loop only. LLVM's
  `CodeExtractor` moves a loop the same way (`-loop-extract`), but calls it
  once.
  - Only a function that is entered a few times has this: no call in a loop,
    no cycle and no table leads to it (`wasm_opt/entered.hd`), as a walk of the
    call edges says. In any other the next call takes the better code anyway,
    and a call around a short loop would cost. The runtime's own functions and
    the link's helpers keep their loops, which are short.
  - The new function takes the locals that the loop reads from before it and
    gives back those that something else reads, so a loop with more than 64 of
    either passes them in a frame (§23.29).
  - It has its old function's name and inlined frames, and the call of it has
    an anchor that no body has, so a panic in the loop prints the same frames
    as before.
- **Same input, same bytes.** Symbols are numbered in the order of the
  request, a map is never walked where its order could reach the output, and
  data is ordered by rank, alignment and first request. A test links each
  program twice, and `selfhost/tests/link/run.ts` does for whole programs on
  both targets.
- **Numbers that stay** (`link/spread.hd`). The engine's code cache finds a
  function by its code (`docs/compiler/engines-and-test-runner.md` §18.2),
  which holds the addresses of static data and vtables and the numbers of table
  slots. In a dev build of 1,024 functions or more, these do not
  follow the order of first request: each has a place that its content picks
  in a room a quarter to three quarters larger than needed, or the place right
  after the one before. Room a size class, so that one long text pushes no
  row of short ones. The place depends on the program alone, never on the
  build before it, so the same input still gives the same bytes. An incremental
  linker keeps the last output's places instead. Of the 78,726 functions of the
  compiler's own tests, a changed text changed the code of 2,884 before and of
  61 with this, and a new closure 11,874 and 52. Cost: a sort of the symbols,
  0.75 MB more static data in a module of 71 MB, and a table a third longer.
- **A patch of the last module** (`link/patch.hd`). After an edit of one body
  nearly every function has the code that it had, so a dev link of 1,024
  functions or more keeps what it settled beside its module (`link/base.hd`): the
  number and code place of each function, each relocation, the static data's
  symbols and what each function names. MSVC's `.ilk` and gold's
  `.gnu_incremental_*` sections hold the same. The next link of the program
  compares the hash of each unit. Where all else that a link is given is the same,
  it links the functions of the changed units alone and copies the rest.
  - The module is a clean build's, byte for byte. The patches of MSVC, gold
    and Zig leave the output of the edits so far instead. For this, a number
    follows from what it numbers and not from who asked first: static data and
    slots as above, and in such a build the helpers, the count shims, the globals
    and the types too.
  - What a link settles for the whole program follows from what the code names. So
    a patch is right where the changed units name only what the module has, and
    each thing that the module has still has a use (`link/graph.hd`). That is an
    edit of a constant, a text or an operator, or of calls of functions that the
    program also calls elsewhere. Any other edit is linked from the units: one
    that brings a new instance or takes the last call of one away, one of a function
    small enough to be copied into its callers, of a module init, or of a
    literal that only a binding held.
  - A changed text moves a few symbols of the static data, and each address of
    one is written again by its relocation.
  - A patch keeps no record of its own, so the next link compares with the
    last whole one, and the store has one record for each program.
  - A build that checks its cache hits links from the units as well and compares.
  - Cost: the hash of each unit, a step for each function, symbol, static address and
    row of the line table, and one copy of the module. A build of the compiler's
    own stage, a module of 15.9 MB, takes 1.44 s after an edit of a text in one
    function in place of 3.00 s, with its last collection taken again too. Writing
    the two records makes a build with no cache 4% slower.
- **Parts** (`wasm_opt/parts.hd`). The passes that read one function are four
  steps, and between them the instance that links does what needs the whole
  program, on a summary that each step gives: what a function passes to its
  callees, what it calls, what it names. The first step sends each other
  instance of the stage a part of the functions, about equal in length, and
  the last brings them back. This is ThinLTO's shape: a short serial step on
  summaries between backends that run at once. Most of a part is the stored
  code of its units, which the instance that links never reads: its job says
  only where each function's code is in the request, and the driver copies
  it on the thread of the instance that takes it. The last step also runs
  the passes on final code (`last.hd`) on each function that the link does
  not lower afterwards; the link runs them on the others. The driver starts
  the instances (`hd_driver::selfhost::Crew`), two a thread, so that a slow
  core leaves no thread idle for long. Tables that a rule makes are numbered in
  the order of their functions, so the bytes are the same with any number of
  parts. On one thread, in a small program and on the page, the instance
  that links does the passes itself. An instance shares no memory with
  another, so what crosses is written out; it holds nothing that no pass
  reads, such as the names of inlined calls. Threads on one heap would share
  the functions, but hd 0.0.14 lets no thread's closure reach a top-level
  `let`, which every constant of the optimizer is.
- **What an earlier link made** (`wasm_opt/kept.hd`). After an edit nearly
  every unit is what it was, and most of a release link was the passes on its
  functions. So the store keeps for each unit of a program what the steps gave
  the last time: the summary of its functions, what they name, and their code
  after the rules. Each comes with a hash of all that its step read: the stored
  code with the link's choices, then which parameters hold only constants and
  which callees do nothing, then which functions are reached and the vtables'
  words. A worker makes the hash first, and where it is the same it takes the
  result and does not read the code. Where it is another, it reads the code and
  runs the steps so far, so a change that reaches a unit late costs that unit
  alone. ThinLTO's cache keys a module by what the thin link decided of it; here
  a step's facts rest on what the step before gave, hence a hash for each. An
  edit moves the program's symbol numbers, so hashes and results name a symbol
  by its place in the unit, and those that only a fact brings after these. A
  debug `hd` runs every step again and compares. An entry is replaced by the
  next link of the same program that finds other facts, so the store holds one
  for each unit and program, not one for each edit. A checked build, a tool's,
  a session's and one that is not optimized keep none.
- **A step leaves nothing for the next to find.** A run of the local rules
  walks a body about twenty times, so a later pass that changes a body costs
  another twenty. The first step therefore folds the literals and drops the
  blocks that no branch names before the local rules run, and again before
  their second sweep, since the first has brought more literals to their
  reads. The rules must then hold without the blocks that emission nests: a
  test that every path decides goes by the fold of its literal where no block
  marks the paths (`pkg.wasm_opt.constant`), with all that the code behind it
  names. A pass reports a change only when the body differs: a literal that it
  showed to a fold and put back is none.
- **Addresses** are an address-class value of the target throughout, and
  `memory64` is a field of the request, so nothing here holds an address in
  32 bits.
- **Cost**: a fixed number of walks of the program, each linear in it, and a
  sort of the imports and of the data. Tests count the merge's entries, the
  functions a walk visits, the relocations that the fold reads and the
  records that a mark follows, at growing sizes. `selfhost/tests/link/steps.test.ts`
  counts every call, loop turn and 16 bytes of a bulk copy of a whole link,
  std's included, for seven shapes of program at N and 4N in both builds.
  It counts the emitter the same way, for five shapes of one block or record
  of N entries (`selfhost/src/emit/probe.hd`): a question about one entry
  reads that entry (`Body.record_at`) and copies no list.
- **Bodies are checked between steps** (`selfhost/src/wasm_opt/verify.hd`,
  #3299) in a build that verifies: a checked build, a test of the compiler, or
  any build by a debug `hd`. After each step of the link and each pass of the
  optimizer, every body keeps a stack height that its instructions, blocks,
  branches and results agree with, and names only its own locals. The link
  fails with the name of the first step and function that break this, where an
  engine would refuse the finished module and not say why. The heights are
  those of Wasm's validation algorithm without the types.
- **Audits and origins** (`audit.hd`, `origins.hd`): a checked module's hooks
  and the map of each function's instructions for the development views are
  made here, since only the link knows the final code.
- **REPL inputs** (`session.hd`): a later input imports what earlier ones
  defined, by symbol, and places its data at an address that it reads when
  it starts.
