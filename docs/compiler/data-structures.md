# Core Data Structures

Part of the [compiler design](ARCHITECTURE.md).

## 3. Core Data Structures

This chapter covers the data structures the compiler keeps. §3.1 to
§3.10 give the shared rules: IDs, paths, interners, types, arenas,
poison, spans, diagnostics, the data-oriented encoding and each IR's
contract. §3.11 to §3.23 describe each structure.

| Structure | Section | Code |
| --- | --- | --- |
| IDs and sentinels | §3.1 | `hd_base` |
| stable paths, path hashes | §3.2 | `hd_types::intern::PathTable` |
| strings and symbols | §3.3 | `hd_types::intern::ShardedInterner` |
| InternPool: types, rows, lists | §3.4, §3.9.2 | `selfhost/src/types/pool.hd`; the driver's store of rows, `hd_types::pool` |
| diagnostics and fix-its | §3.8 | `hd_base::diag::buf::DiagBuf` |
| tokens and line tables | §3.11 | `TokenBuf` in `selfhost/src/syntax/lexer.hd` |
| layout cursor | §3.12 | `selfhost/src/syntax/layout.hd` |
| green tree and its wire form | §3.13 | `selfhost/src/syntax/green.hd`; in the driver its bytes, `hd_base::syntax::columns::File` |
| file skim, item index | §3.14 | `hd_base::syntax::FileSkim`; `Parse.items` in `selfhost/src/syntax/parser.hd` |
| name-resolution tables | §3.15 | `selfhost/src/resolve/scope.hd` |
| unit interface and blob | §3.16 | `Records` in `selfhost/src/resolve/item.hd`; in the driver its bytes, `hd_driver::iface::Items` |
| impl tables | §3.17 | `ImplTable` in `selfhost/src/types/impls.hd` |
| TIR | §3.18, [§4.13.11](tir.md#41311-the-typed-ir-tir) | `Body` in `selfhost/src/tir/body.hd`; in the driver its bytes, `hd_driver::tir::body::Body` |
| per-body checker state | §3.19 | `Ck` in `selfhost/src/check/body.hd`, `InferTable` in `selfhost/src/types/unify.hd` |
| cache entries | §3.20 | `hd_cache::store` |
| jobs of a run | §3.21 | `selfhost/src/graph/turns.hd` |
| instance table | §3.22 | `pkg.mono.instances.Instances` |
| Wasm emission state | §3.23 | `Em` in `selfhost/src/emit/emitter.hd` |

### 3.1 IDs And Their Scopes

Every ID is a `u32` newtype made by `hd_base`'s `id!` macro, with
`NONE = u32::MAX`, `get() -> Option<Self>`, `idx()`, `raw()` and
`from_raw()`. IDs derive `Eq` and `Hash`, not `Ord`, and have no
`StableHash` impl, so code that sorts by an ID or hashes one into a key
does not compile.

| ID | Scope | Indexes | Stable form at boundaries |
| --- | --- | --- | --- |
| `Symbol` | run | interned string (§3.3) | the string |
| `PackageId` | run | resolved package | the package identity |
| `FileId` | run | source file | package plus package-relative path |
| `ModuleId`, `UnitId` | run | module, unit; dense | package plus path |
| `PathId` | run | a node of the stable-path trie (§3.2) | the printed path |
| `DefId` | run | any declaration, member, variant or impl; a `PathId` whose node is an item | its path (§3.2) |
| `Ty`, `TyList`, `RowId` | run (global) or body (local) | an InternPool item (§3.9.2) | the entry's own type table (§3.20.2) |
| `TokenIdx`, `NodeIdx` | file | token, green node | byte offsets |
| `InferVar`, `LocalId`, `SubId`, `LabelId` | body | inference variable, local, sub-body, label | none: never leaves the body |
| instance row (`pkg.mono.instances`) | build | collected instance | instance key (§3.22) |

**Sentinel rule.** `NONE` means "absent" in every column, in memory and
on disk. Index 0 is a real item, so a column is indexed without an
offset. Storage never holds `Option<Id>`, which would be 8 bytes.

### 3.2 Stable Paths And Stable Hashing

A stable path names a declaration across runs, machines and checkouts.
Interface blobs, cache keys, instance keys and diagnostics print or hash
it. In a run, code compares `DefId`s and never builds a path.

**Layout: a hash-consed trie.** Every package, module segment and item
segment is one node of `PathTable`. Equal paths are the same node, so
path equality is one compare. Columns are `AppendVec`s: `parent`, `seg`
(the segment text), `kind` (`Package | Module | Item | Member | Variant
| Impl | Hidden`), `hash` and `def_module`. Each package has its own
dedup index of 64 locked shards, mapping `(parent, kind, segment)` to
the node, as rustc keeps one `DefPathTable` per crate; appends take one lock. A key's shard and read-through slot come from its content (the
parent's stable hash, the kind, the segment's text hash), never from run
IDs, so one package's index work is the same whatever other packages
the run holds.

- **The path hash is incremental.** `hash(node) = H("path", hash(parent),
  kind, segment)`, computed once at intern time, so every `DefId` has its
  128-bit stable hash in one load. A package root hashes against zero.
- `Hash128` is xxh3-128.

**Stable hashing.** `StableHasher` is streaming xxh3-128 that starts
from a tag string. Integers hash little-endian at their declared width;
strings and lists hash their length first. No `usize` is hashed.

**Hash tables in memory** are `hd_base::HashMap` and `HashSet`,
`std` tables with a fixed-seed hasher (`hd_base/src/hash.rs`).
`clippy.toml` bans randomly seeded `std` tables outside that module.
Iteration is allowed; determinism tests vary the seed through
`set_hash_seed` to detect table order leaking into output.

**Wire form.** None: blobs and entries carry their own path rows of
`(parent, kind, segment)`, written from the trie and re-interned on read
(§3.20.2).

### 3.3 Interners

| Interner | Holds | Concurrency | Lifetime |
| --- | --- | --- | --- |
| strings (`Symbol`) | identifiers, module and package names | `ShardedInterner`: 16 locked dedup shards, one append lock | run |
| stable paths (`PathId`) | the trie of §3.2; segment spellings are `Symbol`s of the run's one string interner | the same scheme | run |
| InternPool (`Ty`) | types with no inference variables, rows, lists | one set of columns, one append lock, 64 dedup shards, a per-thread read-through table | run |
| body-local pool | types holding `InferVar`s | hash-consed through a body-local table; one pool per body | body |

1. **Lookup** hashes the content, locks one shard and probes it.
2. **Miss**: append under the append lock, publish the length, insert
   into the shard.
3. **Read** of an existing ID takes no lock. `AppendVec` never moves an
   item (§3.9.4).
4. **Pre-seeding.** `InternPool::default` interns the primitives in
   `Prim::ALL` order, then `Never`, `Poison`, the empty list, the empty
   row and `void` (the empty tuple), so `Ty::I32` and friends are
   constants.
5. **Per-thread read-through table (pool only).** The hottest keys
   (`i32`, `string`, `Option[i32]`) land on fixed shards. So each thread
   keeps a direct-mapped table of 4,096 slots in front of the shards. A
   hit is checked against the item's content, with no lock. An interned
   item never changes, so a slot is never stale.

The string and path interners lock one shard per lookup. Per-thread
columns with owner bits in the ID, a compiled table of pre-seeded names
and a read-through table are not used: interning is off the hottest path.

Interning order depends on thread scheduling. Only content determines
published hashes, cache keys, output order and diagnostics. String and
path interners also use content to pick their shards and read-through
slots, so scheduling cannot change which entries collide.

A link can use a type ID or body address to choose a lock for a
run-local lookup. The table compares the full key, retains all entries
and never exposes shard order. The type memos for canonical digests,
closure sets and declarations share computed answers through
reader-writer locks (`hd_base::sharded`, after rustc's `Sharded`).
Only a miss takes the underlying memo's lock. The owned-form map
partitions its entries directly by body address.

A single worker uses the underlying type memos directly and one
owned-form shard, preserving repeatable serial work counts. With
multiple map workers the count rounds four times the
width up to a power of two, capped at 64. Shard growth can vary with
scheduling. It must never change an answer or evict another key.

### 3.4 Types

A type is an index into the InternPool (§3.9.2). Storage is a one-byte
tag, a `u32` data word, a `u32` meta word and, for variable parts, words
in the pool's `extra` and `tys` columns. `TyData` is the decoded view,
owned for simplicity; `Types` reads and builds through the global pool
and, inside a body, the body's local pool.

`TyData` forms: `Prim` (`i8` to `u64`, `usize`, `f32`, `f64`, `bool`,
`char`, `string`), `Never`, `Poison`, `Adt(id, args)`, where `id` is a
declared struct or enum (`Option` and `Result` included) or an anonymous
product (a tuple, with its rest flag) or sum (a union), `Fn { params, result,
row, suspends, inputs }`, `TraitValue { def, args, bindings }`, `Param`,
`Assoc { assoc, trait_, self_ty, args }`, `Ref { inner, mutable, counted }`,
`Opaque`, `Closure` (a closure's own type), `Const` (an evaluated const
argument), `Infer`, `Canon` (a solver placeholder), `Row` (a row in a
row-argument slot) and `Context`.
`void` is the empty anonymous product.

- **Projections name their item.** `Assoc` holds the associated type's
  `DefId` and the full trait reference, so `<S as Add[i32]>::Out` and
  `<S as Add[i64]>::Out` are different types.
- **Bindings are keyed by item**, not by name.
- **No `mut` type.** No type starts with `mut`
  (`grammar.type.no-mut`); a reference's permission is part of the
  reference type, and `mut self` is a mark on the signature
  (`FnSig::mut_self`).
- **One inference form.** A literal is an `Infer` variable whose kind
  (general, integer literal, signed integer literal, float literal)
  lives in the inference table (§3.19), because unification merges
  kinds.
- `TyList` and `RowId` are interned, so type equality is one integer
  comparison for global types.
- A global type never contains a local one: building a type that holds
  an inference variable without a local pool panics.
- Body types with variables live in the body's local pool. `resolve`
  replaces variables by their bindings and interns the result globally.
  Equal content gives the equal `Ty` whichever thread interns it.

**Rows.** A row is one pool item: its keys, sorted, and its declared row
parameters. Printing and hashing re-sort keys by canonical content
(§3.20.2), never by `Ty` value.

**Omitted rows.** A private callable with an omitted row has its row
solved from row facts beside the types (`selfhost/src/check/rows`), so no type holds a pending row. Keeping them out
of the pool means it needs no tier bits, and nothing has to be rewritten
before an entry is written.

### 3.5 Arenas And Lifetimes

| Arena | Holds | Lifetime |
| --- | --- | --- |
| session | interners, path table, global pool, frozen interfaces, impl tables, solver memo, task result slots | the run (a REPL keeps its session) |
| file | source text, `TokenBuf`, `GreenTree`, item index | the run, once parsed |
| body | the local pool, the inference table, the checker state, the body's TIR columns | one body check; the TIR moves into the module's result |
| build | the instance table, layouts | one program's build |

**Frozen versus per-task.** A task writes its result once into a
`OnceLock` slot, read only by tasks that the graph orders after it. So
body tasks read shared data with no locks. The only shared mutable
structures are the append-only interners and the solver memo, whose
answers are pure functions of frozen inputs.

Each body's columns are built fresh, not reused per worker.

### 3.6 The Poison Type

1. `Ty::POISON` is a pre-seeded global type.
2. It unifies with every type, satisfies every bound, has every member, and
   entails every row.
3. Any check whose operand or expected type contains poison stays silent.
   Only the error that created the poison reports. The `HAS_POISON` meta
   flag (§3.9.2) makes "contains poison" one load.
4. Sources of poison: an unknown name, a broken header, a top-level item
   that holds a syntax error (`grammar.recovery.item`), a failed limit, and
   an item whose interface is poison.
5. A poisoned item still exports: its interface record carries `Poison`
   where its type is unknown, so dependents check the rest without noise.

### 3.7 Spans And Files

`Span { file: FileId, lo: u32, hi: u32 }` is 12 bytes of byte offsets.

- Line and column are computed only when output is rendered.
- A body stores spans as `NodeIdx` (TIR's `syn` column).
- In a `check` entry, positions are written relative to the module's
  code lines (the skim's `code_lines`), so a comment or blank-line
  edit moves them without changing the module's semantic key.
- **Token anchors.** An interface row stores locations as an `Anchor`
  (`selfhost/src/resolve/anchor.hd`), `(decl, member, tok, count)`: the
  declaration's index among the file's top-level nodes, the block
  member, the first token counted from the declaration's first token,
  and the token count. A blank line above a declaration, or spaces and
  comments inside it, change no interface key and leave no stale
  position.

- Doc tests map their spans back to the comment or included Markdown line
  that holds them
  ([`cli.test.doc.source`](../../spec/cli/command-line.md#r-cli.test.doc.source)).

### 3.8 Diagnostic Records

The stages in hd report into `Diags` (`selfhost/src/resolve/diag.hd`), a
list of records, and store them in the entry of the unit or module with
their positions as anchors and code lines (§3.7). At the end of a run one
job, `report` (`selfhost/src/check/reported.hd`), takes the rows of every
unit and module, built and stored alike, and places all of them in the
files. The Rust passes report through a `DiagBuf`, which also holds the
placed rows. One more job of the run (`selfhost/src/diag/settled.hd`) orders
them all, keeps one of each, gives each its file, line and column, and words
its texts for the user: a package by its name, test code by its file. The
renderer reads its reports at output;
`hd check --fix` and `hd lint --fix` read fix-its.

**Layout.** A `DiagBuf` is columns, one row per diagnostic: `code`,
`severity`, `primary` span, `message` and `fixes`, plus pooled fix-it
and edit columns and one `text` buffer.
`FixSafety::Exact` marks a fix-it that a `--fix` mode may try.

- Messages are stored as text, rendered when reported through stable
  paths, so a message is the same on every run. Rendering into text
  or JSON lines happens at output (`selfhost/src/diag/render.hd`), so
  `--format` never enters a key.
  Typed message arguments and generated per-template builders are not
  used: text is simpler and deterministic.
- `--max-errors` caps output, not storage, so summary counts stay exact.

No diagnostic names its root cause, since a poisoned type or name already stops a second report.

**Structured `NotImplemented` carries an optional span.**
`hd_base::unsupported::NotImplemented` has `span: Option<Span>`;
`.at(span)` sets it only when none is set, so the innermost node that
knows its position wins as the error unwinds, and the driver falls back
to a sentinel span when no stage knew the position.

### 3.9 Data-Oriented Encoding

Tokens, the green tree, the InternPool, TIR and diagnostics are stored as
columns of fixed-size items with `u32` indices between them. Each
encoding is chosen by who reads it. The ideas come from Zig (AIR, the
InternPool, `MultiArrayList`), Carbon's SemIR, and the Yuku parser's
flat nodes and scratch buffers. Interfaces, impl tables and the checker
state are ordinary Rust structs.

#### 3.9.1 Four IRs, And The Stopping Point Of Each

There are four: tokens with the syntax tree, the interface, TIR, and
Wasm.

```text
tokens ─► syntax tree ─► interface (cached) ─► TIR, one per body ─► Wasm
```

- **TIR** is one typed IR per body, emitted directly by the checker.
  There is no checked tree that is later lowered to a mid-level IR: the
  checker's region and exclusivity passes and the ownership passes read
  TIR itself, so hd has no THIR and MIR split.
- **No second IR for instances.** A generic instance is a TIR body with
  concrete types (`pkg.mono.instance.instantiate`), on which the folds, the
  inliner and the ownership passes run. Checked TIR is cached per module.

| IR | Consumers | Encoding |
| --- | --- | --- |
| tokens | the parser, skim, the formatter | columns (§3.11) |
| syntax tree | the checker, `hd fmt`, the `--fix` modes, `hd doc` | columns with typed views (§3.13) |
| unit interface | resolution, the checker, `hd doc`, collection | decoded tables and lazy item records (§3.16) |
| TIR | collection and emission | tag + 8-byte data + `extra` (§3.18) |

Interface tables and item indexes decode when an entry is read; item
records decode on first use (`decode_lazy_in`, `Items`). Entries are
copied out of the store, and `Collect` reads a body's ids and keeps the rest as bytes.

#### 3.9.2 The InternPool

A stage's pool (`selfhost/src/types/pool.hd`) holds every global type,
interned list and row that its jobs name. Resolution writes header types;
interface readers write types decoded from blobs; the checker writes body
types; the solver, collection and emission read them. The driver, which
starts the stages, keeps a store of its own (below), and knows no form.

**Layout.** One set of columns:

| Column | Item |
| --- | --- |
| `tag` | `PoolTag`, 1 byte |
| `data` | `u32`: an inline payload, or an offset into `extra` |
| `meta` | `u32`: flags in the low 16 bits (`HAS_INFER`, `HAS_POISON`, `HAS_PARAM`, `HAS_ASSOC`, `HAS_CANON`, `HAS_REF`, `HAS_OPAQUE`, `HAS_FN`), a depth above |
| `extra` | `u32` words: variable parts |
| `tys` | `Ty`: list items, lent as `&[Ty]` |

Tags: `Prim`, `Never`, `Poison`, `Adt` (declared, sum, product, or
product with a rest), `Fn`, `TraitValue`, `Opaque`, `Closure`, `Param`,
`Assoc`, `Ref`, `RefMut`, `CRef`, `CRefMut`, `Infer`, `Canon`, `List`,
`Row`, `RowTy`, `Context`, `Const` and `Deps` (a function type's
dependency map). Tags with a record keep its first `extra`
word in `data`; the record's length follows from the tag and, for rows
and trait values, from counts inside it.

- **Lists are items in their own column.** A list's record is
  `[start, len]` into `tys`, so `list_items` lends `&[Ty]` with no cast.
- `meta` is computed from the children's flags at intern time.
- **Constants are not in the pool**, except an evaluated const generic
  argument (`Const`: its scalar type and value), which is part of a
  type's identity. TIR keeps each body's constants as
  `(Ty, u64)` rows and its string literals in the body (§3.18). A global
  constant pool is not used: per-body rows are simpler, and a constant
  never needs sharing across bodies.

**The driver's store** (`hd_types::pool`) is one per run, shared by every
thread. A type there is a row as the wire form has it (§3.20.2): a tag and
its words, equal when they are the same words, since hd's writer has put
rows and bindings in content order. For each word the store knows only
whether it is a path, another row or a plain number, and for each row
whether a type parameter is in it. So it carries any type from one stage to
another, and a new form costs a tag and its kinds of word. Appends
serialize on one lock, and the dedup index is sharded; a lookup takes no
lock. Zig differs: it keeps one item list per thread (`locals: []Local`)
and puts the thread id in the top bits of each `Index`.

**The body-local pool** has the same columns plus a body-local dedup
table, so interning the same content twice returns the same index. It
must be hash-consed because the checker compares variable-holding types
with `==`. It is never truncated on rollback, so an index stays valid
after a trial. A local index sets bit 31, carries its pool's 4-bit
generation in bits 27..30, and the row in bits 0..26; reading it against
another body's pool fails loudly.

**Determinism.** Index values depend on thread order. They never reach
output: printing goes through stable paths, hashing through the
canonical encoding of §3.20.2.

**Wire form.** None for the pool itself. Each cache entry holds a type
table over its own path, string and type rows (§3.20.2).

#### 3.9.3 The Dense Encoding

TIR uses the pool's shape with two more columns (its full definition is
§4.13.11): `tags` (1 byte), `data` (`[u32; 2]`), `ty` (the result type),
`syn` (the syntax node) and `extra` (operand lists and records), plus
side columns.

- **Operands by index.** An operand is a `u32` reference. A list of
  operands is `{start, len}` in `extra`.
- **Rare data in side columns**, keyed by instruction index, so common
  instructions stay small: cancellation blocks (`cancel`) and literal
  fallbacks.
- **Order.** Every operand has a lower index than its user, so a loop
  from 0 to n visits operands first. Each block lists its instructions
  in `extra`, so emission walks block lists front to back.

#### 3.9.4 Tables As Struct-Of-Arrays

The pool, the path table, the item index, the module scope, impl tables
and TIR locals are columns indexed by an ID. A pass that reads one
property reads one dense column. A record whose every access reads all
its fields stays one struct.

**Building blocks** in `hd_base`:

- `AppendVec<T>`: a growable column whose items never move. Chunk `k`
  holds `2^(k+10)` items; 22 chunks. Readers index without a lock;
  appends hold the column's writer lock.
- `Col<T> = Box<[T]>`: an exact-size frozen column.
- `Range32 { start, len }`: a range of `extra` words or of another
  column.

`AppendVec` is the workspace's one audited unsafe exception in the
compiler proper. Only its module in `hd_base` has `#[allow(unsafe_code)]`.
A chunk pointer is stored with a release store before any item in it is
published; slot `i` is written once, before `len` is raised past it with
a release store; readers acquire `len` and read only slots below it.

#### 3.9.5 Building: Scratch Buffer, Checkpoints, Truncation

- **Scratch buffer.** A builder that collects a variable list (call
  arguments, a block's instructions) pushes onto a scratch buffer, then
  flushes the range into `extra` and truncates the scratch back. Nested
  lists nest checkpoints.
- **Rollback is truncation.** Every column is append-only while a body
  is checked, so a checkpoint is a tuple of lengths. A `Checkpoint`
  holds the lengths of instructions, `extra`, scratch, locals, captures,
  sub-bodies, labels, constants and strings. The
  checker's speculations emit no TIR: they unwind the inference trail
  (`InferTable.rollback`). The local
  pool is never truncated.
- **Writes after the fact** are allowed only as a fixed-size word or a
  column written once: the final type sweep rewrites `ty`; `finish`
  writes the capture modes; closing a loop writes its label row; a
  **reserved slot** is filled once. None moves an instruction.
- **Reserved slots.** A join decides an arm's coercion after the arm closed. A block's list is
  evaluation order, so the builder appends a placeholder instruction
  (`reserve`, tag `Hole`) and the checker fills it later (`fill`), once. The TIR verifier rejects an unfilled slot.





#### 3.9.6 Byte Budgets And Linear Passes

| Item | Size | Fields |
| --- | --- | --- |
| token | 9 B + 1 bit | kind 1, start 4, end 4; line-first bit (§3.11) |
| physical line | 10 B + flags | start 4, first token 4, indent 2 (§3.11) |
| syntax node | 14 B | kind 2, first token 4, last token 4, subtree length 4 (§3.13) |
| pool item | 9 B + `extra` | tag 1, data 4, meta 4 (§3.9.2) |
| TIR instruction | 17 B + `extra` | tag 1, data 8, type 4, syntax node 4 (§3.18) |

Passes that are one linear scan over columns: lexing; tree building from
events; TIR's final type sweep; collecting calls for init summaries (a
scan of `tags`); TIR serialization (column copies plus a remap of ID
words, §3.20.2). Emission walks block lists in order with a stack of
open blocks.

#### 3.9.7 What It Buys: Locality And Memory

- **Locality.** A pass touches only the columns it reads. The final type
  sweep reads `ty` and the local pool; the call scan reads `tags`. A
  column of 4-byte items puts 16 to a cache line, where a tree of boxed
  enums would put one node per line or less.
- **Serialization is copying plus a remap.** TIR columns of plain
  numbers are copied; columns of run IDs go through the entry's tables
  (§3.20.2).

### 3.10 IR Abstraction Contracts

Each IR has a contract: what is already decided in it, what is
deliberately not in it, and the invariants its verifier checks. A pass
may rely on the contract of its input and must establish the contract of
its output.

#### 3.10.1 What Each IR Holds

| IR | Resolved in it | Deliberately not in it |
| --- | --- | --- |
| tokens | token kinds and spans, line facts | decoded literal values, names, layout decisions |
| syntax tree | full syntax, every layout token, every comment by position | names, types, desugaring |
| item index | which syntax node each item is, its parent, its name lookup | anything the node already holds |
| unit interface | public signatures as pool types; resolved re-exports; impl heads; reachable private type declarations; hashes | template and function bodies, fact values, layouts |
| TIR | every name as a `DefId` or a local; every type; every callee (static, trait method with its choice, trait value, function value); every coercion as an instruction; operators on primitives as primitive instructions and all others as trait calls; indexing as calls; pipe, interpolation, string prefixes, literal suffixes, compound assignment, comprehensions and `?` desugared; evaluation order as instruction order; default and named arguments mapped to parameter slots; match decision trees; cleanup scopes with their `defer` suites; suspension points; providers per call; closure captures with their sharing mode; structured control flow | layouts; boxing; capture cells; vtables and dictionaries; frame layouts and state-machine dispatch; overflow and bounds check sequences (a profile choice); instantiation |

Everything in TIR's right column is decided during emission, per
instance and per tier. Nothing in it needs a second IR.

#### 3.10.2 Invariants And Verifiers

A verifier failure is an internal error naming the item, never a user
diagnostic.

| IR | Verifier checks | Where |
| --- | --- | --- |
| tokens and tree | tokens and comments in order inside the text; every subtree inside its parent's | `selfhost/tests/syntax.hd` |
| TIR | operands precede users; every reserved slot is filled; the structural rules of §4.13.11 | `pkg.tir.verify`, on each body that the check stage gives, in builds that verify |
| cache entries | magic, kind, length, checksum and section bounds on every read | `hd_cache::store::decode_entry` |
| Wasm | `wasmparser` validation of the linked module | driver tests |

### 3.11 Tokens And Line Tables

The lexer writes `TokenBuf`. The parser reads `kind` with one token of
lookahead; the layout cursor reads `kind`, the line-first bits and the
line table; the tree, the formatter and diagnostics read `start` and
`end`.

**Layout.** Token columns `kind` (1 byte, significant tokens only),
`start`, `end` and `line_first` (a bit set in `u32` words); line columns
`line_start`, `line_tok` (first token, or `NONE` for a blank or
comment-only line), `line_indent` and `line_flags`; comment columns
`com_start`, `com_end` and `com_kind` (`Plain | Doc | ModuleDoc`).

- **Why `start` and `end` (not Zig's start only).** Zig recomputes a
  token's end by re-lexing it. hd's string frames and interpolation make
  re-lexing a single token depend on the frame stack, and diagnostics,
  the formatter and node spans read `end` constantly.
- **Indentation is a line column**, not a token column. Bracket depth is
  tracked by the layout cursor as it walks, the only reader.

**Identity.** `TokenIdx` per file. Layout tokens are not in `TokenBuf`;
the tree holds them (§3.13).

**Accessors.** `kind(i)`, `span(i)`, `text(i, src)`, `is_line_first(i)`.

### 3.12 Layout Cursor And Skim State

The layout cursor turns tokens into tokens plus virtual layout tokens
(`Newline | Indent | Dedent`) for the parser. It holds a
stack of open indented blocks (statement column, bracket depth, header
column), the bracket depths of open same-line suites, and a queue of
pending layout tokens. Its decisions are recorded as zero-width positions
in the tree's layout columns, not in the token stream.

Skim (`selfhost/src/syntax/skim.hd`) finds body ranges, `use`
lines and the hashes from the token columns (§3.14).

### 3.13 The Green Tree, Its Wire Format And The JS Decoder

The tree is the full syntax of one file. The header pass and the checker
read it through typed views; the formatter walks it in preorder with
tokens and layout tokens interleaved; fix-its and `hd doc` find nodes by
offset.

**Layout.** Node columns `kind` (`SyntaxKind`, 2 bytes), `first_token`,
`last_token` (inclusive; first > last for an empty node) and
`subtree_len`. Nothing else is stored per node: layout tokens stay in the
token columns, and parse errors go to the diagnostics.

- **Preorder with subtree sizes.** The first child is `i + 1`, the next
  sibling `j + subtree_len[j]`. Skipping a subtree is one addition. A
  node's tokens not covered by its children are its own tokens.
- **Recovery by truncation.** The parser's event vector is append-only
  and truncated to a checkpoint after a failed attempt. The tree is built
  from the events in one pass after parsing.

### 3.14 The File Skim And The Item Index

**The skim** is what a file's tokens say of it, a function of its text
alone. `selfhost/src/syntax/file_skim.hd` makes it and `hd_base::syntax::FileSkim`
reads it: `source_hash`, `api_text_hash`, `template_text_hash`,
`token_hash` (the code lines without plain comments, so a comment edit
keeps it), `doc_hash`, `code_lines`, the `use` lines with their paths and
shapes, the paths of a `tests:` block's uses, and flags such as whether the
file may declare a host trait.

**The item index** comes from the full parse (`Parse.items`): the
header node of each top-level item except `use` and error nodes, in
source order. It is sorted by node index, so a binary search finds the
item that holds a node.

An interface cache miss fully parses every file of the unit
(`hd_driver::Run::unit_iface`). The parse gives a file's tokens, its
skim and its tree from one lexing.

That full parse is rarely wasted. The interface key holds
the unit's API text and what its headers read: each read unit's
deep hash and names hash. Every check key of the unit's
modules holds the module's token hash and the deep hashes of the whole
closure. A read unit is in the closure, so an API text edit or a
read unit's deep hash change misses both keys. So a unit whose
interface misses almost always rechecks its modules in the same run,
and the check needs the full parse anyway.

Two cases rebuild the interface while the checks hit. A read unit
changes only its private names, which the `names` hash covers and no check
key holds. Or the manifest changes the unit's use roots, say a new
dependency no module uses yet. Both are rare edits.

A header-only build is not done: it adds a pass that pays only when a
check key often hits while its unit's interface misses.

### 3.15 Name-Resolution Tables

A module scope answers "what does this name mean here" for headers and
bodies. `ModulePrep` builds it; the checker reads it on every
unqualified name.

The scope (`selfhost/src/resolve/scope.hd`), frozen after `ModulePrep`: one row per name
visible at module level, with `name`, `binding` (an 8-byte `Binding`:
`Item | Module | Prelude | Ambiguous | Poison` plus a value), `origin`
(`Own | Use | PubUse | Prelude`); an `index` from name to row; and the
module paths that `Module` bindings name. While hd's resolver builds a
unit's interface, its scope (`selfhost/src/resolve/scope.hd`) also notes
each name looked up: only the uses that bind one of those names count
among the reads that key the interface.

- **Body scopes are not here.** Local names live in the checker's scope
  stack (§3.19).
- A second binding of a name from a different origin is ambiguous.

A unit's exports are part of its interface (§3.16).

### 3.16 The Unit Interface: In Memory And As A Blob

A unit's interface is everything a dependent's check can read: public
items and their signatures, impl heads, templates, hidden template
items, hashes. Resolution reads exports by name; the checker reads
signatures, fields and variants by item; the solver reads impl heads
through impl tables (§3.17); `hd doc` reads
items in order.

**In the driver.** `hd_driver::iface::Items` keeps the blob's bytes and reads its
index: per declaration its `DefId`, the bytes of its documentation and a
`Row`, which says whether it is a trait, a struct or an implementation,
has a signature or parameters, suspends, takes the place of its call, or
has its body from the compiler, and names a member's owner or an
implementation's trait. No Rust decodes a record.

**A unit's interface row** (`hd_driver::rows`) has ten sections: the
blob, header diagnostics, anchors, private names, loop names, REPL module
uses, API hash, mentioned-unit hashes, documentation and the transitive
section ([docs/compiler/resolution.md §4.11](resolution.md#411-the-interface-blob)). The blob holds
entry-local tables (§3.20.2), the item index and records, then exports.

- `private_names` lets cross-unit lookup tell `private-import` from
  `unknown-import` without exposing a private item. Anchors keep
  positions out of the interface; no record stores a file offset. Both
  are outside `api_hash` and `deep_hash`. The hash of the private-name
  and loop-name sections (`Digest.names`) is in the keys of the interfaces
  and header checks that read them
  ([crates/hd_cache/DESIGN.md §5.3](../../crates/hd_cache/DESIGN.md#53-key-composition)).
- The header diagnostics leave out what a use reports when it names
  nothing; `HeaderCheck` reports those.
- **Canonical bytes.** Rows are written in content order: table rows in
  first-use order of a walk over items in source order, exports sorted
  by bytes. Never by run IDs or hash-map order.
- `deep_hash(F) = H("deep", api_hash(F), sorted [(path(G), deep_hash(G))
  for G in mentions(F)])`.

- **Index scans.** The stages read the index rather than every item: each
  item's tag marks an impl (and its kind) or a trait, so the solver's impl
  tables, the conflict checks, template lookup and the method index decode
  only those records.
- **Mentions.** An interface entry stores the units its interface
  names, so a hit derives its deep hash without decoding.
- **Cost.** The driver reads the tables and one index row per item. The
  blob is read into memory, not mapped.

Std sources are external; native lexical facts come from a build
manifest. Interfaces enter the ordinary cache on first use.

### 3.17 Impl Tables

The solver asks for the impls of one trait, fast-rejected by the head's
outer constructor. Method
lookup asks for the inherent impls of one type.

`ImplTable` of `pkg.types.impls`, built by `pkg.resolve.impl_table`, has row
columns `trait_`, `def`, `n_params`, `head_self`, `head_args`, `head_key`,
`plan` (the bound plan), `assoc` and `origin`; `by_trait`, each trait's row
range; and `by_key`, the rows of each trait sorted by head key.

- `HeadKey` is `Ctor(DefId) | Prim | Tuple(arity) | TupleAny | Fn |
  SuspendFn | Param | Any`, a full-width payload per kind.
- Rows of one trait come together, in the order of the stored declarations,
  so candidate order is the same on every run.
- **Tuple templates and numeric families are rows**, with head keys
  `TupleAny` and `Param`
  ([docs/compiler/type-checking.md (trait solver) §3.9](type-checking.md#39-compiler-supplied-impls)).
- **Sealed traits have no rows.** They are answered from the type's form
  (`pkg.types.sealed`).

### 3.18 TIR

The full encoding, instruction catalog and builder are in
[§4.13.11](tir.md#41311-the-typed-ir-tir).

**Layout.** `hd_driver::tir::Body`, one per body:

| Column | Item | Read by |
| --- | --- | --- |
| `tags` | `Tag`, 1 byte | everyone; collection scans it alone |
| `data` | `[u32; 2]` | emission, collection |
| `ty` | `Ty` | the type sweep, emission |
| `syn` | `NodeIdx` | diagnostics |
| `extra` | `u32` | operand lists, callee and coercion records |
| locals: `local_ty`, `local_name`, `local_syn`, `local_flags` | `local_flags` is a `u16` | emission, the checker |
| subs: `sub_root`, `sub_params`, `sub_flags` (nesting comes from `Topology`, `selfhost/src/tir/topo.hd`) | | emission of closures |
| captures: `cap_local`, `cap_mode` | | emission of closures |
| `label_inst` | | emission |
| `consts`, `strings` | `(Ty, u64)`; literal text | emission; indexed by a constant `Ref` |
| `fallback` | | panic reports for defaulted literals |
| `exit_drops` | `(SubId, LocalId)` | emission after the ownership passes, which write it; carried by the wire's owned section |
| `exit_tree`, `exits`, `exit_empty` | `[u32; 3]`, `(u32, u32)`, `(u32, LocalId)` | the exit chains and their ways in, which drop elaboration writes from known-null's `exit_empty` (per way out, the exit-set locals empty there); emission; carried by the wire's owned section |


The full column list is in §4.13.11.

**Identity.** Instruction, local, sub-body, capture and label indices are
body-local `u32`s. A `Ref` is an instruction below 2^31, or, with bit 31
set, a row in the body's `consts`, so constants need no instruction.

**Determinism.** Instructions are in evaluation order, locals and
captures in creation order. Run IDs are remapped on write (§3.20.2), so
the entry's bytes and the TIR hash are run-independent.

**Wire form.** The TIR section of the `check` entry (§3.20.4), each body
under its item's path hash, so `Collect` decodes only the bodies it
reaches.

**Shared store queries.** `hd_driver::tir::stores` answers "which value does
this local or field hold here" for every pass:
- `LocalStores` gives each local's stores, and the unique one if there is one.
- `FieldStores::reaching` gives the store that reaches a field read of an
  unexposed local, keeping each field's facts apart: a whole constructor
  defines every field, and a later field store hides only its own.

A pass that needs reaching values asks these queries and never builds its
own store census.

**One dataflow engine.** `selfhost/src/tir/flow.hd` walks a body's structured
control forward (`Forward`) or backward, over bit sets in one `BitArena`:
loops run to their fixpoint, and `Break`, `Continue`, `Return` and cleanup
suites route their states. A pass that needs a fact across control flow
(what reaches here, what is still unchanged) writes a client of it, never
its own walk, preorder comparison or loop rule.

### 3.19 Per-Body Checker Scratch

Everything a body check mutates is in `Ck` (`selfhost/src/check/body.hd`), made per
body: the TIR builder, the local pool, the inference table, scope and
loop stacks, pending goals, fuel and the body's memo. `BodyCx` holds the
module-level context the bodies share.

- **Inference table** (`selfhost/src/types/unify.hd`): columns `parent`,
  `rank`, `binding` and `kind`, plus the trail.
- **One local table.** The checker uses TIR's local columns, written
  through the builder.
- **Union-find: union by rank, undone by the trail.** Links, rank
  changes and kind changes are each trailed (`Parent`, `Rank`, `Kind`,
  plus `Bind`/`Rebind`), and a rollback restores each one exactly. There
  is deliberately no path compression: `root` is a read, and each
  compressed link would need its own trail entry.
- **Snapshot** (§3.9.5): the trail length and variable count
  (`TrialMark`), the output lengths and a `Checkpoint`. The local pool
  has no length in it: it is never truncated, so an index survives a
  rollback.

Scratch is allocated per body, as body columns are (§3.5).

### 3.20 Cache Entries And The Manifest

#### 3.20.1 The Entry Container

Every cache entry kind uses one container, so one reader and one
checksum serve all of them (`hd_cache::store`).

- **Header**, 64 bytes, little-endian: magic `HDCE`, kind (`u16`),
  layout (`u16`), key and toolchain key (`Hash128` each), payload length
  (`u64`), checksum (the low 64 bits of xxh3-128 over everything after
  the header), section count and flags.
- **Section table**: 16 bytes per section, `kind u16, flags u16, rows
  u32, offset u64`. Each payload starts with its `u32` length.
- **Validation on load:** magic, kind, length, checksum and section
  bounds. Any failure is a miss (§5.4).
- **Versioning.** `hd_cache::LAYOUT_VERSION` is part of every toolchain
  key, so a layout change misses instead of misreading. Old entries are
  never read, only evicted.

#### 3.20.2 The Wire Rule: Entry-Local Tables

**No run ID is ever written to disk or hashed.** Pool indices, `DefId`s,
`Symbol`s and `FileId`s depend on the run. So every entry that holds
types or names carries its own tables (`hd_types::wire`):

| Table | Rows | Replaces |
| --- | --- | --- |
| paths | `(parent, kind, segment)`, parents first | `DefId`, `PathId` |
| types | the pool encoding over these tables, children first | `Ty`, `TyList`, `RowId` |
| symbols | strings | `Symbol` |

For TIR, each body owns its own tables. Its TIR hash is therefore a
function of that body alone: adding or changing another body cannot
renumber its rows. Shared rows are repeated once per body on purpose.

- **The writer** looks each ID up in a per-write memo and appends a new
  row on a miss, so rows are in first-use order of a walk that is
  already in content order. Row keys, bindings and row parameters are
  re-sorted by their own encoding before writing, so they are in content
  order on disk.
- **The reader** re-interns each row into the run's tables.
- A stage writes a body (`selfhost/src/tir/wire.hd`), whose words name each
  ID by its place in the body's own lists. The driver maps the lists alone
  (`hd_driver::tir::body`).

#### 3.20.3 The Stat Manifest

The last-run record of each source set is a `depfiles` entry in the
cache rather than a file in `build/` (`hd check` writes nothing into
the package). It holds, per file, its path, change stamp (size, modification and
change times, inode, device) and `FileSkim`, read whole at start, so a
warm run reads and hashes only files whose stamp changed
([crates/hd_cache/DESIGN.md §5.5](../../crates/hd_cache/DESIGN.md#55-the-stat-manifest-and-change-detection)).
The keys are recomputed from the skims, not stored.

#### 3.20.4 Entry Sections By Kind

| Kind | Content |
| --- | --- |
| `iface` | §3.16 |
| `check` | diagnostics; module meta; items (private signatures and inferred results); the TIR, one section of bodies; row results; the init summary; `dbg` references; frame names and frame sites; a REPL input's bindings |
| `graph` | one part: a unit's header findings (`hdr`), the coherence result (`coh`) or a unit's init order (`init`) |
| `depfiles` | a source set's last-run record (§3.20.3) |
| `parse` | empty: the source parses cleanly |
| `link` | the linked module |
| `owned` | one body after the ownership passes |
| `unit` | one instance's emitted unit in a dev link |
| `finish` | one function's finish in a release link |
| `lint` | a root module's lint findings |
| `uses` | a module's uses index, which references read |
| `clpack` | one module's Cranelift machine code: per function, Cranelift's key and its serialized code |

Positions in `check` entries are relative to code lines (§3.7), so
emission never needs the syntax tree. `clpack` holds one module's Cranelift machine code
([engines §18.2](engines-and-test-runner.md#182-compile-caches)).

### 3.21 The Jobs Of A Run

The loop of a run's front half (`selfhost/src/graph/job.hd`) numbers the jobs
as it asks for them, and holds each until a worker takes it:

- **The graph** (`Run` in `selfhost/src/graph/run.hd`) counts, for each unit
  and module, what it still waits for. A job is asked for when its count is
  zero, so a job in the queue can always start.
- **The queue** (`Turns` in `selfhost/src/graph/turns.hd`) is one heap by
  rank, a heap for each worker of the jobs near it, or a seeded bag. A job
  taken from one queue is dead in the other, and a pick drops a dead entry
  when it meets it.
- **What jobs make** is in the driver's `OnceLock`s, by the place of
  the file, unit or module, and in the instance that made it.

A workspace check's jobs, one for each member, are known at the start
(`hd_driver::sched::pool::Jobs`): a count of waits for each, and the jobs that wait
until it is ready or ended. Each waits only for earlier ones, so there is no
cycle to find.

**Determinism.** Job numbers and the order in which jobs end never reach
output. One thread takes the jobs first in first out, by rank, or by a
seeded shuffle.

### 3.22 Codegen: The Instance Table

Collection builds the instance set of one program; emission reads one
instance at a time.

**Instance table** (`pkg.mono.instances.Instances`), columns by
row: `item`, `sub` (the item or a closure sub-body), `args` (the
concrete type arguments), `known` (the known closures of a specialized
instance), `depth` (type-argument nesting, §13.4), `parent` (the
requesting instance, for the depth diagnostic) and `key` (the instance
key). An index maps `(item, sub, args, known)` to the instance.

- **Dedup in run IDs, keys in content.** Collection dedups by run IDs
  and computes the 128-bit instance key once per new instance. The key
  sorts the set.

### 3.23 Wasm Emission Buffers

A link emits each instance whose unit the store lacks, on several instances
of the stage at once, and one writes the module. Emission state
(`selfhost/src/emit/emitter.hd`) is made per
instance: the assembler buffer, value and local maps, the control stack,
cleanup scopes and suspension state.

State is per instance; buffers are not reused per worker.

**Determinism.** Wasm locals are numbered in TIR order.

### 3.25 The Schema Language

TIR's tags and
operand kinds come from the tables of
`selfhost/src/tir/tag.hd`, and the diagnostic codes from
`tools/tasks/diagnostic-codes.hd`.
