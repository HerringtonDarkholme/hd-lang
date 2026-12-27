# Resolution And Interfaces

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

Name resolution, header lowering and the interface's encoding run in hd:
`selfhost/src/resolve/`, in the front stage (§4.13). This crate is what the
Rust stages after it read of the result: the interface and its items
(`src/iface.rs`). It goes when those stages run in hd (#3384).

### 4.7 Discovery, Module Identity And Units

The `lex` stage (`selfhost/src/modules/`) maps the file list to modules from
paths only. `hd_driver`'s `src/modules.rs` lists the files, answers what the
stage asks, and keeps its answers under their jobs; `hd_project` holds the
tables as data. The stage's work:

1. Take the files under the source root, the test root and `tasks`, which
   the driver listed through `SourceSet`.
2. Apply the module rules: `mod.hd`, `lib.hd`, `main.hd`, `_test.hd`,
   `tests/` programs and shared modules
   ([Path-Inferred Modules](../../spec/lang/10-modules.md#path-inferred-modules),
   [Test Modules](../../spec/lang/10-modules.md#test-modules)).
3. Validate identities: NFC identifiers and case-folding collisions
   (`duplicate-module-name`, `invalid-module-path`, `reserved-module-name`).
4. Start each module as its own compile unit; the module graph groups
   them (§4.8).

**Use roots.** One mapping, `module_path` (with `module_below` for the path
below the root; `modules/paths.hd`, and the same in `hd_project` for a
command that names one file): the package identifier
(each `-` as `_`, e.g. `acme-shop` → `acme_shop`), then the path below
the source root. `src/lib.hd` is the root module itself, `src/x/mod.hd`
is `x`, and a flat `main.hd` is `main`. Integration test programs,
shared test modules and tasks have no user-visible module path
(`module.test.integration.no-path`, `cli.task.no-path`):
`src/tests/checkout.hd` is `pkg.tests.checkout`, and `tests/checkout.hd`
is named by its file. Internally they get segments no source path can
spell (`$tests`, `$tasks`), and
`selfhost/src/diag/shown.hd` names them by file in messages.

Each module also records its relative base (its root for a root file:
`src/lib.hd`, `src/main.hd`, or a file directly under `tests/` or
`tasks`), so `self` starts there, and its floor (the package root, or the
test/task root), which a root `super` must stay within. Entry modules
(`src/main.hd`, test programs, tasks) are their own program, which no
`use` reaches. `UseRoots::absolute` maps `pkg`, `std`, `dep.NAME`, `self`
and `super` and rejects any other first segment; an unknown `dep.NAME`,
a `super` above the floor, and a dev dependency named from non-test code
are their own errors. Dependencies load only their library (test code
and executables never build), `requires` maps each `dep.NAME` to its
package, and a manifest loop is `package-cycle`. A package with `src/`
takes files only from `src`, `tests` and `tasks`.

Module privacy (`module.vis.parent`) is a fact of the module table:
the module graph (`modules/graph.hd`) marks each module whose parent writes
`pub use PARENT.{child}`, and the resolver asks the world `published(path)`
for each segment of a use path past the second (`resolve/visible.hd`),
O(segments) per use. That fact lives in the parent's text, which the user's
unit may not depend on, so a unit's reads key hashes the facts its uses read, and a lowering's read answers hash them too. A
refused use still binds its names; the diagnostic is reported with the
interface, as `std-only-use` is.

The module set always comes from this scan, never from cache entries, so a
deleted file is never served from the cache (Gleam #4320).

### 4.8 Module Graph And Units

A run opens in the instance of the front stage that then has its loop
(`selfhost/src/graph/open.hd`): the driver gives it the packages' files, once,
and gets the modules, their graph and what the settings decide
(`hd_driver`'s `modules.rs`). In between the stage names the files that no
record has a skim of, which the driver parses on the run's threads. The graph
is that of `selfhost/src/modules/graph.hd`. Each `use`
line names a module: the module of a grouped path, the module a single
path names, or the module holding the declaration it names. The graph has
module dependencies, interface prerequisites, and cycle-policy edges:

1. **Module dependencies** are the library uses in each skim, including
   prelude and REPL prerequisites. They order initialization
   (`module.init.use-graph`). A facade's own `pub use` of a child namespace
   publishes it without adding an initialization edge; an item re-export
   reaches the module that declares the item.
2. **Interface prerequisites** include the real-use closure of fixed prelude,
   compiler-known item modules, and built-in inherent homes. The driver
   adds this closure to checking and its keys without source-cycle edges.
   A written package-namespace import shares child library interfaces at
   the package root, independently of initialization dependencies.
   Import advice uses an explicit immutable public-name index rather than
   the checked interface closure.
3. **Policy edges** are the written library uses of one package, a
   `pub use` making none
   ([`module.cycle.edge`](../../spec/lang/10-modules.md#r-module.cycle.edge)).
   Each strongly connected group of them is checked against "one sibling
   group holds every module": module P's group is P and its children, so
   the two candidate groups are the first module's parent's and its own,
   each answered by a parent lookup. A forbidden group reports
   `module-cycle` once, with shortest paths found by breadth-first search
   inside the group
   ([Cycle Diagnostic](../../spec/lang/10-modules.md#cycle-diagnostic)).

**Units.** Discovery starts each module as its own unit, every test module
of a package in one unit, `PKG.$tests`, so no library unit holds test code.
The strongly connected groups of the dependency edges, one Tarjan walk over
the units, become the units, each named after its first module in path
order, in path order. An illegal loop is just a unit with an error: its
modules resolve together and their bodies still check, with no recovery
step. `closure(U)` is a lazy fold over the unit edges, each unit's reach
computed once as a shared persistent set
([crates/hd_sched/DESIGN.md §6.1](../hd_sched/DESIGN.md#61-tasks)); the whole-run scopes (a REPL input's, `hd check FILE`'s,
the std modules a program reaches) are one mask each.

`tests:` blocks make no edges: they and doc tests are checked by the
module's test-role `ModulePrep` after the units they use
(`crates/hd_tir/DESIGN.md` §4.13.9). A use of a test module from non-test
code is an error and makes no edge, and no unit outside the test unit reads
its interface. Integration test programs are their own roots. The package
graph comes from manifests, and `package-cycle` is found the same way.

### 4.9 Name Resolution

Resolution runs inside the `UnitIface` task for headers, and inside
`ModulePrep` for the module's private signatures and bodies. What a use
reports when it names nothing is reported by `HeaderCheck(F)`
(§4.10.1), which takes it from the interface build of the same run, or
builds the module scopes again (`use_diags`) when the interface was
reused.

**Module scope.** The prelude, the module's uses, and its own top-level
declarations, with the shadowing and duplicate rules of
[Module Scope](../../spec/lang/03-names-and-scopes.md#module-scope).
`ModuleScope` (`resolve/scope.hd`; `src/lib.rs` for the checker) holds
`(name, binding, origin)` rows; a
binding is 8 bytes, a kind (`Item`, `Module`, `Prelude`, `Ambiguous`,
`Poison`) and a value.

**Uses into other units.** The target unit's interface is complete and
frozen. Its export index maps a name to the **real declaration**: a
`pub use` re-export is followed to its end when the interface is built.
A dependent never follows chains. The unit that declares the item is
a mention of the re-exporting interface, so the deep hash covers it
(TypeScript #64386).

**Uses inside the unit** may loop, and `pub use` chains may run through
several sibling modules. One serial worklist per unit resolves them:

```text
exports[m] = own pub declarations of m  ∪  { name -> Pending(use) : each pub use in m }
for each pending entry, in (module path, source order):
    follow its path through sibling exports or external interfaces,
    marking each pub use passed; reaching a marked one is re-export-loop
```

- Every `pub use` on a loop gets `re-export-loop`, and so does a plain use
  whose name leads into one
  ([`module.pub-use.chain.loop-use`](../../spec/lang/10-modules.md#r-module.pub-use.chain.loop-use)).
  The interface keeps the looping names (`loop_names`), so a use through
  another unit fails quietly.
- The work is bounded by the unit's uses times the chain length.
- Other use errors: `unknown-module`, `unknown-import`, `private-import`,
  `direct-variant-use`, `ambiguous-import`, `test-only-use`.

**Failed uses bind poison.** A failed use (unknown module, unknown
import, private import, bad root, ambiguous import) still binds every
name it would have bound, as `BindingKind::Poison`, so later references
resolve to something and stay quiet. `ModuleScope::bind` gives poison
both directions of precedence: a poison binding never overwrites a real
one, and a real binding replaces poison. The checker reports nothing at
a poison reference: one error at the `use`, silence after.

**Private-name index.** Each interface carries the `(module path, name)`
of every top-level declaration without `pub` (`private_names`), as its
own cache-entry section outside every hash. A failed export lookup
checks it: a matching row reports `private-import`; no row reports
`unknown-import`. Dependents never see private items, and a private
header edit does not invalidate their checks. What reported something
is kept under a key that takes the names hash too, since a failed lookup
reads these names, so the edit rebuilds or checks again only the units
and modules in its reach that had a diagnostic
([crates/hd_cache/DESIGN.md §5.3](../hd_cache/DESIGN.md#53-key-composition)).

**Paths in types and expressions** resolve through the module scope:
module aliases, qualified names, `Self`, type parameters, and the names
behind literal suffixes and string prefixes
([Forms Resolved By Name](../../spec/lang/02-grammar.md#forms-resolved-by-name)).

**Ownership.** `impl_placement` (`resolve/impls.hd`) takes the module of the
trait, of the target's outer constructor and of each trait argument's
outer constructor. No owner in the impl's module is `nonlocal-impl` when
an owner is in the package, `orphan-impl` otherwise
([Implementation Ownership](../../spec/lang/09-traits.md#implementation-ownership)).
The same facts make trait lookup local (§4.12.1).

### 4.10 Unit Interface Construction

`UnitIface` (`src/iface.rs`) holds the unit path, `Items`, exports,
lookup indexes, the blob and its API, heads and deep hashes. It also
keeps diagnostic anchors, private and looping names, and REPL module uses.
`Items` keeps the blob, which hd wrote in this run or the cache held, and
decodes each item into its `OnceLock` slot on first use
(`decode_lazy_in`). In hd an interface built in this run is its items
themselves (`resolve/world.hd`'s `Iface`).

**Algorithm** for unit `F`, once the interfaces of the units it uses
are frozen (`build_unit`, `resolve/unit.hd`):

1. Collect the items of `F`'s modules.
2. Resolve uses (§4.9). The run records each module path asked about
   and each other unit whose interface is opened (`Answers`), from
   here to step 5, and keys the interface by those reads
   ([crates/hd_cache/DESIGN.md §5.3](../hd_cache/DESIGN.md#53-key-composition)).
   A use's own reads are held while it binds. The scope notes each name
   looked up, and once the headers are lowered, each use that binds a
   looked-up name is resolved again with its reads recorded
   (`reread_uses`). So a use only bodies need adds nothing to the key.
   A use that names nothing binds poison here and is reported in
   `HeaderCheck(F)` (§4.10.1).
3. Lower every header to interface types: generics with bounds, variance
   and defaults; parameters with default presence; results; rows,
   normalized after alias expansion; `!`; fields; variants with payloads;
   trait members, associated types, supertraits and default presence;
   impl heads with `by` delegation; aliases and newtypes.
   While lowering a written trait reference, fill omitted trailing trait
   arguments from the declaration's defaults in declaration order
   (`fill_trait_args`). Substitute earlier arguments and the reference's
   `Self`: the bounded type in a bound, or the target type in an impl
   head. Thus a bound or head written `Add` lowers as `Add[Self]` for the
   declared `Rhs = Self` default.
4. Build derived heads. For `@derive(X)`, the impl of `X` with `T < X` for
   each type parameter in a walked member
   ([Derived Bounds](../../spec/lang/14-annotations.md#derived-bounds)). For
   `@error`, `@from` and `@source`, the `Display`, `Error` and `From`
   heads.
5. Run the header checks of stage A in §4.10.1: everything that reads
   only headers, F's own and its dependencies'.
6. Write the blob and its digest, `api_hash` among its hashes.

Each run builds a unit's impl table and its `arg_impls` rows from the
interface's impl items (`impl_table`, `src/iface.rs`; `UnitImpls` in
`crates/hd_types/src/impls.rs`), including each impl's bound plan. A
trait's `dyn` availability is computed on demand from its items. Both
are cheap to derive, so the interface does not store them.

After step 6 the interface is usable: dependents may read it. The
stage-B checks of §4.10.1 run next, in their own task, and no dependent
reads their result.

**Alias parameters are positional.** An alias item's body, generics'
bounds and defaults name the alias's own parameters as
`ParamRef { owner: KnownItems::alias_params, index }`, one owner for
every alias (a path no source names, `std.core.'alias`), as rustc's
`ParamTy` is `{ index, name }` with no owner. So a use of an alias at
another alias's own parameters in order, as `A[S]` in
`type B[S] = (A[S], A[S])`, is `A`'s body itself (`instantiate_alias`,
rustc's `EarlyBinder::instantiate_identity`), and a chain of `n` aliases
interns `n` nodes, not each body again with each alias's parameter.
Every other use substitutes by position. Parameter names stay
recorded under the alias itself; the alias's lowering and its header
check hold a `ShowAlias` scope, so their messages show the parameters by
those names, and anywhere else one shows by position (`'alias#0`). An
alias's parameters are written as that path in the blob.

**Row aliases and context types in interfaces.** A row alias is an alias
item whose body is a row (`TyData::Row`). Every use in a header expands
first (`req.row.alias.expand.first`), recursively, so headers store only
expanded normalized rows; all aliases of a unit lower first, in
dependency order. At use sites the same expansion runs before
normalization, entailment and solving. Cycles are `alias-cycle`
regardless of declaration order. `$.Context[$ R]` is its own type form,
`TyData::Context(RowId)`, with its row argument expanded. Expanded rows
hash by stable-sorted content, so two spellings of one row share cache
entries. Diagnostics print the row as written plus the expanded keys,
naming the missing one (`req.row.union.literal.diagnostics`,
`req.row.alias.diagnostics.expanded`).

**What the interface holds.** Public items, all impl heads, template
heads (their bodies are read from source), hidden items, and per parameter and field whether it has a
default. It holds no private item record except hidden ones. It holds no
ordinary body, doc comment or fact value.

**Top-level bindings.** An ordinary top-level binding is
module-initialization state, not an interface item kind. Bodies in its
declaring module may read it, where the body checker assigns its global
slot and type, but another module cannot import or refer to it. So
`UnitIface` carries neither its declaration nor its initializer.

**Declaration locations.** Every item, impl head and stored header
diagnostic carries an anchor (`selfhost/src/resolve/anchor.hd`) relative to
its declaration, kept in its own entry section outside every semantic hash.
Stage B and coherence resolve an anchor through the current file, never
the module file's zero offset.

- **Defaults are not in the interface as expressions.** A caller emits a
  call of the default's own body with the earlier arguments
  ([docs/compiler/type-checking.md (type checking) §1.7](../../docs/compiler/type-checking.md#17-body-tasks-and-the-exactly-once-rule)),
  so it needs only the parameter's type and the fact that a default
  exists.
- **Facts carry their type only.** A check needs only a fact's type.
  Values are computed by runtime getter bodies.

Interfaces carry no template bodies or their hidden-helper closure;
template bodies are read from source. Keys cover those reads: a module's
check key and `HeaderCheck` key take the template
text hash of each user template module in the closure
(`template_hashes`, `crates/hd_driver/src/front/checks.rs`). That hash
(`template_text_hash`, `selfhost/src/syntax/skim.hd`) covers the
module's API text and top-level statements, every method body of an
implementation written with `by` (the template's own), and every body
whose function a caller sees inferred parts of: an omitted result, or a
private function's omitted row. A module where no implementation has a
`by` has no template, so its skim gives the source's hash there and saves
the walk. A check key takes a derivation
template's hash only when the module's text names `derive` or
`Structure` and a name of the template's trait; it takes every tuple
template's. The hidden-helper result rule is
checked in the template module's body task (`template_results`,
`selfhost/src/check/results.hd`), not in stage A. The row rule is
not: a hidden helper's omitted row is inferred from its body, so the
hash keeps such bodies. A header edit anywhere in a
template's module, or a body edit of a private helper that omits its
row, rechecks every module that derives one of the module's templates.
A body edit elsewhere in the module rechecks no other module.

**Two hashes, two readers.** The blob carries every impl.
`heads_hash` hashes the whole blob; `api_hash` hashes it re-encoded
without `private_impl_items`: impls whose trait or target head is a
private declaration of the unit, and their members. Coherence and the
unit's own header check read `heads_hash` too. A private type inside
an impl argument still contributes to `api_hash`.

The blob also carries each private type declaration that a kept item's
header reaches, at any depth (`interface_items`, `resolve/iface.hd`): a dependent's solver
walks a public type's fields into it for `Copy` and the markers, as
rustc's crate metadata keeps every ADT, so a public struct with a
private field type is not read as a built-in. Such a declaration binds no name, since only `exports` do, and
`HeaderCheck` leaves it to its module's check (`InterfaceCheck::checks`).
Its fields are in `api_hash`, so a field change there rechecks dependents.

The rule covers impls owned through a trait argument too.
`impl Pick[Product] for Receiver` in `Product`'s module has a nameable
trait and target, whatever `Product`'s visibility, so its head is in
`api_hash`. It belongs to neither its trait nor its target, so it is in its
unit's ambient part, and a module's `check` key holds the ambient parts of
every unit in its dependency closure, the same closure that filters the
candidate directory (§4.12.1). So the key covers every argument-owned impl
that a check can see.

**Complexity.** Linear in the unit's header tokens plus the use worklist.
A unit task cannot be split, so one very large unit bounds the wall
time of a cold run.

#### 4.10.1 Header Validation Stages

Every header rule runs in exactly one of three stages:

| Stage | Task | Reads | Rules |
| --- | --- | --- | --- |
| A | `UnitIface(F)`, step 5 | F's headers, its dependencies' interfaces | duplicate declarations; `private-type-leak`; `orphan-impl`; `nonlocal-impl`; `bare-parameter-impl-target`, `trait-value-impl-target`, `invalid-impl-target`; `unconstrained-impl-parameter` (projections included); `sealed-trait-implementation`; `ambiguous-row-pattern`; `misplaced-derivation`; a second template or a derive beside a written impl (`overlapping-impl`); `mixed-derived-law`; `duplicate-inherent-member`; `missing-result-type`; `default-order`; `generic-kind-mismatch`; cycles of aliases and supertraits (`supertrait-cycle`); `ambiguous-associated-type`; declared variance against every use in fields, payloads and methods, private inherent methods included; impl members against the trait: completeness (`missing-trait-method`), signature equality, associated-type bindings complete |
| B | `HeaderCheck(F)`, after F's interface and its dependencies' interfaces | the solver over frozen impl tables | written types against their declared bounds, for every type written in a header (a `Set[K]` needs `K: Hash` from the item's own bounds: [`trait.bound.no-implied`](../../spec/lang/09-traits.md#r-trait.bound.no-implied)); supertraits of each impl and supertrait bindings (`missing-supertrait-implementation`); a derived newtype's base impl; a delegation target's impl |
| C | body tasks | bodies | derive-instance member obligations; local impls; everything in [docs/compiler/type-checking.md (type checking)](../../docs/compiler/type-checking.md) |

- **Why stage B is a task of its own.** Its goals need the impl tables of
  F and of every dependency. Its answers never change what a dependent's
  check reports, so dependents do not wait for it, nor do F's own body
  tasks. A run with a stage-B
  error fails as any run with an error does, and codegen waits for every
  `HeaderCheck` task of the program graph.
- **Dependencies are checked too.** Stages A and B run for every unit
  of the program graph, std and dependencies included, whether or not
  the run checks that unit's bodies. So an imported impl that misses a
  member or a supertrait is reported, in the dependency's file, even by
  `hd check`.
- **Private items.** The interface holds no private item record, so
  `HeaderCheck(F)` checks only the items whose header names nothing but
  interface items. A private item, and an impl or public item that names
  one, gets its stage-B checks in its module's body task
  (`selfhost/src/check/header.hd`). Each item is checked in exactly
  one of the two places.
- **Caching.** Stage A's diagnostics are their own section of the
  interface entry, outside every hash. Stage B's are the `HeaderCheck(F)`
  task's result; its key is F's interface hashes plus the deep hashes of
  the units in F's dependency closure
  ([crates/hd_cache/DESIGN.md](../hd_cache/DESIGN.md)).
- **Use diagnostics.** `unknown-import`, `private-import`,
  `unknown-module`, `ambiguous-import`, `test-only-use` and
  `cyclic-test-dependency` at a `use` are no stage-A rule: they read every
  unit F's uses reach, and F's interface key holds only the units its
  headers read. `HeaderCheck(F)` reports them: `build_unit` returns them
  apart from its diagnostics
  (§4.13), and the interface build tells both, so a cold build builds each
  module scope once. A run that reuses the interface builds F's module
  scopes again for them (`uses U`, §4.13). Its key adds F's own API text
  and use roots, so a body-only use edit still reports. A module's
  `ModulePrep` builds its scope too and notes whether a use reported an
  error, so its `Body` and `ModuleFinish` know the file has one without
  waiting for `HeaderCheck`.
  `re-export-loop` stays in stage A: it reads only F's own source. The
  same codes at a path in a header, such as `p.T`, are stage A's.
- **Fuel.** Each item's stage-B goals share one fuel budget, as a body's
  do, so one pathological header fails only itself.
- **The hidden-helper rule.** A private function that a template body
  names must write its result type (`missing-result-type`), and without
  a `$` clause it has the empty row, as a public function does. A
  template may not name a private top-level binding.

### 4.11 The Interface Blob

#### 4.11.1 Layout

The driver stores eight interface sections (`HeldIface`): the
items blob, stage-A diagnostics, anchors, private names, loop names,
REPL module uses, documentation and the digest, which is all that the
keys of a run read of an interface (`selfhost/src/resolve/digest.hd`):
the API hash, the hash of what a unit reads without naming this one,
the units that the interface names, and those whose functions or
bindings it names.
The items blob holds entry-local string, path and type tables, an item
index and variable-length item records, followed by exports.

- **Lazy decode.** `decode_lazy_in` reads tables, item indexes and
  exports; `Items::get` decodes each record once, on demand.
- **Diagnostic data.** Private names, anchors and documentation stay
  outside semantic hashes. REPL module uses affect later name resolution
  and contribute to the API hash when present.
- **Canonical bytes.** Records are ordered by stable content, never
  by run IDs or hash-map iteration. Equal inputs produce equal bytes.
- **Templates.** Bodies are loaded from source and checked again at
  each opt-in in their defining scope (§4.10).

#### 4.11.3 The Deep Hash

```text
deep_hash(F) = H("deep", api_hash(F), sorted [(path(G), deep_hash(G)) for G in mentions(F)])
```

- `mentions(F)` is every other unit, in any package or in std, whose
  items `F`'s interface names: in signatures, field types, bounds, impl
  heads and re-export targets (`Digest.mentions`,
  `selfhost/src/resolve/digest.hd`). The run's loop folds the hash
  (`selfhost/src/graph/keys.hd`), so no entry stores it.
- The unit and package graphs are acyclic, so this is a Merkle hash
  computed bottom-up in the order the tasks already run. A merged cycle
  is one unit.
- **What it fixes.** A module that calls `service.load_user()` and reads
  `.name` never names `user/types`. Its key holds the deep hash of
  `service`'s unit, which mentions `user/types`. An edit to `User`
  changes the key.

### 4.12 Traits, Impls And Coherence

#### 4.12.1 Owner-Module Impl Tables

hd's ownership rules say exactly where an impl may live: the module that
declares the trait, the target's outer constructor, or a trait argument's
outer constructor ([Implementation Modules](../../spec/lang/09-traits.md#implementation-modules)).
So no global impl index is needed. Each unit gets an `ImplTable`
(`crates/hd_types/src/impls.rs`), built once per run from its interface, which
the stages read as rows (`selfhost/src/types/impl_rows.hd`):

```rust
pub struct ImplTable {                    // per unit, SoA
    pub trait_: Vec<DefId>,
    pub def: Vec<DefId>,
    pub n_params: Vec<u8>,
    pub head_self: Vec<Ty>,
    pub head_args: Vec<TyList>,
    pub head_outlives: Vec<bool>,         // written head slots need positional outlives checks
    pub self_head_params: Vec<bool>,      // every parameter occurs in the self head
    pub plan: Vec<Vec<PlanStep>>,         // the bound plan
    pub assoc: Vec<Vec<(DefId, Ty)>>,     // associated-type bindings
    pub origin: Vec<ImplOrigin>,          // Written | Derived | Delegated | Error | NumericFamily | TupleTemplate | UnionTemplate
}
```

Rows are sorted by the trait's path hash, then the impl's, so candidate
order is content order. A stage indexes the rows it reads by trait and head
key (`Table` of `selfhost/src/types/impls.hd`): a goal's candidates are the
exact head-key bucket plus the `Param` rows and, for a tuple, the `TupleAny`
rows. The column layout is in
[docs/compiler/data-structures.md §3.17](../../docs/compiler/data-structures.md#317-impl-tables).

To solve `Target: Trait[Args]` with known arguments, look in the tables
of at most `2 + len(Args)` units: the trait's, the target
constructor's, and each argument constructor's. Blanket impls
(`impl[T] Tr for T`) can only be in the trait's module. Block-local
impls are rows of their module's own table, hidden from contexts that do
not see them. `UnitImpls` (`crates/hd_types/src/impls.rs`) sorts each
unit's other rows into two lists that cover what owner lookup misses:

- **Unowned rows.** std's impls for built-in targets kept in another std
  unit, and impls the ownership check rejected, which stay visible so
  their uses add no second error.
- **Open trait arguments.** An impl owned only through a trait argument
  is in its unit's `arg_impls` list.

An **impl universe** merges both lists over the units of a dependency
closure that hold any (`UniverseImpls`): the synthetic unowned table and
the per-trait **candidate directory**. A goal with an open argument reads
the directory of its own closure. The `check` key holds the ambient part of
each unit of the closure (`crates/hd_cache/DESIGN.md` §5.3), which has
those heads, so it needs no extra hash. The solver memo keys the view by its
impl universe.

Every unit consulted declares something the goal mentions, or is in
the asking module's dependency closure. Trait lookup therefore reads
nothing that the module's cache key does not cover. And the table a goal
needs is ready as soon as its one unit's interface is, so bodies can
run while unrelated units are still being resolved.

#### 4.12.2 Solving

The solver is designed in
[docs/compiler/type-checking.md (trait solver)](../../docs/compiler/type-checking.md#the-trait-solver)
and built in `selfhost/src/types/solver.hd`. Candidates come, in order,
from the parameter environment, a trait value as self, compiler-supplied
impls of sealed traits, owner tables and the candidate directory, and
local impls. The solver commits on the one head that matches and never
backtracks among impls. A goal already on the stack is `Overflow`,
reported as `trait-resolution-depth`.

#### 4.12.3 Coherence

- Overlap is decided per trait from heads alone
  ([Overlap](../../spec/lang/09-traits.md#overlap)).
- **In a unit's own checks.** The placement rules put an impl in the
  module of its trait or of a type its head names. So a check of a unit's
  modules compares their impls with those of the units their heads name,
  std's core and the unit's other modules (`overlaps` of
  `selfhost/src/check/coherence.hd`). The impl of the unit under check is
  the one at fault.
- **In the program.** Two units may each implement a third one's trait
  for its type, `impl[P] Pick[Left, P] for Target` and
  `impl[P] Pick[P, Right] for Target`, and neither names the other. One
  job compares those once every interface is there (`apart` of the same
  file, [Jobs Of Several Modules](../hd_sched/DESIGN.md#61-tasks)). It reads
  only the units with an impl that a trait argument alone places, of a
  trait that another unit has such an impl of, so most programs start no
  job. A local dependency that `hd check` does not check has no check of
  its own in the run, so its impls are compared here with all that their
  heads name.
- **Candidate filtering.** Heads are indexed by the outer constructors of
  the target and of the first trait argument. A parameter, or a tuple with
  a rest, is a wildcard. A head is unified only with the earlier heads
  whose constructors can match its own, so many impls for distinct types,
  or of one type for distinct arguments, cost linear time.
- An overlap is reported once, at the later impl in content order (std
  first, then generated `@error` impls, written impls, `@derive`,
  derivation blocks; then module path and position), naming the earlier
  one and a **witness** type that both heads match, such as "both apply
  to `Box[Plain]`". A head written for a tuple also overlaps a tuple
  template.
- `hd check` runs coherence over the whole graph, not only at link time
  ([`module.interface.coherence`](../../spec/lang/10-modules.md#r-module.interface.coherence)),
  so agents see the error one command earlier.

### 4.13 The Stage Frame

The front stage (#3384, `hd_driver::selfhost`) is one hd program that
holds the parser, the resolver and the checker: the `selfhost` package's executable `front-stage`, whose
jobs are in `selfhost/src/front.hd`. Every build has it: `hd` holds the one
that the last release built from the same sources (`hd_stages`), and nothing
stands in for it. It
gives a unit's interface entry, and the driver reads that as it reads a
stored one.

**In a page** it is `page-stage`: the same jobs, the optimizer's, the emitter's
and the linker's, and the editor's documentation. A page's Wasm cannot wait inside a call for
its next job, so `main!` suspends for it (`Page.next!`); see
[crates/hd_web/DESIGN.md](../hd_web/DESIGN.md).

**An instance per thread of the run.** A run holds up to `HD_JOBS`
instances of the program, each of a worker thread that does one job after
another, and one more, whose only job is the loop that hands them out
([crates/hd_sched/DESIGN.md §6.2](../hd_sched/DESIGN.md#62-threads)). At
`HD_JOBS=1`, in a page, and for a tool that parses a text there is one, which
does the loop's jobs between two of its steps.

The instances share no memory. This is the shape of Go's compiler and of
rustc's crates: workers that share encoded interfaces and no heap.

- **A unit is built once.** Its later jobs are near the instance that built
  it, and any other that is idle takes them when it has nothing nearer: it
  reads the unit's interface instead of its build.
- **What another instance made comes in as bytes, once**: a unit's
  interface as the store keeps it, a file's parse as its columns, and std's
  import index as rows. The driver holds all three. An instance reads an
  interface when it first opens it, and decodes an item when one is asked
  for.
- **A file is parsed once a run**, by whichever job needs it first: its
  skim, before units are known, or a job of its unit. The driver marks a
  file that an instance parses (`skims::FileSkims`), and another that wants
  it waits for that parse. The driver lets the parse go once no job of
  the file's unit is left. A job that reads it later parses it again, such
  as the one that builds std's import index for the store. A check of
  `selfhost` so parses 4 of its 1,118 files twice.
- **Nothing waits in a ring.** A job that waits does so for a parse, which
  asks for nothing, or for the import index, whose job waits for parses
  alone.

What a job makes stays on the instance's heap, in the resolver's own types,
for the jobs after it:

- **A file's parse**, under the hash of its text, which the driver names it
  by. The parse is a function of the text alone, so two modules of one
  text share one. A unit's job names its modules' files, and the resolver
  reads their trees through ordinary references. A file the instance does
  not hold it asks for by `source`, and gets either the text, which no
  instance has parsed, as one whose clean parse the cache recorded, or the
  parse another made. One that parses a file for a unit tells the driver the
  parse (`parsed`), so the driver has the parse of every file that a job of
  the run may read again. A file's own job (`syntax`) holds nothing: the
  unit's job, often another instance's, asks for what it gave.
- **A unit's interface**, under its path, which its dependents read. An
  interface the cache held, or another instance built, crosses in once,
  when a unit first opens it.

What crosses out is what the Rust stages after it read: a file's columns
([crates/hd_syntax/DESIGN.md §4.7](../hd_syntax/DESIGN.md#47-the-stage-frame)),
and a unit's entry. The ported checker reads both in place, in the same
program; the boundary stays per file and per unit.

The driver's jobs:

| Job | What the stage gives |
| --- | --- |
| `syntax KEY` | the file's token and tree columns |
| `graph open`, then the files of the packages and the settings; `graph parsed`, then skims | the modules and their graph, or which files are to be parsed first (`selfhost/src/graph/open.hd`) |
| `graph start`, then what the run has | the front half of the run: this loop does the jobs below, or has other instances do them ([crates/hd_sched/DESIGN.md §6.2](../hd_sched/DESIGN.md#62-threads), `selfhost/src/graph/job.hd`) |
| `parse M KEY` | whether module `M`'s file parses, which an entry under `KEY` says too |
| `iface U` | the interface entry of unit `U` and what its uses report, told as `made`; the answer has what the loop reads of it, the read list and the digest |
| `uses U` | what its uses report, for an interface the run reused |
| `paths U` | which of its use paths name no module, for a unit the run does not build |
| `goal plans`, `goal scope`, then a module | what its templates ask, or the names that it binds |
| `check M`, then its keys and its row | the check stage only: what the store has of module `M`, or a check of it ([crates/hd_tir/DESIGN.md §4.13.1](../hd_tir/DESIGN.md#4131-stages-per-module)). What it asks besides is in `selfhost/src/check/job.hd` |
| `unit`, `reach`, `order`, `apart` | a question about several modules or units (`selfhost/src/check/together.hd`) |
| `names M KEY`, a line, then a name and `M`'s bodies | what the identifiers with that name, or all of them, stand for in the bodies, for an editor's query and `hd doc` (`selfhost/src/check/identified.hd`) |
| `hosts` | whether the manifests' `[host]` tables and the traits marked `@host` agree (`selfhost/src/check/hosts.hd`) |
| `plan`, `needs`, then the entry points of the root's modules | the test cases that run; the reports of the capabilities that the manifest does not grant, and what each test case needs (`selfhost/src/check/entries.hd`, `ungranted.hd`) |
| `owners`, then the C tables that the checks made | what the packages say of their host traits: identities, the names a manifest grants each by, C tables (`selfhost/src/graph/owners.hd`). The driver keeps the bytes for the collection, the link and `hd`, and reads none |

**What the run's modules are crosses once.** The first job of an instance
asks for `project`: every package, module and unit by place, with the
hash of each text, what each module and each unit uses, and what a module's
job needs besides (`selfhost/src/graph/project.hd`). The loop makes it from the run's packages, what the modules' stage said of them, and
the settings (`selfhost/src/graph/about.hd`). A job then names its unit and modules by place, `iface
UNIT` or `check MODULE ...`, and the stage
works out the rest from the project: use roots, the scope of a REPL input's
session (below), what `main` binds, whose interfaces the job may read (those
its unit's uses lead to), and in which of them an implementation may lie
that no use shows. The run's texts and what each unit uses are fixed before
the first job, so nothing in it changes; a session has a project for each
input. It costs one list of the modules and their uses an instance. The stage asks with
`Compiler.ask`, a line of words, and takes the answer with
`Compiler.answer` (`Run::unit_answer`). A path answer is `-` for none, a
flag `0` or `1`:

| Request | Answer |
| --- | --- |
| `source M` | module `M`'s file, then a byte: its text and 0, to parse; its text and 1, to parse and tell (`parsed`); or the parse another instance made (`hd_syntax::columns::File::write`) and 2. The byte is last so that the stage takes the text over as it came. A `syntax` job's is its only file, asked for as `source -` |
| `parsed M`, a line, then every column | nothing: the parse `source` wanted told |
| `made KIND U`, `broken U`, a line, then a row | nothing: what a job made of unit `U`, a row of the records (`selfhost/src/graph/rows.hd`) or the names that no use may bind |
| `found WHAT AT`, a line, then diagnostics | nothing: what a job reports |
| `entry KIND KEY`, `put KIND KEY` | the section of an entry of the store after a `1`; nothing, once it is stored |
| `index`, a line, then the rows | nothing: std's import index, which the job built |
| `project` | the run's packages, modules and units (above) |
| `lines M` | the length of module `M`'s file and where its code lines start, which place what a `check` entry holds |
| `text M`, `sources P`, `left P PATH`, `manifest` | for `hosts` and `needs`: a module's text, the paths of a package's sources, the text of one that the build leaves out, and the text of the root's `hd.toml` |
| `outside M` | the file outside the source root that would be module `M`, or nothing |
| `iface U` | whether unit `U` has an interface, for a job of no unit. A unit's job knows: one that its uses lead to has, and it does not read any other, built by now or not |
| `interface U` | its item blob, private, looping and broken names, module uses, modules and deep hash |
| `deep U` | its deep hash |
| `index` | std's import index as rows, which an instance asks for once, at its first hint; nothing when no run and no store has it, and the job then builds it and tells it |
| `loose N` | the units with an implementation that neither its trait nor its type leads to, of those whose interface is there, from the `N`th on. A job reads those that its unit leads to |
| `settled N` | the units that no job is left of, nor of a module of theirs, from the `N`th on, in the order that the loop said so (`Do.Settled`). An instance asks as it starts a job, and frees what it holds of their files and builds |

The answer to a job is one column of `Compiler.bytes`. A stage that gives
none is a compiler bug.

**A module's job never builds a unit.** When this run built the unit, the
instance holds that build, and the module is read out of it. Otherwise
the module alone is lowered over the unit's finished interface
(`held_module` in `selfhost/src/front.hd`): every name of the unit, the
module's own public ones too, is read through the interface, and only the
module's own scope holds its private names. A module in the test role
always takes the second way, since a unit's build leaves its `tests:`
block out. So a run builds a unit at most once, however many of its
modules are asked for, and none for an edit that leaves the interface.
`HD_WORK`'s `stage_ifaces` counts the builds. The first module
read from a build groups the build's records by module once, so a cycle's
modules cost their own size each.

The checks and the linter read the build in place, as rustc's read the
resolver's tables. `goal scope` gives the names a module binds to the documentation and the REPL.

- **Cost.** One parse per file, one resolution per unit, and at most one
  lowering per module checked. One request per module, and per unit
  a unit asks about, never per token, node or item, since each crosses two
  threads and back; an interface's records decode
  when asked for (`selfhost/src/resolve/item.hd`, `Records`), as
  `decode_lazy_in`'s do.
- **Memory.** An instance holds the text, tokens and tree of the files that
  its latest jobs read, the build of each unit it resolved until no job of
  that unit is left, and the items of every unit it resolved or opened until
  the run ends, since a later check may read any interface. So an interface
  lies in each instance that opens it, and a file's tree in the driver, as
  bytes, and in the instances that work on its unit now. The files of an
  instance are in two generations (`Files` in `selfhost/src/driver.hd`): a
  job's are young, and once the young ones hold 512 KiB of text, the old ones
  go and the young ones are old. The build of a unit lets go of them too, and
  takes them again when a job reads it. A file that went twice stays, so a
  run reads each file at most three times an instance, whatever the order of
  its jobs. The loop counts the jobs left of each unit and says when
  there is none (`one_less` in `selfhost/src/graph/run.hd`); an instance
  hears of it when it starts its next job, so an idle one holds what it has,
  and the driver drops the unit's files (`FileSkims::settle`), but for those
  that a job found something in: the run's report places it there at the end.
  rustc frees the MIR of a body in the same way, once its last reader took
  it (`Steal`). A run that reads its builds after the loop
  (`Loop::keeps`) keeps them all. The heap reuses freed blocks and gives no
  page back before the instance ends. Cost: one step per job, one request
  per unit's job, and each file read three times an instance at most.
- **Parallel.** An instance does one job at a time, and the run's threads
  work in one each. The result is the same at every `HD_JOBS`, since no
  answer depends on what is built by then or on which instance asks
  (`crates/hd_driver/tests/front_stage.rs`).
- **Failure.** An instance that stops ends the run: no job starts after it
  in any instance, and the run reports one internal error, which names the
  unit or file it had.
- **Sessions.** A REPL input's unit also lists the modules its scope is
  nested in, in order: `src/lib.hd`, when the session holds it, then each
  earlier input. The stage nests them
  (`nest_session`): the library's scope, private names included, bound
  once a run over its finished interface, then the exports and module uses
  of each input's interface. Each input is a run, so an instance.
  So each input nests the whole session again. To nest only the new
  input's names, once the port is done: the REPL session owns the instance
  and lends it to each run; the stage holds an interface by its unit and
  its content's hash; and it keeps the scope after input n under that
  input's hash, which the next job names instead of the session.
