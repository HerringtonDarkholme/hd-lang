# Compiler Design: Body Checking And The TIR

Part of the [compiler design](ARCHITECTURE.md).

The detailed type-checking design is
[docs/compiler/type-checking.md (type checking)](type-checking.md); this
file keeps the summary of body checking and the TIR definition.

### 4.13 Body Checking

#### 4.13.1 Stages Per Module

The checker is hd code (`selfhost/src/check`), a job of the front stage. It
checks a module at once, on one thread; the modules of a unit
are checked in parallel. The coordinator (`selfhost/src/front/coordinator.hd`)
asks the store first, and keeps what the job gives as a stored entry.

| Phase | Work |
| --- | --- |
| Declarations | the header checks that need a goal (`header.hd`, `conform.hd`, `derive.hd`, `coherence.hd`), errors that belong to no body |
| Top level | the module's statements, because an unannotated top-level binding gets its type there |
| Bodies | each body once, in the order of the names it holds; then the rows that wait (`rows/solve.hd`) |
| Finish | the initialization order (`late.hd`), the module's summary (`summary.hd`), what the linter reads (`noted.hd`), the module's `check` entry (`kept.hd`) |

**Each body is checked to its end once** (docs/compiler/type-checking.md (type
checking) rule TC-4). A body that reads an omitted result not known yet
waits for that one, below.

**What a one-function edit costs.** An edit rechecks the whole edited
module: its bodies dominate. Diagnostics print before any entry is
published, and the TIR is written only for an error-free module.

**Omitted result types** (`results.hd`). A body that reads the result of a
function that writes none, and that is not checked yet, waits: its check is
dropped and runs again after that one's. The bodies wait on a list, so no
chain of functions takes native recursion. The bodies are taken in the order
of the names they hold, so only one in a cycle of names waits, and a body
that waits twice has every function it names checked before its third check,
which is its last. The final value and the `return` operands of an omitted
result take the least common type and the row union (`joined.hd`). A
function that is itself waiting closes a cycle:
`recursive-function-needs-result-type`, reported once at the cycle's first
function in source order. A top-level statement is a literal-class body of
its own, so a top-level binding's class closes at the end of its statement
(`types.literal.local.class.open`).

**Omitted rows** (`rows/`). A private function or inherent method without a
`$` clause takes each key and row parameter that its body uses outside its
own `$.with` blocks.

- **Order.** Rows never order checking. A call whose callee's row is not
  known leaves an edge (`Edge`): the callee, the call's type arguments, and
  the keys of the `$.with` blocks around the call. Until the row is found, it
  stands in the body's types as a row parameter of an owner that no
  declaration has (`rows/pending.hd`), and each type takes the solved rows
  afterwards, as GHC zonks a binding group after solving it.
- **Strongly connected groups.** Rows are solved callees first, one group at
  a time. In a group, a semi-naive worklist finds the least rows
  ([`req.row.omitted.cycle`](../../spec/lang/11-requirements-and-suspension.md#r-req.row.omitted.cycle)):
  only a row's new keys cross its edges. For K distinct keys this costs
  O((rows + edges) * K).
- **Termination.** The solve only adds keys, and keys come from a finite
  set unless a generic member calls itself at a growing argument
  (`g[T]` calling `g[List[T]]`). A key nested past depth 32 is
  `instantiation-too-deep` at the call.
- **Local functions.** The row of a local function or closure that its own
  body names stands in the same way, and is known where the function ends,
  but for the rows of the functions around it that it calls.
- **Cache.** The solved rows go into the module's items next to the inferred
  results. A row never enters a unit interface: only private callables infer,
  so no other module's `check_key` sees it, and a row changes only with the
  module's source, which `check_key(m)` covers.

**The Check Stage Frame.** `hd_driver::selfhost` runs the checker as a job
of the front stage (`selfhost/src/front/`), the job
`check M` of the frame of
[docs/compiler/resolution.md §4.13](resolution.md#413-the-stage-frame).
The job first asks for the module's row or entry by its keys, and then
checks. Each module is a job of its own, on its own thread, so the modules
of a unit are checked at once however long their cycle is. Two files of one
path, an error of the package, are one module to the check: the job of each
checks both. The program is its own, with an instance for each call that runs,
and an instance that built the module's unit checks it from what it holds.

- **Output.** What the job tells the driver (`selfhost/src/check/job.hd`): the
  `check` entry, whose sections `selfhost/src/check/kept.hd` lists, and the key
  to store it under; and why a check stops, which is a question that the checker
  left open or an invariant that a body breaks, both bugs of it. A body that
  stands for an error which the module does not have is one too, unless
  another module has the error. A module that a view prints gives its bodies
  with an error too, one that the run lints what the linter finds in it, and one
  that an editor asks about the answer.
- **Places.** An entry outlives the run that made it, and an edit of comments
  and blank lines keeps it. So a place in the module's file is a code line and
  a distance from its start (`selfhost/src/check/code_lines.hd`), and one at
  another module's declaration is that declaration and its slot, whose place
  the reader takes from the interface that has it.
- **Refused bodies.** A body with an error has no TIR. One mistake gives one
  error (rustc's `ErrorGuaranteed`): a value that does not fit counts as one of
  the type expected, and a type nobody could find is poison, of which
  nothing is reported. A body that reads such a type from a refused one has
  no error of its own and names that one. The checker says that it breaks when
  no error stands behind such a body, so none fails in silence.
- **Cost.** The unit's resolution, and one check and one write of each body,
  whose bytes the driver copies into the store and decodes only when the
  program reaches it. An instance that resolved the unit checks it from
  what it holds.

#### 4.13.2 The Inference Engine

- **Bidirectional and local to the body.** `check(expr, expected)` and
  `infer(expr)`. An expected type flows into literals, closures, `match`
  arms, and data and collection literals.
- **Declarations are never inferred.** Generic parameters, signatures,
  public rows and bounds are what the source writes. Inference solves only
  use-site type arguments, local bindings, closure parameters from an
  expected function type, literal widths, and private results and rows as
  above.
- **Use-site type arguments.** Instantiate the callee's generics with
  fresh variables, unify parameters with arguments in source order, apply
  defaults, and solve bounds through the trait solver
  ([Inference From Several Arguments](../../spec/lang/04-type-system.md#inference-from-several-arguments),
  [Inference Through A Bound](../../spec/lang/04-type-system.md#inference-through-a-bound)).
  A variable still unsolved at the end is `cannot-infer-type` when no
  solution exists and `ambiguous-type` when several do. The permission
  join, the instantiation choice and its trial bound are in
  [docs/compiler/type-checking.md (type checking) §2.4 and §3.4](type-checking.md#24-calls-and-use-site-type-arguments).
- **Tables.** `InferTable` (`selfhost/src/types/unify.hd`) is union-find
  with union by rank and no path compression, so a lookup never writes
  and a rollback undoes each link exactly. Literal widths follow
  [Literal Inference](goals.md#literal-inference):
  literal classes in union-find, the family rule for methods on open
  literals, and no statement retry
  ([docs/compiler/type-checking.md (type checking) §3.6](type-checking.md#36-literal-widths)).
- **Speculation without copies.** Trying a candidate pushes bindings on a
  trail, and failure pops back to a mark. No checker state is cloned.
- **No overloading, no disjunctions.** Every call resolves to one callee by
  name and receiver type, so there is no search over alternatives (the
  Swift lesson).
- **Local items lift to hidden module items.** A `data`, `enum`,
  `trait`, `type` or `fn` declared in a body becomes a module-level
  item with a mangled path (enclosing item, kind, name, statement
  index), visible only from its declaration point to its suite's end.
  Outer generic parameters become its parameters, so one declaration
  keeps one identity per instantiation
  (`names.local-type.identity`, `names.local-type.refs`). Local types
  capture nothing and execute nothing (`names.local-type.static`). A
  local `fn` lowers as a named `Closure` value with closure captures and
  a self-visible name (`fn.local.capture-rules`). A generic local `fn` is
  checked once over its own type parameters, which continue the body
  owner's parameter numbers; its sub-body is generic, its defining `Closure` makes no value, and each
  use is a `Closure` that names its type arguments and takes the
  declaration's captures, which collection instantiates like any generic
  item (`selfhost/src/tir/lift.hd`). The four-word instantiation record gains an optional
  fifth type list when specialization freezes enclosing arguments. It holds
  sorted `(slot index, bound type)` pairs, omitting identity slots and sharing
  one interned context across matching uses. Type substitution, copying and
  wire relocation visit that list, so inlining preserves the lexical binding
  without making unused generic slots live. Its instantiations share those captures, so their
  convention is the generic sub-body's: each environment takes its own
  copy, and none moves a capture (`pkg.own.moves`, rule 5), as
  Swift's lifted function takes its captures by one convention. A local `impl` emits no item and captures nothing
  (`names.local-impl.static`, `names.local-impl.no-capture`). It extends
  the lexical impl-table overlay to the suite's end, so method and trait
  lookup inside find its methods (which must involve a visible local
  nominal or trait, `names.local-impl.involve`). `pub` and decorators
  stay rejected (`names.local.no-pub`, `names.local.no-metadata`).

#### 4.13.3 Expressions And Statements

The checker follows the spec chapters in order. Points that matter for the
design:

- **Coercions** (implicit `Option` wrapping, permission weakening, function row
  subsumption) become explicit TIR instructions, so D2 never re-derives
  them.
- **Mutability and access** checks run during checking, on the
  checker's own access types and local flags, never over TIR
  ([Writable Places](../../spec/lang/04-type-system.md#writable-places);
  [docs/compiler/type-checking.md (type checking) §8](type-checking.md#8-mutability-access-and-initialization)).
- **Typed holes.** `_` and `todo()` record the expected type and the
  in-scope names whose types fit, for the hole diagnostic.
- **Definite initialization** of locals and the `let-else` rules are
  one checker pass after overload selection, over the body's committed
  branch records and a side table of the syntax lowering erases, so a
  trial never decides them. They read no emitted code, so checking does
  not depend on emission (docs/compiler/type-checking.md (type checking)
  §8.4 and rule TC-3).

#### 4.13.4 Rows

- A row is one pool item: sorted keys and declared row parameters. Keys
  are kept sorted by `Ty` value for in-run set operations, so union and
  membership are linear merges
  ([Row Sets](../../spec/lang/11-requirements-and-suspension.md#row-sets)).
- A closure's row belongs to its function type. Creating, returning or
  storing the closure adds nothing to its creator's row; calling it does.
- Printing and hashing re-sort keys by stable content, never by `Ty` value
  (the tsgo lesson).
- Entailment is membership after alias expansion
  ([Entailment](../../spec/lang/11-requirements-and-suspension.md#entailment)).
- A pattern with one unknown row parameter takes the least solution
  ([Least Row Solutions](../../spec/lang/11-requirements-and-suspension.md#least-row-solutions)).
- `$.with` blocks push lexical keys onto the body's `available` set.
- **Row unions form at four join sites.** A list or map literal with no
  expected type whose elements are function values, the branches of a
  value-producing `if`, the arms of a value-producing `match`, and the
  final value plus `return` operands of a closure or result-inferred
  function (`req.row.union.literal`, `req.row.union.sites`) all take the
  union of their rows. Each site joins into a *join variable*
  (`Ck::join_target`, `selfhost/src/check/joined.hd`). Each later value meets
  the type so far, and at the site's top level two function types meet
  at the union of their rows (`types.lct.row-union-every-site`).
  Nested sites that share the variable (an `else if` chain, an `if`
  inside a list) widen the same one. Anything holding function values
  (rather than being one) keeps its own type
  (`req.row.union.literal.direct`, `req.row.union.sites.direct`). With
  an expected type there is no union: each member checks against it
  directly, and a key outside it is `type-mismatch`
  (`req.row.union.literal.expected`, `req.row.subsume.missing`). An
  unsolved type variable, such as a generic argument's, is no expected
  type: the site joins on its own and the caller solves the variable
  from the result. Exact-key subsumption preserves representation.
  Supertrait-only entailment records `Coerce RowAdapt` with a typed
  supplier recipe. Its wrapper projects the invocation's providers,
  never providers captured where the value was converted. Loop `break`/`else` joins
  are not a `types.lct.sites` site and take no union.

**Context values.** `$.Context[$ R]` is `TyData::Context(row)` with a
concrete row. `$.with(...)` and `$.context(...)` check their entries
alike, in source order. An entry `K=e` checks `e` and keeps the
`mutable-upgrade` test of `req.mut.install-writable-counted`. Every provider
keeps a counted trait value reference through `RefAsProvider`. A value
provider for a trait without reference receivers is copied into a new
object; an existing counted reference shares its place
(`req.ref.share.counted-values`). The reference converts to `*dyn K` or
`*mut dyn K` through `RefToTraitValue`, or widens through `Supertrait`.
A key with reference receivers requires a counted reference
(`req.ref.install-counted`); a local reference is
`req.mut.install-no-local`. `$.use(K)` reads the reference back with
`ProviderAsRef`, so each provider slot still has the key's type `K`.
An entry `ctx...` needs a value
of a context type, else `type-mismatch`. Both forms record
`(key, value)` pairs, where a spread's key word is the spread value's
own context type. `ContextNew` has the type `$.Context[$ keys]` over
every key the entries bind, duplicates merged
(`req.context.one-per-key`). The constructor consumes each direct provider
operand and borrows each spread context. A selected direct entry transfers
its count into the context, and a shadowed direct entry is released by
its conditional operand packet. Spread entries take their own copies.
`With` pushes the same key set as its
lexical frame. An expected context type is matched by type equality, so
`$.Context[$ Backup]` where `$.Context[$ Clock]` is expected is
`type-mismatch`. The pairs keep source order, which is all that
`req.context.order` needs: codegen applies them left to right.

#### 4.13.5 Suspension

- `!` is part of the name, so suspension needs no inference.
- A bang call outside a driver context is `bang-call-outside-suspension`
  ([`req.bang.driver-forms`](../../spec/lang/11-requirements-and-suspension.md#r-req.bang.driver-forms)).
- **The `block_on` ban is direct-only.** In cleanup suites, default
  expressions, fact expressions and module initialization, a call whose
  resolved callee is `block_on` or `println` is an error. The check reads
  resolved callees in those contexts and no other body. An indirect call
  panics at run time; D2 emits that check.
- `Suspend[T]` values, `join!` and `race!` are typed as the spec says;
  their lowering is D2's.

#### 4.13.7 Tuples, Varargs And Arity

There are no variadic generics ([chapter 12](../../spec/lang/12-variadic-generics.md)).
`Args < Tuple` bounds an ordinary type parameter, a vararg's type is a
tuple, and a spread `f(args...)` unifies a tuple with a parameter list.
Tuple rest elements are the `rest` field of the tuple type. Tuple `Eq`,
`Ord`, `Hash` and `Debug` come from std's tuple templates: `Impl`
evidence of the template at the tuple type, like any impl
([docs/compiler/type-checking.md (trait solver) §3.9](type-checking.md#39-compiler-supplied-impls)).

**Arity-generic function types.** A function type's `params` spell its
inputs tuple in one of three forms (`Inputs`): one parameter per element,
the same with the last a rest element's `List` (`fn.type.vararg-rest`), or
one type that is the whole inputs tuple of an arity not known there.
`Fn[Args, O, $ R]` with `Args < Tuple` takes the third form, as does its
inference variable at a call. A written inputs argument that is neither a
tuple type nor a `Tuple`-bounded parameter is `generic-kind-mismatch`
(`fn.type.ctor.inputs-tuple`). Interning a function type whose one input
is a tuple type gives the first or second form. So substitution,
resolution and canonicalization all land on one type, and
`Fn[(A, B), O, $()]` stays `fn(A, B) -> O`. Unifying, matching an impl
head, or fitting an expected type, a whole input against the other
side's inputs tuple unifies the two tuples. So `?Args` meeting `add2`
becomes `(i32, i32)`, meeting `g` becomes `(usize, usize, List[i32]...)`,
and meeting `zero` becomes `()` (`fn.vararg.tuple-param.expected`). A
call of `f: Fn[Args, O, $ R]` takes one positional spread whose operand
has the inputs' type (`expr.call.spread.inputs`). Separate arguments
there are `type-mismatch`, since the arity is unknown. A spread of a
value of unknown arity before fixed parameters is `type-mismatch` too,
since `Args` is not the type of those inputs. When unifying the operand
solves the inputs as a tuple, the spread fills each parameter with one
read of its element (`Read [%t .k]`), as for any tuple. Otherwise the checker emits `CallValue f,
[args]`: one argument, the inputs tuple, under a callee whose TIR type
keeps the third form. Instantiation substitutes a tuple for every
`Args`, so the callee's instance type has one parameter per element. The
emitter sees the third form on the callee's unsubstituted type and
passes the tuple's elements as the arguments, read as an element read
reads them, boxed tuple or not. There is no runtime machinery and no new TIR
instruction.

#### 4.13.8 Exhaustiveness

Maranget's usefulness algorithm over the pattern matrix, with literal
ranges, `Option` and tuples (`selfhost/src/check/useful.hd`).

- Each matrix cell visited costs one fuel step, so a pathological match
  stops instead of hanging (§4.15).
- The missing-case witness becomes the diagnostic's example.

#### 4.13.9 Derive Instances, Templates, Facts And Test Overlays

- **Derive instances.** Each `@derive(X)` on a type whose trait has a
  template is checked in the type's module. The result is part of that
  module's `check` entry. No interface carries template bodies. The
  driver lowers each foreign template module from source once per run
  and checks it under a fresh body context built from
  its scope, the opt-in module's items, and both units' closures. An
  opt-in module's check key takes the template text hash of each
  non-std template module in its closure whose trait the module's text
  names (`Keys.templates`, `selfhost/src/graph/keys.hd`); a
  module whose text names neither `derive` nor `Structure` takes none.
  The hash covers the module's API text, the template's method bodies,
  and every body whose signature a caller infers
  ([docs/compiler/resolution.md §4.10](resolution.md#410-unit-interface-construction)).
  This is worse: a header edit in a template's module rechecks every
  module that derives one of its templates.
- **The instantiated-template check at each opt-in.** Every `@derive(X)`
  and every derivation block re-checks `X`'s template methods once more,
  in the target's body stage after ordinary checking passes, in the
  template module's scope with the opt-in's parameters and bounds in the
  environment
  ([`annot.template.checked`](../../spec/lang/14-annotations.md#r-annot.template.checked)).
  Ordinary checking infers the walker, describer or source type at each
  `walk`, `describe` or `build` call, however the template obtains it,
  and records each call's Structure method and walker/describer/source
  type; a finish-time obligation pass then holds
  each member's type to the bounds of that implementation's `member[F]`
  (`annot.walker.obligation`). A failing member is one
  `member-not-derivable` at the opt-in naming it; every other diagnostic
  of the instance check is dropped, since the template's own module
  reports its own mistakes. Members with a declared default
  (`name = pass`) contribute no obligation, as a derived `Default`
  exempts them.
- **One error per field.** Comparison derivations (`Eq`, `PartialOrd`,
  `Ord`, `Hash`) run the same instance check and report
  `derive-field-missing-trait` at the field: the driver dedups by
  (type, slot) and reports a field that misses several traits once, for
  the first trait. Other derivations report `member-not-derivable` at
  the opt-in. A derived newtype gets an implementation head, and its
  base type is checked against the derived trait through the solver in
  header checks (`trait.derive.newtype.requires`, slot 1 is the base
  type). Anchor slots repeat the type's field positions (and a newtype's
  base slot) onto the derived implementation, so field errors point at
  the field even when the private type has no interface item of its own.
  Member failures of derivation blocks (`impl X for D by Structure`)
  report at the block header.
- **No coinductive assumption.** The derived head is already in the
  target module's impl table, so a member goal such as `List[Tree[T]]:
  Eq` reaches it as an ordinary `Impl` and the search meets no cycle
  ([docs/compiler/type-checking.md (trait solver) §3.10](type-checking.md#310-derives-delegation-and-error)).
- **Opt-in bodies become the derived methods.** Each checked template
  method becomes a method of the derived implementation: the opt-in body
  is kept, the template's `T` replaced by the target and the methods'
  parameters by the instance's (`pkg.tir.wire.map_ids` rewrites every
  run ID), and each `Structure` call chooses the derivation itself
  (`Impl` choice), so collection calls these bodies directly. The bodies
  and the derived methods' items join the module's check entry.
- **Header goals are not body work.** Supertraits of each impl,
  supertrait bindings, a derived newtype's base impl and a delegation
  target's impl are checked by the unit's `HeaderCheck(F)` task
  ([docs/compiler/resolution.md §4.10.1](resolution.md#4101-header-validation-stages),
  stage B; [docs/compiler/scheduler.md §6.1](scheduler.md#61-tasks)), never by a
  body task.
- **Facts and defaults.** A fact or default expression is checked once, in
  its declaring module, as a requirement-free body of its own (body kind
  `Fact` or `Default`). A call that omits an argument emits a
  `DefaultCall` of that body per call (§4.13.11). A fact's value is
  computed at run time, on first read, by a lazily initialized global
  ([docs/compiler/back-half.md §12.3](back-half.md#123-facts-defaults-derives-and-tests)).
- **Test overlay.** The `tests:` block and the doc tests of module `m` are
  checked under `hd check --tests` and `hd test` by the module's
  test-role `ModulePrep(m)` task
  ([docs/compiler/scheduler.md §6.1](scheduler.md#61-tasks)).
  Their uses make no unit edge, so the test role's `ModulePrep(m)`
  waits for the interfaces they use; the result is cached as
  `check-test`. Doc tests are
  extracted from `##` blocks into synthetic files whose spans map back to
  their lines.
- **Registration declarations are plain hd.** `lib/std/testing.hd`
  declares `it`, `it_each`, `it_prop`, `it_prop_with` and `snapshot`
  with their documented signatures; the language tier checks their
  names, options and positions at each registration call. The bodies
  never run, since test position intercepts the call, so each body is an
  unreachable stub.
- **Rows and properties expand at run, not at plan.** The plan lists one
  case per registration. `it_each` evaluates `rows` once in its program
  instance when the case runs, then runs the body per element and
  reports each as `name[i]`. `it_prop`/`it_prop_with` runs `examples`
  first, replays the saved `__regressions__` stream, then generates
  `cases` inputs from consecutive seeds (so the first four cover the
  low/high/zero/none edges); discards do not count toward `cases` (past
  10× `cases` the property fails). A failure shrinks the choice stream
  (draws are reported per `std-testing.choices.from-case`), prints the
  shrunk input with `Debug`, and saves the regression file.
- **Test bodies.** Each `it` case is a synthesized suspending item
  (`$testN`, body kind `TestCase`) with no parameters, whose row frame is
  the profile the runner binds: `TestRunner` alone for a unit test, the
  test profile's host traits too for an integration test. Its row is the
  profile keys the body uses, so a body that names `$ TestRunner` (or
  calls a function that does) checks in a `tests:` block, and any other
  key is `missing-requirement` (`module.testing.unit-row.test-runner`).
  A `timeout` argument is checked as `Duration?` and evaluated first, in
  the case's instance; a duration goes to std's `case_timeout`, which
  calls `TestRunner.report_timeout(ms)`, so a timed case's row also holds
  `TestRunner`. The host supervisor stops a body past its deadline and
  `hd test` reports it as a `time-limit` panic. A trailing block is the
  item's own body, with the fixed result `void`, or
  `Result[void, dyn Error]` when it holds a `?` outside nested closures
  (`expr.try.test.*`). An explicit closure (`body=fn!() -> T: ...`, or
  the second positional argument) is checked with no expected type, so
  it keeps its written or inferred result `T`; `T < Termination` is
  required at the closure (`unsatisfied-trait-bound`), and the item's
  body calls it, bang for a suspending one, so its row joins the case's
  row and the item's result is `T`. An `it_each`, `it_prop` or
  `it_prop_with` body gets the fixed result
  and runs under the std case body, which
  takes the registration's generics and parameters, so the case passes
  the call's arguments, defaults included, unchanged. For a
  result other than `void`, collection roots the `std.rt` status
  function that `pkg.mono.starts.report` picks, as for `main`: an `.Err` writes its
  report and cause chain through `entry_write` into the case's captured
  standard error, and `hd test` prints that text as the case's `FAIL`
  message on standard output (the JSON `message` in `--format json`),
  never on its own standard error (`module.testing.err-runner-source-report`). A `?`
  whose error neither is assignable nor converts by `From` is
  `invalid-result-propagation` (`expr.try.convert.none`).
- **Snapshots are host work inside ordinary cases.** `snapshot_file`
  calls `TestRunner.snapshot_check` (file IO, `--update` recording and
  the missing-file failure live in the host); the planner only runs the
  case body, keeping the per-case call counter that names
  `<test-slug>-<n>.snap`. A mismatch fails as `assertion-failed`.
- **Per-case reporting.** `hd test` keeps its line per case: pass and
  fail counts, `PANIC` lines with `--filter` repros, rows as `name[i]`
  lines, property failures with the shrunk `Debug` input.

#### 4.13.10 Module Initialization

A binding whose initializer is a constant expression is
constant-initialized (`module.init.constant`): the init body lists it in
`const_inits` with its value, the backend gives it that value before any
statement runs (`docs/compiler/wasm.md` §15.4), and no order below
needs it. A statement that stores another constant stays in the body; collection
reads it there (`pkg.tir.init_values`).

Definite initialization of top-level bindings follows transitive read sets
through function bodies
([`module.init.definite`](../../spec/lang/10-modules.md#r-module.init.definite)).
Inside one module, the checker computes it while it checks. But a module
cycle that spans several modules of a unit, through a use loop, needs
the bodies of all of them: a body-derived fact across modules.

So the `check` entry holds an **init summary** per module, in its flow
(`selfhost/src/check/summary.hd`), from the facts the checker records
while it checks (never from TIR): for each function and top-level
statement, the top-level bindings it reads directly, the same-unit
functions it calls, and the dispatch sets it calls through
([`module.init.definite.dispatch`](../../spec/lang/10-modules.md#r-module.init.definite.dispatch)),
each named by one key (a trait's method, or a trait for all of its
methods). The summary lists each key's methods in the module's impls once,
so its size is linear in the module's facts and impl methods, not their
product.
One job per unit reads the summaries of its module cycles
(`selfhost/src/check/together.hd`), orders statements by
[Order Inside A Cycle](../../spec/lang/10-modules.md#order-inside-a-cycle),
and reports `top-level-read-before-initialization`. Its key is over the
flows, so a body edit that does not change what a
function reads reruns nothing. Groups never span units, so the fact
stays inside one unit. The job starts when the last check of the unit
ends; a unit with no module cycle whose modules have statements starts
none, and neither does a cycle with an error, since the build stops before
collection.

#### 4.13.11 The Typed IR (TIR)

TIR is the one typed IR of a body. The checker emits it directly while it
checks, as Zig's Sema emits AIR and Carbon's checker emits SemIR. D2
consumes it: collection reads it, and emission writes Wasm from each
instance's TIR body. There is no other tree between the syntax tree and Wasm. The checker builds TIR only through the builder API below,
and D2 relies only on the invariants below.

A **body** is a function or method, an init group's statements, a test
case, a fact, a default expression, a derive instance or a structure
handle. A closure is a **sub-body** of the body that contains it, in the
same columns.

##### Encoding

The storage card is
[docs/compiler/data-structures.md §3.18](data-structures.md#318-tir).
The encoding is `Body` of `selfhost/src/tir/body.hd`, here in Rust's
notation, with the data words `a` and `b` as one pair:

```rust
pub struct Body {
    pub item: DefId,
    pub kind: BodyKind,                 // u8: Fn | Init | TestCase | Fact | Default | DeriveInstance | Handle
    pub phase: Phase,                   // Checked, Lowered (a count shim, built lowered) or Elaborated
    pub instance: bool,                 // an instance's body: concrete types, chosen trait calls; hashed
    // instructions, by Inst
    pub tags: Vec<Tag>,                 // 1 B
    pub data: Vec<[u32; 2]>,            // 8 B; operands, meaning set by the tag's schema
    pub ty: Vec<Ty>,                    // 4 B; result type; `void` or `never` for statements
    pub syn: Vec<NodeIdx>,              // 4 B; the syntax node, for spans and sites
    pub extra: Vec<u32>,                // records: a length word, then that many words
    // locals: parameters, user bindings, pattern bindings, by LocalId
    pub local_ty: Vec<Ty>, pub local_name: Vec<Symbol>, pub local_syn: Vec<NodeIdx>,
    pub local_flags: Vec<u16>,          // READ | ASSIGNED | MUTATED | CAPTURED | CAPTURED_ASSIGNED | PARAM | SHORT
                                        // | NOT_YET | VIEW | COPY_CAPTURE | UNREAD_SLOT
    // sub-bodies, by SubId: 0 is the body itself, then one per closure in creation order
    pub sub_root: Vec<u32>, pub sub_params: Vec<Range32>, // nesting comes from Topology
    pub sub_flags: Vec<u8>,             // GENERIC | EXCLUSIVE | BORROWED_RESULT | ONCE | FRAME_ENV
    pub label_inst: Vec<u32>,           // by LabelId: the Loop or Block a Break or Continue targets
    pub cap_local: Vec<LocalId>,        // by capture number; one closure's captures are contiguous
    pub cap_mode: Vec<CaptureMode>,     // Copy | Move | Shared | Frame; written once, at finish
    pub consts: Vec<(Ty, u64)>,         // body-local constants, by constant Ref
    pub strings: Vec<Box<str>>,         // string constants' text
    pub label: Box<str>,                // what a Fact body is attached to, for panics
    pub fallback: Vec<[u32; 2]>,        // overflow checks on a literal's usize default; with the local each reads
    pub held_args: Vec<(u32, u32)>,     // a call whose result a bare reference binding stores, and the argument it holds
    pub loan_slots: Vec<LoanSlot>,      // per-call origin groups and reference fragments
    pub const_inits: Vec<(DefId, Ty, [u32; 2])>, // an init body's scalar constant-initialized bindings
    pub const_values: Vec<(DefId, Ty, Range32)>, pub const_words: Vec<u32>, // the same, for values of several words
    // the ownership passes' output, empty in the checker's TIR; the wire's owned section
    pub exit_drops: Vec<(SubId, LocalId)>, // the exit set
    pub storage: Vec<(SubId, LocalId, Storage)>, // where a local lives when not in Wasm locals
                                        // and, in a link's copy, the drop flags after its value,
                                        // and where each local that no register holds lies
    pub cancel: Vec<(u32, u32)>,        // each suspension point's cancel block: (point, block)
    pub forwarded_reads: Vec<(u32, u32)>, // unary RC forwarding identities
    pub tail_calls: Vec<u32>,           // calls a release build may lower as tail calls
    pub exit_tree: Vec<[u32; 3]>, pub exits: Vec<(u32, u32)>, pub exit_empty: Vec<(u32, LocalId)>, // exit chains
    pub anchors: Vec<u32>,              // per pass-made instruction, the checker's instruction it came from
    pub inlined: Inlined,               // the inliner's provenance rows
    pub built: Vec<Built>,              // in a link's copy, where its functions build values in memory
}
pub struct Inst(pub u32);
pub struct Ref(pub u32);   // bit 31 clear: an Inst's value; set: a row in this body's consts
```

The tags and each tag's operand schema are the tables of
`selfhost/src/tir/tag.hd`, so every encoding goes through them.

- **Four kinds of reference.** The schema (`Op`) types every operand word
  as one of: a **value** (`Ref`), a **child block** (an `Inst` of a
  `Block` that this instruction owns), a **label**, or a
  **local**. Metadata words (`DefId`, types, indices) are a
  fifth, non-reference kind, and `Values`, `Blocks` and `Record` point at
  a record in `extra`. A **place** word (`Op::Place`) names where a value
  lives, below. Def-before-use and visibility (invariant 1) apply
  to value edges only. A label is allocated when its loop or block opens,
  before the body, so `Break` and `Continue` never point forward; the
  label row is written once when the target closes.
- **Values are instructions.** An instruction's result is its value, used
  by later instructions through a `Ref`. Mutable user bindings are locals
  read with a `Read` and written with a `Store` of their place.
- **Constants are `Ref`s, not instructions.** A `Ref` with bit 31 set
  names a row in that body's `consts` table: the constant's type and 64
  value bits; a `string` constant's bits index `strings`. There is no
  `Const` instruction.
- **Blocks list instructions.** A `Block` holds a record in `extra` of
  the instructions it runs, in evaluation order. Every ordinary
  instruction is in exactly one block.
- **Owned blocks have their owner as parent.** A `Block` named by an
  `If`, `Match` or `Loop` child-block operand is owned by that
  instruction. It is also listed in the enclosing block (invariant 2),
  and walks skip it there. The structure passes (`pkg.tir.topo`) take the
  owner as its parent, so a loop's body is inside its `Loop`. A guarded
  `match` row has one condition block, named by the `Guard` of every
  decision path that reaches the row. Its owner there is the innermost
  instruction around those `Guard`s (`Topology::shared`), so the block
  tree stays the dominator tree: what one path tests does not hold in it.
- **Types** are pool indices. While a body is checked they may be
  inference variables; the checker's final pass resolves them.
- **Capture modes** depend on statements after the closure, so they are
  a column written once at `finish`. The checker decides the modes
  (rule TC-1); the builder only stores them. No instruction word is
  patched.
- **Places** (`Place`; [docs/compiler/tir-v2.md](tir-v2.md#places)).
  A place is a root (a local, a top-level binding and its type, a value,
  a tier-2 frame slot, or a pointer's target) and projections (dereference, field by
  declaration index, and enum variant). A
  place word with bit 31 set is a bare local `$n` (bits 0 to 30) with no
  record. Otherwise it is the offset of a place record
  `[len, root kind, root word, (root word 2), projection word ...]`: root
  kinds 0 local (`LocalId`), 1 global (`DefId`, `Ty`), 2 value (`Ref`), 3
  frame (reserved), 4 pointer (`Ref` to a `std.rt.memory.Ptr[T]`: the `T`
  at its address, written `[ptr %n]`, which the checker makes of `read`
  and `write`); a projection word's top two bits are its kind, 00
  field (bits 0 to 29 the index), 01 dereference, 11 variant (bits 0 to
  29 the index); 10 is unused. A record
  is immutable, so instructions may share one; the wire form remaps a
  shared record's IDs once. `TirBuilder::place` encodes a place,
  `Body::decode_place` decodes one, and its text form is
  `[*$0 .1 as .2]`. `Read`, `Store` and `Ref` take a place
  (below).
- **Sizes.** 17 bytes per instruction plus its `extra` records; 14 per
  local.

##### Instruction Catalog

Notation: `a` and `b` are the two data words; `[...]` is a record in
`extra`. "Join" is the arms' common type by the spec's join rules.

**Values.** A local and a top-level binding are read with `Read`
(below): `Read [$l]`, whose place word is the bare local and has no
record, has the local's type, without its outer `mut` when the binding
is readonly; `Read [@g]` has the binding's type.

| Tag | Operands | Type rule |
| --- | --- | --- |
| `ItemRef` | a: `[item DefId]`, b: `[type arguments]` | the item's function type, instantiated (functions, variant constructors, unbound method references, receiver first). The type arguments are the owner's, then the item's own: an inherent member's impl arguments; a trait member's `Self`, then the trait's arguments. A bound reference `value::name` is no `ItemRef`: it is a `Closure` whose body calls the method on a captured local holding the receiver (`selfhost/src/check/fnref.hd`) |
| `ProviderGet` | a: `[key type]` | the key's provider type (`$.use(K)`) |
| `Hole` | a: expected type | the expected type; only in a module with errors |
| `Poison` | none | poison; only in a module with errors |

**Operators and calls**

| Tag | Operands | Type rule |
| --- | --- | --- |
| `Prim` | a: the operator (`PRIM_OPS` in `selfhost/src/tir/tag.hd`), its proofs, and in an elaborated body its mode (invariant 19), b: `[operands]` (one or two; three for `Select`: a `bool`, then the value if true and if false, which `pkg.opt.select` writes) | arithmetic, bitwise and shifts: the operand type; comparisons: `bool`; conversions: the target; `Select`: its value operands'. Only on primitive types |
| `And`, `Or` | a: left, b: right `Block` | `bool`; the right block runs only when needed |
| `Call` | a: `[callee]`, b: `[arguments, providers]` | the callee's result, substituted; `Suspend[T]` when the callee suspends and the call is plain (a cold call) |
| `CallValue` | a: function value, b: `[arguments, providers]` | the function type's result |
| `Is` | a: left, b: right | `bool`. Only on two operands whose types implement `AnyRef` (`&T`, `&mut T`, an `AnyRef` type parameter), or on trait values and `Any`. `is` on a struct, list, map, enum, optional, `Result`, tuple, primitive, string or function value is `identity-requires-references` before TIR ([`expr.is.value-operand`](../../spec/lang/05-expressions.md#r-expr.is.value-operand)); codegen lowers it by layout (docs/compiler/wasm.md §15.2) |
| `Intrinsic` | a: intrinsic, b: `[type arguments, arguments]` | the intrinsic's declared result |
| `Vector` | a: the operation (`VEC_KEYS`, in the same file), b: `[operands]`, the `std.simd` intrinsic's arguments in order, the receiver first | the intrinsic's result: a vector, a mask, a lane, or a scalar of a mask reader. A lane-wise vector operation is a `Prim` instead ([lowering catalog](lowering-catalog.md#simdt-n-and-maskt-n), SIMD "TIR") |
| `DefaultCall` | a: `[default body DefId, type arguments]`, b: `[earlier argument values, providers]` | the parameter's or field's type, substituted. One per omitted argument, per call |
| `Coerce` | a: value, b: `[kind, evidence or NONE]` | the target type in `ty`; the kinds are in the table below |

**Coercion kinds** (docs/compiler/type-checking.md (type checking) §4.2). Each
changes the type, so each is an explicit instruction and invariant 4
holds.

| Kind | From → to | Evidence word | Run-time meaning for D2 |
| --- | --- | --- | --- |
| `Never` | `never` → any | none | unreachable |
| `Weaken` | `&mut T` → `&T`, `*mut T` → `*T` | none | none: a static permission change |
| `Variance` | `C[A]` → `C[B]` by declared variance, readonly outer type | none | none ([Representation-Preserving Variance](../../spec/lang/04-type-system.md#representation-preserving-variance)) |
| `WrapSome` | `T` → `T?`, one layer | none | build `.Some` |
| `RowSubsume` | `fn ... $ R1` → `fn ... $ R2`, exact-key entailment | none | none: the invocation context already holds the source's keys |
| `RowAdapt` | `fn ... $ R1` → `fn ... $ R2`, supertrait-only entailment | typed `TyList` of `(required K, whole supplier H)` pairs | wrap the callable, projecting checked suppliers from its invocation context and forwarding uncovered row-tail entries |
| `Supertrait` | child trait value → parent trait value | none: the target type names the parent | re-table: load the parent's vtable from the child's |
| `SuspendFnToCtor` | `fn!` type → constructor type | none | none, or a thin adapter |
| `ClosureToFn` | a closure's own type → its signature's function type (`fn.closure.coerce`) | `NONE`, or after the passes that its object is in the frame | a new closure object whose payload is the value's image, which takes the value's counts |
| `Identity` | `T` → `T` | none | none: a least-common-type slot whose value needed no conversion |
| `RefToTraitValue` | `&S` or `&mut S` → `Tr`, inside a trait value reference's `get`, or inside a counted provider reference | none | box the reference itself, with a dispatch table at `S`'s impl that reads through it or passes it per slot (docs/compiler/wasm.md §15.2, "Trait value references") |
| `RefAsProvider` | `&dyn K` or `&mut dyn K` → `K`, the provider slot of a requirement key | none | the reference is the payload; the vtable is the one its `get` returns, which no call reads (docs/compiler/wasm.md §15.2, "Providers of reference traits") |
| `ProviderAsRef` | `K` → `&dyn K` or `&mut dyn K`, at `$.use(K)` | none | cast the payload back to the reference |

`RowAdapt` evidence is type metadata, never an SSA operand. Type mapping,
inlining and wire caching remap its whole keys through the type pool;
other coercions keep their existing evidence representation.

**Default calls.** A default is evaluated at each call that omits it,
after every explicit argument, in parameter declaration order
([`fn.default.eval`](../../spec/lang/07-functions.md#r-fn.default.eval)),
and a data field default at each construction that omits it
([`data.default.eval`](../../spec/lang/08-data-and-enums.md#r-data.default.eval)).

- Each default is a body of its own, kind `Default`, checked once in its
  declaring module (docs/compiler/type-checking.md (type checking) §1.7). Its
  parameters are the callee's earlier parameters; a field default has
  none. Its `DefId`'s stable path is the declaration's path plus the
  parameter or field name.
- At a call, the checker emits one `DefaultCall` per omitted argument,
  after the explicit arguments' instructions, in declaration order. Its
  operands are the callee's type arguments and the `Ref`s of the earlier
  parameters' values, explicit or defaulted. Those are the same `Ref`s
  the call passes, so nothing is evaluated twice.
- It is a separate tag, not a `Call`, for two reasons. The verifier can
  check that its operands are exactly the call's earlier argument `Ref`s.
  And emission brackets it with the forbidden-context counter that makes
  an indirect `block_on` or `println` panic (docs/compiler/wasm.md
  §14.9), unless the default body calls nothing.
- Lowering is a direct call of the default body's instance. A default
  that is a constant, such as `= 10`, passes the trivial-inlining test
  and costs nothing.
- A temporary that the default's value may refer to lives in the caller. Its
  **room** is a caller's local of type `Option[T]`, `.None` before the call; the
  default takes a `&mut` to it after the earlier arguments, stores `.Some`, and
  refers to the part there (`selfhost/src/tir/omitted.hd`, which finds the
  temporaries by one walk back from the value, and through what a list or
  another holder is given by a call that takes a `&mut` to it). A default has these parameters
  in an instance's body, not in the checked one; a local function's default,
  which is a closure, has them from the check on, in its type.

**Qualified associated calls (`Type::f::[T]()`).** A call whose callee
spells explicit type arguments resolves in one order: the owner first
(a type, trait, or type parameter, as `fn.ref.lookup` resolves it for
references), then the member (methods and associated functions, never
fields), then the written type arguments: the owner's, then the member's
own, with trailing slots inferred or defaulted, over-long lists rejected
(`fn.generic.explicit.*`, `argument-count`), and row slots after `$`.
That is `selfhost/src/check/fnref.hd` (`member_of`, vars, substitution) with
the value path's expected-type fit replaced by ordinary call checking.
The result is an ordinary `Call`: an `Item` callee, or a `TraitMethod`
with the solver's choice for trait members. No new TIR node.

A **callee record** (`Callee`) is `Item(DefId, type arguments)`, three
words with its kind word, or `TraitMethod(trait, method, self type, type
arguments, choice)`, seven words. The `TraitMethod` record has one
`targs` list: the trait declaration's arguments first, in declaration
order, then the method's own type arguments; the interface supplies the
split point from the trait's generic count. The **choice** is two words:
a kind and a full 32-bit value.

| Choice | Value | Meaning |
| --- | --- | --- |
| `Impl` | the impl's `DefId` | a written, derived, delegated, generated, numeric-family or tuple-template impl |
| `Bound` | the bound's index in the parameter environment | dispatch through a bound in scope; static in every instance |
| `TraitValue` | the trait's `DefId` | the self type is a trait value of this trait or a subtrait: a vtable call, through `Call` or `Await` |
| `Builtin` | a `BuiltinImpl` number | a sealed trait answered from the type's form, such as `Any`, `AnyRef`, `Tuple` or `Copy` |

These are the solver's `Evidence` values
([docs/compiler/type-checking.md (trait solver) §8.1](type-checking.md#81-what-a-holds-answer-carries))
written into TIR.
Tuple `Eq`, `Ord`, `Hash` and `Debug` are `Impl` choices of std's tuple
templates, not `Builtin`. A `Builtin` callee has no TIR body: collection
maps `(BuiltinImpl, concrete self type)` to a body that D2 generates per
primitive or per shape, named by the stable path `std.builtin.<trait>`
plus the canonical self type in its instance key. **Arguments** are
listed in parameter order; their instructions appear earlier in the
enclosing block's list in source order, which is how named arguments
keep their evaluation order. **Providers** (`Providers`, 3 words) are
`None`, `(required key, borrowed provider)` pairs, or one context `Ref`; in a
link's copy, the values that the call passes, in the order of its callee's row.
`Call`, `CallValue`, `DefaultCall`, `Await` and `AwaitValue` share that
footer; a stored suspension has an empty argument prefix. Identity keys
keep exact signature-row lookup. Projected keys carry checked borrowed
providers; the inliner preserves their packet rather than resolving it
again. Finalization runs after row solving and before publication,
ownership analysis or caching. `Pending` cannot escape that boundary.

**Suspension and hooks**

| Tag | Operands | Type rule |
| --- | --- | --- |
| `Await` | a: `[callee]`, b: `[arguments, providers]` | the callee's result `T`. A bang call: a suspension point |
| `AwaitValue` | a: a `Suspend[T]` value, b: `[arguments, providers]` | `T`. `s!()` on a stored suspension: a suspension point |
| `AwaitAll` | b: `[children]`, each `Suspend[X_i]` | `(X_1, ..., X_n)`. `join!`: one suspension point |

Ownership lowering records each suspension point's cancellation block
in `Body::cancel` (`pkg.own.scopes`). Emission derives suspension states
from instructions and follows those blocks; it computes liveness.

**Data and closures**

| Tag | Operands | Type rule |
| --- | --- | --- |
| `NewStruct` | b: `[field values]` in declaration order | the struct type in `ty` |
| `CopyStruct` | a: source, b: `[(field, value)]` replacements | the source's type. Copy-update literals only: every field not replaced is read from the source ([`expr.update.copy-fields`](../../spec/lang/05-expressions.md#r-expr.update.copy-fields)); a field write is a `Store` |
| `NewVariant` | a: variant declaration index, b: `[payload values]` | the enum type in `ty` |
| `NewTuple` | a: rest-list operand or `NONE` (tuple spread), b: `[elements]` | the tuple type; with a rest operand, its rest element |
| `Closure` | a: sub-body, b: captures as a range of `cap_local` | the closure's function type. Each capture's mode, in the `cap_mode` column, is `Copy` (no side writes it after the capture), `Move` (only the closure uses it afterward) or `Shared` (both may) |

**References**

A reference names its place, so the RC backend lowers it to the
place's address (`docs/compiler/wasm.md` §23.20). The checker
makes references with `Ref`, reads through them with `Read` and writes
through them with `Store` (Places, below). Two reference instructions
remain:

| Tag | Operands | Type rule |
| --- | --- | --- |
| `RefDyn` | a: address-form `Block`, the trait value the source reference converts to | the trait value reference (`trait.dyn.ref.share`, `trait.dyn.ref.widen`) |
| `RefIdentity` | a: reference | std's `RefIdentity` (`identity_of`) |

**Places** ([docs/compiler/tir-v2.md](tir-v2.md#reads-stores-and-references)).
Every reference is a `Ref`, every read of a place a `Read` and every
write a `Store`. That covers a plain read of a local or a top-level
binding (`[$l]`, `[@g]`, each naming its mark) and every read of a field: `[%v .k]` of a struct,
newtype or tuple value (embedded fields included; the base's access
carries to the field's type), `[*%o .k]` of a compiler-supplied data
object, and `[%v as .V .k]` of a payload. `Proj`
(`selfhost/src/tir/body.hd`) is a step of such a read. A collection element is no step: `xs[i]` is a call
of the collection's `Index`, `IndexMut` or `IndexSet` implementation,
and a read or write of the element goes through the reference the call
returns. A `Store` writes a whole local (`[$l]`), a top-level binding
(`[@g]`), a struct field of either, or a place through a reference
(`[*%r .x]`).

**Places rooted at the local** (docs/compiler/tir-v2.md, "Places"). The
checker builds a place one step at a time, a read of the base and a
projection rooted at that read's value, since its own walkers (the
writable check, `Ck::place_writable`) step back through those values. It
then roots every such chain at its local when it finishes a body
(`root_places`, `selfhost/src/tir/root.hd`): `self.pos.x` through `&mut self`
is one `Read [*$0 .pos .x]`, and a top-level binding's chain is rooted
at the binding, `state.items` as `[@state .items]`. A base read
`%v = Read P` of a local's or a top-level binding's place folds into
its uses when every use is the root of a `Read`, `Store` or `Ref` place
(a `Store` or `Ref` one going into memory: a dereference),
the uses are statements of `%v`'s block with only inert statements
between (reads, primitives, constructions, coercions), and the local's
type names no type parameter of the body's own item and no opaque type
(a binding's type is never open). The folded read goes, and the body
is rebuilt once (`own::splice`). A base used as a value too (a match's
scrutinee, an intrinsic's operand) keeps its read. A place rooted at a
local lies in the local itself only when every step is a field or a
variant (`Body::local_in_place`); a `Store` or `Ref` through a
dereference writes or addresses a referent, not the local, and the passes and the verifier read it so.

| Tag | Operands | Type rule |
| --- | --- | --- |
| `Read` | a: place, b: `ReadMode` (`Use` from the checker; `Copy`, `Move` or `Borrow` after the ownership passes); in a link's copy also whether the value is the bytes where they lie, and whether only its tag and parts of a variant are read (`selfhost/src/memory/reads.hd`) | the place's type; the value at the place |
| `Store` | a: place, b: value | `void`; replaces the value at the place. The place is writable (invariant 21) |
| `Ref` | a: place, b: `0` shared or `1` mutable (`REF_MUT` in `selfhost/src/tir/body.hd`), plus `8` (`REF_LOCAL`) for a local reference, `&T` or `&mut T`, which the checker sets as it erases the kind, `2` (`REF_TAKES`) after the move pass, and `16` (`REF_FRAME`) after insertion for a frame local's (`own/frame.hd`) | `&T` or `&mut T`: the place's address. A mutable one's place is writable (invariant 21). A taking one, of a whole local in a cell at its last access, takes the local's count of the cell and leaves the local empty. A frame one's local lives until the last use of every value that may point into it, so the backend may keep it in a frame slot |

`value_operands` of these is the place's value root (then a `Store`'s
value); a local or global root is no value.

**Ownership** ([docs/compiler/tir-v2.md](tir-v2.md#ownership-statements)).
The ownership passes write these after decoding (invariant 22). The
checker writes only the pointer loans, `LoanBegin` and `LoanClose`.
Each has type `void`. The full catalog, with `Retain`, `Release`, `Box`,
`LoanEnd` and `OwnLoans`, is in
[docs/compiler/tir-v2.md](tir-v2.md#ownership-statements).

| Tag | Meaning |
| --- | --- |
| `Drop` | releases the value at the place and leaves it empty; a drop of an empty place does nothing |
| `FlagSet`, `FlagClear` | set and clear the drop flag of a move path (`selfhost/src/own/drop_flags.hd`): a is the path, a part of a local or a value in place, and b its `bool` flag local; the statement uses no value. A hook at node P runs when its nearest flagged path and every flagged path under P hold. On a cell or a frame slot the backend writes the flag slots of its layout instead of b, and a cell's clear for a whole move stands before the move, which may free the cell |

A body's one exit per sub-body drops the locals of its exit set,
`exit_drops`: rows of a sub-body and a local, sorted, which the passes
write. A suspension point's cancellation, a way out no TIR jump spells,
runs its cancel block, as rustc's `yield` names its `drop` target:
`cancel` rows of a point and a `Block` that no list holds, sorted, one per
point, which `pkg.own.scopes` makes (the cleanup suites around the point,
then a cancelled `Return`) and the known-null pass starts with a
`Release` (at `Value`, reason `cancelled`) of each value that may hold a
count there.

**Providers**

| Tag | Operands | Type rule |
| --- | --- | --- |
| `With` | a: `[(key, provider value)]`, b: body `Block` | the block's type (`$.with`). Each value is a trait value of its key; a pair whose key is a context type spreads that context value |
| `ContextNew` | a: `[(key, provider value)]`, as for `With` | the reusable context's type (`$.context`) |

A link's copy has none of `With`, `ProviderGet`, `ContextNew` and `Closure`:
`selfhost/src/evidence/arguments.hd` makes providers ordinary values there, and
`selfhost/src/memory/environments.hd` makes each closure's environment one. No
stored body has one of the tags below.

| Tag | Operands | Type rule |
| --- | --- | --- |
| `Given` | a: the number of a hidden parameter | that parameter's key, or the context type of a closure's or an open row; at the function's entry alone |
| `ContextFind` | a: context, b: key | `key`: the context's nearest provider of it, lent |
| `ContextEntry` | a: context, b: position in the context type's row | the key there, lent |
| `ContextMake` | a: base context or `NONE`, b: `[(provider value, key, given)]` | a counted context: the entries, then the base's. An entry that is `given` moves its count in, and the `Retain` after the instruction counts the others |
| `EnvNew` | a: sub-body, b: `[place, a fill for each field]` | the closure: an object, or its own type's value. The place is `static` (no field), `object`, `frame` or `value`. A field is filled by `copy`, which the `Retain` after the instruction counts, by `take`, which ends the local, or by `lend`, in each field of an environment that a frame outlives |
| `EnvOf` | a: a value of a closure's own type, b: place | its signature's function type: an `object`, which takes the value's counts, an object in the `frame`, or the image that the one call right after it reads, in the function's area for `calls` or in one for that `call` |
| `Capture` | a: local, b: field, or `NONE` | `void`; the captured local has that field of the environment, or, for a closure's own name inside itself, is the environment. At the function's entry alone, each field once and in order |
| `EnvTaken` | none | `void`; after the `Capture`s of a body that runs once: it owns the fields now, and the environment holds none |

`Body.environments` lists the fields of each sub-body's environment: the local,
and whether the field holds the value or the address of a shared cell. The
closure's code comes before them. Their offsets are the layout's, for the
target's address width.

`Body.lent_values` lists the values that hold no count of their own
(`selfhost/src/memory/lent.hd`): a borrow and what forwards it, each holder of a
short loan, and a trait value made of a local reference. No `Retain` counts one,
and it ends with a `LoanEnd`, as a local that holds one does.

A local reference owns nothing, and what one names has an address: a slot, a cell,
a home, or, by the storage row `IN_ENVIRONMENT`, the bytes of a captured copy in the
closure's environment. A function over a task's frame has those bytes in the frame,
which its environment may not outlive.

What a function value takes of its arguments is stated too
(`selfhost/src/memory/inputs.hd`). A stored body has its call take an argument
that does not copy, with a `Release` of the call's arguments after it. In a link's
copy no such `Release` is left. An argument that the callee was only lent has its
`Drop` after the call, which does not take it. Where the callee was lent a part, that
part has the `Drop`: a member of a spread tuple, or the counted references of the
value or of a member, for the reason `R_REFERENCES`. A `LoanEnd` then takes the rest.
The entry statement of a closure's parameter that it takes counts its references alone
(part `PART_REFERENCES`), or is gone.

An object that lies in the function's frame has no count at all, nor does a copy
of its address. The same pass takes out each count of one that the ownership
passes stated, and a local that holds only those ends with a `LoanEnd`.

**Control flow and cleanup**

| Tag | Operands | Type rule |
| --- | --- | --- |
| `Block` | a: `[instructions]`, b: tail value or `NONE` | the tail's type, or `void` |
| `Scope` | a: body `Block`, b: `[cleanup suite Blocks]`, in instruction order | the body's type. A cleanup scope ([`flow.cleanup.scopes`](../../spec/lang/06-control-flow.md#r-flow.cleanup.scopes)) |
| `Defer` | a: suite number in the enclosing `Scope` | `void`; registers that suite here |
| `If` | a: condition, b: `[then Block, else Block]` | the join of both |
| `Loop` | a: body `Block`, b: always `NONE` | the join of its `Break` values, or `void` |
| `Break` | a: target label, b: value or `NONE` | `never` |
| `Continue` | a: target label of a `Loop` | `never` |
| `Return` | a: value, or `NONE` for a bare `return` in a `void` body | `never` |
| `Unreachable` | none | `never`; the default of an exhaustive switch |

An exit (`Break`, `Continue`, `Return`, or falling off a scope) runs the
registered suites of every `Scope` it leaves, innermost first. Which
scopes those are is explicit in the nesting, and cancellation at a
suspension point runs the same suites of the same scopes (its side
record). Ordinary cleanup and cancellation therefore share one source.

**Matching**

| Tag | Operands | Type rule |
| --- | --- | --- |
| `Match` | a: scrutinee, b: `[decision Block, arm Blocks]` | the join of the arms |
| `SwitchTag` | a: an enum or `Option` value, b: `[(variant declaration index, Block) cases, default Block or NONE]` | `never`: inside a decision tree, every path ends in `ToArm` or `Unreachable` |
| `SwitchInt` | a: value, b: `[(constant or range, Block) cases, default]` | as `SwitchTag` |
| `CellOf` | a: an enum value in whose niche another enum may lie | `u32`: the cell that says the variant, and that of the enum in the niche. Only a link's own copy of a body has one, for a `SwitchInt` on it, several of whose values may name one block (`pkg.memory.shared_cell`, whose `check` has the rules) |
| `Guard` | a: condition `Block`, b: `[arm, fail Block]` | `never`; the fail block continues with the remaining rows |
| `ToArm` | a: arm number | `never`; the leaf has already bound the arm's locals with `Store`s |

The checker emits each arm's `Block` while it checks the arm, then builds
the decision tree after exhaustiveness and emits it as these switch
instructions. Shared arms appear once. A payload field of a value
switched to a variant is a `Read` of the variant projection,
`[%v as .V .k]`, of the payload field's type; an `Option`'s `.Some`
value is `[%v as .1 .0]`.

**Wire-visible identities.** `NewVariant`, `SwitchTag` and a variant
projection identify a variant by its declaration index within the enum, not by
`DefId`; the enclosing value or result type identifies the enum. The run
IDs used by `ProviderGet`, `ItemRef`, a global place root,
`DefaultCall`, `With`, `ContextNew` and calls live in their `extra`
records. The two data words hold only record offsets, values or
declaration indices, because the wire writer remaps typed words in
`extra` (`pkg.tir.wire`) and never guesses whether a data word
is a run ID.

##### What The Checker Desugars

| Source | TIR |
| --- | --- |
| `a \|> f(_, b)` | `a`'s instructions, then `Call` with `a` in the placeholder's slot |
| `"x $y"` | `Call`s measure each piece, allocate one result, and write its bytes ([`expr.interp.builder.sized`](../../spec/lang/05-expressions.md#r-expr.interp.builder.sized)); a custom `Display.write` runs once and its text is retained for assembly; `b.push("x $y")` is the same build and an ordinary push, which the optimized pipeline may forward into `b`'s room ([`expr.interp.builder.push`](../../spec/lang/05-expressions.md#r-expr.interp.builder.push)) |
| string prefixes, literal suffixes (`10ms`) | `Call` of the resolved prefix or suffix function |
| `x[i]`, `x[i] = v` | `Call` of the resolved index or set method |
| `x += y`, and the other compound assignments | the place's operands evaluated once (their `Ref`s used twice), `Prim` or a trait `Call`, then a `Store` of the place or a set `Call` |
| `a ** b` on integers | a `Prim` integer-power operation: checked multiplication in the base's result type (`expr.power.checked`, `expr.power.int.*`); float `**` calls std's `float_pow_f64` (`expr.power.float.special`, `expr.power.float.within-ulp`) |
| `a ** b` otherwise | the trait `Call` |
| `a..`, `..b` range patterns | bound comparisons in the decision tree (`n >= a`, `n < b`), no range value built (`flow.match.range.from`, `flow.match.range.to`, `flow.match.range.no-bind`) |
| `..` full-range expression | `RangeFull {}`: a `NewStruct` of the fieldless struct (`expr.range.form.full`) |
| `(a, rest...)` tuple pattern | the `Match` decision tree, with the rest subpattern binding the trailing elements as a `List` (`flow.match.spread.rest`, `flow.match.spread.cover`) |
| `p = e` through a call (`count() = 1`) | the callee evaluated to a place, then the store, in `expr.assign.order.call` order, with the evaluate-once machinery of compound assignment (`expr.assign.target`, `expr.assign.order`) |
| `Variant(pos, named=…)` mixed construction | checked by call conventions (positionals first), then `NewVariant` with payloads in order (`data.enum.construct.call`) |
| `(1, 2, 3, 4)` against `(usize, usize, List[i32]...)` | `NewTuple` with fixed elements plus the rest list as its rest operand, checked against the rest type (`types.tuple.rest.*`) |
| `T { ...base, f: e, ... }` | `base` evaluated first, then a read of each copied field when an explicit field expression may run code (`expr.update.copy-time`), then the explicit field expressions in source order, then `CopyStruct(base, [(f, e), ...])` with those reads among the replacements (copy-update; one spread max, first) |
| `[a, xs..., b]`, `{k: v}` | each item evaluated once, in order, then the target type's `FromListLiteral` (`FromMapLiteral`) calls on a local: `literal_with_capacity`, then `literal_push` per item, `literal_extend` per spread of the item type, or a loop of converting pushes over a spread of another (`expr.list.spread.convert`) |
| `(a, xs...)` | `NewTuple` with fixed elements `[a]` and the `xs` operand (a `List[T]`) as rest |
| `f(xs...)` at a vararg | the `xs` value itself as the vararg's collected value |
| `f(a, b, xs...)` after a tuple vararg's arguments | `a`, `b` as ordinary arguments, `xs` as the rest-element list |
| `f(xs...)` before fixed parameters | `xs` evaluated once into a temp, then ordinary arguments: element reads for the fixed inputs, the rest list for a `List[T]` vararg |
| `[for x in xs if c => e]`, map comprehensions | a `Block`: the target's `literal_with_capacity`, a loop, a `literal_push` (`literal_insert`) `Call`; a list comprehension of one `for` and no `if` reserves the source's round count once before the loop |
| `e?` | `SwitchTag` on the `Result` or `Option`; the failing leaf converts the error with the resolved `From` call and `Return`s |
| `while c: body` | `Loop` whose body is `If c then body else Break` |
| `for` over a std numeric range | a counting `Loop` with cursor/end/inclusive locals and ordinary tests and assignments; the cursor advances before the body, and the inclusive endpoint clears its flag instead of overflowing |
| any other `for` | a `Block`: the `into_iter` `Call`, then a `Loop` around the `next` `Call` and a `Match` on its `Option` |
| `let p = e else: ...`, `if let p = e: ...`, `x is p` | `Match` with two arms |
| `while let p = e: body` | `Loop` whose body is a `Match`: `p => body`, `_ => Break` |
| `x := e`, `let p = e` | a new local and a `Store` of it, or a `Match` for a pattern |
| `Order(x)` newtype call | nothing: the newtype is erased, so construction and unwrapping change no value (`types.newtype.construct`, `types.newtype.construct-ref`, `types.newtype.construct-value`) |
| a type parameter in a type (`T?`) | nothing: the name resolves to the in-scope parameter (`names.type-param.local`) and types erase |
| `$.with`, `$.use`, `$.context` | `With`, `ProviderGet`, `ContextNew` |
| `join!(a(x), b(y))` | two cold `Call`s, then `AwaitAll` |
| `race!(...)` | a bang `Call` of `std.task.race!` on a list literal of cold suspensions, then `Await` |
| test registrations | `Call`s in a `TestCase` body |
| `f(a): block` (trailing block call) | the ordinary arguments, then `Call` with one more final argument: a `Closure` built from the block, contextually typed by the callee's final zero-argument function parameter |
| top-level `it("name"):` in a test module | test registration, exactly as in a `tests:` block (a `TestCase` body), not an ordinary statement |

A trailing block is a closure in call position. Check resolves the
callee first: its final parameter must have a zero-argument function
type (`fn.trailing.form`), else the form does not apply. The ordinary
arguments check in order, then the block checks as a zero-argument
closure whose result and behavior come from that parameter
(`fn.trailing.closure`); when the parameter is suspending (`fn!`), the
block is a suspending body and may make bang calls
(`fn.trailing.suspending`). `return` inside the block returns from the
callback (`fn.trailing.return`), as in any closure body. At run time the
closure value is created when the call's arguments evaluate, and the
block runs only when the callee invokes it.

In a test module (including one integration test file), a top-level
`it` / `it_each` / `it_prop` / `it_prop_with` trailing call goes through
the same registration as `tests:` blocks: name and
options from the argument list, the block as a `TestCase` body. Any
other top-level trailing call lowers as an ordinary call.

**Type names in bodies resolve before anything else.** A bare type or
trait name in a body is resolved through scope, prelude and imports
first. An unresolvable name is a rejection, not a value: `list` and `Set`
are `unknown-type` (`names.module.other-module.type`), and `Mailer` or
`Priced` out of scope are `unknown-trait`
(`names.module.other-module.trait`). Only resolvable names reach value
checking: a type parameter in a type erases, and a newtype-name call
unwraps the newtype.

##### The Builder API

`selfhost/src/tir/builder.hd` is the builder. Its methods, in Rust's
notation:

```rust
impl TirBuilder {
    fn konst(&mut self, index: u32) -> Ref;
    fn local(&mut self, ty: Ty, name: Symbol, flags: u16, syn: NodeIdx) -> LocalId;
    fn get(&mut self, l: LocalId, mode: ReadMode, ty: Ty, syn: NodeIdx) -> Ref;
    fn set(&mut self, l: LocalId, v: Ref, syn: NodeIdx);
    fn prim(&mut self, op: u32, args: &[Ref], ty: Ty, syn: NodeIdx) -> Ref;
    fn call(&mut self, callee: &Callee, args: &[Ref], prov: Providers, ty: Ty, syn: NodeIdx) -> Ref;
    fn coerce(&mut self, kind: Coercion, evidence: u32, v: Ref, to: Ty, syn: NodeIdx) -> Ref;
    fn emit(&mut self, tag: Tag, a: u32, b: u32, ty: Ty, syn: NodeIdx) -> Ref;
    fn open_block(&mut self) -> BlockMark;
    fn close_block(&mut self, m: BlockMark, tail: Option<Ref>, ty: Ty, syn: NodeIdx) -> Ref;
    fn open_scope(&mut self) -> ScopeMark;
    fn defer(&mut self, suite: Ref, syn: NodeIdx);
    fn close_scope(&mut self, m: ScopeMark, body: Ref, ty: Ty, syn: NodeIdx) -> Ref;
    fn open_loop(&mut self) -> LoopMark;       // allocates the LabelId that Break and Continue name
    fn close_loop(&mut self, m: LoopMark, body: Ref, ty: Ty, syn: NodeIdx) -> Ref;
    fn reserve(&mut self) -> Slot;             // a position in the open block's list, filled later
    fn fill(&mut self, slot: Slot, tag: Tag, a: u32, b: u32, ty: Ty, syn: NodeIdx) -> Ref;
    fn open_sub(&mut self, params: &[LocalId]) -> SubMark;    // a closure's body
    fn capture(&mut self, sub: SubMark, outer: LocalId);
    fn close_sub(&mut self, m: SubMark, root: Ref, fn_ty: Ty, syn: NodeIdx) -> Ref;  // emits the Closure
    fn checkpoint(&self) -> TirCheckpoint;
    fn rollback(&mut self, c: TirCheckpoint);
}

impl TirBuilder {
    pub fn new(item: DefId, kind: BodyKind) -> Self;
    /// The root block and the capture modes.
    pub fn close(self, root: Ref, capture_modes: &[CaptureMode]) -> Body;
    /// `close`, then the verifier.
    pub fn finish(self, root: Ref, capture_modes: &[CaptureMode], tolerated: &[u8]) -> Result<Body, Vec<VerifyError>>;
}
```

- The builder is the only writer of TIR. An open block's instruction list
  lives on a scratch stack until the block closes.
- The checker holds a concrete `TirBuilder` (`Ck::b`); there is no
  builder trait and no discarding sink.
- **Open literals.** Literal width is decided per connected literal
  class, so a literal may be emitted before its class binds. The checker
  pushes the constant with its class variable as its type
  (`TirBuilder::const_value`). Before `close` the checker's final pass
  resolves every `consts` type, as it resolves instruction types
  (`selfhost/src/check/body.hd`). No placeholder bits and
  no operand rewrite are needed, since the `Ref` names the row whatever
  its type turns out to be.
- **Captures.** A closure's captures are collected while its body is
  checked, since nested closures interleave, and flushed contiguously
  into the capture columns at `close_sub`.
- Types may be inference variables while a body is built. `coerce` is
  called where bidirectional checking finds a coercion, so coercions are
  never re-derived later.
- **Slots.** An arm's tail coercion is decided at the join, after the arm
  closed. The arm reserves a slot for its tail, and closing the `If` or
  `Match` fills each arm's slot. The verifier rejects an unfilled slot.
  [docs/compiler/type-checking.md (type checking)](type-checking.md) says when the checker reserves.
- **Speculation.** `checkpoint` and `rollback` truncate every column,
  `extra` and the scratch stack together.

##### Invariants

The verifier checks each of these:

1. Every **value** operand precedes its user, and is visible where it is
   used: in the same block earlier, or in an enclosing block. Child
   blocks, labels and locals follow their own rules (5 and 10).
2. Every non-root instruction is listed in exactly one block. A child
   block is listed too, in the block around the instruction that runs
   it, and is also named by that instruction's operand (an `If`,
   `Match`, `Loop` or `Scope`, for example); a closure's root is listed
   in its parent's block the same way. The verifier checks only the listing:
   it rejects a listed instruction that does not exist and one listed
   in two blocks.
3. After `finish`, every type is global. `Hole` and `Poison` occur only
   in a module with errors, or in one that uses an item of a module with
   errors. D2 lowers neither.
4. **Every operand's type equals the type its position expects**: call
   arguments equal the substituted parameter types, a value stored into
   a bare local equals the local's type, a `Return` value equals the body's result, a
   `Break` value equals its target's type. Coercions are explicit, so any
   mismatch is a checker bug.
5. `Break` and `Continue` labels name a `Loop` or `Block` that encloses
   them, and each label row is written. `ToArm` is inside its `Match`'s
   decision block. `Defer` is inside its `Scope`.
6. `Await`, `AwaitValue` and `AwaitAll` occur only in a
   suspending body or closure. No `Return`, `Break`, `Continue` or
   failing `?` leaf is inside a cleanup suite. A suspension point is
   only where a `using!` binding's `dispose!` put it; a `defer` action is
   an `FnMut() -> void`, so it cannot suspend.
7. (Reserved.)
8. Every projected call key has checked borrowed provider evidence.
   Identity entries use exact-key lookup; open tails use the invocation
   context, never a trait search in the emitter.
9. An `Intrinsic` only
   where it is declared. A `Vector`'s operation word names an
   operation (`VEC_KEYS`), it has that operation's operand count, and a `Const`'s
   operands, one per lane, are constants.
10. A `Closure`'s captures name locals of its enclosing sub-bodies, and
    after `finish` every capture has a mode.
11. Every switch in a decision tree has a case for each value of its
    type, or a default.
12. A constant `Ref` names a row in this body's constant table whose
    type equals the type its position expects.
13. A `Builtin` choice names a `BuiltinImpl` whose trait is the callee's
    trait.
14. No reserved slot is empty after `finish`.
15. A `DefaultCall`'s operands are the `Ref`s its call passes for the
    earlier parameters, in order, and it precedes the call in the block.
    The default body borrows them: after ownership, the call's argument
    may be a whole read of the operand instead of the operand itself.
    The operands after those are its rooms: each a `Ref mut` of a whole
    local of the caller that is no parameter.
    A local function's default is a closure, and its `CallValue` lends
    the same way: bit `k` of `Body::call_lends` marks argument `k`, which
    the closure's parameter views (`local_flags::VIEW`). The view owns
    nothing; the call that follows consumes the argument. The inliner
    leaves such a call a call, since a copy binds each parameter by a
    `Store` that would take the argument.
16. **Call-loan rows name calls** (`Body::loan_slots`): each row names
    a `Call`, `CallValue` or awaited call, and one of its argument
    positions or its result. A row names its argument by position, as
    MIR's region constraints name an operand, so a pass that substitutes
    an argument's value keeps it true; a pass that turns a call into
    something else (the inliner's `Scope`, `clone_copy`'s read, a fold's
    value, a fact's constant) removes the call's rows, and one that
    changes a call's argument list keeps the positions (`pass_callee`
    appends the callee last). The rows list each value's own reference
    fragments: a result origin may come from behind an argument's
    reference, as `Iterator.next(&mut self)`'s item does, and has no
    argument row then.
18. A `LoanBegin` with `loan_word::RESULT` takes the guard returned by
    its call, even when that result is discarded. It follows the call's
    result regions through copies, joins and moves. A `LoanClose` with
    `LOAN_TRANSFER` passes a live guard to the caller on a return
    edge. The backward holder walk visits the returned value first so
    that another dying holder cannot close the same guard twice. Each
    edge visits the same holder rows as an ordinary close, plus the
    result row once. A returned loan can meet a conflict in the caller,
    so only the whole-program access test may elide it.

    Before simplifying a settled body or inline copy, the driver drops
    result begin/close pairs for known callees without a transfer edge.
    Like LLVM's FunctionAttrs, this infers a property from all exits.
    hd scans each decoded callee once and leaves unknown calls and
    forwarding edges conservative, without traversing recursive calls.
    In a copied scope the last remaining transfer tells whether the
    scope may pass a guard, without rescanning nested scopes. Cost is
    linear in decoded bodies and the rows of the copies simplified.
    The driver records the callee read for incremental invalidation.
19. **Each integer operation states its mode**: what it does where its
    operands have no result (`MODE` in `selfhost/src/tir/tag.hd`). `+`,
    `-`, `*`, `**`, unary `-`, `/`, `%`, `<<` and `>>` of an elaborated
    body on integers have one of these modes; no other `Prim` has one,
    and no body before elaboration.
    - `proven`: there is no such operand. The word's `exact` proof, a
      constant shift count below the width, or a constant divisor that is
      not zero (nor -1 of a signed `/`) says so.
    - `wraps`: it keeps the low bits, or masks the shift count, as in a
      body whose arithmetic wraps (`types.arith.release`). No `/` or `%`.
    - The panics it tests for: `overflow` (`integer-overflow`), `zero`
      (`integer-division-by-zero`) and `shift` (`invalid-shift`). A signed
      `/` may test for the first two.

    `pkg.opt.modes` writes them after SIMD legalization, and
    `pkg.tir.owned.modes` states the rule once, for that pass and for the
    verifier. It reads `usize` at the target's width. The pass also makes a
    builtin operator's `Call`, which generic code keeps, the `Prim` that it
    is. So a backend translates each operation and decides none. A cleared
    range test says the same of an index: `IN_RANGE` on a `StrIndex`, or
    the cleared footer of a call of `bytes_at` or `bytes_slice`, and nowhere
    else.
20. Every place operand is well formed: it decodes, a local root names a
    local of the body, a value root precedes the user and is visible there, a frame root occurs only in tier 2, and a
    pointer root is the whole place of a `Read` or a `Store`.
21. A `Store` or a mutable `Ref` reaches a writable place: a local,
    global or pointer root, or a dereference among its projections.
    A value root is never written in place.
22. **The checker's TIR has no ownership**: every `Read` has a known
    mode, the checker's mark, no `Ref` takes a count, and there
    is no `Drop`, `FlagSet` or `FlagClear`, no `exit_drops` or `cancel`
    row.
23. **After the ownership passes, ownership balances**: every owned
    value has exactly one consumer or one `Drop` on each path; no `Read`
    of a place follows its `move` on any path without a `Store` in
    between; no `borrow` value is live across a write to an overlapping
    place (a `Store` that fills a binding local anew is one only for what is
    used by that local's name: a `borrow` that loaded its value lives on
    across it), or across a suspension point unless it views an owned value,
    which no other code reaches while the body waits and the frame keeps
    to its consumer (a guard's view of its scrutinee), a reference
    parameter's referent, or a field of a parameter the body never
    stores. Every `Read` has a decided mode, the exit
    set names locals of the body, sorted, and each `FlagSet` and
    `FlagClear` names one in-place move path for its `bool` flag local.
24. **An instance body holds no generic form**: a body marked an
    instance (`Body::instance`), before or after elaboration, names no type parameter, no unnormalized
    projection and no unopened opaque result in its instruction, local and constant columns or in a
    record's type words, has no generic local function's sub-body, and
    has no trait call chosen through a bound (`Bound`) at a receiver that
    is not a trait value (instance TIR's verifier):
    `pkg.mono.instance.instantiate` chooses each one at a concrete receiver as an
    `Impl` or `Builtin` call. The driver marks each body it owns for an
    instance before the ownership passes, and `pkg.tir.owned.verify` checks the
    passes' output.
    A generic local function is lifted as Swift lifts it
    (`selfhost/src/tir/lift.hd`): its code is collection's closure instance at the
    item's arguments followed by its own; an instance body makes a bound
    one a plain sub-body and empties an open one, so it holds none.
26. **The checker's read marks hold** (`pkg.tir.marks`): the checker
    marks each read `copy` when its type copies, `move` when its value
    moves where it is used, and `borrow` when every use only lends it.
    A `copy` read's type copies; no use of a place follows its `move` on
    any path without a `Store` in between; and no use of a `borrow`
    read's value follows a `move` of or a `Store` into its place. The
    checker checks it with invariant 22 where it verifies its TIR; the
    ownership passes refuse a read still marked `use`. They keep every
    mark except one: insertion reads a `move` of a non-`Copy` value whose
    only uses are lent arguments as `copy`, since the passes choose
    whether a parameter is lent. The copy verifier (`pkg.own.uncopied`)
    checks the copies that result.
27. **A `Drop` that ends its value names its last part**
    (`owned::counted`): a `Drop` with the reason `R_LAST_PART` stands in
    an elaborated body and names the one counted part that the `move`
    reads and `Drop`s of parts before it in its block leave of a value. A
    backend relies on it to test no variant on the way.
28. **A concatenation takes its place's count in the way it may**
    (`owned::counted`): a `Release` whose part is `place` names a string
    concatenation, once and right after it, in an elaborated body; its index
    is the way that `pkg.own.appends` finds for that concatenation, its read
    and its store; and the store releases what its place holds exactly when
    the way is not `left`. A backend appends to the string where it lies.
29. **A count of allocations' starts is one** (`owned::counted`): a `Drop`,
    `Retain` or `Release` whose reason has the bit `STARTS` stands in an
    elaborated body, and `pkg.own.starts` proves again that every source of
    what it counts is a new allocation or the empty string. A backend finds
    the count at the address, with no search for the block's start.
30. **A result refers to nothing that its body ends** (`owned::results`):
    no local reference that a body gives names the storage of a local of
    its own, nor the object that a local counts which the body drops,
    unless that object was read from behind a reference parameter. The
    verifier walks back from each result over the values and the stores
    that may hold it, once each. What a call gives is the callee's to
    answer for, so an error behind a call is found in the callee or not
    at all, as is a reference that a call puts into a list.

`verify_checked` (`selfhost/src/tir/verify.hd`) checks invariants 1 to 6,
8 to 16 and 20 to 22, several in part, and `pkg.tir.owned.verify` the
same with 23 in place of 22, for a body after the ownership passes.
On an instance body `pkg.tir.owned.verify` checks 24 too, wherever it runs:
one pass over the columns and the calls, O(1) per type by its flags.
On an elaborated one it checks 19 and 25 too, in O(1) an instruction.
The check stage runs it on each body it gives (`pkg.check.give`) in debug
compilers, allocation/count audit builds, or explicit verification
(`HD_VERIFY=1` in the CLI and CI, `Packages::verify_tir` for embedders), and
the `opt` stage on each body that the inliner gives (`pkg.program.job`) in a
build that verifies the ownership passes. Ordinary compilers without debug
assertions skip these passes. The verifier combines the structural rules with
context-free record checks (intrinsic IDs, tag maps and switch defaults). Call
provider contexts are constructed from their rows, and trait evidence comes
from the solver, so neither is checked again.
- **Partial checks.**
  - 1 and 20: only def-before-use.
  - 2: only block lists.
  - 3: that no type is body-local, and no `Hole` or `Poison` in a module
    without errors. The second half runs in the driver's
    `ModuleFinish` (`selfhost/src/tir/verify.hd`), not in `finish`: an import's error
    is reported at the unit, outside the body that reads its poisoned
    name. It fires when neither the module nor the run so far reported
    an error.
  - 4: only a `Store` value into a bare local against its local, and a
    `Break` value
    against its target.
  - 5: only that labels exist and are written.
  - 6: only the cleanup-suite half (`Suites`).
  - 12: only that the row exists.
  - 15: only the operands, for a `DefaultCall` passed to a `Call` or
    `Await`.
  - 23 (`selfhost/src/tir/owned`): a `Read` after a
    `move` read or a `Drop` of an overlapping place, joined over every
    path and to a fixed point around loops, with a `Store` that covers
    the place refilling it; a `borrow` value live (a backward liveness
    walk over the structured control flow, two bits per borrow, loops to a
    fixed point) at a write of an overlapping place or a suspension
    point, where a use of a value is a use of each borrow it lives on (a
    `borrow` read rooted at a borrow, a read of a binding local), a
    control instruction reads its operands before its blocks run, a
    borrow's own `Drop` is no use, and a write through the borrow's own
    value (into its list's buffer, behind its reference) keeps it; a
    borrow of a counted object's field that a local with several stores
    walks through, live at a call that may write anything but locals
    whose address it is given; a
    binding local (a `Store` of a borrow) stored with an owned value,
    dropped, moved out of, addressed or in the exit set, and a counted
    parameter outside the exit set (one the body does not own) stored
    into, dropped or moved out of. Its immutable frame address may lend
    to one read-only direct call whose result holds no local reference;
    other addresses remain rejected. The caller keeps its count while
    the callee borrows the descriptor in its private frame slot. Places overlap as
    docs/compiler/tir-v2.md's "Places" says, with no types: two roots
    overlap only when one goes behind a reference or into a buffer and
    the other is where a reference can reach; a `Drop` of a whole local
    empties only the local itself (a reference reaches its cell, which
    the reference keeps); a value's new round refills its places; a
    cleanup scope's suites run from the states at the body's exits. The
    one-consumer clause is a forward walk with three bit sets (owned
    values that may hold a count, values that may have met their
    consumer or `Drop`, owned locals that may hold a value), joined by
    union: a use or a `Drop` after a value's consumer or drop on some
    path, a value still owned where its sub-body ends or where a loop
    that computes it goes round, a local that may hold a value at the
    exit outside the exit set, and at a suspension point an owned value
    its cancel block does not release or such a local are errors. A `move` read of
    a whole value consumes it; a `move` read or a `Drop` of a part of a
    value or a local takes that part, which a fourth bit set records
    (one bit per distinct part place): more parts, or a `Drop` of what
    is left, may follow, and nothing else, and once the parts taken on
    the path cover every counted leaf (`OwnCx::parts`) the value or the
    local is empty. A `Ref` that takes its local's count
    empties the local, as a `move` read of it does. Which uses consume is
    `own::operands` and `own::consumes`, with `OwnCx`'s parameter modes
    and counted types; `pkg.tir.owned.verify` takes the same `OwnCx` as the
    passes. No `Ref` takes its local's count in a sub-body with a
    suspension point.
- **8.** The verifier rejects pending provider packets, malformed pair
  ranges and providers of the wrong reference kind. Explicit pairs may
  cover only projected keys: remaining keys retain exact lookup.
- **9.** An `Intrinsic` must name a known operation (`INTRINSIC_OPS`). Std's provider
  bodies are generated in Wasm (`selfhost/src/emit`), outside TIR.
- **11.** A `SwitchTag` with no default must have a case for every
  variant of its scrutinee's enum or optional. A `SwitchInt` must have a
  default. Its cases are `(constant Ref, Block)` pairs, each constant of the
  type of its value, and a range is not encoded; the structure generator
  emits this switch, and `opt/equal_chains.hd` makes one of a dense chain of
  `==` tests. Either switch names each case once.
- **13.** A `Builtin` choice's value is the `BuiltinImpl` plus one, 0 when the solver answered with none, or `u32::MAX` or
  `u32::MAX - 1` while the checker still holds it. A named impl must
  answer the callee's trait.
- **Cost.** It runs on every `finish` of a builder that verifies: the
  checker turns it on in debug compilers, count-audit builds and under
  `HD_VERIFY=1`, and a direct builder client verifies by default. The
  context checks read one item per call or switch.

##### Lifetime And The `tir` Entry

- A body's TIR lives in its builder until the body finishes, then moves
  into the module result. `ModuleFinish` serializes every body of the
  module into the TIR section of the module's `check` entry. A later
  build reads the entry instead of rechecking.
- **One entry, under `check_key(m)`.** The TIR is a function of the same
  inputs as the diagnostics, so it is a section of the `check` entry,
  not a file of its own. It is written only when the module has no
  error: a module with errors cannot be built, so its TIR would never be
  read.
- Each body is stored under its item's path hash, so `Collect` decodes
  only the bodies it reaches. The module's **TIR content hash** combines
  each body's item path hash and TIR hash with the init summary's hash;
  `prog_key` reads it.
- The `check` entry's types stay generic (`Param`). The driver makes an
  instance body (`Body::instance`, invariant 24) from an item's checked
  body for each generic instance, before the ownership passes.
- **The ownership passes** (`selfhost/src/own/`, docs/compiler/tir-v2.md "The
  ownership passes") run on every body the program reaches, once per
  instance, after the folds and the inliner; their output never reaches
  the `check` entry (a dev build stores some owned bodies in `owned`
  entries, docs/compiler/tir-v2.md "Where and when the passes run"). They read
  places the checker roots at their local (above). The main stages
  (`pkg.own.run`):
  insertion (`own/insert.hd`): copies, drops and the exit set; a list
  or a map is a std struct that no statement counts or checks for
  sharing; then
  borrow (`own/derive.hd`): a `copy` read whose value only lends,
  over a span no write of what it reads, call that may reach it or
  suspension point crosses, becomes a `borrow` and loses its `Drop`s
  (one an instance may make fresh keeps them); a local stored once with
  such a read holds a borrow and owns nothing, and so does a lent
  parameter the body never stores (both leave the exit set); then move
  (`own/moves.hd`): a backward liveness walk turns each
  `copy` that no path reads after into a `move` (a `Ref` of a whole
  celled local into a taking one), deletes the `Drop` that follows it
  in its block, and splits a base's drop into its other parts' when a
  part moves; a use of a borrow keeps what it lives on live, and a counted part
  of a local or a temporary has its own liveness bit, so its read moves
  where no path touches that part again and a `Drop` of just that part
  goes; then known-null (`own/known.hd`): a forward walk of which owned locals and
  values may hold a count deletes the `Drop`s no path reaches with one,
  removes the exit rows of locals empty at every way out (a `Return`,
  the root's end, a suspension point; never a parameter's or a
  capture's), and fills each suspension point's cancel block. Insertion
  rebuilds the body once, and the other passes record their edits for
  one more rebuild at the end, renumbering it (`selfhost/src/tir/splice.hd`). They
  read the body and `OwnCx` (counted types, parameter modes, how a body
  receives its own parameters, `may_write`, the in-place parts of a
  type, which types hold a collection in place, and receivers)
  only.
  `pkg.tir.slots` names each value operand of an instruction with its
  use (lent, consumed, a call argument, a block tail, a drop); the
  verifier reads the same.

**The wire form** (`selfhost/src/tir/wire.hd`). A stage writes a body and a
stage reads it. The driver, which passes it from one to the other and to the
store, keeps its bytes in `hd_driver::host::blobs::BlobArena` and never decodes a column (`selfhost/src/program/back_host.hd`).

| Part | Content |
| --- | --- |
| header | a stored body's only: how many bytes after it the hash covers, and where the block starts |
| tables | string, path and type tables: a stored body's own, or those that the bodies of one message share |
| lists | the definitions, names, types and type lists that the body names, each once, as rows of the tables |
| edits | what whoever reads the body changes in it first |
| block | the form, the kind, the `Phase` and the instance mark; the item; where the locations start; the outline; the columns, a finished body's pass columns last; `syn` and `local_syn` |

- **A list of ids for each body.** The block names each `DefId`, `Symbol`,
  type and type list by its place in the body's own lists, so its bytes hold
  no run ID. Passing a body on writes the lists against the tables of
  the message, or of the entry, and copies the block. This is how a linker
  moves an object's code: it reads the symbol table and copies the section.
- **Two forms.** A stage stores a body packed, each word in one, two, three or five
  bytes, and tells it plain: whole words, and the position of each ID word of
  `extra`, so the reader finds them without a walk of the records. A reader
  takes either form from either place. Three in five bytes of a plain block
  are zeros, so the driver keeps one in the store without them
  (`selfhost/src/tir/wire.hd`, Cap'n Proto's packing).
- **The outline** is what the driver asks of a body: how many instructions it
  has, the types of its values and its locals (the first of its list of
  types), its result, its parameters, whether it holds a `Hole` or `Poison`,
  its fallback rows with the locals' names, what it does with the parameters
  that it may take by address, the constants of an `Init` body, and what each
  closure literal captures.
  `pkg.tir.body_ids.outline` writes it, and `selfhost/src/program/back_host.hd` slices it.
- **Edits** (`pkg.tir.edits`). A body differs from its stored one in three
  cases, which the driver writes before the block and the reader applies:
  a fetched package's calls say that they are not the root package's
  (`fn.caller.root-package`), the room functions of a checked build use its
  ledger, and a step of a module cycle runs a part of an `Init` body
  (`module.init.cycle.step`). The body's key holds each.
- **Remap, not copy.** Pool indices, `DefId`s and `Symbol`s are run IDs
  and cannot be written. The writer knows the ID words of each tag's
  records (`Refs`), and a body with a tag whose words it does not
  know is refused, never written with run IDs. `map_ids` rewrites a
  body's IDs in place.
- **Reached records only.** `extra` is written with only the records
  the body reaches, in first-reach order, every pointer renumbered
  (`compact`). A rebuild leaves records nothing reaches, such as an
  inlined call's callee record, whose IDs no remapping sees; dropping
  them makes the bytes a function of the body's content, the same for
  every run and thread count. One enumeration (`Refs`) lists how
  a word reaches a record: a data word by its `Op`, the `ProviderGet`
  and `ItemRef` meta records, a closure's `sub_params` record (the
  root's only when it has parameters); the ID
  remapper and the compaction both read it.
- **The TIR hash** (`tir_hash`) is the hash of all of a stored body but its
  header and its locations. Because
  the tables are per body, it is a function of that body alone, the same on
  every run and thread count. A module pays for this stability by
  repeating strings, paths and types shared by several bodies once per
  body.
- **Positions are not hashed.** The locations come last,
  so moving a body, or changing a header so later
  syntax-node indices shift, keeps the hash and reuses its emitted code.

### 4.14 Diagnostics

**One per root cause.**

1. Poison silences follow-ups.
2. An unknown name reports once per body, a broken header once per item, a
   failed import once per use, and arms naming unknown variants once per
   match and subject type.
3. A header error in module `m` is reported in `m`, never again in its
   dependents, which see poison.

**A real primary span.** Every diagnostic carries a primary span into
source text; a sentinel file or zero-width synthetic placeholder is not a
publishable diagnostic; `module-cycle` is reported at the `use` line of
the edge it names.

**Order.** Diagnostics are sorted by file, start offset and code
(`selfhost/src/diag/settled.hd`). Ties stay as reported: each unit's and
module's rows are placed in one fixed order, so no tie falls back to who
finished first. Exact duplicates are dropped.

**Fix-its.**

- A fix-it is a list of exact edits on byte ranges, marked `Exact` or
  `Suggestion` by the code that makes it.
- **`hd check --fix`** applies the first exact checker fix-it of each diagnostic, checks
  the package again, and keeps a round only if no diagnostic occurs more
  often after it; otherwise it tries the fix-its one at a time. At most
  3 rounds. A full check after the edit is a stronger test than
  re-parsing each fix-it at emission. `hd lint --fix` additionally applies
  only lint fixes proven behavior-preserving.
- Kinds include did-you-mean names, missing `use` lines, `let mut`,
  inserting `dyn`, and the fix-its the spec names.

**Rendering.**

- **Compact text** (default): one line `file:line:col: code: message`, and
  at most one `hint:` line naming the fix. The target is at most 60
  tokens per diagnostic (the `mistakes` metric).
- **JSON lines** with the fields of
  [Machine Output](../../spec/cli/command-line.md#machine-output).
- **Capping.** `--max-errors N` stops printing after N errors and still
  prints the summary with full counts.
- **`modules_checked`** in the JSON summary is the number of module
  `check` entries computed in this run, not read from the cache. It is an
  operational field: it differs between a cold and a warm run by design.

### 4.15 Limits

Each limit counts language-level units, so a program passes or fails the
same way on every run, thread count and cache state.

| Limit | Counts | Default | Diagnostic |
| --- | --- | --- | --- |
| nesting depth | brackets, blocks, closures and interpolations open at once | 160 (`selfhost/src/syntax/parser.hd`) | `nesting-too-deep` |
| chain length | binary operators and postfix operations on one path, brackets included; `.m(...)` is one; the `?` marks after one type | 10,000; 500 in the browser build (`MAX_CHAIN_LINKS`, same file) | `nesting-too-deep` |
| trait resolution depth | nested subgoals | 64 | `trait-resolution-depth` |
| projection depth | associated-type bindings one normalization follows, one after another, in the checker and in codegen | 64 (`PROJECTION_DEPTH` of `selfhost/src/types/projection.hd`) | `trait-resolution-depth` |
| body fuel | candidates, subgoals, unification steps, matrix cells, trials, joins, obligation retries; memo hits at their stored cost ([docs/compiler/type-checking.md (type checking) §11.1](type-checking.md#111-what-counts)) | 2^24 steps per body (`BODY_FUEL` of `selfhost/src/types/fuel.hd`) | see below |
| embedding depth | nested `data` embedding | the spec's | `embedding-too-deep` |
| type depth | type constructors on the longest path from a type down to a leaf, for a body value's type and a written one; every type walk stops there | 1,000 (`TYPE_DEPTH` of `selfhost/src/types/pool.hd`) | `type-too-large` |
| instantiation depth | nesting depth of an instance's type arguments; length of the request chain from a root; also row keys grown by polymorphic recursion | 32; 256 | `instantiation-too-deep`: a build error, and for rows a check error |
| file size | bytes in one source file; the lexer reads none of a larger one, so every offset fits its `u32` | 16 MiB (`FILE_SIZE` of `selfhost/src/syntax/lexer.hd`) | `file-too-large` |
| match work | one match's coverage and reachability checks: each state of the usefulness work stack costs one plus its rows, as rustc's pattern complexity counts; also charged to body fuel | 2^22 (`MATCH_WORK` of `selfhost/src/check/useful.hd`) | `match-too-complex`, on the match |

A body that runs out of fuel is `item-too-complex` naming the item, with
its TIR rolled back to one `Poison`
([docs/compiler/type-checking.md (type checking) §11.2](type-checking.md#112-running-out)).

Usefulness is exponential in the worst case: a match over a tuple of
`bool`s can encode a SAT formula. A match past its work is one
`match-too-complex`, and its decision tree, as large as that work, is a
poison value. A body with less fuel left than the limit stops at its
fuel instead, as `item-too-complex`. `type-too-large` counts depth, not nodes: depth is what a
recursive type walk spends, and a type's depth is kept in its meta word,
so the check costs one read per body value and per written type. A body
reports its first such value; the header check reports a written type
once per item, as a chain of aliases (`type A1 = List[A0]`, ...) grows
one.
