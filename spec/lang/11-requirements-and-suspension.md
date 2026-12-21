# Requirements and Suspension

Status: language specification draft.

This chapter defines static dependency requirements, provider injection, and
one-shot suspension. The mechanisms are related but deliberately separate.
The grammar and semantics in this chapter are part of hd-lang; additional
runtime and library policies are tracked as future work.

## Decomposed Model

hd-lang decomposes concerns often grouped under algebraic effects into three
mechanisms:

| Mechanism | What it does |
| --- | --- |
| One-shot suspension | `fn!`, `Suspend[T]`, bang calls, polling, and cancellation describe a resumable computation. |
| Requirement checking | `$` rows let the compiler prove that every dependency used by a function is available. |
| Dependency injection | Contexts bind requirement keys to ordinary values that implement those requirement traits. |

1. r[req.model.one-shot] Suspension is not a general or multi-shot continuation system.
2. r[req.model.not-capability] A requirement is not necessarily a host capability.
3. r[req.model.errors] Normal errors are values represented by `Result[T, E]`.
4. r[req.model.lookup-no-suspend] Dependency lookup does not suspend.
5. r[req.model.suspend-no-errors] Suspension does not raise ordinary errors.
6. r[req.model.no-provider-choice] Declaring a requirement does not by itself choose a provider.
7. r[req.model.runtimes] Production, test, sandbox, and replay runtimes may bind different providers or drivers at explicit requirement and suspension boundaries.
8. r[req.model.never-reinterpreted] Code outside those boundaries is never reinterpreted: every runtime runs it the same way.

```hd complete
trait Store:
    fn get(&self) -> string

fn read() -> string $ Store:
    $.use(Store).get()
```

## Requirement Rows

This section defines requirement rows, the `$` clause that writes them, and
how the compiler checks them.

1. r[req.row.definition] A **requirement row** is the normalized unordered set of requirement keys on a callable signature.
2. r[req.row.parameter] A **row parameter** is a generic parameter whose values are requirement rows.

These are the only terms used below for the concrete and generic forms.

```hd complete
trait Logger:
    fn log(&self, text: string) -> void

fn work() -> void $ Logger:
    $.use(Logger).log("done")
```

### Row Syntax

A function signature may end with `$` and a list of requirement keys:

```text fragment lang/requirements/requirements-and-suspension.hd
fn load_user!(id: UserId) -> Result[User?, DbError] $ Database + Cache:
    ...
```

[Requirement Clauses](02-grammar.md#requirement-clauses) gives the
grammar of `requirement_clause`, `requirement_row`, and `requirement_key`.

1. r[req.row.syntax.signature] A function signature may end with `$` and an unordered list of requirement traits.
2. r[req.row.syntax.plus-list] Each key names a separate injected value, and several keys are joined with `+`, as in `$ Database + Cache`.
3. r[req.row.syntax.single-bare] A single key may be bare, as in `$ Console`.
4. r[req.row.syntax.same-form] A header and a type write a row the same way, as in `fn(UserId) -> User $ Database + Cache`.
5. r[req.row.syntax.empty] The clause `$()` writes the empty row explicitly.
6. r[req.row.syntax.no-mut] A key has no `mut` prefix; a trait's methods decide the provider's access, as [Mutable Providers](#mutable-providers) describes.

See also: [Mutable Providers](#mutable-providers),
[Types](02-grammar.md#types).

### Callable Forms

Function declarations, closure expressions, and function types use the same
requirement clause:

[Functions](02-grammar.md#functions), [Types](02-grammar.md#types), and
[Closures](02-grammar.md#closures) give the productions `function_decl`,
`function_type`, and `closure_expression`.

1. r[req.row.callable.same-clause] Function declarations, closure expressions, and function types use the same requirement clause.
2. r[req.row.callable.methods] The same callable name and optional requirement clause apply to trait methods and functions inside `impl` blocks.
3. r[req.row.callable.impl-agrees] A trait requirement and its implementation must agree on suspension and normalized requirement row behavior.

```hd complete
trait Store:
    fn get(&self) -> string

fn read() -> string $ Store:
    $.use(Store).get()

fn run(read: fn() -> string $ Store) -> string $ Store:
    read()
```

### Omitted Requirement Clauses

1. r[req.row.omitted.empty-pub] A public function, a public inherent method, a trait method, or a method of a trait implementation without a requirement clause has the empty row.
2. r[req.row.omitted.empty.body] The body of such a callable may use only requirements satisfied by a `$.with` block in that body.
3. r[req.row.omitted.inferred-private] A non-public function, a non-public inherent method, or a local `fn` declaration without a requirement clause has an inferred row. It is computed by the same rule as a closure's below.
4. r[req.row.omitted.cycle] Inferred rows of functions that call each other in a cycle are the least rows that satisfy every member of the cycle.
5. r[req.row.omitted.closure-row] When a closure omits its requirement clause, the compiler infers a row for it. The row is the least one containing every requirement its body uses outside the `$.with` blocks of that body.
6. r[req.row.omitted.outer-scope] A `$.with` block around a closure or local `fn` declaration never satisfies that callable's requirements, so each key its body uses goes into its row.
7. r[req.row.omitted.parameter-calls] Calls through function parameters contribute their normalized rows.
8. r[req.row.omitted.expected-parameter] If an expected function type contains a row parameter, the inferred concrete row is unified with that parameter.
9. r[req.row.omitted.not-empty] Omission never means an empty row merely because the expected row is generic.
10. r[req.row.omitted.written] A written `$` clause is explicit and must entail the same body requirements.

```text mixed lang/requirements/requirement-rows/method-without-requirement-clause.hd
trait Logger:
    fn write(&self, message: string) -> void

fn log(message: string) -> void $ Logger:
    logger := $.use(Logger)
    logger.write(message)

trait Job:
    fn run(self) -> void

struct Nightly: pass

impl Job for Nightly:
    fn run(self) -> void:
        log("nightly")  # error: missing-requirement
```

> **Why.** A public row is the reader's summary of what a function reaches,
> so every package writes it. A [row alias](#row-aliases) shortens a long
> public row instead of inference.

### Row Sets

1. r[req.row.set.order] Rows are sets: order does not affect type identity.
2. r[req.row.set.once] A key occurs at most once after normalization.
3. r[req.row.set.union] The row denoted by a list is the union of its keys.
4. r[req.row.set.parameter] A row parameter listed beside other keys contributes every key of its row.
5. r[req.row.set.duplicate] `$ Logger + Clock + Logger` is the row `$ Clock + Logger`.
6. r[req.row.set.call] A function may call another required function only when its own row includes those requirements or a lexical provider scope satisfies them. Error: `missing-requirement`.

```text mixed lang/requirements/requirement-rows/missing-requirement.hd
trait Database

fn query() -> void $ Database:
    pass

pub fn invalid() -> void:
    query()  # error: missing-requirement
```

### Entailment

1. r[req.row.entail.sets] Requirement checking uses set entailment after alias expansion.
2. r[req.row.entail.available] For a body, `available` is the union of the declared row and the lexical keys.
3. r[req.row.entail.member] Every required key must be a member of `available`.
4. r[req.row.entail.membership] Rows contain only unions, so entailment reduces to membership.
5. r[req.row.entail.concrete] A concrete key `K` is entailed by a row exactly when the row lists `K` or lists a key that supplies `K` through its supertraits.
6. r[req.row.entail.super] A listed key supplies the key of each direct or transitive supertrait of its trait. Under `trait Named < Base`, the row `$ Named` entails `$ Base`.
7. r[req.row.entail.super.arguments] A supertrait key has the arguments that the listed key's supertrait lists bind. Under `trait Cache < Store[i32]`, `$ Cache` entails `$ Store[i32]` but not `$ Store[string]`.
8. r[req.row.entail.concrete.parameter] An unknown row parameter listed in the row never entails `K`.
9. r[req.row.entail.parameter] An unknown row parameter `R` is entailed by a row exactly when that row lists `R` itself.
10. r[req.row.entail.parameter.concrete] No set of concrete keys entails `R`.
11. r[req.row.entail.generic] A generic key such as `Repo[T]` is entailed only by a key that is identical to it after alias expansion, or that supplies it through its supertraits.

```text mixed lang/requirements/requirement-rows/call-missing-requirement.hd
trait Clock

fn read() -> i32 $ Clock: 1

pub fn value() -> i32: read()   # error: missing-requirement

fn tick() -> i32 $ Clock: read()   # ok: the row entails Clock
```

### Least Row Solutions

1. r[req.row.least.solution] Inference for a parameter pattern that lists a row parameter beside concrete keys chooses the least row solution.
2. r[req.row.least.examples] Matching `$ R + K` against the row `$ K` infers the empty row for `R`, and matching it against `$ K + Clock` infers `$ Clock`.
3. r[req.row.least.absent-key] When the matched row lacks `K`, the pattern still matches, and `R` is the whole matched row.
4. r[req.row.least.removal] This least-solution rule is also how a callee removes a key from a callback row.
5. r[req.row.least.one-unknown] A row pattern may list at most one row parameter that is still unknown when the pattern is solved.
6. r[req.row.least.fixed] A parameter's row pattern fixes a row parameter when that parameter is the only one in the pattern not already fixed. Patterns are solved one at a time in that order.
7. r[req.row.least.ambiguous] A declaration is an error when a row pattern in a parameter type lists two or more row parameters that no other parameter's pattern fixes. Error: `ambiguous-row-pattern`.
8. r[req.row.least.ambiguous.reported] The error is reported on the parameter whose type holds that pattern.

```text mixed lang/requirements/requirement-rows/least-row-solutions/ambiguous-row-pattern.hd|lang/requirements/requirement-rows/least-row-solutions/row-pattern-fixed-by-parameter.hd
trait Db

trait Clock

fn both[$R1, $R2](first: fn() -> void $ R1, second: fn() -> void $ R1 + R2) -> void $ R1 + R2:
    first()
    second()

fn split[$R1, $R2](f: fn() -> void $ R1 + R2) -> void $ R1:  # error: ambiguous-row-pattern
    pass
```

In `both`, `first` fixes `R1`, so `R2` is the one unknown in the pattern of
`second`. For a callback row `$ Db + Clock`, `split` could take `R1` as
`$ Db` or as `$()`, and the two choices give `split` different rows.

> **Why.** A callback that needs fewer keys than its pattern allows is
> always safe to call where the pattern's keys are provided. A pattern with
> one unknown has one least solution. Koka and Links state the same limit in
> their syntax, where a row ends in at most one variable.

See also: [Requirement Polymorphism](#requirement-polymorphism).

### Row Subsumption

A function value fits a function type whose row is wider than its own:

```text complete lang/requirements/requirement-rows/row-subsumption/row-subsumption-list.hd
trait Db

trait Clock

fn health() -> string $ Clock:
    "ok"

fn orders() -> string $ Db + Clock:
    "orders"

fn routes() -> List[fn() -> string $ Db + Clock]:
    [health, orders]
```

1. r[req.row.subsume] A function value fits an expected function type when the expected row entails every key of the value's row and the two types otherwise match.
2. r[req.row.subsume.sites] Row subsumption applies wherever a function value is checked against an expected function type. That includes an argument, an assignment, a declared binding, a return value, a field, and a list element.
3. r[req.row.subsume.missing] A function value whose row lists a key the expected row does not entail does not fit. Error: `type-mismatch`.
4. r[req.row.subsume.adapt] The compiler may adapt such a value, so that a call through the wider type passes the value only the providers of its own row.
5. r[req.row.subsume.closure] A closure whose inferred row is narrower than an expected row therefore fits that row without taking it.

```text mixed lang/requirements/requirement-rows/row-subsumption/row-subsumption-missing-key.hd
trait Db

trait Metrics

fn record() -> void $ Db + Metrics:
    pass

fn store(callback: fn() -> void $ Db) -> void $ Db:
    callback()

fn run() -> void $ Db + Metrics:
    store(record)  # error: type-mismatch
```

> **Why.** Calling a function where more providers are available than it
> needs is always safe. A table of handlers can then share one wide row,
> while each handler keeps its own least row.

> **Note.** Row subsumption converts a function value, not a container of
> function values. Variance still keeps a function type's row invariant
> ([Variance](04-type-system.md#variance)), so a
> `List[fn() -> void $ Db]` value does not convert to
> `List[fn() -> void $ Db + Clock]`. A wider list is built by an explicit
> copy, such as a spread into a list with the wider element type:
> `let wide: List[fn() -> void $ Db + Clock] = [narrow...]`.

See also: [Assignability And Coercion](04-type-system.md#assignability-and-coercion),
[Least Row Solutions](#least-row-solutions).

#### Row Union In Literals

A list or map literal with no expected type gives its function values the
union of their rows, and so does every other
[least-common-type site](04-type-system.md#least-common-type):

```text complete lang/requirements/requirement-rows/row-subsumption/row-union-list.hd|lang/requirements/requirement-rows/row-subsumption/row-union-if.hd
trait Db

trait Clock

fn health() -> string $ Clock:
    "ok"

fn orders() -> string $ Db:
    "orders"

fn serve() -> string $ Db + Clock:
    handlers := [health, orders]
    let text = ""
    for handler in handlers:
        text = text + handler()
    text

fn serve_one(admin: bool) -> string $ Db + Clock:
    handler := if admin: orders else: health
    handler()
```

1. r[req.row.union.literal] When a list literal has no expected type and its elements are function values, its element row is the union of the elements' rows.
2. r[req.row.union.literal.map] The same holds for the values of a map literal with no expected type.
3. r[req.row.union.literal.type] The element type is the [least common type](04-type-system.md#least-common-type) of the elements' types after each function type's row is widened to that union.
4. r[req.row.union.literal.fit] Each element then fits the element type by [row subsumption](#row-subsumption), so a call through the collection passes each function only its own row's providers.
5. r[req.row.union.literal.spread] A spread contributes the row of its list's element type, as it contributes that type ([`expr.list.spread.inferred`](05-expressions.md#r-expr.list.spread.inferred)).
6. r[req.row.union.literal.other-parts] When the widened types still have no common type, as for `fn() -> string $ Db` and `fn() -> i32 $ Clock`, the literal is an error. Error: `no-common-type`.
7. r[req.row.union.literal.direct] Only function elements take the union. An element that holds function values, such as a list, keeps its own type, so `[[health], [orders]]` has no common type. Error: `no-common-type`.
8. r[req.row.union.literal.expected] With an expected type, each element is checked against the expected element type ([`expr.collection.expected`](05-expressions.md#r-expr.collection.expected)), and a key outside the expected row is `type-mismatch` ([`req.row.subsume.missing`](#r-req.row.subsume.missing)).
9. r[req.row.union.literal.invariant] The inferred collection keeps the union row, and it converts to no list or map with a wider row, as the Note above states.
10. r[req.row.union.literal.diagnostics] A diagnostic prints an inferred union row with each key once, in a stable order.
11. r[req.row.union.literal.diagnostics.expanded] A `missing-requirement` or `type-mismatch` diagnostic on that row also lists its expanded keys and names the missing key, as [`req.row.alias.diagnostics.expanded`](#r-req.row.alias.diagnostics.expanded) states.
12. r[req.row.union.sites] The other least-common-type sites take the union the same way. They are the branches of a value-producing `if` and the arms of a value-producing `match`. They also include the final value and `return` operands of a closure or non-public function whose result type is inferred.
13. r[req.row.union.sites.type] At each such site, the inferred type is the least common type of the values' types. Before that, each function type's row is widened to the union of their rows. Each value then fits that type by row subsumption.
14. r[req.row.union.sites.direct] At every site, only function values take the union. A value that holds function values keeps its own type, so `if admin: [orders] else: [health]` has no common type. Error: `no-common-type`.

```text mixed lang/requirements/requirement-rows/row-subsumption/row-union-list-no-convert.hd|lang/requirements/requirement-rows/row-subsumption/row-union-if-nested-lists.hd
trait Db

trait Clock

trait Log

fn health() -> string $ Clock:
    "ok"

fn orders() -> string $ Db:
    "orders"

fn serve_all(handlers: List[fn() -> string $ Db + Clock + Log]) -> void:
    pass

fn wire() -> void:
    handlers := [health, orders]
    serve_all(handlers)  # error: type-mismatch

fn group(admin: bool) -> void:
    groups := if admin: [orders] else: [health]  # error: no-common-type
```

> **Why.** Without the union, `[health, orders]` has no common type. A
> handler table would then need a written element type even when every row
> is known. The union is the least row that every element fits. One rule
> for every least-common-type site is simpler than a literal-only case.

### Row Parameters

A row parameter is marked with `$` where it is declared:

```text complete lang/requirements/requirement-rows/row-parameters/row-parameter-marked.hd|lang/requirements/requirement-rows/row-parameters/row-parameter-data-owners.hd
fn map[T, U, $R](items: List[T], f: fn(T) -> U $ R) -> List[U] $ R:
    let mut result: List[U] = []
    for item in items:
        result.push(f(item))
    result

struct OnExit[$R]:
    run: fn() -> void $ R

fn run_on_exit(exit: OnExit[$ Console]) -> void $ Console:
    (exit.run)()
```

1. r[req.row.param.marked] A generic parameter written with `$` before its name, as `$R` in `fn map[T, U, $R]`, is a row parameter.
2. r[req.row.param.marked.owners] A function, a method, an implementation, and a row alias may declare row parameters.
3. r[req.row.param.marked.use] Inside a row, a row parameter is written by its name, as in `$ R` or `$ R + Log`.
4. r[req.row.param.no-inference] A parameter's kind comes only from its declaration. A parameter written without `$` is type-kinded, whatever its uses.
5. r[req.row.param.unmarked] A parameter written without `$` and used in a row is an error whose fix-it adds `$` to its declaration. Error: `generic-kind-mismatch`.
6. r[req.row.param.as-type] A row parameter used as a type, as in `value: R` after `$R`, is an error. Error: `generic-kind-mismatch`.
7. r[req.row.param.one-kind] One parameter cannot be used as both an ordinary type and a requirement row.
8. r[req.row.param.data-owner] A struct, an enum, a trait, or a newtype may declare a row parameter.
9. r[req.row.param.data-written] A written use of a struct, enum, trait, or newtype supplies each required row argument. Error: `partial-generic-arguments`.
10. r[req.row.param.data-infer] A constructor expression may infer a struct's, enum's, or newtype's row argument from its fields or payload.
11. r[req.row.param.data-substitute] Instantiation substitutes a declaration's row argument through every type in that declaration.
12. r[req.row.param.context] `$.Context[...]` takes only a concrete row, so a row parameter in its row is an error. Error: `row-parameter-in-context`.
13. r[req.row.param.scopes] A row parameter has the scopes of a type parameter, as a const parameter does. So a [local type declaration](03-names-and-scopes.md#r-names.local-type.refs) may name an enclosing declaration's row parameter.

```text mixed lang/requirements/requirement-rows/row-parameters/row-parameter-unmarked.hd|lang/requirements/requirement-rows/row-parameters/row-parameter-as-type.hd
fn run[R](job: fn() -> void $ R) -> void $ R:  # error: generic-kind-mismatch
    job()

fn keep[$R](value: R) -> void:  # error: generic-kind-mismatch
    pass
```

```text error-fragment lang/requirements/requirement-rows/row-parameters/row-parameter-on-data.hd|lang/requirements/requirement-rows/row-parameters/row-parameter-on-newtype.hd|lang/requirements/requirement-rows/row-parameters/row-parameter-data-written-missing.hd|lang/requirements/requirement-rows/row-parameters/row-parameter-in-context.hd
struct Job[R]:
    run: fn() -> void $ R  # error: generic-kind-mismatch

type Task[R](fn() -> void $ R)  # error: generic-kind-mismatch

fn keep_exit(exit: OnExit) -> void:  # error: partial-generic-arguments
    pass

fn run_job[$R](providers: $.Context[$ R], job: fn() -> void $ R) -> void:  # error: row-parameter-in-context
    $.with(providers...):
        job()
```

> **Why.** The marker at the declaration distinguishes a row parameter from
> a type parameter. The `$` at each argument keeps that distinction visible.

> **Note.** Handlers stored in one table share a concrete row, often a
> [row alias](#row-aliases), as in `List[fn(Request) -> Response $ AppRow]`.
> [Row Subsumption](#row-subsumption) lets each handler keep a narrower row.

### Row Slots

A row written inside a type's brackets starts with `$`, even for one key:

```text complete lang/requirements/requirement-rows/row-slots/row-slots.hd
use std.ops.Fn

trait Db

trait Cache

type Job[$R] = fn() -> void $ R

fn schedule(first: Job[$ Db], second: Job[$ Db + Cache], ctx: $.Context[$ Db]) -> void:
    pass

fn wrap(callback: Fn[(), void, $ Db]) -> Job[$ Db]:
    callback
```

1. r[req.row.slot] A **row slot** is a place in a type or a type argument list that takes a requirement row.
2. r[req.row.slot.list] The row slots are the brackets of `$.Context[...]` and the row argument of `Fn` and `SuspendFn`. They also include an argument for a row parameter of an alias. An explicit type argument for a row parameter of a function or method is one too.
3. r[req.row.slot.dollar] Every row in a row slot is written after `$`, including one key and a row alias, as in `Job[$ Db]`, `$.Context[$ AppRow]`, and `Fn[(), void, $ AppRow]`.
4. r[req.row.slot.empty] The empty row in a row slot is `$()`.
5. r[req.row.slot.bare] A bare key or a bare row alias in a row slot is an error whose fix-it adds `$`. Error: `generic-kind-mismatch`.
6. r[req.row.slot.data] An argument for a row parameter of a struct, enum, trait, or newtype is a row slot.

```text mixed lang/requirements/requirement-rows/row-slots/row-slot-bare-alias-argument.hd|lang/requirements/provider-scopes/row-slot-bare-context.hd|lang/requirements/requirement-rows/row-slots/row-parameter-data-slot-bare.hd
trait Db

type Job[$R] = fn() -> void $ R

fn schedule(job: Job[Db]) -> void:  # error: generic-kind-mismatch
    pass

fn install(ctx: $.Context[Db]) -> void:  # error: generic-kind-mismatch
    pass
```

> **Why.** A bare name in brackets reads as a type argument. With `$` on
> every row, a reader tells a row from a type at each use, without looking
> up the parameter's kind.

### Row Aliases

A **row alias** names a set of requirement keys with an ordinary transparent
alias. Its right side is a row, written after `$` like every other row:

```text complete lang/requirements/requirement-rows/row-aliases/row-alias.hd
trait Db

trait Cache

trait Log

trait Clock

type AppRow = $ Db + Cache + Log

fn get_order() -> string $ AppRow + Clock:
    "order"
```

1. r[req.row.alias.dollar] A row alias is a transparent alias whose right side is a row after `$`, as in `type AppRow = $ Db + Cache + Log` or `type Web = $ AppRow`.
2. r[req.row.alias.empty] `type NoRow = $()` declares a row alias for the empty row.
3. r[req.row.alias.expand] A row alias written in a row stands for its keys, so `$ AppRow + Clock` is the row `$ Db + Cache + Log + Clock`.
4. r[req.row.alias.expand.first] Expansion comes before normalization, entailment, least-row solving, row subsumption, and the check for [generic key collisions](#generic-key-collisions).
5. r[req.row.alias.nested] A row alias may name another row alias, and expansion flattens every level into one set.
6. r[req.row.alias.dollar.missing] A right side that joins keys with `+` without `$`, as in `type AppRow = Db + Cache`, is an error. So is one that names one row alias without `$`, as in `type Web = AppRow`. The fix-it adds `$`. Error: `generic-kind-mismatch`.
7. r[req.row.alias.duplicate] A key reached twice, directly or through aliases, occurs once in the row, as [`req.row.set.duplicate`](#r-req.row.set.duplicate) states, and is not diagnosed.
8. r[req.row.alias.in-rows] A row alias is written only in a row after `$`: in a requirement clause, or in a [row slot](#row-slots), as in `$.Context[$ AppRow]`.
9. r[req.row.alias.type-or-key] A row alias is row-kinded. Using one as a value type, a bound, a type-kinded argument, or a single key, as in `$.use(AppRow)` or `AppRow=value`, is an error. Error: `generic-kind-mismatch`.
10. r[req.row.alias.type-alias.reference-values] A right side without `$` declares a type alias, never a key, as in `type Users = &dyn Store[Item = User]`. It is usable only where a type is, as in `x: Users`.
11. r[req.row.alias.type-alias.key] A type alias names a type, so writing one where a trait goes, as in `$ Users`, `$.use(Users)`, `Users=value`, or the bound `T < Users`, is an error. Error: `unknown-trait`.
12. r[req.row.alias.bare-trait.reference-values] A bare trait on the right side, as in `type Store = Db`, is a trait in a type position, so [`types.trait.value.dyn-required.reference-values`](04-type-system.md#r-types.trait.value.dyn-required.reference-values) rejects it. Error: `trait-used-as-type`.
13. r[req.row.alias.named-key] A key or a set of keys gets a name only through a row alias, as in `type UserRow = $ Store[Item = User]`, written `$ UserRow` in a row.
14. r[req.row.alias.bound-key] A row alias may list a [bound key](#bound-requirement-keys), as in `type UserRow = $ Store[Item = User] + Log`.
15. r[req.row.alias.key-written] `$.use`, a binding in `$.with`, and a bound write the trait itself, as in `$.use(Store[Item = User])`.
16. r[req.row.alias.access] A key reached through an alias is its trait, so its provider's access follows [`req.mut.trait-access`](#r-req.mut.trait-access).
17. r[req.row.alias.generic.marked] A row alias may declare generic parameters, and a row parameter among them is marked `$`, as in `type WithLog[$R] = $ R + Log`.
18. r[req.row.alias.generic.use] `$ WithLog[$ Clock]` is the row `$ Clock + Log`, and in a function with row parameter `R`, `$ WithLog[$ R]` extends `R` with `Log`.
19. r[req.row.alias.generic.kind] A row argument for a type-kinded alias parameter, as in `$ Only[$ AppRow]` after `type Only[T] = T`, is an error. Error: `generic-kind-mismatch`.
20. r[req.row.alias.cycle] A row alias that expands to itself is an [alias cycle](04-type-system.md#r-types.alias.cycle). Error: `alias-cycle`.

```text complete lang/requirements/requirement-rows/row-slots/row-alias-bare-slots.hd
use std.ops.Fn

trait Db

trait Cache

trait Log

type AppRow = $ Db + Cache

type WithLog[$R] = $ R + Log

fn install(ctx: $.Context[$ AppRow], job: Fn[(), void, $ AppRow]) -> void:
    $.with(ctx...):
        job()

fn logged() -> void $ WithLog[$ AppRow]:
    pass

fn provide_log[$R](callback: fn() -> void $ R + Log) -> void $ R:
    pass

fn run() -> void $ AppRow:
    provide_log::[$ AppRow](logged)
```

```text mixed lang/requirements/requirement-rows/row-aliases/row-alias-bare-target.hd|lang/requirements/requirement-rows/row-aliases/row-alias-bare-alias.hd|lang/requirements/requirement-rows/row-aliases/row-alias-as-type.hd|lang/requirements/requirement-rows/row-aliases/row-alias-in-use.hd|lang/requirements/requirement-rows/row-aliases/type-alias-as-key.hd
trait Db

trait Cache

type AppRow = $ Db + Cache

type Bare = Db + Cache  # error: generic-kind-mismatch

type Web = AppRow  # error: generic-kind-mismatch

fn load(rows: AppRow) -> void: pass  # error: generic-kind-mismatch

fn read() -> void $ AppRow:
    _ := $.use(AppRow)  # error: generic-kind-mismatch

type Users = &dyn Db

fn count() -> i32 $ Users:  # error: unknown-trait
    0
```

```text mixed lang/requirements/requirement-rows/row-aliases/row-alias-cycle.hd
trait Db

trait Cache

type Front = $ Back + Db  # error: alias-cycle

type Back = $ Front + Cache
```

> **Why.** Koka, Scala, Effect-TS, and Haskell name a set of requirements
> with the language's ordinary alias. A row alias works the same way, so it
> adds no new kind of declaration.

> **Why.** With `$` on every row, the declaration shows that a row alias is a
> row, as each use does. A right side without `$` is always a type, so
> `type` never declares a trait alias. A key is written as its trait or
> reached through a row alias, never through a type alias.

> **Note.** A `pub` row alias names only public traits, as
> [`module.vis.signature.coverage`](10-modules.md#r-module.vis.signature.coverage)
> requires of every alias target.

#### Aliases In Diagnostics

1. r[req.row.alias.diagnostics] A diagnostic prints a row as it is written, with alias names kept.
2. r[req.row.alias.diagnostics.expanded] A `missing-requirement` or `type-mismatch` diagnostic on a row that uses an alias also lists the row's expanded keys and names the missing key. The expansion may be part of the message text.

For example, a missing `Metrics` under `$ WebRow + Auth` might read:

```console
error[missing-requirement]: `respond` requires `Metrics`
  --> handlers/orders.hd:12:5
   | pub fn get_order!(req: Request) -> Response $ WebRow + Auth
   |                                               ------ WebRow = Db + Cache + Clock + Log
```

See also: [Transparent Aliases And Newtypes](04-type-system.md#transparent-aliases-and-newtypes),
[Type Declarations](02-grammar.md#type-declarations).

### Requirement Keys

1. r[req.key.traits] Requirement keys are traits, including interfaces such as `Database` and host capabilities such as `Clock` or `Network`.
2. r[req.key.no-effect-syntax] The language does not introduce a separate effect-declaration syntax.
3. r[req.key.in-scope] A requirement key is an ordinary trait name, so its trait must be [in scope](03-names-and-scopes.md#r-names.module.scope) where the key is written, as in `$.with(Mailer=mailer)`. Error: `unknown-trait`.
4. r[req.key.in-scope.only-error] A row key that names no trait is that error alone: the row stands as though it named every key, so no use of the row in the body reports a missing requirement.
5. r[req.key.inspectable] A trait that is `std.meta.Inspectable` or has it as a direct or transitive supertrait is never a requirement key.
6. r[req.key.inspectable.error] Writing one as a key is an error reported on the key. That covers a requirement clause, a provider scope, and any other place a key is named. Error: `inspectable-requirement`.
7. r[req.key.inspectable.bound] Such a trait remains valid as a bound and as a value type.
8. r[req.key.any-trait-members.reference-values] A requirement key may name any trait. A member unavailable on the trait value reference that `$.use` yields is unavailable through `$.use` too.

```text mixed lang/requirements/requirement-rows/inspectable-requirement-key.hd|lang/requirements/requirement-rows/requirement-keys/requirement-key-any-trait.hd
use std.meta.Inspectable

trait Storage < Inspectable:
    fn get(&self, key: string) -> string?

fn load() -> void $ Storage:  # error: inspectable-requirement
    pass

trait Factory:
    fn create() -> Self
    fn name(&self) -> string

fn build() -> string $ Factory:  # valid: create is only unavailable on the provider
    $.use(Factory).name()
```

> **Why.** The rule keeps provider values attenuated: a provider reached
> through a key can never be tested for its concrete type.

See also: [Runtime Type Identity](09-traits.md#runtime-type-identity).

#### Bound Requirement Keys

A requirement key may bind the trait's associated types, as a bound does:

```text mixed lang/requirements/requirement-rows/requirement-keys/requirement-key-binding.hd|lang/requirements/requirement-rows/requirement-keys/requirement-key-binding-missing.hd
trait Store:
    type Item
    fn load(&self, id: string) -> Self::Item

struct User:
    name: string

struct Post:
    title: string

fn find(id: string) -> User $ Store[Item = User]:
    $.use(Store[Item = User]).load(id)

type UserRow = $ Store[Item = User]

fn greet(id: string) -> string $ UserRow:
    find(id).name

fn wrong(id: string) -> User $ Store[Item = Post]:
    find(id)  # error: missing-requirement
```

1. r[req.key.binding] A requirement key may bind associated types after its positional arguments, as in `$ Store[Item = User]`.
2. r[req.key.binding.names] The rules of [Binding Names](09-traits.md#binding-names) apply to a key's bindings. So a binding may name a supertrait's associated type. An unknown name is an error. Error: `unknown-associated-type`. An ambiguous name is an error. Error: `ambiguous-associated-type`.
3. r[req.key.binding.identity] Two keys are the same key when they name the same trait instantiation and bind the same associated types to the same types. Order does not matter.
4. r[req.key.binding.identity.example] So `Store[Item = User]` and `Store[Item = Post]` are two keys, as `Repo[User]` and `Repo[Post]` are.
5. r[req.key.binding.identity.super] A binding that the key's trait fixes through its supertrait list counts as written, as for a trait value ([`trait.dyn.binding.identity`](09-traits.md#r-trait.dyn.binding.identity)). So under `trait PriceFeed < Feed[Item = i32]`, `$ PriceFeed` and `$ PriceFeed[Item = i32]` are one key: a provider given for one covers a function that names the other, and `$.use` of either has the same provider value type.
6. r[req.key.binding.rows] Row sets, entailment, least row solutions, and row subsumption compare keys by that identity. A row that lists `Store[Item = Post]` therefore does not entail `Store[Item = User]`.
7. r[req.key.binding.value.reference-values] The provider value of a bound key has the bound trait value type, so `$.use(Store[Item = User])` has type `&dyn Store[Item = User]` and its `load` returns `User`.
8. r[req.key.binding.complete] A requirement key must bind every associated type of its trait, including those that its supertraits declare.
9. r[req.key.binding.complete.error] A key that leaves one unbound, such as `$ Store` for the `Store` above, is an error, as its trait value type is. Error: `invalid-dyn-type`.

```text mixed lang/requirements/requirement-rows/requirement-keys/requirement-key-unbound.hd
trait Store:
    type Item
    fn load(&self, id: string) -> Self::Item

fn count(id: string) -> i32 $ Store:  # error: invalid-dyn-type
    0
```

> **Why.** A key names the type of its provider value
> ([`req.use.value.ordinary-type.reference-values`](#r-req.use.value.ordinary-type.reference-values)), and a trait value
> type may bind associated types
> ([Bound Associated Types](09-traits.md#bound-associated-types)). The key
> takes the same form, so a provider's methods have concrete types.

See also: [Associated Type Bindings](09-traits.md#associated-type-bindings).

## Provider Access

`$.use` retrieves providers from the statically known current context:

```text fragment lang/requirements/requirements-and-suspension.hd
db := $.use(Database)
let (db, cache) = $.use(Database, Cache)
```

1. r[req.use.context] `$.use` retrieves providers from the statically known current context.
2. r[req.use.order] The result order matches the requested key order.
3. r[req.use.missing] A missing provider is a compile-time error at every call site below an entry point. Error: `missing-requirement`.
4. r[req.use.entry-row] Entry-point rows may contain only host capability traits declared by the selected runtime profile. Error: `nonhost-entry-requirement`.
5. r[req.use.registered-profile-set] For a registered boundary, the registration contract's explicit bindable-trait set is that boundary's profile.
6. r[req.use.host-configuration] Failure to configure one of those host providers is a pre-execution host configuration error.
7. r[req.use.no-dynamic-search] `$.use` is non-suspending and performs no dynamic handler search that can fail at runtime below that boundary.

```text mixed lang/requirements/provider-access/use-without-provider.hd
pub fn main() -> void: _ := $.use(Clock)  # error: missing-requirement

trait Clock
```

### Provider Values

1. r[req.use.value.ordinary-type.reference-values] A provider returned by `$.use(K)` has type `&mut dyn K` for a mutable requirement trait, and `&dyn K` otherwise.
2. r[req.use.value.local] That provider is a [local reference](13-values-and-references.md#local-references), so it is never stored, returned, or captured.
3. r[req.use.value.counted] Where a counted reference is expected, as for a `*mut dyn K` field, `$.use(K)` yields the counted `*mut dyn K` or `*dyn K` instead.
4. r[req.use.value.access-by-trait] Its access follows from its trait, as [Mutable Providers](#mutable-providers) describes: writable for a mutable requirement trait, not writable otherwise.
5. r[req.use.value.flow] A counted provider value may flow anywhere an ordinary value of that type may flow, including fields, collections, closure captures, return values, and suspension frames.
6. r[req.use.value.outlives-scope] A provider value remains usable after its provider scope ends.
7. r[req.use.value.row-meaning] A requirement row therefore records unresolved provider lookup, not every authority a callable can exercise through values it holds.

```hd complete
trait Store:
    fn get(&self) -> string

fn keep() -> *dyn Store $ Store:
    $.use(Store)   # counted: the result type expects *dyn Store
```

### Context Namespace

1. r[req.use.namespace] `$` is a special context namespace, not an ordinary value.
2. r[req.use.namespace.keys] Requirement keys in its operations are type-level keys rather than named argument labels.

```hd complete
trait Store:
    fn get(&self) -> string

fn read() -> string $ Store:
    $.use(Store).get()   # $ is the context namespace, not a value
```

## Provider Scopes

`$.with` binds providers for one lexical trailing block:

```text fragment lang/requirements/requirements-and-suspension.hd
fn demo!() -> Result[User?, DbError] $ Cache:
    $.with(Database=mock_db):
        load_user!(UserId("user_123"))
```

1. r[req.with.block] `$.with` binds providers for one lexical trailing block.
2. r[req.with.evaluated] Each provider expression is evaluated before entering the block.
3. r[req.with.type-or-ref] Each provider expression must have a type implementing its named requirement trait, or be a reference to such a type, as [Providers Behind References](#providers-behind-references) states.
4. r[req.with.type.binding.reference-values] For a [bound key](#bound-requirement-keys), the provider's implementation must also bind each associated type to the type the key states. A value converting to that trait value type must do the same ([`trait.dyn.binding.reference-convert`](09-traits.md#r-trait.dyn.binding.reference-convert)). A provider whose implementation binds another type is an error. Error: `type-mismatch`.
5. r[req.with.nested] Nested scopes may replace an outer provider for the same key within the nested block.
6. r[req.with.nearest] A call receives, for each key of its row, the nearest provider in effect at the call.
7. r[req.with.nearest.which] The nearest provider is that of the innermost enclosing `$.with` that binds the key, or else the one the caller received.
8. r[req.with.nearest.suspending] A suspending call receives its providers when its suspension is constructed ([`req.bind.construction`](#r-req.bind.construction)).
9. r[req.with.nearest.row-parameter] This holds when a key reaches a callback both through a row parameter and through a nearer scope.
10. r[req.with.nearest.forced] So when a caller fixes `R` to a row listing a key the callee installs, the callback's lookups of that key use the callee's provider.
11. r[req.with.nearest.not-error] Such an overlap is not an error.

```text complete lang/requirements/provider-scopes/row-forced-overlap-nearest.hd
trait Tag:
    fn name(&self) -> string

struct Named:
    label: string

impl Tag for Named:
    fn name(&self) -> string: self.label

fn read_tag() -> string $ Tag:
    $.use(Tag).name()

fn with_tag[$R](callback: fn() -> string $ R + Tag) -> string $ R:
    $.with(Tag=Named { label: "inner" }):
        callback()

fn run() -> string:
    $.with(Tag=Named { label: "outer" }):
        with_tag::[$ Tag](read_tag)  # "inner": the callee installs the nearer Tag
```

> **Why.** One rule finds every provider: the nearest scope that binds the
> key, as for nested `$.with` scopes.
>
> [`req.with.nearest.forced`](#r-req.with.nearest.forced) is intended. A
> callback that keeps a key in its row asks its call site to supply that key.
> Zhang and Myers (POPL 2019) name the unintended case *accidental handling*.
> They prevent it with lexically scoped handlers. The language keeps one
> dynamic rule,
> and a closure gets lexical scope by an explicit capture
> ([Lexical And Dynamic Providers](#lexical-and-dynamic-providers)).

### Lexical And Dynamic Providers

A closure gets a **dynamic provider** at each call when its row keeps the
key. It fixes a **lexical provider** where it is written by capturing the
value of `$.use`. The dynamic form keeps `Clock` in the callback's row, so
the callee's `$.with` supplies it:

```text complete lang/requirements/provider-scopes/provider-scope-dynamic-callback.hd
trait Clock:
    fn now(&self) -> i32

struct Fixed:
    hour: i32

impl Clock for Fixed:
    fn now(&self) -> i32: self.hour

fn at_noon[$R](callback: fn() -> i32 $ R + Clock) -> i32 $ R:
    $.with(Clock=Fixed { hour: 12 }):
        callback()

fn dynamic() -> i32:
    $.with(Clock=Fixed { hour: 9 }):
        at_noon(fn(): $.use(Clock).now())  # 12: the callee's Clock
```

The lexical form captures the provider value when the closure is written:

```text fragment lang/requirements/provider-scopes/provider-scope-lexical-capture.hd
fn lexical() -> i32:
    $.with(Clock=Fixed { hour: 9 }):
        clock := $.use(Clock)
        at_noon(fn(): clock.now())  # 9: the captured Clock
```

1. r[req.with.dynamic] A closure's row keys are resolved at each call, so a callee's `$.with` may supply a key the closure keeps in its row.
2. r[req.with.lexical] A closure fixes a provider where it is written only by capturing the value of `$.use`, as in `clock := $.use(Clock)` and then `fn(): clock.now()`.
3. r[req.with.lexical.row] Such a closure's row omits that key, so no callee's `$.with` changes the provider it uses.

> **Why.** Dynamic scope costs nothing to write, and lexical scope is one
> binding. A closure that captured providers implicitly would hide which of
> the two a reader is looking at.

See also: [Omitted Requirement Clauses](#omitted-requirement-clauses),
[Provider Values](#provider-values), [Captures](07-functions.md#captures).

### Generic Key Collisions

1. r[req.with.collision.compared] At each `$.with`, the compiler compares every newly bound key with every other new key. It also compares each with every declared-row or lexical key visible in the block.
2. r[req.with.collision.closure] Inside a closure, the visible keys are only those a lookup in the closure body can select. Those are the closure's declared or inferred row, and the keys of `$.with` blocks inside the closure.
3. r[req.with.collision.closure.outer] The keys of a `$.with` block around the closure are therefore not compared.
4. r[req.with.collision] Two distinct generic key expressions that can become identical under any valid type-argument substitution are an error. Error: `generic-requirement-key-collision`.
5. r[req.with.collision.context] The same check applies among entries of a `$.context` expression.
6. r[req.with.collision.exact] An exact replacement written with the same key expression remains the ordinary nested-scope override described above.
7. r[req.with.collision.before-erasure] This check is performed before erasure or specialization, so compilation strategy cannot change which provider a lookup selects.
8. r[req.with.collision.concrete] Distinct concrete keys such as `Repo[User]` and `Repo[Post]` remain valid.
9. r[req.with.collision.bindings] A key's bindings participate in the comparison as its type arguments do, so `Store[Item = T]` and `Store[Item = User]` collide.

For example, a generic body must not make `Repo[T]` and `Repo[U]` concurrently
visible, because an instantiation can choose `T = U`. It likewise must not
combine a declared `Repo[T]` with a lexical `Repo[User]`, because `T` can be
`User`:

```text mixed lang/requirements/provider-scopes/generic-requirement-key-collision.hd|lang/requirements/provider-scopes/declared-generic-key-lexical-collision.hd
trait Repo[T]

struct User: pass

fn choose[T, U](first: *dyn Repo[T], second: *dyn Repo[U]) -> void:
    $.with(Repo[T]=first):
        $.with(Repo[U]=second):  # error: generic-requirement-key-collision
            pass

fn mixed[T](local: *dyn Repo[User]) -> void $ Repo[T]:
    $.with(Repo[User]=local):  # error: generic-requirement-key-collision
        pass
```

Inside a closure, only the closure's own row and blocks count:

```text mixed lang/requirements/provider-scopes/closure-with-ignores-outer-key.hd|lang/requirements/provider-scopes/closure-row-key-collision.hd
trait Repo[T]

struct User: pass

fn outer[T](generic: *dyn Repo[T], local: *dyn Repo[User]) -> void:
    $.with(Repo[T]=generic):
        run := fn() -> void:
            $.with(Repo[User]=local):  # valid: the outer block is not compared
                pass
        run()

fn declared[T](local: *dyn Repo[User]) -> void:
    _ := fn() -> void $ Repo[T]:
        $.with(Repo[User]=local):  # error: generic-requirement-key-collision
            pass
```

> **Why.** No closure takes a provider from a `$.with` block around it
> ([`req.row.omitted.outer-scope`](#r-req.row.omitted.outer-scope)), so
> no lookup in its body can select that block's key.

### Reusable Contexts

Reusable provider maps use `$.Context[$ Row]`:

```text fragment lang/requirements/requirements-and-suspension.hd
fn prod_context() -> $.Context[$ Metrics + Cache]:
    $.context(Metrics=metrics, Cache=cache)

$.with(Database=db, Logger=logger, prod_context()...):
    ...
```

1. r[req.context.row] `$.Context[$ A + B]` is indexed by one unordered, duplicate-free requirement row; it is not a variadic generic.
2. r[req.context.dollar] Its brackets are a [row slot](#row-slots), so one key or a row alias is written after `$` too, as in `$.Context[$ Clock]` and `$.Context[$ AppRow]`.
3. r[req.context.empty] `$.Context[$()]` is the empty context.
4. r[req.context.create] `$.context` creates a context value.
5. r[req.context.spread] An entry `ctx...` spreads the providers of the context value `ctx`.
6. r[req.context.spread.suffix] Like every spread, a context spread is written with a suffix `...`, and a prefix `...ctx` is a syntax error. Error: `syntax-error`.
7. r[req.context.spread.known] The spread value's type must be known where the spread is written; a later use does not fix it. Error: `cannot-infer-type`.
8. r[req.context.order] Context spreads and explicit bindings are applied left to right, and the later binding wins when the same key appears more than once.
9. r[req.context.one-per-key] The resulting context still has one provider per key.

```text mixed lang/requirements/provider-scopes/prefix-context-spread-in-scope.hd
trait Tag:
    fn name(&self) -> string

fn run(ctx: $.Context[$ Tag]) -> void:
    $.with(...ctx):  # error: syntax-error
        pass
```

> **Why.** A prefix `...` means copy.

See also: [Data Expressions](05-expressions.md#data-expressions).

### Provider Grammar

[Requirements And Provider Contexts](02-grammar.md#requirements-and-provider-contexts)
gives the productions `context_use`, `context_create`, `context_type`,
`context_scope`, and `context_entries`.

1. r[req.context.grammar.categories] `context_use` and `context_create` are primary expressions; `context_type` is a reference type; and `context_scope` is a suite expression.
2. r[req.context.ordinary-values] Provider values are ordinary values and use ordinary trait implementations.
3. r[req.context.no-handler] There is no separate `handler` declaration.

```hd complete
trait Logger:
    fn log(&self, text: string) -> void

struct Quiet:
    silent: bool

impl Logger for Quiet:
    fn log(&self, text: string) -> void: pass

fn demo() -> void:
    $.with(Logger=Quiet { silent: true }):
        $.use(Logger).log("done")
```

## Mutable Providers

A requirement trait with a `&mut self` method is always
provided with mutable access, so a provider written in hd can change its own
state:

```text complete lang/requirements/mutable-providers/mutable-provider-state.hd
trait Counter:
    fn count(&self) -> i32
    fn bump(&mut self) -> void

struct MemoryCounter:
    value: i32

impl Counter for MemoryCounter:
    fn count(&self) -> i32:
        self.value

    fn bump(&mut self) -> void:
        self.value = self.value + 1

fn tick() -> i32 $ Counter:
    $.use(Counter).bump()
    $.use(Counter).count()

fn demo() -> i32:
    counter := box(MemoryCounter { value: 0 })
    $.with(Counter=counter):
        _ := tick()
        tick()   # 2
```

1. r[req.mut.trait-changing] A **mutable requirement trait** is a trait that declares or inherits at least one `&mut self` or `*mut self` method.
2. r[req.mut.trait-access] A provider's access follows from its trait alone: writable for a mutable requirement trait, not writable for any other trait.
3. r[req.mut.no-spelling] Requirement syntax never writes `mut`: a row key `mut K`, `$.use(mut K)`, and a binding `mut K=expression` are errors. Error: `syntax-error`.

```text mixed lang/requirements/mutable-providers/mutable-requirement-key.hd
trait Counter:
    fn bump(&mut self) -> void

fn tick() -> void $ mut Counter:  # error: syntax-error
    $.use(Counter).bump()
```

> **Why.** `mut` marks where code may change a value. A requirement is one
> provider shared by its whole call tree, so its trait already says whether
> the provider can change.

> **Note.** Adding a `&mut self` method, even one with a default, to a
> published requirement trait that had none is a breaking change. `$.use`
> then yields a writable provider, installing a `*T` reference becomes
> `mutable-upgrade`, and a value provider needs a box
> ([`req.ref.install-value`](#r-req.ref.install-value)).

> **Note.** Two tasks in one provider scope, such as the children of
> `std.task.join!`, share one mutable provider. Each sees the other's changes
> between its `!` calls, which are the only yield points
> ([Cooperative Scheduling](#cooperative-scheduling)). Code that needs
> isolation installs a provider per task with `$.with`.

### Installing

1. r[req.mut.install-writable-counted] For a mutable requirement trait `K`, a reference in a binding `K=expression` in `$.with` or `$.context` must be `*mut T` for a type `T` implementing `K`. A `*T` reference is an error. Error: `mutable-upgrade`.
2. r[req.mut.install-readonly-counted] For any other trait, the reference may be `*T` or `*mut T`, and the provider is installed without write access.
3. r[req.mut.install-no-local] A binding `K=expression` in `$.with` or `$.context` takes no local reference, for any trait `K`. A `&T` or `&mut T` there, such as `&mut counter`, is an error. Error: `local-reference-escapes`.

```text error-fragment lang/requirements/mutable-providers/mutable-provider-install-readonly-value.hd
fn demo(counter: *MemoryCounter) -> void:
    $.with(Counter=counter):  # error: mutable-upgrade
        _ := $.use(Counter).count()
```

> **Note.** A new object is installed as a box, as in
> `$.with(Counter=box(MemoryCounter { value: 0 }))`, by
> [`req.ref.install-counted`](#r-req.ref.install-counted). Code that reads
> the provider's state after the scope boxes the value up front and keeps
> the box.

### Retrieving

1. r[req.mut.use-writable.reference-values] For a mutable requirement trait `K`, `$.use(K)` yields a writable provider, `&mut dyn K` by [`req.ref.use.reference-values`](#r-req.ref.use.reference-values). The methods of `K` that change their receiver may be called on it.
2. r[req.mut.use-readonly.reference-values] For a trait without a mutable receiver, `$.use(K)` yields `&dyn K`.
3. r[req.mut.use.shared-reference] A read-only `&dyn K` provider reference cannot call a `&mut self` method, regardless of its binding spelling. Error: `not-writable`.

```text mixed lang/requirements/mutable-providers/readonly-provider-mut-method.hd
trait Counter:
    fn count(&self) -> i32
    fn bump(&mut self) -> void

fn tick() -> void $ Counter:
    let counter: &dyn Counter = $.use(Counter)
    counter.bump()  # error: not-writable
```

> **Note.** A `&mut dyn K` provider
> ([`req.ref.use.reference-values`](#r-req.ref.use.reference-values)) stays writable in a `:=` binding, as
> every `&mut` reference does.

### Access In Rows

1. r[req.mut.row.plain] A row entry is always the plain key `K`, and it requires the provider for `K` with its trait's access.
2. r[req.mut.row.no-access-rules] Rows, `$.Context[$ Row]` rows, and removal by extension therefore compare and remove keys by trait alone.
3. r[req.mut.row.missing-key] A required key with no available provider is an error, whatever its trait's access. Error: `missing-requirement`.

```hd complete
trait Counter:
    fn bump(&mut self) -> void

fn demo() -> void $ Counter:
    $.use(Counter).bump()
```

### Entry-Point Access

1. r[req.mut.entry.trait-access] A runtime profile binds the host provider for a mutable requirement trait with write access, and every other host provider without it.
2. r[req.mut.entry.registered-access] A registration contract binds each trait it lists the same way.
3. r[req.mut.entry.no-marking] Neither a runtime profile nor a registration contract marks a trait mutable.

```hd complete
pub fn main!() -> void $ Console:
    println("hi")
```

See also: [Wasm Boundary](10-modules.md#wasm-boundary).

### Captured Access

1. r[req.mut.capture-trait] A cold suspension captures each provider with its trait's access.
2. r[req.mut.capture.fixed] [Construction-Time Requirement Binding](#construction-time-requirement-binding) therefore also fixes the access a stored computation later uses.

```hd complete
trait Store:
    fn get(&self) -> string

fn fetch!() -> string $ Store:
    $.use(Store).get()   # a stored suspension keeps the Store access
```

## Providers Behind References

A provider may be a reference, so the state a provider changes is in a
place the caller reads after the scope:

```text complete lang/requirements/providers-behind-references/provider-ref-mut-changes-caller.hd
trait Counter:
    fn bump(&mut self) -> void
    fn total(&self) -> i32

struct Tally:
    n: i32

impl Counter for Tally:
    fn bump(&mut self) -> void:
        self.n += 1
    fn total(&self) -> i32:
        self.n

fn tick() -> i32 $ Counter:
    counter := $.use(Counter)  # a `&mut dyn Counter`
    counter.bump()
    counter.total()

fn demo() -> i32:
    tally := box(Tally { n: 0 })
    $.with(Counter=tally):
        _ := tick()
        _ := tick()
    tally.n  # 2: the provider changed the object `tally` refers to
```

### Keys Of Mutable Requirement Traits

1. r[req.ref.key.reference-values] Every requirement provider is a [trait value reference](09-traits.md#trait-value-references).
2. r[req.ref.use.reference-values] `$.use(K)` yields `&mut dyn K` for a mutable requirement trait, and `&dyn K` otherwise.
3. r[req.ref.install-counted] The expression of a binding `K=expression` for the key of a mutable requirement trait converts to that type as any value does, by [Trait Value References](09-traits.md#trait-value-references). So `*S` and `*mut S` share the object they refer to.
4. r[req.ref.install-value] A value of `S` in such a binding is an error. Error: `type-mismatch`.
5. r[req.ref.install-value.fix] The fix-it writes `box(...)` around the value at its declaration: around the initializer of the local binding the expression names, or else around the expression itself.
6. r[req.ref.same-place] Every `$.use(K)` that reaches one provider refers to the place that provider refers to. So `is` between two of them is true, and so is `is` with a reference converted from the one installed.
7. r[req.ref.host.reference-values] A host provider is a trait value reference to a new object holding the host implementation; every `$.use(K)` below that entry refers to the same place.

```text mixed lang/requirements/mutable-providers/provider-ref-shared-for-mutable.hd
trait Counter:
    fn bump(&mut self) -> void

struct Tally:
    n: i32

impl Counter for Tally:
    fn bump(&mut self) -> void:
        self.n += 1

fn shared(tally: *Tally) -> void:
    $.with(Counter=tally):  # error: mutable-upgrade
        pass
```

> **Why.** Every provider is a counted reference. A trait whose members
> write their receiver requires a box, so the writes reach an object the
> caller still holds.

### References To Other Providers

1. r[req.ref.share.counted-values] A provider for any other trait accepts `*S` or `*mut S`, sharing its object, or a value of `S`, moved into a new object.
2. r[req.ref.share.impl] A reference to a type that does not implement `K` explicitly is an error. Error: `type-mismatch`.
3. r[req.ref.share.write-ref-receiver] A method declared `&mut self` or `*mut self`, called on that provider through `$.use(K)`, changes that place.
4. r[req.ref.share.by-value-self] A method declared `self` or `mut self`, called through `$.use(K)`, is an error, by [`trait.dyn.ref.by-value-self`](09-traits.md#r-trait.dyn.ref.by-value-self). Error: `move-out-of-place`.

```hd complete
trait Inventory:
    fn stock(&self, sku: string) -> i32

struct Shelf:
    apples: i32

impl Inventory for Shelf:
    fn stock(&self, sku: string) -> i32:
        self.apples

fn count() -> i32 $ Inventory:
    $.use(Inventory).stock("apple")  # a `&dyn Inventory` to the object `shelf` refers to

fn demo() -> i32:
    shelf := box(Shelf { apples: 10 })
    $.with(Inventory=shelf):
        count()  # 10
```

> **Why.** A counted reference shares its object; a value provider moves
> into a new object. Both yield the same reference type from `$.use`. No
> member writes that object, so the caller loses nothing it could read.

See also: [Mutable Providers](#mutable-providers).

## Suspending Functions

A suspending declaration places `!` after its name:

```text fragment lang/requirements/requirements-and-suspension.hd
fn fetch_user!(id: UserId) -> Result[User, DbError]:
    ...
```

It introduces two call forms:

```text fragment lang/requirements/requirements-and-suspension.hd
let pending: Suspend[Result[User, DbError]] = fetch_user(id)
result := fetch_user!(id)   # Result[User, DbError]
```

1. r[req.suspend.marker] A suspending declaration places `!` after its name.
2. r[req.suspend.two-forms] A suspending declaration introduces two call forms: the ordinary call and the bang call.
3. r[req.suspend.cold] The ordinary call constructs a cold suspension.
4. r[req.suspend.cold.captures] The ordinary call evaluates and captures arguments and required providers but does not begin executing the body.
5. r[req.suspend.bang] The bang call constructs that suspension and drives it as a child of the current suspending computation.
6. r[req.suspend.bang.point] A bang call is a possible suspension point.

### Suspending Function Types

The surface type of `fetch_user` is `fn!(UserId) -> Result[User, DbError]`.
A suspending function type and a function type returning a suspension are
two distinct types:

```text type-fragment
fn!(A, B) -> T $ R
fn(A, B) -> Suspend[T] $ R
```

1. r[req.suspend.type.distinct] A suspending function type and an ordinary function type returning a suspension are distinct types, with the constructors `SuspendFn` and `Fn`. A generic parameter of one does not match the other.
2. r[req.suspend.type.spellings] The first spelling preserves the source-level bang-call operation; the second is its lowered callable type.
3. r[req.suspend.type.conversion] Assignment or argument checking may convert the first to the second, but not back.
4. r[req.suspend.type.plain-call] Calling either form without `!` constructs the cold `Suspend[T]`.
5. r[req.suspend.type.bang] Only the first form supports `callee!(...)` directly.
6. r[req.suspend.type.not-suspending] A bang call whose callee is neither a suspending function or function value nor a `Suspend[T]` value is an error. Error: `not-suspending`.

```text mixed lang/requirements/suspending-functions/bang-call-non-suspending.hd
fn plain() -> i32: 42
fn run!() -> i32: plain!()  # error: not-suspending
```

> **Note.** Store the result with
> `let pending: Suspend[T] = callee(...)` when it must be driven later.

### Suspending Closures

Anonymous suspending callables use the same marker after `fn`:

```text fragment lang/requirements/requirements-and-suspension.hd
loader := fn!(id: UserId) -> Result[User, DbError] $ Database:
    db := $.use(Database)
    db.load_user!(id)
```

1. r[req.suspend.closure.marker] Anonymous suspending callables use the same marker after `fn`.
2. r[req.suspend.closure.requirements] Requirement-bearing non-suspending closures omit `!` and place `$` after their result type.
3. r[req.suspend.closure.row-inference] Closure inference may infer a requirement row from an expected function type.
4. r[req.suspend.closure.trailing-only] Inference makes a closure suspending only for a trailing block passed for a suspending parameter, whose `fn!` type is the visible marker ([Trailing Callback Blocks](07-functions.md#trailing-callback-blocks)). Every other suspending closure is written `fn!`.

### Bang Calls And Driver Contexts

A bang call ends in the `suspension_call_suffix` of
[Expressions](02-grammar.md#expressions): `!`, optional type arguments, and an argument clause.

1. r[req.bang.suffix] This suffix is part of `postfix_suffix` at ordinary call precedence.
2. r[req.bang.not-negation] It follows a completed operand, so it never collides with prefix logical `!` at the start of an operand. `!fetch!(id)` is a legal negation of a bang call's `bool` result.
3. r[req.bang.driver-forms] A bang call is valid only in a **driver context**. A driver context is exactly one of: a suspending function or closure body, the host executor driving `main!`, or the top level of a [script](10-modules.md#r-module.init.script-driver) or of a [REPL input](../cli/command-line.md#r-cli.repl.input.driver). A test body is a suspending closure.
4. r[req.bang.top-level-module] The top level of any other module is not a driver context. A bang call outside a driver context is an error. Error: `bang-call-outside-suspension`.
5. r[req.bang.active] A driver is **active** while its executor is evaluating or polling that driver context on the current program-instance call stack.
6. r[req.bang.pending-not-active] A pending invocation retained by the host between polls is unfinished but not active.
7. r[req.bang.test-driven] The test runner drives each test body as a suspension, so a driver is active throughout the test, including calls through non-suspending helpers.
8. r[req.bang.requirements-not-suspending] Merely using requirements does not make a function suspending; a non-suspending function may have a `$` row.

```text mixed lang/requirements/suspending-functions/bang-call-in-plain-function.hd
fn work!() -> i32: 42
fn main() -> i32: work!()  # error: bang-call-outside-suspension
```

### Driving A Stored Suspension

1. r[req.drive.bang] For any expression `s` of type `Suspend[T]`, `s!()` drives that stored suspension to completion and has type `T`.
2. r[req.drive.once] The expression `s` is evaluated once.
3. r[req.drive.not-method] This is the same postfix bang suffix used for a direct `fn!` call; it is not a method lookup.
4. r[req.drive.block-on.signature] Non-suspending code imports `use std.task.block_on` and calls the standard function `block_on[T](s: Suspend[T]) -> BlockOn[T]`, which owns the driver loop until the drive ends or panics. [`BlockOn`](../std/task.md#block-on) is an enum of `std.task`.
5. r[req.drive.block-on.completed] When the suspension completes, `block_on` returns `.Completed` with its value. That holds also when a dispose was cut short after an ordinary exit, by [`req.abandon.dependency.completed`](#r-req.abandon.dependency.completed).
6. r[req.drive.block-on.cancelled] When the suspension turns out cancelled, `block_on` goes on driving its cleanup until the cleanup has ended. It then returns `.Cancelled` when the cleanup ran to its end, and `.Abandoned` when a part of it was cut short.
7. r[req.drive.block-on.cancelled.when] That holds for a suspension cancelled before the call, and for one that code inside the drive cancels, as an await of a suspension cancelled elsewhere does by [`req.cancel.await`](#r-req.cancel.await).
8. r[req.drive.block-on.forbidden-contexts.v2] `block_on` is forbidden while a synchronous registered cleanup runs, and directly in a default expression or non-entry module initialization; those contexts cannot start suspension work.
9. r[req.drive.block-on.fact-contexts] `block_on` is also forbidden in a fact or metadata expression of [typed derivation](14-annotations.md#r-annot.fact.block-on.direct-call).
10. r[req.drive.block-on.direct] A `block_on` call written directly in a forbidden context is an error. A call inside a closure or local function declared there is not direct. Error: `suspension-forbidden-context`.
11. r[req.drive.block-on.direct.syntax] The check of a direct call reads only the forbidden context's own source, never the body of a function it calls.
12. r[req.drive.block-on.indirect] A `block_on` call reached through a call while a forbidden context runs panics when it is reached. Panic: `suspension-forbidden-context`.
13. r[req.drive.block-on.indirect.nested] A forbidden context runs from its start to its end, including every call it makes, even while another driver is active.
14. r[req.drive.block-on.under-driver] Outside a forbidden context, a `block_on` call is valid while another driver is active, as in `main!` or a test body. That holds whether it is reached directly or through non-suspending helpers.
15. r[req.drive.block-on.inner-only] That call drives only its own argument to completion, synchronously, and never polls or cancels a suspension of the outer driver.
16. r[req.drive.block-on.deadlock] When an inner `block_on` call's argument is pending and no host operation, timer, or wake can resume it, the call panics. Panic: `suspension-deadlock`.

```text mixed lang/requirements/suspending-functions/direct-contexts-block-on-in-a-parameter-default-is-forbidden.hd
use std.task.block_on
fn ready!() -> i32: 42

fn f(v: i32 = block_on(ready())) -> void:  # error: suspension-forbidden-context
    pass
```

> **Why.** A direct call is found from the source of the context alone,
> so checking never reads another function's body. An indirect call is
> caught when it runs, as Rust's tokio panics on a nested `block_on`.

> **Why.** The caller of `block_on` is synchronous code that expects a
> value, and nothing can cancel it. So `block_on` names each way the drive
> can end instead of panicking, as a task awaiting the suspension would be
> cancelled.

> **Note.** Only code that holds another reference to the suspension can
> cancel it: code before the call, or code inside the drive. A caller that
> passes its only reference never gets `.Cancelled` or `.Abandoned`,
> unless the suspension cancels its own work.

> **Note.** The outer driver makes no progress while an inner `block_on`
> call runs. An inner suspension that can progress only when the outer
> driver runs never completes. When nothing else can wake it, the call
> panics with `suspension-deadlock`; while a host operation or timer is
> pending, it waits.

### Entry Driver

1. r[req.entry.driver] The host executor is the driver for `main!`.
2. r[req.entry.waker-driven] This entry driver is waker-driven.
3. r[req.entry.pending] When a poll returns `Pending` because a host provider operation is pending, the driver returns control to the host. It polls again only after a waker for that suspension is invoked.
4. r[req.entry.busy-poll] A driver that keeps polling a pending host operation without returning to the host is not conforming.
5. r[req.entry.deadlock] When the entry suspension is pending and no host operation, timer, or wake can resume it, the program panics instead of waiting. Panic: `suspension-deadlock`.

```hd complete
pub fn main!() -> void:
    pass   # the host executor drives this entry point
```

#### Cancelling The Entry

The host may cancel the entry suspension, as an embedder's stop request does. It then waits
for the entry's cleanup, as `cancel!()` does, under a bound of its own:

```hd complete
use std.ops.{AsyncDisposable, Disposable}
use std.time.{Clock, ms, s, sleep}

struct Conn:
    closing: Suspend[void]

impl AsyncDisposable for Conn:
    fn dispose!(&mut self) -> void:
        let mut wait = self.closing
        wait!()   # the host waits here, up to its cleanup bound

pub fn main!() -> void $ Clock:
    using! conn = &mut Conn { closing: sleep(ms(50)) }
    sleep!(s(60))   # a cancel by the host stops the entry here
```

1. r[req.entry.cancel] The host may cancel the entry suspension while it waits on the host. It cancels it as `cancel!()` does, by [`req.cancel.steps`](#r-req.cancel.steps), with the host as the waiter.
2. r[req.entry.cancel.wait] The host then goes on driving the entry until its cleanup has ended, by [`req.cancel.wait`](#r-req.cancel.wait).
3. r[req.entry.cancel.bound] The host waits under a **cleanup bound**, a host setting. The bound's deadline is set once, at the first cancel, and no later cancel moves it.
4. r[req.entry.cancel.bound.abandon] When the deadline passes before the cleanup has ended, the host abandons the entry, by [`req.abandon.unwind`](#r-req.abandon.unwind).
5. r[req.entry.cancel.bound.cooperative] The host abandons it at the first moment at or after the deadline when the entry waits on the host. Code that computes is never interrupted for the bound.
6. r[req.entry.cancel.bound.timer] While the host bounds a cleanup, the deadline counts as a pending timer for [`req.entry.deadlock`](#r-req.entry.deadlock).
7. r[req.entry.cancel.abandon] The host may also abandon a cancelled entry at once, before the deadline.
8. r[req.entry.cancelled] An entry suspension that turns out cancelled ends the run once its cleanup has ended. That holds whoever cancelled it: the host, or the entry's own code, as an await of a suspension cancelled elsewhere does by [`req.cancel.await`](#r-req.cancel.await).
9. r[req.entry.cancelled.status] A run that ends this way does not panic. It exits with the cancellation status that the runtime profile selects, and reports how the cleanup ended.

> **Why.** A cancel asks a program to stop, not to drop its cleanup, so
> the host waits as Kotlin's `cancelAndJoin` does. A bound keeps a close
> that never ends from holding the program, as Trio's shielded deadline
> does, and only the host's own `abandon()` cuts the cleanup short.

> **Note.** The default profile's host is `hd`, which never cancels the
> entry: a Ctrl-C ends it at once, by
> [Interrupting A Run](../cli/command-line.md#interrupting-a-run). Its
> cancellation status, for an entry that its own code cancels, is there
> too.

### Host Waits

1. r[req.host-wait.wait] The runtime-provided leaf `std.task.host_wait![T](operation: std.task.HostWait[T]) -> T` suspends until an opaque host wait operation completes, then returns its result.
2. r[req.host-wait.abi] How a host wait operation crosses the host boundary is an implementation detail, not part of the language.
3. r[req.host-wait.source] User code obtains `HostWait[T]` values only from host providers; the type has no public constructor.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo!() -> string:
    fetch!("k")   # a host wait inside resolves through the provider; user code never builds one
```

## `Suspend[T]` Protocol

`Suspend[T]` is the stateful one-shot computation. `Poll[T]` describes one poll
result:

```text type-fragment
enum Poll[T]:
    Pending
    Ready(T)

impl[T] Suspend[T]:
    fn poll(self, context: PollContext) -> Poll[T]
    fn cancel!(self) -> CleanupEnd
    fn abandon(self) -> void
```

1. r[req.protocol.builtin] `Suspend[T]` is a built-in type that no package implements; code writes it without `dyn`, as `Suspend[i32]`. Its values come only from compiler-generated frames and from `std.task`. Ordinary packages may consume them, but an `impl` of `Suspend[T]` outside the standard library is an error, because `Suspend` names a built-in type and no trait. Error: `unknown-trait`.
2. r[req.protocol.no-other] There is no separate `Pollable` or public `Continuation[T]` abstraction.

> **Why.** A built-in type makes the one-shot runtime checks part of the
> protocol rather than an unenforceable user convention.

### Suspension Values

| Rule | A `Suspend[T]` value is |
| --- | --- |
| r[req.value.cold] Cold | cold until first polled |
| r[req.value.single] Single execution | single-execution, not a reusable plan or memoized result |
| r[req.value.exclusive] Exclusive | exclusively driven at runtime |
| r[req.value.stateful] Stateful | stateful across normal successive polls while pending |

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo() -> Suspend[string]:
    pending := fetch("k")   # cold: the plain call only constructs, nothing runs
    pending
```

### Poll Context

Standard-library suspension implementations access the waker of a
`PollContext` through this sealed surface:

```text type-fragment
struct PollContext: pass

impl PollContext:
    fn waker(self) -> *dyn Waker

trait Waker:
    fn wake(self) -> void
```

1. r[req.poll-context.construction] `PollContext` is constructed only by the host runtime and `std.task`; user code cannot construct one. Its field is private and not shown above, so a construction in user code is an error. Error: `private-member`.
2. r[req.poll-context.waker] Standard-library suspension implementations access its waker through this sealed surface.
3. r[req.poll-context.user] Ordinary user packages may receive a `PollContext` only inside APIs explicitly provided by `std.task`; they cannot use it to implement `Suspend[T]`, a built-in type.

### Wakers

1. r[req.waker.arrange] An operation returning `Pending` must arrange for the waker to be invoked when another poll may make progress.
2. r[req.waker.retained] A waker may be retained after `poll` returns, invoked from a host callback, and invoked more than once.
3. r[req.waker.coalesced] Redundant wakes are coalesced and never poll concurrently.
4. r[req.waker.no-result] The waker carries no result; state remains in the suspension frame.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo!() -> void:
    _ := fetch!("k")   # a pending poll arranges its own waker; the driver polls again on wake
```

### Runtime Checks

1. r[req.check.panics] Competing drivers, reentrant polling, polling after `Ready`, or attempting a second execution cause a runtime panic.
2. r[req.check.cancel-active] Cancelling a suspension while it or one of its descendants is active on the current poll stack causes `suspension-reentrant-poll`.
3. r[req.check.cancel-active.no-effect] That cancellation performs no cleanup or state transition.
4. r[req.check.cancel-idempotent] Cancellation is otherwise idempotent: cancelling an already cancelled or completed suspension has no further effect.
5. r[req.check.driver-cancelled.await] A task that awaits a cancelled suspension is cancelled, by [`req.cancel.await`](#r-req.cancel.await), but a driver cannot be cancelled. `block_on` returns how the cleanup ended instead, by [`req.drive.block-on.cancelled`](#r-req.drive.block-on.cancelled).
6. r[req.check.driver-cancelled.entry-ends] The entry driver is a driver too. Its suspension, once cancelled, ends the run instead of a panic, by [`req.entry.cancelled`](#r-req.entry.cancelled).
7. r[req.check.runtime-only] These are runtime checks rather than ownership rules in the type system.
8. r[req.check.code.competing] Competing drivers report `suspension-competing-driver`.
9. r[req.check.code.reentrant] Recursive polling and active-stack cancellation report `suspension-reentrant-poll`.
10. r[req.check.code.after-end] Polling after completion and attempting a second execution report `suspension-invalid-state`.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo!() -> string:
    first := fetch!("k")
    first   # one driver only: a second driver on this suspension would panic
```

### Discarding A Suspension

1. r[req.discard.cold] Discarding a cold suspension that has never been polled has no cleanup work to perform.
2. r[req.discard.started] Once polling has begun, a host or driver that stops owning the suspension must cancel it before discarding it.
3. r[req.discard.dropped] Dropping a started suspension without cancelling or abandoning it does not run its registered cleanup suites.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo() -> void:
    _ := fetch("k")   # discarded cold: no cleanup to run
```

### Cooperative Scheduling

1. r[req.schedule.one-thread] Each program instance executes cooperatively on one thread.
2. r[req.schedule.yield-points] Bang calls are the only language-level yield points; code between them does not interleave with a sibling suspension in that instance.
3. r[req.schedule.all-unfinished] `std.task.join!` polls its children in argument order on its initial poll. After every wake it polls again, in argument order, only the children that have not completed.
4. r[req.schedule.all-completed] `join!` never polls a completed child again; it keeps that child's result.
5. r[req.schedule.race-order] `std.task.race!` polls its unfinished children in argument order on every poll, including after a wake, by the same rule as `join!`.

```hd complete
fn first!() -> i32: +1

fn second!() -> i32: +2

fn demo!() -> i32:
    first!() + second!()   # one thread: no interleaving between bang calls
```

## Compilation Strategy

`fn name!(args) -> T` is source sugar for a compiler-generated cold state
machine implementing `Suspend[T]`.

1. r[req.lowering.sugar] `fn name!(args) -> T` is source sugar for a compiler-generated cold state machine implementing `Suspend[T]`.
2. r[req.lowering.frame] The frame stores captured arguments, construction-time providers, locals live across suspension points, and a state discriminant.
3. r[req.lowering.poll] The frame's `poll` method advances until it returns `Pending` or completes with `Ready(value)`.
4. r[req.lowering.representation] The compiler may use a different representation, but it must preserve cold construction, provider binding, suspension points, and single-execution behavior.

Conceptually, not as normative source code, a suspending function lowers to a
constructor:

```text illustrative-pseudocode
fn adjusted(base: i32) -> Suspend[i32] $ Counter:
    counter := $.use(Counter)
    AdjustedFrame {
        state: AdjustedState.New(base=base, counter=counter),
    }
```

and to a plain struct whose inherent `poll` method advances its state. The
suspension owns this frame and drives it through `&mut self`:

```text illustrative-pseudocode
struct AdjustedFrame:
    state: AdjustedState

enum AdjustedState:
    New(base: i32, counter: Counter)
    Waiting(child: Suspend[i32], offset: i32)
    Complete

impl AdjustedFrame:
    fn poll(&mut self, context: PollContext) -> Poll[i32]:
        while true:
            match self.state:
                AdjustedState.New(base, counter) =>
                    let child: Suspend[i32] = counter.next()
                    self.state = AdjustedState.Waiting(child, offset=base)
                AdjustedState.Waiting(child, offset) =>
                    match child.poll(context):
                        Poll.Pending => return Poll.Pending
                        Poll.Ready(value) =>
                            self.state = AdjustedState.Complete
                            return Poll.Ready(offset + value)
                AdjustedState.Complete => panic("already completed")
```

## Construction-Time Requirement Binding

Requirements of a suspending function are resolved when its cold suspension is
constructed:

```text fragment lang/requirements/requirements-and-suspension.hd
let pending: Suspend[Result[User?, DbError]] = $.with(Database=mock_db):
    load_user(id)

# Driving pending later still uses mock_db.
```

1. r[req.bind.construction] Requirements of a suspending function are resolved when its cold suspension is constructed, not when a later driver first polls it.
2. r[req.bind.captured] The chosen providers are captured by the generated frame.
3. r[req.bind.caller] A caller constructing a required suspension must itself satisfy that requirement even if it does not immediately bang-call the suspension. Error: `missing-requirement`.

```text mixed lang/requirements/construction-time-requirement-binding/missing-requirement-cold-construction.hd
trait Tag:
    fn name(&self) -> string

fn tagged!() -> string $ Tag:
    $.use(Tag).name()

pub fn rejected_construction() -> void:
    let pending: Suspend[string] = tagged()  # error: missing-requirement
    _ := pending.cancel()
```

> **Why.** Binding at construction prevents a stored computation from
> silently changing dependencies when it moves between drivers.

## Cancellation

This section defines `cancel!`, which stops a suspension and waits until
its cleanup has ended, `abandon`, which stops it and cuts its cleanup
short, and how the standard combinators cancel their children.

```text complete lang/requirements/cancellation/cancel-waits-for-dispose.hd
use std.ops.AsyncDisposable
use std.task.{join, race}
use std.time.{Clock, ms, s, sleep}

struct Conn:
    log: *mut List[string]
    closing: Suspend[void]

impl AsyncDisposable for Conn:
    fn dispose!(&mut self) -> void:
        self.log.push("closing")
        let mut wait = self.closing
        wait!()
        self.log.push("closed")

fn session!(log: *mut List[string]) -> string $ Clock:
    using! conn = &mut Conn { log: log, closing: sleep(ms(2)) }
    sleep!(s(60))
    "late"

fn ready!() -> string:
    "won"

fn stopper!(job: Suspend[string], log: &mut List[string]) -> string:
    end := job.cancel!()   # returns once the dispose! of conn has finished
    match end:
        .Finished => log.push("stopper finished")
        .Abandoned => log.push("stopper abandoned")
    "stopped"

pub fn main!() -> void $ Console + Clock:
    let log: *mut List[string] = box([])
    let job: Suspend[string] = session(log)
    let (winner, stopped) = join!(race(job, ready()), stopper(job, log))
    println("${winner} ${stopped}")   # won stopped
    println(log.join(", "))           # closing, closed, stopper finished
```

1. r[req.cancel.bang.v2] `Suspend[T]` has the suspending method `cancel!(self)`, which returns a [`CleanupEnd`](../std/task.md#cleanup-end) of `std.task`.
2. r[req.cancel.steps] It marks the suspension cancelled, synchronously propagates cancellation to an unfinished child, and asks unfinished external operations to abort through their provider/runtime contracts.
3. r[req.cancel.cold] Like every suspending call, `job.cancel()` without the bang builds a cold suspension of the cancel. `job` keeps its state until that suspension is driven.
4. r[req.cancel.cold.discard] A cold cancel that is discarded is an error, as any discarded suspension is. Error: `discarded-must-use-value`.
5. r[req.cancel.sync-cleanup] After an unfinished child has completed its own cancellation cleanup, registered synchronous cleanup suites in the suspension's unfinished frames run inline. They run in last-in, first-out order, from the innermost frame outward.
6. r[req.cancel.async-dispose] A `using!` binding's dispose may suspend, so cancellation that reaches it follows [Using Bindings](06-control-flow.md#using-bindings) instead of running synchronously. A synchronous `using` dispose runs inline.
7. r[req.cancel.wait] The cancel completes only once the suspension's whole cleanup has ended, every dispose that suspends included.
8. r[req.cancel.result] It then returns how the cleanup ended. A cleanup that ran to its end gives `.Finished`.
9. r[req.cancel.cold-job] Cancelling a cold suspension marks it cancelled without running its body, and returns `.Finished` at once.
10. r[req.cancel.completed] Cancelling a completed suspension changes nothing. It returns how the suspension's own cleanup ended.
11. r[req.cancel.shared] A suspension has at most one cleanup, and the runtime runs it. A cancel made while that cleanup runs waits for it and starts no other, so each registered cleanup suite runs once.
12. r[req.cancel.shared.result] Every cancel that waits on one cleanup returns the same result.
13. r[req.cancel.kept] A cancel made after the cleanup ended returns at once how it ended.
14. r[req.cancel.takeover] A cancel that reaches a suspension already disposing, after `return`, `?`, or the end of a block, takes over that dispose. The dispose goes on from where it is, and the code after the block never runs.
15. r[req.cancel.nested.using-split] Cancelling the task that waits in a cancel stops only that wait. The cleanup goes on as part of the task's own cleanup, which ends after it, by [`flow.using.async.cancel.wait`](06-control-flow.md#r-flow.using.async.cancel.wait).
16. r[req.cancel.await] A task that awaits the value of a cancelled suspension, by a bang call or as a child of `join!`, is cancelled at that await.
17. r[req.cancel.await.unwind] The task unwinds as any cancellation does, and its cleanup folds the awaited suspension's cleanup. No value is produced, and nothing panics.
18. r[req.cancel.await.kinds] The rule holds for every suspension: a compiler-generated frame, a `std.task` combinator or cancel, and a pending host operation.
19. r[req.cancel.await.propagate] A task that awaits a task cancelled this way is cancelled the same way, up to the first task where the chain ends.
20. r[req.cancel.await.dispose] Inside a `dispose!`, the await unwinds that dispose instead, by [`req.abandon.dependency`](#r-req.abandon.dependency), and the chain ends there.
21. r[req.cancel.await.driver] The chain also ends at a driver, by [`req.check.driver-cancelled.await`](#r-req.check.driver-cancelled.await).
22. r[req.cancel.cooperative] Cancellation is cooperative at suspension boundaries for language code.
23. r[req.cancel.external-abort] A runtime must not leave a known active HTTP request or equivalent external operation running when its provider supports abort.
24. r[req.cancel.no-ownership] Cancellation runs already registered synchronous cleanup suites, but it does not establish ownership or stop aliases from escaping.

```text mixed lang/requirements/cancellation/cancel-cold-discarded.hd
fn ready!() -> i32: 42

fn stop!(job: Suspend[i32]) -> void:
    job.cancel()  # error: discarded-must-use-value
```

> **Why.** Kotlin's `cancelAndJoin` also cancels a job and then waits for
> its cleanup. Because `cancel!()` waits inside the call, no cleanup
> outlives the code that asked for it. Because a suspension has one
> cleanup, a close handshake never runs twice, however many tasks cancel
> it. A value that a cancelled suspension owes never comes, so its awaiter
> is cancelled, as Python's asyncio raises `CancelledError` at such an
> `await`.

> **Note.** A cancel that waits keeps the code after it from running. In
> the example, `stopper` logs only after the close has finished.

### Abandoning

`abandon()` stops a suspension and unwinds it at once, cutting short every
`dispose!` that waits:

```text complete lang/requirements/cancellation/abandon-unwind-order.hd
use std.ops.{AsyncDisposable, Disposable}
use std.task.race
use std.time.{Clock, ms, s, sleep}

struct Release:
    log: *mut List[string]
    closing: Suspend[void]

struct Mark:
    log: *mut List[string]
    label: string

impl Disposable for Mark:
    fn dispose(&mut self) -> void:
        self.log.push(self.label)

impl AsyncDisposable for Release:
    fn dispose!(&mut self) -> void:
        using mark = Mark { log: self.log, label: "dispose cleanup" }
        self.log.push("dispose start")
        let mut wait = self.closing
        wait!()                        # abandon() stops the dispose here
        self.log.push("dispose end")

fn ordered!(res: &mut Release, log: *mut List[string]) -> string $ Clock:
    using outer = Mark { log: log, label: "outer" }
    using! r = res
    using tail = Mark { log: log, label: "tail" }
    sleep!(s(60))
    "late"

fn stop!(job: Suspend[string]) -> string:
    job.abandon()   # returns once the unwinding has ended
    "stopped"

pub fn main!() -> void $ Console + Clock:
    let log: *mut List[string] = box([])
    let job: Suspend[string] = ordered(&mut Release { log: log, closing: sleep(ms(5)) }, log)
    println(race!(job, stop(job)))   # stopped
    println(log.join(", "))          # tail, dispose start, dispose cleanup, outer
```

1. r[req.abandon.method.v2] `Suspend[T]` has the method `abandon(self) -> void`. It does not suspend, so any function may call it.
2. r[req.abandon.unwind] It marks the suspension cancelled and unwinds it once, synchronously. The unwinding has ended when the call returns, before any other task runs.
3. r[req.abandon.order.using-split] The unwinding runs registered cleanup suites as one last-in, first-out list, from the innermost frame outward. Disposes keep the order of [`flow.using.order.v2`](06-control-flow.md#r-flow.using.order.v2).
4. r[req.abandon.registered-cleanup] Every registered synchronous cleanup suite runs once, including those of a `dispose!` that is running. A cleanup suite never registered does not run.
5. r[req.abandon.dispose] A `dispose!` that waits is stopped at its suspension point, after its own registered synchronous cleanup suites run. The code after that point never runs.
6. r[req.abandon.dispose.unstarted] A dispose that has not started yet starts. It runs to its first suspension point and is stopped there the same way.
7. r[req.abandon.host] A pending host operation is aborted as that operation's own cancellation rule says. Abandoning closes no handle: one that a dispose borrows, or that the operation uses, stays open.
8. r[req.abandon.folded] Every cleanup that cancellation folds into the suspension is abandoned the same way. That includes an unfinished child's cleanup, the children's of `join!` and `race!`, and a cleanup the suspension waits on in `cancel!()`.
9. r[req.abandon.result] Every `cancel!()` waiting on the suspension's cleanup returns `.Abandoned`, and so does every later `cancel!()` of it.
10. r[req.abandon.carry] A cleanup that folds an abandoned cleanup ends `.Abandoned` too, even when its own part ran to its end.
11. r[req.abandon.cold] Abandoning a cold suspension marks it cancelled without running its body.
12. r[req.abandon.ended] Abandoning a suspension that has ended does nothing: one that completed, or one whose cleanup ended. Abandoning it twice is the same as once.
13. r[req.abandon.active] Abandoning a suspension while it or one of its descendants is active on the current poll stack panics, as cancelling it does by [`req.check.cancel-active`](#r-req.check.cancel-active). Panic: `suspension-reentrant-poll`.
14. r[req.abandon.dependency] A `dispose!` that awaits a suspension cancelled elsewhere is unwound from that await as an abandon would unwind it. Its registered synchronous cleanup suites run, and the code after the await never runs.
15. r[req.abandon.dependency.result] The cleanup that the dispose belongs to then ends `.Abandoned`. The rest of that cleanup goes on as usual.
16. r[req.abandon.dependency.completed] If that dispose ran after an ordinary exit, the suspension still completes with its value. Only its kept cleanup result is `.Abandoned`.

> **Why.** asyncpg pairs a graceful `close()` with a synchronous
> `terminate()`; `cancel!()` and `abandon()` are that pair. A killed wait
> closes nothing, because a dispose may wait on a handle it only borrows;
> a dispose that owns a handle registers synchronous cleanup that closes it.

> **Note.** A `dispose!` is shielded from the cancellation of its task,
> but no shield can produce the value of a suspension that was cancelled
> elsewhere, so that one await ends its dispose early.

### Standard Combinators

1. r[req.combinator.cancel-children] The `std.task` combinators `join!` and `race!` cancel their children when the parent is cancelled.
2. r[req.combinator.race-losers-disposed.using-split] `race!` also cancels losing children before returning the first completed value. It returns that value once every loser's disposes have finished, by [`flow.using.async.cancel.wait`](06-control-flow.md#r-flow.using.async.cancel.wait).
3. r[req.combinator.intrinsic] The standard polling combinators in `std.task`, including `join!` and `race!`, are compiler intrinsics.
4. r[req.combinator.bang-called] Each is imported and bang-called like an ordinary `fn!` function, but the compiler supplies its frame and polling behavior.
5. r[req.combinator.not-syntax] They are not first-class control-flow syntax.
6. r[req.combinator.user] Because `Suspend[T]` is a built-in type, user code cannot define an equivalent polling combinator; it composes the standard intrinsics instead.
7. r[req.combinator.race-signature] `race!` has the plain vararg signature `fn race![T](tasks...: List[Suspend[T]]) -> T`, with no typing rule of its own.
8. r[req.combinator.race-join] Its children's result types therefore meet only by permission weakening, as [`types.generic.infer.join`](04-type-system.md#r-types.generic.infer.join) states, so children of unrelated types are an inference error.
9. r[req.combinator.race-empty] A `race!` call written with no task argument, as `race!::[i32]()`, is an error. Error: `argument-count`.
10. r[req.combinator.race-empty-literal] A `race!` call that passes an empty list literal by name, as `race!::[i32](tasks=[])`, is the same error. Error: `argument-count`.
11. r[req.combinator.race-empty-run] A `race!` call whose task list is empty at run time, passed by a spread or as a list value, panics when it is called. Panic: `explicit-panic`.
12. r[req.combinator.library-rest] The other concrete signatures, and the complete intrinsic set, remain standard-library API design.
13. r[req.combinator.wait-cell] `std.task` also has one wait that hd code wakes: a compiler-supplied frame over a wait cell, which completes once another suspension of the same instance signals the cell. It is no host wait and creates no `HostWait`, so [`req.host-wait.source`](#r-req.host-wait.source) still holds, and a program whose only pending waits are on cells is a deadlock by [`req.entry.deadlock`](#r-req.entry.deadlock).
14. r[req.combinator.wait-cell.private] The wait cell, its frame, and its signal are private to `std.task`; code reaches them only through its channels.

> **Note.** The channels are in [std task, Channels](../std/task.md#channels).

```hd complete
use std.task.join

fn load_user!(id: i64) -> string:
    "user $id"

fn load_orders!(id: i64) -> List[i64]:
    [id]

fn page!(id: i64) -> string:
    let (user, orders) = join!(load_user(id), load_orders(id))
    "$user: ${orders.len()}"
```

#### Cancelling The Children

A cancelled `join!` or `race!` stops every unfinished child before it waits
for any, so a server shuts down without a deadlock:

```text complete lang/requirements/cancellation/combinator-cancel-fan-out.hd
use std.ops.{AsyncDisposable, Disposable}
use std.task.{join, race}
use std.time.{Clock, ms, s, sleep}

struct Server:
    accepting: bool
    log: *mut List[string]

struct Connections:
    server: *mut Server
    clock: *mut dyn Clock

struct StopAccepting:
    server: *mut Server

impl Disposable for StopAccepting:
    fn dispose(&mut self) -> void:
        self.server.accepting = false
        self.server.log.push("acceptor stops accepting")

struct Mark:
    log: *mut List[string]
    label: string

impl Disposable for Mark:
    fn dispose(&mut self) -> void:
        self.log.push(self.label)

impl AsyncDisposable for Connections:
    fn dispose!(&mut self) -> void:
        self.server.log.push("connections draining")
        while self.server.accepting:
            let mut tick = self.clock.sleep(ms(1))
            tick!()
        self.server.log.push("connections drained")

fn connections!(server: *mut Server) -> void $ Clock:
    using! open = &mut Connections { server: server, clock: $.use(Clock) }
    sleep!(s(60))

fn acceptor!(server: *mut Server) -> void $ Clock:
    using stop = StopAccepting { server: server }
    sleep!(s(60))

fn serve!(server: *mut Server) -> string $ Clock:
    using mark = Mark { log: server.log, label: "serve cleanup" }
    _ := join!(connections(server), acceptor(server))
    "served"

fn shutdown!() -> string $ Clock:
    sleep!(ms(1))
    "shutdown"

pub fn main!() -> void $ Console + Clock:
    let server: *mut Server = box(Server { accepting: true, log: box([]) })
    println(race!(serve(server), shutdown()))
    println(server.log.join(", "))
```

1. r[req.combinator.cancel-fold] A cancelled combinator never abandons a child's cleanup. Each unfinished child's cleanup becomes part of the combinator's own.
2. r[req.combinator.cancel-order] It starts every unfinished child's cleanup, in argument order, before it waits for any of them.
3. r[req.combinator.cancel-parent-last.using-split] The task that awaits the combinator runs its own cleanup only after every child's cleanup has ended, by [`flow.using.async.cancel.wait`](06-control-flow.md#r-flow.using.async.cancel.wait).
4. r[req.combinator.race-outer-cancel] A cancel that reaches `race!` while a loser's cleanup runs continues that cleanup as part of the race's own cleanup.
5. r[req.combinator.all-cancelled] A `join!` child that turns out cancelled cancels the task that awaits the `join!`, by [`req.cancel.await`](#r-req.cancel.await).
6. r[req.combinator.race-child-cancelled] A `race!` child that turns out cancelled cancels the task that awaits the `race!` at once, as a `join!` child does by [`req.cancel.await`](#r-req.cancel.await). A child that completed earlier on the same poll wins instead.

> **Note.** In the example, the connections' dispose waits until the
> acceptor stops accepting, and the acceptor's `StopAccepting` dispose stops it.
> A parent that waited out the connections before it cancelled the
> acceptor would never reach that dispose. A dispose that waits for its
> own parent's cleanup still never ends, since the parent cleans up last.

> **Why.** A child cancelled from outside means the structure around it
> is being torn down, so `race!` stops as `join!` does. Otherwise
> `timeout!`, a race of work and a sleep, would wait out its limit and
> report `TimedOut` for work that was cancelled.

#### Typing `join!`

`join!` awaits children of different result types and returns their results
as one tuple:

```text complete lang/requirements/cancellation/join-tuple-result.hd
use std.task.join

struct User:
    name: string

fn load_user!(id: i64) -> User:
    User { name: "Ada" }

fn load_orders!(id: i64) -> List[i64]:
    [id]

fn page!(id: i64) -> string:
    let (user, orders) = join!(load_user(id), load_orders(id))
    "${user.name}: ${orders.len()}"
```

1. r[req.combinator.all-typing] `join!` has no written signature. A call `join!(e_1, ..., e_n)` in which each `e_i` has type `Suspend[X_i]` has type `(X_1, ..., X_n)`.
2. r[req.combinator.join-arity] A tuple-form `join!` call with more than 31 children is an error, reported on its 32nd child. Error: `argument-count`.
3. r[req.combinator.all-argument] An argument of any other type is an error. Error: `type-mismatch`.
4. r[req.combinator.all-direct] `join` must be the callee of a direct call. A named argument, an explicit type argument list such as `join!::[i32, string]`, or a use as a function value is an error. Error: `type-mismatch`.
5. r[req.combinator.join-cold-tuple] A plain call `join(e_1, ..., e_n)`, with each `e_i: Suspend[X_i]`, has type `Suspend[(X_1, ..., X_n)]`.
6. r[req.combinator.join-cold-list] A plain call `join(tasks...)`, with `tasks: List[Suspend[T]]`, has type `Suspend[List[T]]`.
7. r[req.combinator.join-cold-arguments] Both plain forms follow the corresponding bang form's argument rules and capture their arguments without polling their children.
8. r[req.combinator.join-bang-child] A child written as a bang call, as in `join!(load_user!(id))`, is an ordinary bang call. The caller awaits it before `join!` starts, so its value is not a `Suspend`.
9. r[req.combinator.join-list] `join!(tasks...)`, with one spread of a `List[Suspend[T]]` as its only argument, has type `List[T]`. The result holds each task's value at the task's index in `tasks`, whatever order they complete in.
10. r[req.combinator.join-list.rules] The list form polls, completes, cancels, abandons, and disposes its children as the tuple form does, by the rules above and [`req.combinator.all-cancelled`](#r-req.combinator.all-cancelled).
11. r[req.combinator.join-list.only] A spread with any other argument, positional or named, is an error. Error: `type-mismatch`.

```text mixed lang/requirements/cancellation/join-bang-child.hd|lang/requirements/cancellation/join-forms.hd|lang/requirements/cancellation/join-explicit-type-arguments.hd|lang/requirements/cancellation/join-rejects-its-thirty-second-child.hd
use std.task.join

fn ready!() -> i32: 1

fn eager!() -> (i32, i32):
    join!(ready!(), ready())  # error: type-mismatch

fn both!(tasks: List[Suspend[i32]]) -> List[i32]:
    join!(tasks...)  # the list form: one result per task, in order

fn explicit!() -> (i32, i32):
    join!::[i32, i32](ready(), ready())  # error: type-mismatch

fn oversized!() -> void:
    _ := join!(
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),
        ready(),  # error: argument-count
    )
```

> **Note.** A plain call of a suspending function, such as
> `load_user(id)`, builds the cold `Suspend[User]` that `join!` polls
> ([`req.suspend.type.plain-call`](#r-req.suspend.type.plain-call)).
> Scheduling, cancellation, and failure follow the rules above and
> [Cooperative Scheduling](#cooperative-scheduling).

> **Why.** A written signature for `join!` would need a type-level map over
> a tuple, from `Suspend[X_i]` to `X_i`. The language has no higher-kinded
> types, so one written typing rule replaces the signature. A bounded tuple
> arity permits completion tracking in one word; larger groups use the list form.

> **Note.** The `retry!` combinator of `std.task` is a plain library loop
> over a `fn!` attempt, not an intrinsic, so the stdlib tier specifies it
> ([Retry](../std/task.md#retry)). Its cancellation follows the rules above.

## Requirement Polymorphism

Higher-order code preserves callback requirements with a row parameter:

```text fragment lang/requirements/requirements-and-suspension.hd
fn transform[T, U, $R](items: List[T], f: fn(T) -> U $ R) -> List[U] $ R:
    ...
```

A local provider removes one key from a callback row by extension:

```text fragment lang/requirements/requirement-rows/row-extension-entailment.hd
fn provide_logger[$R](callback: fn(string) -> void $ R + Logger) -> void $ R:
    $.with(Logger=logger):
        callback("message")
```

1. r[req.poly.row-parameter] Higher-order code preserves callback requirements with a row parameter.
2. r[req.poly.extension] A local provider removes one key from a callback row by extension.
3. r[req.poly.extension.form] The parameter row lists the row parameter beside the removed key, and the callee's own row is the plain row parameter.
4. r[req.poly.kind.marked] `R` is a row parameter because its declaration writes `$R`, not because of its use after `$` or the case of its name.
5. r[req.poly.naming] Row parameters follow the ordinary uppercase convention for generic parameters.
6. r[req.poly.least] At a call, the compiler infers `R` as the least row solution of the callback pattern.
7. r[req.poly.least.example] Passing a callback with row `$ Logger + Clock` infers `R` as `$ Clock`, so the call requires only `Clock`.
8. r[req.poly.absent-matches] Passing a callback whose row lacks `Logger` is valid, and `R` is the callback's own row.
9. r[req.poly.body] Inside the body, calling `callback` requires `R` and `Logger`; the declared row supplies `R`, and the `$.with` scope supplies `Logger`.
10. r[req.poly.one-body] A row parameter's providers are passed as one bundle, so a row-polymorphic body is compiled once and never specialized per row.
11. r[req.poly.no-subtraction] Rows have no subtraction operator.
12. r[req.poly.rows-only] This mechanism does not quantify over arbitrary type-level expressions; it is specific to requirement rows.

```text complete lang/requirements/requirement-polymorphism/row-extension-absent-key.hd
trait Logger:
    fn write(&self, message: string) -> void

trait Clock

struct SilentLogger: pass

impl Logger for SilentLogger:
    fn write(&self, message: string) -> void: pass

fn provide_logger[$R](callback: fn() -> void $ R + Logger) -> void $ R:
    $.with(Logger=SilentLogger {}):
        callback()

fn tick() -> void $ Clock: pass

fn run() -> void $ Clock:
    provide_logger(tick)  # valid: R is Clock
```

> **Note.** Extension in the input and the plain row variable in the output
> is the established form for handling one effect. Koka writes
> `<console, exn | e>`, Unison writes `{g, Exception}`, and Effekt writes
> `/ { Console, Exc }`.

See also: [Least Row Solutions](#least-row-solutions).

## Runtime Boundary

This section defines how a stored suspension reaches a driver, where
providers come from, and what a program instance's behavior depends on.

1. r[req.runtime.driver] A stored suspension is driven through a runtime or standard-library driver; no additional source keyword is required.
2. r[req.runtime.exclusive] Drivers enforce exclusive access and the panic rules above without exposing a way to upgrade an arbitrary readonly reference.
3. r[req.runtime.explicit-provider] Provider selection is never implicit: a provider comes from an enclosing `$.with` scope or from the host configuration of an entry point.
4. r[req.runtime.library] Scheduling APIs, durable replay storage and runners, and affine resource ownership are runtime or library concerns.
5. r[req.runtime.cancel-cleanup] Cancellation participates in synchronous registered cleanup but does not replace an ownership or resource-lifetime design.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn demo!() -> string:
    fetch!("k")   # driven by a runtime driver; providers come from $.with or the host
```

### Determinism

1. r[req.determinism.inputs] A program instance is deterministic in its inputs.
2. r[req.determinism.same-program] Two builds are **the same compiled program** when the compiler's outputs for them are byte-identical.
3. r[req.determinism.depends] Its observable behavior depends only on which compiled program it runs, its runtime profile, and its entry arguments. It also depends on the ordered sequence of host-call results and waker and cancellation deliveries it receives.
4. r[req.determinism.no-other-source] Code between host calls has no other source of nondeterminism.
5. r[req.determinism.replay] A runtime may therefore reproduce an instance by supplying the same inputs in the same order.
6. r[req.determinism.limits] Failures caused by host stack or memory limits are outside this guarantee.
7. r[req.determinism.limits-profile] The host's stack and memory limits are part of the runtime profile.
8. r[req.determinism.reclamation] Memory reclamation follows the compiled program and runtime profile's deterministic schedule, not host timing. No finalizer runs.

```hd complete
fn demo(seed: u64) -> u64:
    seed * 2   # same inputs, same outputs: nothing else varies between host calls
```

> **Note.** A host-call result that is a float arrives as its raw IEEE 754
> value, by [`module.profile.host-float.raw`](10-modules.md#r-module.profile.host-float.raw).
> A runtime that records results as text for replay writes each float by
> [`module.boundary.float-bits`](10-modules.md#r-module.boundary.float-bits),
> so a replayed NaN, infinity, or `-0.0` is the recorded value.

See also: [Comparison Traits](09-traits.md#comparison-traits),
[Representation And Garbage Collection](08-data-and-enums.md#representation-and-garbage-collection).
