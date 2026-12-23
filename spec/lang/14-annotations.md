# Annotations

Status: language specification draft.

## Terminology

- **Member metadata** is the ordered list of values attached to a struct
  field, an enum variant, or a parameter.
- Coherence works one `(trait, concrete target)` pair at a time over the
  resolved package graph.

Annotations attach typed values to declarations. They do not alter a declaration's name, type,
behavior, or visibility, and they do not discover or register runtime
objects automatically.

The design principles are:

1. attached values are ordinary typed values;
2. derived behavior is requested explicitly, with `@derive`, `@error`, or a
   derivation block;
3. runtime information is produced explicitly when requested;
4. the semantic foundation is ordinary traits, implementations, and
   values.

An ordinary decorator attaches a value to the item or member it precedes.
That is a type-level fact before a struct or enum, or member metadata
before a field, variant, or parameter. A derivation block with no
trait attaches the same values away from the declaration.

The compiler lowers attached values to fact construction. This is not
runtime wrapper execution. `@derive(Trait, ...)` generates
ordinary trait implementations, either through a compiler intrinsic or
through a trait's template, as [Typed Derivation](#typed-derivation)
defines. An ordinary decorator must not silently change a declaration's
name, type, behavior, or visibility. The one decorator that changes a
body, `@step`, does so as [Step Functions](#step-functions) defines.

> **Note.** Information derived from a type is an ordinary trait with an
> associated function, derived through a template, as in
> `trait Validate: fn validator() -> Validator` read with
> `User::validator()`.
> Building such a value once per type, with deferred `Ref[T]` references for
> recursive types, is the standard library's
> derived-function cache.

## Two `annotate` Forms

Values are attached in two forms. One is a prefix decorator on the
declaration or member. The other is a member line of a derivation block
with no trait, for shared metadata written away from the declaration.

> **Note.** This heading keeps its name so that links to it stay valid.

### Prefix Decorators

An `@value` line immediately before a module-level struct or enum declaration
attaches a type-level fact, as [Facts](#facts) defines. It does not register
or derive anything.

A decorator may precede any item or member, and attaches its value to it.
Items are functions, structs, enums, traits, implementations, and
newtypes. Members are fields, variants, value parameters, and methods:

```text complete lang/annotations/two-annotate-forms/decorator-targets.hd
struct Tool:
    name: string

fn tool(name: string) -> Tool:
    Tool { name: name }

@tool("search")
fn search(query: string) -> string:
    query

@"storage"
trait Store:
    @"read"
    fn load(&self, @"key" key: string) -> string

@"inherent"
impl Tool:
    @"label"
    fn label(self) -> string:
        self.name

@"id"
type ToolId(i64)
```

1. r[annot.decorator.targets] A decorator may precede an item: a module-level function, struct, enum, trait, implementation, or newtype declaration.
2. r[annot.decorator.members] A decorator may also precede a member: a struct field, an enum variant, a value parameter, or a method of a trait or implementation.
3. r[annot.decorator.attach.v2] A decorator before a function, trait, implementation, newtype, or method attaches its value to that declaration. It changes nothing else about it, except that a step function's body is checked as [`annot.step.body`](#r-annot.step.body) says.
4. r[annot.decorator.no-locals] A local declaration, a statement, and an expression take no decorator. A decorator there is an error. Error: `decorator-not-top-level`.
5. r[annot.decorator.module] A module has no declaration. Its only decorator is a [lifecycle line](#r-annot.lifecycle.module) on the first line of its source file.
6. r[annot.decorator.function-derive] A `@derive(...)` line before a module-level function declaration is an error, reported on the decorator. Error: `decorator-not-annotator`.
7. r[annot.decorator.derive-targets] A `@derive(...)` line before a trait, an implementation, or a method is the same error. Error: `decorator-not-annotator`.
8. r[annot.decorator.duplicate] Two values of one concrete type before one function, trait, implementation, newtype, or method are an error, reported on the later value. Error: `duplicate-fact`.
9. r[annot.decorator.facts-of] Code reads a value attached to a module-level function `f` through `facts_of(f).find::[M]()`, as [Function Facts](#function-facts) defines.
10. r[annot.decorator.no-listing] No operation lists the declarations that carry a value, so code cannot enumerate every function with a given decorator.

```text mixed lang/annotations/two-annotate-forms/derive-before-function.hd|lang/annotations/two-annotate-forms/derive-before-trait.hd|lang/annotations/two-annotate-forms/duplicate-function-fact.hd
@derive(Eq)  # error: decorator-not-annotator
fn same(value: i32) -> i32:
    value

@derive(Eq)  # error: decorator-not-annotator
trait Named:
    fn name(&self) -> string

@"first"
@"second"  # error: duplicate-fact
fn twice() -> void:
    pass
```

A decorator that names a function whose parameters all have defaults calls
it, so a marker is written without parentheses:

```text complete lang/annotations/two-annotate-forms/bare-marker-decorator.hd
use std.meta.facts_of

struct Hidden: pass

fn hidden() -> Hidden:
    Hidden {}

@hidden
fn internal_check() -> bool:
    true

marked := facts_of(internal_check).find::[Hidden]()
```

11. r[annot.decorator.bare-call-defaults] In a decorator, a bare name that resolves to a function with no parameters without a default is called, so `@hidden` means `@hidden()`.
12. r[annot.decorator.bare-call.only] The rule applies only to decorators. Elsewhere, the same name stays a function value.

> **Why.** A decorator is a plain value, as in Java, C#, Kotlin, and Dart,
> so one rule covers every place it may go. Whatever reads a value checks
> that it suits its target, so the compiler knows no signatures. Reading
> one function's facts, never a listing, keeps discovery with tools.

An `@value` line immediately before a named or embedded struct field or an enum
variant attaches its value to that member's metadata. For a field
`name: string`, `@max_len(80)` attaches `max_len(80)` to `name`. Member
metadata is also the member's or variant's declaration facts for
[typed derivation](#facts).

For an embedded `Timestamps` field in `Post`, `@flatten()` attaches
`flatten()` to the member `Timestamps`. A generic embedded `Box[T]` keeps
the member name `Box`. Metadata is attached only to the embedded field
itself; it is not propagated to promoted fields or methods.

Multiple lines retain source order and obey the duplicate rule of
[Member Metadata](#member-metadata). A derivation block with no trait may
then extend or replace a member's decorator values. Decorators attach to
declarations or members, never to type expressions. Declaration decorators
are module-level syntax; local declarations cannot be decorated.

An `@value` prefix on a parameter of a module-level named function attaches
parameter metadata. The prefix may be inline or occupy its own line in a
multiline parameter clause:

```text fragment lang/annotations/two-annotate-forms/parameter-decorator.hd
fn get_user(
    @description("User identifier")
    id: UserId,
) -> User:
    ...
```

This attaches `description("User identifier")` to the parameter `id`.
Parameter decorators are also accepted on the value parameters of methods, including trait
requirements. They are not accepted on closures, receiver parameters, or
local functions.

`@derive` uses the same prefix position but is not an ordinary decorator.
It stays a compiler intrinsic, as `@error` does
([Error Derivation](#error-derivation)).
Its arguments are trait names rather than metadata values. The compiler
checks and generates each requested implementation.
[Opting In](#opting-in) defines which traits it accepts.

#### Inline And Cold

`@inline` and `@cold` choose how the compiler compiles calls of a function.
They never change what a program does:

```text complete lang/annotations/two-annotate-forms/inline-and-cold.hd
use std.meta.{cold, inline}

# Runs only on bad input: never copy it, and keep the engine from copying it.
@cold
fn unexpected(at: usize, size: usize) -> string:
    if at >= size:
        return "unexpected end at byte $at"
    "unexpected byte at $at"

# A long loop: keep it a function of its own.
@inline(.Never)
fn checksum(input: &List[u8]) -> u64:
    let hash: u64 = 14695981039346656037
    for byte in input:
        hash = (hash ^ u64(*byte)).wrapping_mul(1099511628211)
    hash

# A small reader: prefer a copy of its body at each call.
@inline
fn first(input: &List[u8]) -> u8:
    input.get(0).unwrap_or(0)
```

1. r[annot.inline.declared.v2] `std.meta` exports the enum `InlineHint`, with the variants `Auto`, `Always`, and `Never`, the function `inline(hint: InlineHint = .Auto)`, the struct `Cold`, and the function `cold()`. The runtime declares them, so its own modules can use them. They are not prelude names, so code imports them from `std.meta`.
2. r[annot.inline.recognized] The compiler recognizes `std.meta.inline` and `std.meta.cold` by their qualified names, through an alias, a re-export, or a module path. Their lines are compiler decorators and attach no value.
3. r[annot.inline.targets] An `@inline` or `@cold` line must precede a module-level function or a method that has a body. Before a trait requirement without a default body, or before an `@intrinsic` declaration, it is an error. Error: `invalid-inline-decorator`.
4. r[annot.inline.argument] The argument of `inline` must be `.Auto`, `.Always`, or `.Never`, or left out, and it is read as written. Any other argument of `inline`, and any argument of `cold`, is an error. Error: `invalid-inline-decorator`.
5. r[annot.inline.bare] A bare `@inline` is `@inline(.Auto)`, by [`annot.decorator.bare-call-defaults`](#r-annot.decorator.bare-call-defaults).
6. r[annot.inline.exclusive] An `@inline` line and an `@cold` line before one declaration are an error, reported on the later line. Error: `invalid-inline-decorator`.
7. r[annot.inline.duplicate] Two `@inline` lines, or two `@cold` lines, before one declaration are an error, reported on the later line. Error: `duplicate-fact`.
8. r[annot.inline.never] No build copies the body of a function marked `@inline(.Never)` or `@cold` into a caller.
9. r[annot.inline.cold] In every build, each direct call of a `@cold` function is a call through the function table.
10. r[annot.inline.instances] A choice holds for every instance of a generic function, and for a method wherever a call resolves to its body. A call through `&dyn` or a function value is a call as before.
11. r[annot.inline.meaning] None of these lines changes a program's output, its panics, or its panic frames.
12. r[annot.inline.auto] In every build and package, `@inline` or `@inline(.Auto)` copies each statically known call whose body has at most 64 TIR instructions and is copyable. Reference parameters are allowed. A body that is too large or cannot be copied remains a call without a diagnostic.
13. r[annot.inline.always] In every build and package, `@inline(.Always)` copies every statically known call. The body's size and reference parameters do not limit the copy.
14. r[annot.inline.always-copyable.v3] A function marked `@inline(.Always)` must not suspend, register cleanup, make a closure, have a requirement row, or contain `with`. Functions marked `@inline(.Always)` must not form a cycle consisting only of such functions. Error: `inline-always-uncopyable`.

```text mixed lang/annotations/two-annotate-forms/inline-on-requirement.hd|lang/annotations/two-annotate-forms/inline-unknown-argument.hd|lang/annotations/two-annotate-forms/inline-with-cold.hd|lang/annotations/two-annotate-forms/inline-twice.hd
use std.meta.{cold, inline}

trait Step:
    @cold  # error: invalid-inline-decorator
    fn step(self, x: i32) -> i32

@inline(.Sometimes)  # error: invalid-inline-decorator
fn twice(x: i32) -> i32:
    x * 2

@cold
@inline(.Never)  # error: invalid-inline-decorator
fn fail(code: i32) -> string:
    "failed with $code"

@inline
@inline(.Never)  # error: duplicate-fact
fn thrice(x: i32) -> i32:
    x * 3
```

An `@inline` or `@cold` line before any other target, such as a struct, is a
`decorator-target-kind` error, because `InlineHint` and `Cold` carry
`@annotate(.Fn, .Method)`, by [`annot.target.limit.kind-error`](#r-annot.target.limit.kind-error).

> **Why.** A table call is one V8 does not inline, so `@cold` keeps a rare
> path out of a hot caller's code in both compilers. The decorators are
> compiler decorators, not values, because an ordinary value changes
> nothing by [`annot.decorator.attach.v2`](#r-annot.decorator.attach.v2).

#### Auto-Closing Functions

`@auto_closing` marks a function whose direct statement calls register their
results for cleanup:

```text complete lang/control-flow/auto-closing-calls/auto-closing-lifo.hd
use std.ops.{AutoClosing, Disposable}

struct Guard:
    id: i32

impl Disposable for Guard:
    fn dispose(&mut self) -> void:
        pass

impl AutoClosing for Guard:
    pass

@auto_closing
fn guard(id: i32) -> Guard:
    Guard { id: id }
```

1. r[annot.auto-closing.compiler-decorator] `auto_closing` is a compiler-known prefix decorator. `auto_closing` is not a value, needs no import, and attaches no fact.
2. r[annot.auto-closing.target] A bare `@auto_closing` line, without value or type arguments, precedes only a module-level function. Any other spelling or target for `@auto_closing` is an error. Error: `decorator-target-kind`.
3. r[annot.auto-closing.duplicate] A module-level function has at most one `@auto_closing` line. Error: `duplicate-fact`.
4. r[annot.auto-closing.result] The function's result type must implement `std.ops.AutoClosing`. Error: `unsatisfied-trait-bound`.
5. r[annot.auto-closing.registration] The decorator does not wrap or run the function. A direct statement call registers its result by [Auto-Closing Calls](06-control-flow.md#auto-closing-calls).

```text mixed lang/annotations/two-annotate-forms/auto-closing-result-not-marker.hd
@auto_closing
fn count() -> i32:  # error: unsatisfied-trait-bound
    1
```

> **Why.** Matching `AutoClosing` and `@auto_closing` makes the registration
> convention visible and searchable at both the result type and its producer.

#### Must-Use Declarations

`@must_use` marks a type whose values, or a function whose results, must
not be discarded, optionally with a message for the diagnostic:

```text complete lang/annotations/two-annotate-forms/must-use-declarations.hd
@must_use("add it to the scene with add(...)")
struct Node:
    id: i32

@must_use
fn area(width: i32, height: i32) -> i32:
    width * height

fn demo() -> i32:
    _ := Node { id: 1 }  # valid: an explicit discard
    area(2, 3)
```

1. r[annot.must-use.compiler-decorator] `must_use` is a compiler-known prefix decorator. `must_use` is not a value, needs no import, and attaches no fact.
2. r[annot.must-use.target] A `@must_use` line precedes only a module-level function, a struct, or an enum. Before any other item or member it is an error. Error: `decorator-target-kind`.
3. r[annot.must-use.argument] A `@must_use` line is bare or has one argument, a string literal without interpolation: its message. Any other spelling is an error. Error: `decorator-target-kind`.
4. r[annot.must-use.duplicate] A declaration has at most one `@must_use` line. Error: `duplicate-fact`.
5. r[annot.must-use.meaning] Discarding a value of a `@must_use` type, or the result of a call of a `@must_use` function, is an error by [Must-Use Values](06-control-flow.md#must-use-values).

```text mixed lang/annotations/two-annotate-forms/must-use-on-a-trait.hd|lang/annotations/two-annotate-forms/must-use-with-a-non-string-argument.hd
@must_use  # error: decorator-target-kind
trait Shape:
    fn area(&self) -> i32

@must_use(404)  # error: decorator-target-kind
struct Response:
    status: i32
```

> **Why.** As in Rust, the type that must be used and the function whose
> result must be used each declare it. Thus std's `Result` gets the rule from
> its declaration like any user type.

#### Lifecycle Marks

`@deprecated` marks an API that is going away and `@experimental` one that
may still change, each optionally with a message:

```text complete lang/annotations/two-annotate-forms/lifecycle-marks.hd
@deprecated("use pkg.text2")

## Text helpers.

@deprecated("call `slug` instead")
pub fn slugify(title: string) -> string:
    title

@experimental
pub struct Draft:
    pub body: string
    @deprecated
    pub legacy: string

@deprecated("renamed to `Draft`")
pub type Sketch = Draft

pub enum Mode:
    Fast
    @experimental("may be renamed")
    Exact

@deprecated
pub let LIMIT: i32 = 10
```

1. r[annot.lifecycle.compiler-decorator] `deprecated` and `experimental` are compiler-known prefix decorators. They are not values, need no import, and attach no fact.
2. r[annot.lifecycle.targets] A `@deprecated` or `@experimental` line may precede a module-level function, struct, enum, newtype, transparent alias, trait, or `let` binding. It may also precede a method, an enum variant, and a field of a struct or a variant. Placing either lifecycle decorator on any other item or member is an error. Error: `decorator-target-kind`.
3. r[annot.lifecycle.trait-impl] A method of a trait implementation takes no lifecycle mark, because a call reaches the trait's method. A mark there is an error. Error: `decorator-target-kind`.
4. r[annot.lifecycle.module] A `@deprecated` or `@experimental` line that is the first line of a module's source file marks the module. It is never a decorator of the declaration after it.
5. r[annot.lifecycle.argument] A lifecycle line is bare or has one argument, a string literal without interpolation: its message. Any other lifecycle line spelling is an error. Error: `decorator-target-kind`.
6. r[annot.lifecycle.duplicate] A target has at most one `@deprecated` line and at most one `@experimental` line. Error: `duplicate-fact`.
7. r[annot.lifecycle.alias] A mark on a transparent alias marks the alias's name, not its target type. The two stay one type.
8. r[annot.lifecycle.own] A mark covers only its own target. The members of a marked type or trait, the items of a marked module, and the implementations of a marked trait are not marked.
9. r[annot.lifecycle.meaning] A mark changes neither a program's typing nor its behavior.
10. r[annot.lifecycle.interface] A mark and its message are part of its target's declaration, which other packages read.

```text mixed lang/annotations/two-annotate-forms/lifecycle-on-an-implementation.hd|lang/annotations/two-annotate-forms/lifecycle-on-a-trait-implementation-method.hd|lang/annotations/two-annotate-forms/lifecycle-with-a-number.hd|lang/annotations/two-annotate-forms/lifecycle-twice.hd
struct Tool:
    name: string

trait Named:
    fn name(self) -> string

@deprecated  # error: decorator-target-kind
impl Tool:
    fn label(self) -> string:
        self.name

impl Named for Tool:
    @deprecated  # error: decorator-target-kind
    fn name(self) -> string:
        self.name

@deprecated(404)  # error: decorator-target-kind
fn old() -> void:
    pass

@experimental
@experimental  # error: duplicate-fact
fn draft() -> void:
    pass
```

> **Why.** As in Rust, each marked item says so itself, so a reader sees the
> mark where the item is declared. Documentation, completion and search
> read the same mark.

See also: [`cli.lint.deprecated`](../cli/command-line.md#r-cli.lint.deprecated),
which reports each use of a `@deprecated` target.

#### Literal Defaults

`@literal_default` marks the implementation whose target a type takes when
a trait is all that is known of it. The standard library marks `List` and `Map`, so a list
or map literal with no expected type is one:

```hd complete
trait Shape:
    fn make() -> Self
    fn area(&self) -> i32

struct Square:
    side: i32

@literal_default
impl Shape for Square:
    fn make() -> Square:
        Square { side: 3 }

    fn area(&self) -> i32:
        self.side * self.side

fn measure[S < Shape](shape: S) -> i32:
    shape.area()

fn demo() -> i32:
    measure(Shape.make())  # a `Square`: only `Shape` is known
```

1. r[annot.literal-default.compiler-decorator] `literal_default` is a compiler-known prefix decorator. `literal_default` is not a value, needs no import, and attaches no fact.
2. r[annot.literal-default.target] A `@literal_default` line precedes only a trait implementation. Using `@literal_default` on any other item or member is an error. Error: `decorator-target-kind`.
3. r[annot.literal-default.form] The line is bare, and the implementation is a written one, not a template, derivation or delegation. Error: `invalid-literal-default`.
4. r[annot.literal-default.module] The implementation is in the module that declares its trait, so a trait's owner chooses its default. Error: `invalid-literal-default`.
5. r[annot.literal-default.one] A trait has at most one `@literal_default` implementation. Error: `invalid-literal-default`.
6. r[annot.literal-default.fallback] Suppose inference has only pending trait bounds for a type. Consider the traits among them with a `@literal_default` implementation. If these traits name a single default, use its target and infer its parameters. This happens at the end of the body or earlier upon member selection on a value of that type. Different defaults decide nothing. Error: `cannot-infer-type`.
7. r[annot.literal-default.use] A [list](05-expressions.md#r-expr.list.builder.default) or [map](05-expressions.md#r-expr.map.builder.default) literal with no expected type is its literal trait's default at once.

```text mixed lang/annotations/literal-defaults/a-literal-default-with-an-argument.hd
trait Unit:
    fn unit() -> Self

@literal_default(i32)  # error: invalid-literal-default
impl Unit for i32:
    fn unit() -> i32:
        1
```

> **Why.** Haskell's `default` declarations and Swift's literal protocols
> give an otherwise ambiguous type a declared choice. The marker sits on
> one implementation in the trait's own module, so a type has at most one
> default and a dependency cannot change it.

#### Build-Profile Bodies

`@cfg(.Debug)` and `@cfg(.Release)` give one callable two checked bodies:

```text mixed lang/annotations/two-annotate-forms/cfg-pair.hd|lang/annotations/two-annotate-forms/cfg-missing-profile.hd|lang/annotations/two-annotate-forms/cfg-ordinary-beside-configured.hd|lang/annotations/two-annotate-forms/cfg-duplicate-profile.hd|lang/annotations/two-annotate-forms/cfg-signature-mismatch.hd|lang/annotations/two-annotate-forms/cfg-inactive-body-checked.hd
@cfg(.Debug)
fn require[F < Fn() -> bool](condition: F) -> void:
    if !condition():
        panic("requirement failed")

@cfg(.Release)
fn require[F < Fn() -> bool](condition: F) -> void:
    pass
```

1. r[annot.cfg.compiler-decorator] `cfg` is a compiler-known prefix decorator. `cfg` is not a value, needs no import, and attaches no fact.
2. r[annot.cfg.target] A `@cfg` line precedes only a module-level function or a method with a body. Error: `invalid-cfg-declaration`.
3. r[annot.cfg.argument] A `@cfg` line takes exactly one argument, `.Debug` or `.Release`, and a declaration has one such line. Error: `invalid-cfg-declaration`.
4. r[annot.cfg.pair] If one callable declaration of a name has `@cfg`, that callable has exactly two declarations in the same scope: one `.Debug` and one `.Release`. A missing variant, a repeated profile, or an ordinary declaration beside a configured one is an error at a declaration. Error: `invalid-cfg-declaration`.
5. r[annot.cfg.signature] The two declarations have identical visibility and complete signatures after resolution, including generic parameters, which parameters have defaults, suspension, result types, and requirement rows. Error: `invalid-cfg-declaration`.
6. r[annot.cfg.checked] Every build resolves and type-checks both declarations and both bodies, including a body that its profile does not select.
7. r[annot.cfg.selection] After both bodies are checked, the selected [build profile](../cli/command-line.md#build-profiles) chooses the body used by later compilation stages. Debug and test select `.Debug`; release selects `.Release`.
8. r[annot.cfg.no-expression] No expression observes the selected profile, and a package declares no additional profile flag.

The two bodies share one function type and one package interface. Ordinary
optimization removes calls and values that the selected body does not use.

#### Step Functions

`@step` makes each call of a `!` function one durable step, whichever way
the call reaches the function:

```hd complete lang/annotations/two-annotate-forms/step-function-call-forms.hd
use std.durable.step

struct Receipt:
    id: string
    cents: i64

@step
fn charge!(order: string, cents: i64) -> Receipt:
    Receipt { id: "receipt for ${order}", cents: cents }

fn total!(order: string) -> i64:
    charge!(order, 1999).cents
```

1. r[annot.step.recognized] The compiler recognizes `std.durable.step` by its qualified name, through an alias, a re-export, or a module path. A decorator line that calls it, or names it bare by [`annot.decorator.bare-call-defaults`](#r-annot.decorator.bare-call-defaults), is an `@step` line.
2. r[annot.step.function] A module-level function or a method with an `@step` line is a **step function**. The line attaches its `std.durable.Step` value as any decorator does.
3. r[annot.step.suspends] A step function must be a `!` function. Error: `invalid-step-function`.
4. r[annot.step.body-own] A step function must have a body of its own. An `@step` line before a trait requirement without a default body, or before an `@intrinsic` declaration, is an error. Error: `invalid-step-function`.
5. r[annot.step.body] A step function's body is checked and runs as the call `std.durable.step_do!(NAME): BODY`. Here `NAME` is its name and `BODY` its written body as a trailing block. So every call of the function runs the step, a call through a function value or a generic bound included.
6. r[annot.step.return] `return` and `?` in the body leave that block, by [`fn.trailing.return`](07-functions.md#r-fn.trailing.return), and its value is the function's result.
7. r[annot.step.name] A step function's name joins with `.` its module's path, for a method its type's or trait's name, and its own name. The module's path is spelled as its declarations print, by [`trait.typeid.name.package`](09-traits.md#r-trait.typeid.name.package) and [`trait.typeid.name.single-file`](09-traits.md#r-trait.typeid.name.single-file). A method `charge` of `Cart` in module `orders` of package `shop` is named `shop.orders.Cart.charge`.
8. r[annot.step.wire] Each parameter of a step function, its receiver included, and its result type must implement `Wire`, whether the body uses the parameter or not. A parameter that does not is an error at the parameter, and a result type that does not is an error at the `@step` line. Error: `unsatisfied-trait-bound`.
9. r[annot.step.captures] The body is a `Wire` crossing closure whose captures are the parameters, so [Capture Mode](07-functions.md#capture-mode) applies. A body that assigns a parameter, or changes one in place, is an error. Error: `crossing-capture-written`.

```text mixed lang/annotations/two-annotate-forms/step-on-requirement.hd|lang/annotations/two-annotate-forms/step-not-suspending.hd|lang/annotations/two-annotate-forms/step-parameter-not-wire.hd|lang/annotations/two-annotate-forms/step-writes-parameter.hd
use std.durable.step

struct Pen:
    ink: *mut i32

trait Job:
    @step  # error: invalid-step-function
    fn run!(self) -> i32

@step  # error: invalid-step-function
fn plain(n: i32) -> i32:
    n

@step
fn write!(pen: Pen) -> i32:  # error: unsatisfied-trait-bound
    1

@step
fn count!(mut n: i32) -> i32:
    n += 1  # error: crossing-capture-written
    n
```

An `@step` line before any other target, such as a struct, is a
`decorator-target-kind` error, because `Step` carries
`@annotate(.Fn, .Method)`, by [`annot.target.limit.kind-error`](#r-annot.target.limit.kind-error).

> **Why.** Rewriting the definition, not each call, makes every call path
> a step, including the ones a call-site rewrite would miss. `NAME` is the
> function's path, so it is the same in every run of one build, and two
> step functions never share one by accident.

See also: [Steps](../std/durable.md#steps) defines what `step_do!` does
in and out of a durable run.

### Function Facts

`facts_of(f)` returns the values that decorators attach to the
module-level function `f`, as a [`Facts`](#r-annot.structure.reference-facts)
value:

```text complete lang/annotations/two-annotate-forms/facts-of-read.hd
use std.meta.facts_of

struct Route:
    path: string

fn route(path: string) -> Route:
    Route { path: path }

@route("/users")
fn list_users() -> string:
    "[]"

fn users_path() -> string:
    match facts_of(list_users).find::[Route]():
        .Some(found) => found.path
        .None => ""
```

1. r[annot.facts-of.declared] `std.meta` declares the compiler intrinsic `facts_of`. It is not a prelude name, so code imports it, as in `use std.meta.facts_of`. Its signature is `pub fn facts_of[F](f: F) -> Facts`.
2. r[annot.facts-of.target] A use of `facts_of` must be a direct call whose one argument names a module-level function declaration. The name may go through a module qualifier or a `use` import. The argument is not evaluated.
3. r[annot.facts-of.result.compiler-decorators.v2] The call returns a `Facts` that holds the values attached to that function, in source order. Missing or extra arguments follow the ordinary call rules. Compiler decorators attach no value, so the result leaves out `@derive`, `@error`, `@from`, `@source`, `@intrinsic`, `@annotate`, `@num_suffix`, `@str_prefix`, `@inline`, `@cold`, `@auto_closing`, and `@cfg` lines.
4. r[annot.facts-of.target.error] Any other argument is an error. That covers a closure, a local binding, a parameter, a method, a field access, a call, a type, and a non-function binding. So is `facts_of` used as a value. Error: `invalid-facts-of-target`. `invalid-facts-of-target` covers only an argument that resolves to something other than a module-level function.
5. r[annot.facts-of.target.unresolved] An argument that names nothing reports the error that the same name reports anywhere else, because name resolution fails first. A name that is not defined is `unknown-name`, a module member that its module does not declare is `unknown-import` by [`expr.name.qualified.missing`](05-expressions.md#r-expr.name.qualified.missing). Using `Type::name` where the type has no member `name` is `unknown-method`.

```text mixed lang/annotations/two-annotate-forms/facts-of-local-binding.hd|lang/annotations/two-annotate-forms/facts-of-closure.hd|lang/annotations/two-annotate-forms/facts-of-an-unknown-name-is-unknown.hd
use std.meta.facts_of

fn get_user(id: string) -> string: id

handler := get_user
handler_facts := facts_of(handler)  # error: invalid-facts-of-target
closure_facts := facts_of(fn(id: string) -> string: id)  # error: invalid-facts-of-target
missing_facts := facts_of(get_usr)  # error: unknown-name
```

> **Why.** A function has no `Structure`, so its values need a read of
> their own. Typing it as `Facts` reuses the lookup that templates use for
> types, members, and variants.

See also: [Prefix Decorators](#prefix-decorators), [Facts](#facts).

### Member Metadata

Member metadata is written on the member with `@value` lines, or away
from the declaration in a
[derivation block with no trait](#derivation-blocks-with-no-trait):

```text fragment lang/annotations/two-annotate-forms/annotations.hd
use std.meta.Structure

struct User:
    display_name: string

impl User by Structure:
    display_name = [min_len(1), max_len(80)]
```

A derivation block with no trait writes metadata for a struct's fields
or an enum's variants. A function has no derivation block, so parameter metadata is
written only with `@value` on the parameter.

1. r[annot.metadata.places] Write field or variant metadata with `@value` lines on the member and member lines in the type's traitless derivation block.
2. r[annot.metadata.params-at-only] Parameter metadata, including a payload parameter's, is written only with `@value` lines on the parameter.
3. r[annot.metadata.reference-storage] Member metadata and parameter metadata are stored as shared references in `List[*dyn Inspectable]`.
4. r[annot.metadata.value] Any value that a global may hold may be attached to any item or member; no marker trait is required. Only a fact type's [target kinds](#target-kinds) limit where it goes.
5. r[annot.metadata.eval-as-fact] Each metadata expression is evaluated as a [fact expression](#r-annot.fact.eval.lazy) is, and under the same [`block_on` ban](#r-annot.fact.block-on.direct-call).
6. r[annot.metadata.duplicate] Two metadata values of one concrete type on one member, variant, or parameter are an error, reported on the later value. Error: `duplicate-fact`.

One member or parameter must not contain two metadata values with the same
concrete type.

Metadata objects are ordinary values. Constructors and helper functions are
equivalent ways to make them:

```text complete lang/annotations/two-annotate-forms/annotations.hd
struct MaxLen:
    value: i32

fn max_len(value: i32) -> MaxLen: MaxLen { value: value }
```

The language does not check that a metadata value suits its member's type,
unless its type opts in as a [typed fact type](#member-typed-facts).
Otherwise the code that reads the value checks it.

> **Note.** `arbitrary.with` opts in, so a generator of the wrong type is
> an error at its decorator, as
> [`std-testing.arbitrary.with.checked-bound`](../std/testing.md#r-std-testing.arbitrary.with.checked-bound)
> states in the stdlib tier.

Reusable compositions are ordinary values or lists, not new language syntax:

```text fragment lang/annotations/two-annotate-forms/annotations.hd
use std.meta.Inspectable

let email_metadata: List[*dyn Inspectable] = [
    box(min_len(3)),
    box(max_len(320)),
    box(contains("@")),
]
```

Different concrete metadata types coexist in one `List[*dyn Inspectable]`. A member
line may name a clone of such a list, as `email = email_metadata.clone()`,
since its right side is [any list-typed expression](#r-annot.line.right-typed).

### Target Kinds

A fact type may limit the kinds of target that its values attach to, with
the standard `@annotate` decorator:

```text mixed lang/annotations/two-annotate-forms/decorator-target-kind.hd
use std.meta.annotate

@annotate(.Field)
struct MaxLen:
    value: i32

fn max_len(value: i32) -> MaxLen:
    MaxLen { value: value }

struct Profile:
    @max_len(80)
    name: string

@max_len(3)  # error: decorator-target-kind
fn greet() -> string:
    "hi"
```

`std.meta` declares the kinds and the limiting fact type:

```text type-fragment
pub enum Target:
    Fn
    Data
    Enum
    Newtype
    Field
    Variant
    Param
    Trait
    Impl
    Method

@annotate(.Data, .Enum)
pub struct Annotate:
    pub kinds: List[Target]

pub fn annotate[T = *dyn Any](kinds...: List[Target]) -> Annotate:
    Annotate { kinds: kinds }
```

Each target has one kind:

| Rule | Target | Kind |
| --- | --- | --- |
| r[annot.target.kind.fn] Function | a module-level function declaration | `.Fn` |
| r[annot.target.kind.data] Struct | a struct declaration | `.Data` |
| r[annot.target.kind.enum] Enum | an enum declaration | `.Enum` |
| r[annot.target.kind.field] Field | a named or embedded struct field, or a variant payload member | `.Field` |
| r[annot.target.kind.variant] Variant | an enum variant | `.Variant` |
| r[annot.target.kind.param] Parameter | a value parameter of a function or method | `.Param` |
| r[annot.target.kind.trait] Trait | a trait declaration | `.Trait` |
| r[annot.target.kind.impl] Implementation | an implementation, including a derivation block | `.Impl` |
| r[annot.target.kind.method] Method | a method or associated function of a trait or implementation | `.Method` |
| r[annot.target.kind.newtype-kind] Newtype | a newtype declaration | `.Newtype` |

1. r[annot.target.declarations] `std.meta` declares `Target`, `Annotate`, and `annotate`. They are not prelude names, so code imports them, as in `use std.meta.annotate`.
2. r[annot.target.limit] A struct or enum `F` whose type-level facts include an `Annotate` value limits values of type `F` to targets whose kind that value lists.
3. r[annot.target.limit.kind-error] A value of a limited type attached to a target of any other kind is an error. It is reported on the decorator or member line that attaches it. Error: `decorator-target-kind`.
4. r[annot.target.unlimited] A type without an `Annotate` fact is not limited: its values may be attached to any target, as `@"note"` may.
5. r[annot.target.recognized] The compiler recognizes `std.meta.Annotate` by its qualified name. A type of another package named `Annotate` limits nothing.
6. r[annot.target.bootstrap] `Annotate` itself carries `@annotate(.Data, .Enum)`, so an `Annotate` value may be attached only to a struct or an enum.
7. r[annot.target.kind-only.untyped] For an untyped fact type, one that is not [typed](#member-typed-facts), the compiler checks only the kind. Whether its value suits its target's type or signature is checked by the code that reads the value.

> **Note.** Only some targets have a reader in the language. User code
> reads a function's values through `facts_of`, and the values on a
> struct or enum, its fields, and its variants through typed derivation. The
> values on the other targets, such as traits, implementations, methods,
> newtypes, and parameters, are for tools.

> **Why.** Java, C#, Kotlin, and Dart check declared target kinds the
> same way. For an untyped fact, a signature check belongs to the reader,
> which knows what it needs. A [typed fact](#member-typed-facts) writes
> its check as an ordinary type, solved as a call's argument is, not in a
> separate pattern language.

See also: [Prefix Decorators](#prefix-decorators),
[Literal Suffixes](05-expressions.md#literal-suffixes).

### Member-Typed Facts

A fact type may describe the type of its target with a pattern over its
own type parameters. The simplest pattern is one parameter alone, which
stands for the whole target type. Each value is then checked against the
fact type at that target's type:

```text mixed lang/annotations/two-annotate-forms/typed-fact-bound.hd|lang/annotations/two-annotate-forms/typed-fact-value-mismatch.hd|lang/annotations/two-annotate-forms/typed-fact-generic-owner.hd
use std.meta.annotate
use std.num.Integer

@annotate::[T](.Field)
struct Fact[T]:
    value: T

fn fact[T](value: T) -> Fact[T]:
    Fact::[T] { value: value }

@annotate::[F](.Field)
struct Positive[F < Integer]: pass

fn positive[F < Integer]() -> Positive[F]:
    Positive::[F] {}

struct Account:
    @fact(5)
    a: i32
    @fact("x")  # error: type-mismatch
    b: i32
    @positive
    id: i64
    @positive  # error: unsatisfied-trait-bound
    name: string

struct Tally[T < Integer]:
    @positive
    hits: T
```

> **Note.** This heading keeps its name so that links to it stay valid.

Each attachment checks like a `let` binding of the value at the fact type
for its target:

| Target | Decorator | Checks like |
| --- | --- | --- |
| `a: i32` | `@fact(5)` | `let f: Fact[i32] = fact(5)` |
| `b: i32` | `@fact("x")` | `let f: Fact[i32] = fact("x")`, a `type-mismatch` |
| `name: string` | `@positive` | `let f: Positive[string] = positive()`, where `Positive[string]` breaks `F < Integer` |
| `hits: T` in `Tally[T < Integer]` | `@positive` | `let f: Positive[Integer] = positive()`, where `Integer` is one fixed type that implements `Integer` |

The check has three steps:

| Step | What it does | Rules |
| --- | --- | --- |
| 1 | Makes the target's type monomorphic | [`annot.typed-fact.monomorphic`](#r-annot.typed-fact.monomorphic) |
| 2 | Infers the pattern's parameters from that type, as a call infers them from its one argument | [`annot.typed-fact.infer`](#r-annot.typed-fact.infer) |
| 3 | Checks the value at the fact type with the inferred arguments | [`annot.typed-fact.check`](#r-annot.typed-fact.check) |

1. r[annot.typed-fact.declare] A struct or enum whose `@annotate` decorator writes a type argument, as in `@annotate::[T](.Field)`, is a **typed fact type**. The compiler recognizes `std.meta.annotate` by its qualified name and reads that argument.
2. r[annot.typed-fact.pattern] That type argument is the fact type's **pattern**, a type over the fact type's own type parameters, such as `T`, `List[T]`, or `fn(T) -> R`. It describes the type of each target that the fact type's values attach to.
3. r[annot.typed-fact.pattern.scope] Names in the pattern see the fact type's type parameters, as the fact type's own fields do.
4. r[annot.typed-fact.pattern.trivial] A pattern that is one of those parameters alone, as `T` in `@annotate::[T](.Field)`, is a **trivial pattern**. That parameter is the fact type's **target parameter**, and it is inferred as the target's whole type.
5. r[annot.typed-fact.pattern.concrete] A pattern that mentions none of the fact type's parameters, as `i32` in `@annotate::[i32](.Field)`, is valid. A value of that fact type attaches only to a target of that type, and any other target is an error. Error: `type-mismatch`.
6. r[annot.typed-fact.untyped.reference-values] A fact type whose `annotate` type argument is the default `*dyn Any`, as in `@annotate(.Field)`, is an **untyped fact type**. Its values stay unchecked, as [Member Metadata](#member-metadata) states.
7. r[annot.typed-fact.untyped.no-annotate] A fact type without an `Annotate` fact is untyped too.
8. r[annot.typed-fact.targets] A value of a typed fact type may be attached only to a field or a module-level function. A field is a named or embedded struct field, or a payload member. Error: `decorator-target-kind`.
9. r[annot.typed-fact.declared-type] A target's type is the type written on the field, so for `hits: *mut Counter` it is `*mut Counter`. A function's type is its signature as a function type, with its `!` and requirement row, as in `fn(i32) -> string`.
10. r[annot.typed-fact.monomorphic] For the check, a target's type is made monomorphic. Each type parameter it mentions, of a generic function or of a field's owner, is written as its bound, and an unbounded one as `Any`.
11. r[annot.typed-fact.monomorphic.bound] There, a bound such as `Integer` or `Integer & Display` stands for one fixed type that satisfies it, the same at each mention. It is not a `dyn` type, so any bound is valid there.
12. r[annot.typed-fact.infer] The fact type's parameters that the pattern mentions are inferred as if the monomorphic target type were the one argument of a call to `infer[P](annotatee: Q)`. Here `P` is the fact type's type-parameter list with its bounds, and `Q` is the pattern.
13. r[annot.typed-fact.infer.call] That call follows the ordinary rules for a call that infers its type arguments, by [`fn.generic.call-list`](07-functions.md#r-fn.generic.call-list) and [`types.generic.infer`](04-type-system.md#r-types.generic.infer). A function target passes as a function value does, by [`fn.type.named-value`](07-functions.md#r-fn.type.named-value) and [`fn.type.declared-variance`](07-functions.md#r-fn.type.declared-variance).
14. r[annot.typed-fact.infer.suspending] So a suspending function does not match a pattern written with `fn`, such as `fn(T) -> R`. It could not be passed to a parameter of that type either. Its `fn!` type is a `SuspendFn`, and the pattern is an `Fn`, by [`fn.type.ctor.sugar`](07-functions.md#r-fn.type.ctor.sugar).
15. r[annot.typed-fact.infer.row] Likewise, a function with a requirement row does not match a pattern whose row is empty, such as `fn(T) -> R`, by [`req.row.subsume.missing`](11-requirements-and-suspension.md#r-req.row.subsume.missing).
16. r[annot.typed-fact.infer.mismatch] A target whose type does not fit the pattern is an error, as an `i32` field or a two-parameter function is under `fn(T) -> R`. Error: `type-mismatch`.
17. r[annot.typed-fact.check.bounds] An inferred argument that breaks the bound of its parameter, as `string` breaks `F < Integer` in `Positive[F < Integer]`, is an error, by [`trait.bound.unsatisfied`](09-traits.md#r-trait.bound.unsatisfied). Error: `unsatisfied-trait-bound`.
18. r[annot.typed-fact.check] A decorator or member-line element `v` whose type constructor is a typed fact type `D` then checks like `let f: D[A] = v`. `A` holds, in the order of `D`'s type parameters, the inferred arguments and a `_` for each parameter the pattern does not mention. Error: `type-mismatch`.
19. r[annot.typed-fact.check.optional-payload] Suppose a field has type `T?` and a typed fact value gets its type independently of the field's expected type. The fact may match the payload `T` when that match produces the value's fact type. Otherwise it matches the whole `T?` as usual. A value already typed `D[i32]` can therefore annotate `i32?`. A builder whose type parameter comes only from its field context keeps the whole optional type. This payload alternative excludes function targets.
20. r[annot.typed-fact.check.other-params] Each type parameter of `D` that the pattern does not mention is inferred from `v` as a `_` slot is, by [`fn.generic.placeholder.solve`](07-functions.md#r-fn.generic.placeholder.solve), [`.default`](07-functions.md#r-fn.generic.placeholder.default), and [`.unsolved`](07-functions.md#r-fn.generic.placeholder.unsolved). Error: `cannot-infer-type`.
21. r[annot.typed-fact.check.inferred] Type arguments in `v` are inferred from that expected type, by [`fn.type.generic.argument.sources`](07-functions.md#r-fn.type.generic.argument.sources), as in any such binding.
22. r[annot.typed-fact.check.reported] Every error of the inference and the check is reported on the decorator or member line.
23. r[annot.typed-fact.read] A template reads such a fact typed, through the field's handle, as [`annot.handle.fact.pattern`](#r-annot.handle.fact.pattern) states.

> **Note.** In `@annotate(.Field)`, nothing solves `T`, since neither
> `kinds` nor `Annotate` mentions it. So `T` takes its default `Any`, by
> the ordinary rule [`types.generic.default.fill`](04-type-system.md#r-types.generic.default.fill).

A fact type may have type parameters that its pattern does not mention. In
this example, `@range(0, 100, "percent")` on `level: i32` checks like a
binding at `Range[i32, G]`, with `G` solved from the value as `string`.
`Port`'s pattern `i32` mentions no parameter, so a `Port` value attaches
only to an `i32` target:

```text mixed lang/annotations/two-annotate-forms/typed-fact-other-params.hd|lang/annotations/two-annotate-forms/typed-fact-concrete-pattern.hd|lang/annotations/two-annotate-forms/typed-fact-concrete-pattern-mismatch.hd
use std.meta.annotate

@annotate::[F](.Field)
struct Range[F, G]:
    low: F
    high: F
    unit: G

fn range[F, G](low: F, high: F, unit: G) -> Range[F, G]:
    Range::[F, G] { low: low, high: high, unit: unit }

struct Reading:
    @range(0, 100, "percent")
    level: i32

@annotate::[i32](.Field)
struct Port:
    number: i32

fn port(number: i32) -> Port:
    Port { number: number }

struct Server:
    @port(8080)
    listen: i32
    @port(9090)  # error: type-mismatch
    admin: i64
```

A function target checks against its signature's function type. In this
example, `@handler` on `count` checks like
`let f: Handler[fn(i64) -> i64] = handler()`:

```text mixed lang/annotations/two-annotate-forms/typed-fact-function.hd|lang/annotations/two-annotate-forms/typed-fact-function-suspending.hd
use std.meta.annotate

@annotate::[F](.Fn)
struct Handler[F]: pass

fn handler[R]() -> Handler[fn(i64) -> R]:
    Handler::[fn(i64) -> R] {}

@handler
fn count(id: i64) -> i64:
    id

@handler
fn wrap[T](id: i64) -> List[T]:
    []

@handler  # error: type-mismatch
fn later!(id: i64) -> i64:
    id
```

The generic `wrap` has the monomorphic type `fn(i64) -> List[*dyn Any]`, where
`Any` is one fixed type, so its line is
`let f: Handler[fn(i64) -> List[*dyn Any]] = handler()`. Likewise
`fn ms[M < Integer, R](n: M) -> R` has the type `fn(Integer) -> Any`.
`later` is a `fn!`, so `Handler[fn!(i64) -> i64]` does not match
`handler`'s result.

> **Note.** Writing each parameter as a fixed type that meets its bounds
> is the same as checking the line inside the declaration's own generic
> scope. There, too, each parameter is an abstract type with its bounds.

A pattern may take the target's type apart. In this example, `@fn_fact`
on `ms` infers `T = i32` and `R = Duration`, as a call
`infer(ms)` would for `fn infer[T < Num, R](annotatee: fn(T) -> R)`. The
value then checks like `let f: FnFact[i32, Duration] = fn_fact()`:

```text mixed lang/annotations/two-annotate-forms/typed-fact-fn-pattern.hd|lang/annotations/two-annotate-forms/typed-fact-fn-pattern-arity.hd|lang/annotations/two-annotate-forms/typed-fact-fn-pattern-bound.hd|lang/annotations/two-annotate-forms/typed-fact-fn-pattern-suspending.hd|lang/annotations/two-annotate-forms/typed-fact-fn-pattern-field.hd
use std.meta.annotate
use std.num.Num

@annotate::[fn(T) -> R](.Fn, .Field)
struct FnFact[T < Num, R]: pass

fn fn_fact[T < Num, R]() -> FnFact[T, R]:
    FnFact::[T, R] {}

struct Duration:
    millis: i32

@fn_fact
fn ms(n: i32) -> Duration:
    Duration { millis: n }

@fn_fact  # error: type-mismatch
fn span(low: i32, high: i32) -> Duration:
    Duration { millis: high - low }

@fn_fact  # error: unsatisfied-trait-bound
fn named(label: string) -> Duration:
    Duration { millis: 0 }

@fn_fact  # error: type-mismatch
fn later!(n: i32) -> Duration:
    Duration { millis: n }

struct Meter:
    @fn_fact  # error: type-mismatch
    count: i32
```

| Target | Its type | Step 2 |
| --- | --- | --- |
| `ms` | `fn(i32) -> Duration` | `T = i32` and `R = Duration`, so the value checks at `FnFact[i32, Duration]` |
| `span` | `fn(i32, i32) -> Duration` | no match, since `fn(T)` takes one parameter: `type-mismatch` |
| `named` | `fn(string) -> Duration` | `T = string`, which breaks `T < Num`: `unsatisfied-trait-bound` |
| `later` | `fn!(i32) -> Duration` | no match, since a `SuspendFn` is not an `Fn`: `type-mismatch` |
| `count` | `i32` | no match, since `i32` is not a function type: `type-mismatch` |

> **Why.** A fact type then accepts exactly what a function with the
> pattern as its parameter type would accept. The reader needs no rule
> beyond the ordinary call.

> **Why.** A fact that holds a function of the member's type, such as a
> test generator, can then be checked where it is written. It need not
> wait for a test's first run. Facts that hold plain settings need no
> check, so the
> check is opt-in. The check is an ordinary call and an ordinary binding,
> so a fact's pattern and its own signature, such as `num_suffix`'s, state
> every shape constraint.

> **Note.** The pattern is a decorator's type argument rather than a
> keyword on a type parameter, so the grammar does not change.

## Grammar

Metadata has no declaration form of its own. Decorator lines are
`decorator_line` in the [Annotations grammar](02-grammar.md#annotations). A
derivation block with no trait is an `impl_decl` with `by` and no `for`, and
its members are `derivation_line`s, as
[Traits And Implementations](02-grammar.md#traits-and-implementations)
defines:

```ebnf
impl_decl = "impl", [ generic_params ], impl_header_types,
            [ "by", identifier ],
            ( NEWLINE
            | ":", NEWLINE, INDENT,
              impl_member, { impl_member }, DEDENT )
            ;
```

## Typed Derivation

**Typed derivation** implements a library's trait for a struct or enum
from the type's members. The library writes the implementation once, as a
template over the compiler-generated `Structure` trait. A type opts in with
`@derive`, and configures the result with facts.

```text fragment lang/annotations/typed-derivation/typed-derivation.hd
@derive(Encode, Keys)
@style(prefix="user_")
struct User:
    id: i64
    @rename("mail")
    email: string
    nickname: string = ""
```

1. r[annot.derive.definition] Typed derivation implements a trait for a struct or enum from the type's members, through the trait's template.
2. r[annot.derive.supplied] The compiler supplies only `Structure`, the handle constants, and the generated `walk`, `describe`, and `build` bodies.
3. r[annot.derive.library] Templates, walkers, describers, sources, and facts are ordinary library code.

> **Why.** The compiler generates one statically typed traversal per type.
> Every format, comparison, or schema is library code over it, so the
> language needs no macro system and no per-library compiler support.

See also: [Derived Implementations](09-traits.md#derived-implementations).

### Opting In

`@derive(...)` lists the traits a declaration derives.

1. r[annot.derive.opt-in] `@derive(...)` is the only form that creates a derived implementation from a declaration.
2. r[annot.derive.accepted] It accepts any trait that has a [template](#templates), the comparison traits of [Derived Implementations](09-traits.md#derived-implementations) included.
3. r[annot.derive.means] For a trait `X` with a template, `@derive(X)` before a struct or enum `T` means exactly the derivation block `impl X for T by Structure` with an empty body. A newtype derives through its base type instead, as [Derived Newtypes](09-traits.md#derived-newtypes) defines.
4. r[annot.derive.no-use] `@derive(X)` needs no `use` of `Structure`. The import is needed only where code writes `by Structure`, as [`annot.block.structure-use`](#r-annot.block.structure-use) states.
5. r[annot.derive.other] Any other trait in a `@derive` list is an error, reported on the `@derive` line. Error: `underivable-trait`.
6. r[annot.derive.error-trait] `Error` has no template, so `@derive(Error)` is an error. Error: `underivable-trait`.
7. r[annot.derive.facts-only] Every other decorator only attaches information: a configuration decorator such as `@style(prefix="user_")` attaches a fact and creates no implementation.
8. r[annot.derive.overlap] Listing a trait in `@derive` and also writing a derivation block for it on the same type is an error, reported on the block. Error: `overlapping-impl`.
9. r[annot.derive.unknown] A name in a `@derive` list that resolves to nothing is an error, reported on the `@derive` line. Error: `unknown-trait`.

```text error-fragment lang/annotations/typed-derivation/opting-in/derive-error-trait.hd|lang/annotations/typed-derivation/opting-in/derive-and-block-overlap.hd|lang/annotations/typed-derivation/opting-in/derive-unknown-trait.hd
use std.error.Error
use std.meta.Structure

@derive(Error)  # error: underivable-trait
enum LoadError:
    Missing

@derive(Sortable)  # error: unknown-trait
struct Coord:
    x: i64

@derive(Show)
struct Point:
    x: i64

impl Show for Point by Structure:  # error: overlapping-impl
    x = []
```

> **Note.** An error type uses the separate `@error` intrinsic, as
> [Error Derivation](#error-derivation) defines.

### The `std.meta` Module

The module `std.meta` declares the derivation protocol. The compiler
supplies every body written `pass`:

```text type-fragment
pub trait Structure:
    fn facts() -> Facts
    fn name() -> string
    fn walk[W < Walker[Self, 's], 's](&'s self, w: &mut W) -> Result[void, W::Error]
    fn describe[D < Describer[Self]](d: &mut D) -> Result[void, D::Error]
    fn build[S < Source[Self]](s: &mut S) -> Result[Self, S::Error]

pub struct Member:
    pub name: string
    pub position: usize
    pub facts: Facts
    pub doc: string?
    pub embedded: bool
    pub positional: bool
    pub self_ref: SelfRef

pub struct VariantInfo:
    pub name: string
    pub index: usize
    pub facts: Facts
    pub doc: string?
    pub type_doc: string? = .None
    pub of_data: bool
    pub positional: usize = 0
    pub named: usize = 0
    pub included_positional: usize = 0
    pub shared: List[(string, *dyn Any)]
    pub self_ref: SelfRef

pub enum SelfRef:
    Absent
    Optional
    Required

pub type Field[S, F] = *FieldRecord[S, F]

pub struct FieldRecord[S, F]:
    pub info: Member

impl[S, F] FieldRecord[S, F]:
    pub fn get['a](&self, s: &'a S) -> &'a F: pass
    pub fn has_default(&self) -> bool: pass
    pub fn default(&self) -> F?: pass
    pub fn fact[M](&self) -> M?: pass

pub type Variant[S] = *VariantRecord[S]

pub struct VariantRecord[S]:
    pub info: VariantInfo

impl[S] VariantRecord[S]:
    pub fn holds(&self, s: &S) -> bool: pass

pub type Members[S] = *MembersRecord[S]

pub struct MembersRecord[S]:
    pub infos: List[Member]

impl[S] MembersRecord[S]:
    pub fn at(&self, position: usize) -> Key[S]?: pass
    pub fn find(&self, matches: fn(Member) -> bool) -> Key[S]?: pass
    pub fn id(&self) -> usize: pass

pub type Key[S] = *KeyRecord[S]

pub struct KeyRecord[S]:
    pub info: Member

pub trait Walker[S, 's]:
    type Error
    fn data_variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]:
        self.variant(v)
    fn variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn data_member[F](&mut self, h: Field[S, F], value: &'s F) -> Result[void, Self::Error]:
        self.member(h, value)
    fn member[F](&mut self, h: Field[S, F], value: &'s F) -> Result[void, Self::Error]
    fn rest[T](&mut self, h: Field[S, List[T]], items: &'s List[T]) -> Result[void, Self::Error]: pass

pub trait Describer[S]:
    type Error
    fn variant(&mut self, v: Variant[S]) -> Result[void, Self::Error]
    fn member[F](&mut self, h: Field[S, F]) -> Result[void, Self::Error]

pub trait Source[S]:
    type Error
    fn data_variant(&mut self, choice: Variant[S]) -> Result[Variant[S], Self::Error]:
        self.variant(&[choice])
    fn variant(&mut self, choices: &List[Variant[S]]) -> Result[Variant[S], Self::Error]
    fn next(&mut self, members: Members[S]) -> Result[Key[S]?, Self::Error]
    fn data_member[F](&mut self, h: Field[S, F], previous: F?) -> Result[F, Self::Error]:
        self.member(h, previous)
    fn member[F](&mut self, h: Field[S, F], previous: F?) -> Result[F, Self::Error]
    fn missing[F](&mut self, h: Field[S, F]) -> Result[F, Self::Error]
```

1. r[annot.structure.decl] The standard module `std.meta` declares `Structure`, `Facts`, `Member`, `VariantInfo`, `Field`, `FieldRecord`, `Variant`, `VariantRecord`, `Members`, `MembersRecord`, `Key`, `KeyRecord`, `Walker`, `Describer`, and `Source`. `Facts`, `Member`, `VariantInfo` and the four record types are struct values: a copy is independent of the value it was copied from. `Field`, `Variant`, `Members`, and `Key` are read-only counted references to a `FieldRecord`, `VariantRecord`, `MembersRecord`, and `KeyRecord` respectively.
2. r[annot.structure.bodies] The compiler supplies every body written `pass` in the declarations above, and the `Facts` type.
3. r[annot.structure.reference-facts] `Facts` holds shared references to the facts attached to one type, member, variant, or module-level function, in source order.
4. r[annot.structure.find-copy] `facts.find::[F]()` copies the first fact of concrete type `F` through `downcast_ref`, or returns `.None`.
5. r[annot.structure.find-exact] `find` compares exact concrete runtime identities, without conversions.
6. r[annot.structure.find-key] Each type parameter that `F` mentions must be bounded by `Inspectable`, whose evidence supplies its runtime identity to the lookup. Without that bound, the call is an error. Error: `unsatisfied-trait-bound`.
7. r[annot.structure.members.at-option] `members.at(position: usize)` returns `.Some(key)` for the member at that position.
8. r[annot.structure.members.find-option] `members.find(matches)` returns `.Some(key)` for the first member that `matches` accepts.
9. r[annot.structure.members.lookup-none] Either lookup returns `.None` when no member fits.
10. r[annot.structure.members.id] `members.id()` returns a `usize` that identifies the member directory `members` refers to. Two different directories in one program instance have different ids, and every call on one directory returns the same id.
11. r[annot.structure.members.key-entry] A `Key[S]` represents a found member and carries its `Member` information. The keys and the member directory of one variant live as long as the program.
12. r[annot.structure.lookup-names] The names of `Members`, `Key`, and the handle methods are fixed by these declarations. Further helpers over them are standard-library design, outside this specification.
13. r[annot.structure.self-ref-enum] `std.meta` also declares the enum `SelfRef`, whose three values [Self References](#self-references) defines.
14. r[annot.structure.self-ref-field] The compiler computes the `self_ref` field of every `Member` and `VariantInfo` value it supplies.
15. r[annot.structure.opaque] `FieldRecord`, `VariantRecord`, `MembersRecord`, and `KeyRecord` are opaque outside `std.meta`: they have private fields that the declarations above omit. A literal of one, or a copy-update of one, in another module is an error. Error: `private-member`.

```text mixed lang/annotations/typed-derivation/the-stdmeta-module/facts-find-generic-key.hd|lang/annotations/typed-derivation/the-stdmeta-module/facts-find-unbounded-key.hd
use std.meta.Inspectable
use std.meta.Facts

fn fact_or[M < Copy & Inspectable](facts: Facts, fallback: M) -> M:
    match facts.find::[M]():
        .Some(found) => found
        .None => fallback

fn first_or[M < Copy](facts: Facts, fallback: M) -> M:
    match facts.find::[M]():  # error: unsatisfied-trait-bound
        .Some(found) => found
        .None => fallback
```

> **Note.** A concrete `F`, as in `facts_of(list_users).find::[Route]()`,
> mentions no type parameter and needs no bound. The key rule holds for
> every `Facts`, including one that `facts_of` returns.

> **Why.** A shared generic body cannot find a fact of type `M` without
> knowing `M` at run time. The `Inspectable` bound already supplies that
> identity to `downcast_ref`, so the lookup reuses it.

> **Note.** Standard walkers, describers, and sources, such as the ones a
> `std.encoding.json` would use, are library design.
> The archived STDLIB draft sketches the standard modules.

### The Structure Trait

`Structure` is the compiler-generated view of one type's members.

1. r[annot.structure.sealed] `Structure` is a sealed trait: an `impl Structure for T` outside the standard library is an error. Error: `sealed-trait-implementation`.
2. r[annot.structure.generated] The compiler generates `Structure` for a declared target only while it instantiates a template for that target. No declared type has it otherwise. A tuple type has it as [Tuple Structure](#tuple-structure) states.
3. r[annot.structure.per-derivation] Each derivation sees its own `Structure` for the target, which reflects that derivation's facts and omitted members.
4. r[annot.structure.named-positions] `Structure` may be named, as a bound or in a call such as `T::facts()`, only inside a template. Outside one, it may appear only in the `use` declaration that imports it and after `by` in a derivation block's header.
5. r[annot.structure.named-positions.error] Any other use of `Structure`, such as the bound in `fn fields[X < Structure]`, is an error. Error: `structure-outside-template`.
6. r[annot.structure.borrowed-receiver] `walk` takes `&self`; `facts`, `describe`, and `build` are receiverless.
7. r[annot.structure.protocol-ref] `walk`, `describe`, and `build` take the walker, describer, or source as a `&mut` reference, and every method of `Walker`, `Describer`, and `Source` takes `&mut self`. So a struct walker changes in place, and its caller reads the walker's fields after the traversal.
8. r[annot.structure.private] `walk`, `describe`, and `build` include private members. Opting a type in lets the template's library read every member.
9. r[annot.structure.pure] `walk`, `describe`, and `build`, and every method of `Walker`, `Describer`, and `Source`, have the empty requirement row and are not suspending.
10. r[annot.structure.pure.impl] An implementation method of `Walker`, `Describer`, or `Source` that declares a requirement or suspends is an error. Error: `trait-method-signature`.
11. r[annot.structure.name] `T::name()` returns the target's declared name, with no module path and no type arguments. Like `facts`, `name` is receiverless.
12. r[annot.structure.name.constant] `T::name()` is a compile-time constant. Like every use of `Structure`, it may be called only inside a template.
13. r[annot.structure.name.newtype] A newtype has its own name: its `name()` is the newtype's declared name, not its base type's.
14. r[annot.structure.name.alias] A transparent alias has no `Structure` of its own. A derivation through it sees its base type's, so `name()` is the base type's declared name.
15. r[annot.structure.protocol-move] `Walker`, `Describer`, and `Source` do not require `Copy`. So a walker, describer, or source may hold a `&mut` reference, as a serializer's walker holds its writer.
16. r[annot.structure.noncopy-target] `Structure`, its handles, and the target parameter of `Walker`, `Describer`, and `Source` accept non-copyable types.
17. r[annot.structure.borrowed-field-types] `Walker.member`, `Walker.data_member`, and `Describer.member` accept non-copyable field types.

> **Why.** Reading a non-copyable value must leave its ownership in place.
> Borrowed fields let standard derivations inspect it without acquiring it.

```text mixed lang/annotations/typed-derivation/the-structure-trait/structure-outside-template.hd
use std.meta.Structure

struct Point:
    x: i64

impl Structure for Point  # error: sealed-trait-implementation

fn fields[X < Structure]() -> void:  # error: structure-outside-template
    pass
```

For `struct Box[T]` declared in the module `shapes`, `T::name()` is
`"Box"`, not `"shapes.Box"` or `"Box[i32]"`.

> **Note.** A newtype gets no `Structure` today
> ([`trait.derive.newtype.templated`](09-traits.md#r-trait.derive.newtype.templated)),
> so no template reads a newtype's `name()`. A derivation through the base
> type sees the base type's name. `annot.structure.name.newtype` applies
> once newtypes gain a `Structure`.

> **Why.** Traversal stays pure, as serde's is: input and output happen
> before `build` or after `walk`, so a derivation never needs a provider.

> **Why.** `name()` gives a template the one piece of type information it
> needs for a message or a tag, without runtime reflection. Runtime type
> information stays opt-in through `Inspectable`. The declared name alone
> does not change when a file moves.

> **Note.** Once a codec writes `name()` into its output, renaming the type
> changes that output, as renaming a type does with serde or Go's
> encoders.

### Templates

A template is a trait's one derived implementation, written over
`Structure`:

```text fragment lang/annotations/typed-derivation/typed-derivation.hd
use std.meta.Structure

impl[T] Encode for T by Structure:
    fn encode(self) -> string:
        let mut w = Encoder { style: style_of(T::facts()), out: "" }
        _ := Structure::walk(&self, &mut w)
        w.out
```

1. r[annot.template.form] `impl[T] Trait for T by Structure:` declares the **template** of `Trait`.
2. r[annot.template.not-impl] A template is not an implementation. It never applies by itself and claims no `(trait, concrete target)` pair, so it never overlaps a hand-written implementation.
3. r[annot.template.module] Declare a template in its trait's module or a same-package module that re-exports the trait with `pub use`. A declaration elsewhere is an error. Error: `misplaced-derivation`.
4. r[annot.template.unique] A trait has at most one template. A second one is an error. Error: `overlapping-impl`.
5. r[annot.template.structure] Inside a template, `T` implements `Structure`. Its bodies may call `Structure::walk(self, w)`, `T::describe(d)`, `T::build(s)`, and `T::facts()`.
6. r[annot.template.qualified-self] Inside a template, a call qualified by `Structure` or by the derived trait, `Structure::f(args)` or `Trait::f(args)`, has the template's `T` as its `Self`. This replaces the `Self` that [`trait.assoc-call.trait`](09-traits.md#r-trait.assoc-call.trait) infers.
7. r[annot.template.qualified-self.receiverless] So a receiverless qualified call is valid in a template. `Structure::name()` is `T`'s generated `name`, `Structure::facts()` is `T::facts()`, and `Encode::name()` in `Encode`'s template is `Encode`'s `name` for `T`.
8. r[annot.template.body] A template must have a body in which at least one method calls `walk`, `describe`, or `build`.
9. r[annot.template.body.error] A template without such a body, such as a bodiless marker template, is an error. Error: `marker-template`.
10. r[annot.template.instance] Each derivation instantiates the template once, as one ordinary implementation of the trait for the target, in the target's module.
11. r[annot.template.no-families] A template never derives an implementation family, a new type, or a builder: it implements the existing trait exactly once per derivation.
12. r[annot.template.checked] The instantiated implementation is type-checked at its opt-in, where the member types and the walker's bounds are both known.

```text mixed lang/annotations/typed-derivation/templates/marker-template.hd
use std.meta.Structure

trait Tagged:
    fn tag(&self) -> string:
        "tagged"

impl[T] Tagged for T by Structure  # error: marker-template
```

> **Why.** Only the trait's package may declare the template, in the trait's
> module or a module that re-exports it. Thus a trait has one derivation and a
> reader finds it beside the trait. A marker template
> would derive a trait without reading one member.

> **Note.** Among the templates that `std` declares, the one for `Default`
> reads a `@default` fact to choose an enum's default variant
> ([Derived Default](../std/ops.md#derived-default)).

> **Why.** A template has exactly one target, so `Structure` and the
> derived trait each have one `Self` inside it. A receiverless call such as
> `Structure::name()` or `Encode::name()` has no argument to infer that
> `Self` from.

> **Note.** The generated `walk`, `describe`, and `build` keep their
> names. This holds even when the derived trait or another trait of `T`
> has a method of the
> same name. The qualified call `Structure::walk(self, w)` always calls the
> generated `walk`.

> **Note.** The receiverless `facts` and `name` clash the same way when
> the derived trait declares its own receiverless member of that name.
> Inside the template, qualifying the call resolves it. When `Encode`
> declares its own `name`, `Structure::name()` is the generated one, and
> `Encode::name()` is `Encode`'s. Both have `T` as their `Self`, by
> [`annot.template.qualified-self`](#r-annot.template.qualified-self).

#### Tuple Templates

A **tuple template** derives a trait for every tuple type, at every size,
through the tuple's [Structure](#tuple-structure):

```text fragment lang/annotations/typed-derivation/templates/tuple-template.hd
use std.ops.Tuple
use std.meta.Structure

impl[T < Tuple] Encode for T by Structure:
    fn encode(self) -> string:
        let mut w = Encoder { style: style_of(T::facts()), out: "" }
        _ := Structure::walk(&self, &mut w)
        w.out
```

1. r[annot.template.tuple.form] `impl[T < Tuple] Trait for T by Structure:` declares the tuple template of `Trait`, where `Tuple` is `std.ops.Tuple`.
2. r[annot.template.tuple.rules] The template rules for its module, its uniqueness, its body, its `Structure` calls, and its qualified calls apply to a tuple template as well.
3. r[annot.template.tuple.separate] A trait may have both a template and a tuple template. `@derive` uses only the template, so a trait with only a tuple template is not derivable.
4. r[annot.template.tuple.implements] A tuple type implements `Trait` through its tuple template exactly when each of its members meets the obligation of [`annot.walker.obligation`](#r-annot.walker.obligation).
4. r[annot.template.tuple.unmet] A tuple type that fails the obligation does not implement `Trait`. This is not an error until a use requires the implementation.
5. r[annot.template.tuple.overlap] A tuple template is an implementation for every tuple type. A hand-written implementation of the same trait for a tuple type is an error. Error: `overlapping-impl`.
6. r[annot.template.tuple.instance] Each tuple type that a program uses with `Trait` instantiates the tuple template once, as an ordinary implementation.

> **Why.** A tuple has no declaration to write `@derive` on, so the trait
> opts every tuple in. A separate form keeps `@derive` meaning one thing.
> So a trait that suits only tuples, such as a tuple `Display`, does not
> become derivable for structs.

### Derivation Blocks

A derivation block applies one template to one type and may configure it:

```text fragment lang/annotations/typed-derivation/typed-derivation.hd
use std.meta.Structure

struct Order:
    id: i64
    total_cents: i64
    cache: Cache = Cache {}

impl Encode for Order by Structure:
    Self += [style(prefix="order_")]
    total_cents = [rename("total")]
    cache = pass
```

1. r[annot.block.form] `impl Trait for X by Structure:` is a **derivation block**: it applies the template of `Trait` to `X`.
2. r[annot.block.template] `Trait` must have a template. A block for a trait without one is an error. So is a block for `Eq`, `PartialOrd`, `Ord`, or `Hash`, whose templates only `@derive` instantiates. Error: `underivable-trait`.
3. r[annot.block.module] A derivation block must be declared in the module that declares `X`. One declared elsewhere is an error. Error: `misplaced-derivation`.
4. r[annot.block.structure-use] In an implementation header, `Structure` after `by` must name `std.meta.Structure`, imported with `use std.meta.Structure` like any other name. Without that import, `Structure` is unknown. Error: `unknown-trait`.
5. r[annot.block.not-delegation] `by Structure` is never a delegation, as [`trait.by.structure`](09-traits.md#r-trait.by.structure) also states.
6. r[annot.block.methods] A block may write a method of the trait. The written method replaces the template's method, as a written method replaces a default.
7. r[annot.block.lines] A block may carry [member lines](#member-lines), which edit the `Structure` that this derivation sees.
8. r[annot.block.local] A derivation block's member lines are local to it. Another derivation for the same type sees only the declaration facts.
9. r[annot.block.header] A block may state generic parameters and bounds in its header, as in `impl[T < Hash] Encode for Bag[T] by Structure:`. The derived implementation then has exactly those bounds.
10. r[annot.block.newtype] The target of a derivation block must not be a newtype. A newtype derives only through its base type, with `@derive`, as [Derived Newtypes](09-traits.md#derived-newtypes) defines.
11. r[annot.block.newtype.error] A derivation block whose target is a newtype is an error, reported on the block. Error: `misplaced-derivation`.

```text error-fragment lang/annotations/typed-derivation/derivation-blocks/newtype-derivation-block.hd
use std.meta.Structure

type Meters(i64)

impl Show for Meters by Structure  # error: misplaced-derivation
```

A module that writes `by Structure` without importing `Structure` gets the
ordinary unknown-trait error:

```text mixed lang/annotations/typed-derivation/derivation-blocks/structure-without-use.hd
struct Point:
    x: i64

impl Show for Point by Structure  # error: unknown-trait
```

> **Note.** A foreign type has no derivation exception. Derive on a local
> mirror type with the foreign type's public fields, and convert, as with
> serde's `remote`.

#### Member Lines

A **member line** in a derivation block adjusts facts, or leaves a member
out, for that block only. A derivation block with no trait uses the same
lines to write shared metadata, as
[Derivation Blocks With No Trait](#derivation-blocks-with-no-trait) defines:

| Rule | Form | Meaning for this block |
| --- | --- | --- |
| r[annot.line.extend] Extend | `f += [facts]` | the declaration facts of `f`, followed by `facts` |
| r[annot.line.replace] Replace | `f = [facts]` | `facts` in place of the declaration facts of `f` |
| r[annot.line.omit] Omit | `f = pass` | `f` is left out of `walk`, `describe`, and `build` |
| r[annot.line.self] Type-level | `Self += [facts]`, `Self = [facts]` | the type-level facts, extended or replaced |

1. r[annot.line.name] The name on the left of a member line must be a direct member of the target, or `Self`. Any other member line name is an error. Error: `unknown-annotation-member`.
2. r[annot.line.enum] In an enum's block, a member line names a whole variant or `Self`. A line that names a payload member is an error. Error: `unknown-annotation-member`.
3. r[annot.line.right-typed] The right side must be an expression of a list type, or `pass` after a member name and `=`. A named list, as in `name = shared_list`, needs no spread. A top-level list that is not `Copy` is read with `.clone()`, as in `name = shared_list.clone()` ([`ref.move.out-of-place.global`](13-values-and-references.md#r-ref.move.out-of-place.global)); the line runs once.
4. r[annot.line.right.error] Any other line is an error. That includes `f += pass`, `Self = pass`, and `pass` for a whole variant, such as `Busy = pass`. Error: `invalid-member-line`.
5. r[annot.line.right.not-list] A right side whose type is not a list type, such as `name = 5`, is this error rather than a type mismatch. Error: `invalid-member-line`.
6. r[annot.line.reference-elements] A member line builds `List[*dyn Inspectable]`, checking typed fact elements by [`annot.typed-fact.check`](#r-annot.typed-fact.check).
7. r[annot.line.duplicate] After a line applies, one member, variant, or type must not hold two facts of the same concrete type. `+=` with a type already present is an error; `=` changes it instead. Only a list literal's own elements are checked; a named list that `+=` brings is not. Error: `duplicate-fact`.
8. r[annot.line.unchanged] A member without a line keeps its declaration facts.
9. r[annot.line.placement-blocks] A member line anywhere other than a derivation block, with or without a trait, including in a template or an ordinary implementation, is an error. Error: `misplaced-derivation`.

```text error-fragment lang/annotations/typed-derivation/derivation-blocks/duplicate-fact.hd|lang/annotations/typed-derivation/derivation-blocks/member-line-payload-member.hd|lang/annotations/typed-derivation/derivation-blocks/invalid-member-line.hd|lang/annotations/typed-derivation/derivation-blocks/member-line-not-list.hd
use std.meta.Structure

struct Pair:
    left: i64
    right: i64

impl Show for Pair by Structure:
    left += [rename("l")]
    left += [rename("first")]  # error: duplicate-fact
    right = 5                  # error: invalid-member-line

enum Reply:
    Sent(id: i64)
    Busy

impl Show for Reply by Structure:
    id = [rename("x")]  # error: unknown-annotation-member
    Busy = pass         # error: invalid-member-line
```

> **Why.** A whole variant cannot be omitted, because `build` could never
> produce it. A payload member has no line, because a line names what a
> derivation walks as a unit.

#### Omitted Members

1. r[annot.omit.skip] A member omitted with `= pass` is not walked or described, and `build` never offers it to the source.
2. r[annot.omit.default] `build` fills an omitted member by evaluating its declared default.
3. r[annot.omit.no-default] Omitting a member that declares no default is an error, reported on the member line. Error: `omitted-member-without-default`.
4. r[annot.omit.exempt] An omitted member's type need not satisfy any walker's, describer's, or source's bound.
5. r[annot.omit.only-code] `= pass` is the only member line that changes generated code. Every other line changes only facts.

```text error-fragment lang/annotations/typed-derivation/derivation-blocks/omitted-member-without-default.hd|lang/annotations/typed-derivation/derivation-blocks/omitted-embedded-part.hd
use std.meta.Structure

struct Audit:
    at: i64

struct Account:
    Audit
    id: i64
    token: Token

impl Show for Account by Structure:
    token = pass  # error: omitted-member-without-default
    Audit = pass  # error: omitted-member-without-default
```

An embedded field has no default syntax
([`data.default.embedded`](08-data-and-enums.md#r-data.default.embedded)),
so omitting one, as `Audit = pass` above, is always this error.

#### Line Drift

1. r[annot.line.drift.lint] Derivation blocks for traits of one package on one type with differing member lines produce a lint finding on the later block. Warning: `derivation-line-drift`.
2. r[annot.line.drift.lint.derive] A block beside another same-package trait’s `@derive` produces the same lint finding when it contains any member line. Warning: `derivation-line-drift`.
3. r[annot.line.drift.legal] Different member lines stay legal: configuration may differ per direction, such as encoding and decoding.

```hd complete
use std.encoding.{Deserialize, Serialize}
use std.meta.Structure

struct Session:
    id: i64
    cache: i64 = 0

impl Serialize for Session by Structure:
    cache = pass

impl Deserialize for Session by Structure:
    cache = pass   # the lines agree: no warning
```

> **Why.** Most blocks of one library should agree, so a difference is
> worth a second look. Some differences are deliberate, as serde's
> `skip_serializing` shows.

#### Derivation Blocks With No Trait

A derivation block with no trait writes shared metadata for one type,
away from its declaration. It names no trait and derives nothing:

```text fragment lang/annotations/typed-derivation/derivation-blocks/trait-less-derivation-block.hd
use std.meta.Structure

struct User:
    @max_len(80)
    name: string
    email: string

impl User by Structure:
    name += [min_len(1)]
    email = [max_len(320)]
```

Every derivation of `User` then sees `max_len(80)` and
`min_len(1)` on `name`, and `max_len(320)` on `email`.

Each line names an existing direct member, as any member line does. An
embedded field is named by its final type name, and members promoted
through it are not direct members. The block cannot add, rename, remove, or
change the type of a member.

1. r[annot.no-trait.form] `impl X by Structure:`, written without a trait, is a derivation block with no trait. It writes metadata of `X` and implements nothing.
2. r[annot.no-trait.not-inherent] A block with no trait is not an inherent implementation: it declares no members of `X`.
3. r[annot.no-trait.lines-only] Its body holds only member lines. A method or an associated type in it is an error, reported on that member. Error: `misplaced-derivation`.
4. r[annot.no-trait.no-omit] It writes only metadata, so an omit line `f = pass` in it is an error. Error: `invalid-member-line`.
5. r[annot.no-trait.after-decorators] Its lines apply to the values that a member's decorators attach: a `+=` line appends after them, and a `=` line replaces them.
6. r[annot.no-trait.self] Its `Self` lines apply the same way to the type-level facts that decorators before `X` attach.
7. r[annot.no-trait.declaration-facts] The result is the declaration facts of `X` and its members: every derivation of `X` sees it.
8. r[annot.no-trait.then-blocks] A derivation block's member lines then edit those declaration facts, for that block only.
9. r[annot.no-trait.module] A derivation block with no trait must be declared in the module that declares `X`, as an inherent implementation must. One declared elsewhere is an error, reported on the block. Error: `misplaced-derivation`.
10. r[annot.no-trait.local] A derivation block with no trait in a local scope is an error, reported on the block: local declarations carry no metadata. Error: `misplaced-derivation`.
11. r[annot.no-trait.target] `X` must be a struct or an enum. Any other target, including a newtype, is an error, reported on the block. Error: `misplaced-derivation`.
12. r[annot.no-trait.by] The name after `by` in a header without a trait must be `Structure`, as [`trait.by.no-trait`](09-traits.md#r-trait.by.no-trait) states.
13. r[annot.no-trait.generic] The header must declare only the own type parameters of `X`'s declaration, in order and without bounds, and apply `X` to them, as `impl[T] Box[T] by Structure:`.
14. r[annot.no-trait.generic.rename] The header may rename the parameters, as `impl[U] Box[U] by Structure:` for `struct Box[T]`. Only their count, their order, and the absence of bounds are checked.
15. r[annot.no-trait.generic.error] Any other header, such as `impl Box[i32] by Structure:` or `impl[T < Hash] Box[T] by Structure:`, is an error, reported on the block. Error: `misplaced-derivation`.
16. r[annot.no-trait.unique] A type has at most one derivation block with no trait. A second one is an error, reported on the second block. Error: `overlapping-impl`.

```text mixed lang/annotations/typed-derivation/derivation-blocks/trait-less-block-omit.hd|lang/annotations/typed-derivation/derivation-blocks/trait-less-block-method.hd|lang/annotations/typed-derivation/derivation-blocks/trait-less-block-newtype.hd|lang/annotations/typed-derivation/derivation-blocks/trait-less-block-generic-argument.hd|lang/annotations/typed-derivation/derivation-blocks/trait-less-block-second.hd
use std.meta.Structure

struct Token:
    text: string = ""

struct Account:
    id: i64
    token: Token = Token {}

type Meters(i64)

struct Box[T]:
    item: T

impl Account by Structure:
    token = pass  # error: invalid-member-line
    fn label(self) -> string:  # error: misplaced-derivation
        "account"

impl Meters by Structure  # error: misplaced-derivation

impl Box[i32] by Structure  # error: misplaced-derivation

impl Account by Structure  # error: overlapping-impl
```

> **Why.** The block reuses the derivation block's header and member lines,
> so shared metadata needs no keyword of its own. An omit line is not
> metadata, because it changes generated code. One block per type keeps
> shared metadata in one place, so no line depends on the order of blocks.

See also: [Member Metadata](#member-metadata), [Facts](#facts).

### Facts

A **fact** is an ordinary value attached to a type, member, or variant for
derivations to read:

```text fragment lang/annotations/typed-derivation/typed-derivation.hd
fn key_for(style: Style, m: Member) -> string:
    match m.facts.find::[Rename]():
        .Some(r) => r.name
        .None => style.prefix + m.name
```

1. r[annot.fact.descriptive] Facts are descriptive: a fact changes no generated call. Only a template's own code reads it.
2. r[annot.fact.type-level-decorator] A decorator before a struct or enum declaration attaches a type-level fact, as `@style(prefix="user_")` does.
3. r[annot.fact.member-metadata] A member's or variant's declaration facts are its member metadata. Those are the values that its decorators attach, in source order, as the type's derivation block with no trait edits them.
4. r[annot.fact.payload] A payload member's declaration facts are the values of the decorators before its payload parameter.
5. r[annot.fact.shared] Declaration facts are seen by every derivation of the type. A derivation block's member lines edit them for that block only.
6. r[annot.fact.eval.lazy] A fact expression is evaluated once per program, at run time. A type-level fact is evaluated when the program first reads it, like a lazily initialized global. A member or variant fact is evaluated when a traversal first builds the handle (`Member`, `VariantInfo`) that carries it.
7. r[annot.fact.eval.unread] A type-level fact that the program never reads is never evaluated. A member or variant fact whose handle is never built is never evaluated.
8. r[annot.fact.requirement-free] A fact expression must be requirement-free, as defined for [default values](07-functions.md#default-values).
9. r[annot.fact.value] A fact may hold any value that a global may hold.
10. r[annot.fact.eval.panic-runtime] A panic while a fact or metadata expression is evaluated is a runtime panic at the read that started the evaluation. Its report names the fact and the original panic category. Panic: `fact-evaluation-failed`.
11. r[annot.fact.eval.reentrant] A fact or metadata expression whose evaluation reads the same fact again is a runtime panic at that second read, before the second evaluation starts. Its report names the fact. Panic: `fact-evaluation-failed`.
12. r[annot.fact.read] A template reads the type-level facts through `T::facts()`, and a member's or variant's facts through its handle's `info.facts`.
13. r[annot.fact.default] A template falls back to its own default when a fact is absent. An absent or foreign fact is never an error.
14. r[annot.fact.unused-block-decorator.lint] A decorator before `impl ... by Structure:` attaches an unread value and produces a lint finding on the decorator. Warning: `unused-derivation-fact`.
15. r[annot.fact.unused-block-decorator.any-type] This warning applies whatever the value's type, so a primitive or standard value, such as `@"internal"`, gets it too.
16. r[annot.fact.unused-block-decorator.fix] The warning offers a fix-it that moves the value into the block as a `Self += [...]` member line.
17. r[annot.fact.duplicate-decorator] Two decorators before one declaration whose type-level facts have one concrete type are an error, reported on the later decorator. Error: `duplicate-fact`.

```text error-fragment lang/annotations/typed-derivation/facts/type-level-fact-without-template.hd|lang/annotations/typed-derivation/derivation-blocks/trait-less-self-line-fact.hd|cli/lint-fix-derivation-fact/src/lib.hd|lang/annotations/typed-derivation/facts/duplicate-type-level-fact.hd
use std.meta.Structure

@style(prefix="p_")
struct Plain:
    id: i64

@"internal"
struct Note:
    id: i64

struct Quiet:
    id: i64

impl Quiet by Structure:
    Self += [style(prefix="q_")]

struct Loud:
    id: i64

@style(prefix="l_")  # warning: unused-derivation-fact
impl Loud by Structure:
    id += ["key"]

struct Hidden:
    id: i64

@"internal"  # warning: unused-derivation-fact
impl Hidden by Structure:
    id += ["key"]

@style(prefix="a_")
@style(prefix="b_")  # error: duplicate-fact
struct Twice:
    id: i64
```

17. r[annot.fact.block-on.direct-call] A call of `std.task.block_on` written directly in a fact or metadata expression is an error. Error: `suspension-forbidden-context`.
18. r[annot.fact.block-on.indirect] Such a call reached through another call while the expression is evaluated panics, as [`req.drive.block-on.indirect`](11-requirements-and-suspension.md#r-req.drive.block-on.indirect) says. Panic: `suspension-forbidden-context`.

```text mixed lang/annotations/typed-derivation/facts/block-on-in-fact.hd
use std.task.block_on

struct Style:
    prefix: string

fn ready!() -> string:
    "p_"

fn style_of[T](source: T) -> Style:
    Style { prefix: "p_" }

@style_of(block_on(ready()))  # error: suspension-forbidden-context
struct User:
    id: i64
```

> **Why.** Configuration is data on the type, not a hook on the trait. So
> a derived trait gains no associated function, and two libraries' facts
> never collide.

> **Note.** A fact expression may call a function in another file. The
> [package interface](10-modules.md#r-module.interface.fact-expressions)
> records each fact's expression and type, and the running program
> computes the value on its first read. So checking a dependent never
> waits for the bodies a fact expression calls.

> **Note.** The panic of an indirect `block_on` call happens
> while the program evaluates the fact. So it is reported as
> `fact-evaluation-failed`, by
> [`annot.fact.eval.panic-runtime`](#r-annot.fact.eval.panic-runtime),
> naming `suspension-forbidden-context`.

> **Why.** Facts are runtime values so that the compiler needs no
> evaluator, no evaluation budget, and no cache of fact values. A fact
> that no derivation reads costs nothing.

### Walk, Describe, And Build

The compiler generates three traversals for each derivation. A struct uses
the data hooks, while an enum and a tuple use the variant hooks.

#### Walk

1. r[annot.walk.enum-match] Generated `walk` matches the value once and calls `w.variant(v)` for an enum or tuple value's variant.
2. r[annot.walk.data-variant-hook] For a struct value, generated `walk` calls `w.data_variant(v)` for its one variant.
3. r[annot.walk.enum-members] Generated `walk` calls `w.member(h, value)` for each member of an enum or tuple variant, in declaration order.
4. r[annot.walk.data-member-hook] For a struct, generated `walk` calls `w.data_member(h, value)` for each member in declaration order.
5. r[annot.walk.borrowed-member] A walked member declared `F` is lent from `self` as `&F`, without copying it.
6. r[annot.walk.lifetime] `walk` lends each member at the walked value's lifetime `'s`, which `Walker[S, 's]` names. So a walker that implements `Walker[S, 's]` may keep a member's reference for as long as the value lives. One kept past it is an error. A walker that keeps no reference implements `Walker[S]`, whose `'s` takes the trait's default. Error: `local-reference-outlives-local`.
7. r[annot.walk.error] The first `.Err` that `variant` or `member` returns ends the walk, and `walk` returns it. Otherwise `walk` returns `.Ok(())`.
8. r[annot.walk.borrowed-nested] A member is passed as one reference; its own members are reached only through its type's implementations.
9. r[annot.walk.rest] For a [rest member](#r-annot.tuple.rest), generated `walk` calls `w.rest(h, items)` in place of `w.member`, with the rest element's list as `items`.
10. r[annot.walk.rest.default] `Walker`'s default `rest` calls `self.member(h, items)`. So a walker that does not implement `rest` sees the rest member as one `List[T]` member.
11. r[annot.walk.data-hook-defaults] `Walker`'s default `data_variant` calls `self.variant(v)`, and its default `data_member` calls `self.member(h, value)`.
12. r[annot.walk.data-hook-error] The first `.Err` that `data_variant` or `data_member` returns ends the walk, and `walk` returns it.

```hd complete
@derive(Debug)
struct Point:
    x: i32
    y: i32

fn show(p: Point) -> string:
    debug(p)   # Point { x: 1, y: 2 }: the walk visits members in declaration order
```

#### Describe

1. r[annot.describe.order] Generated `describe` calls `d.variant(v)` for every variant in declaration order, each followed by `d.member(h)` for that variant's members in declaration order.
2. r[annot.describe.no-value] `describe` holds no value.
3. r[annot.describe.error] The first `.Err` ends the traversal and is returned, as for `walk`.

```hd complete
use std.meta.{Describer, Field, Structure, Variant}

struct NameList:
    pub names: List[string]

impl[T] Describer[T] for NameList:
    type Error = never
    fn variant(&mut self, v: Variant[T]) -> Result[void, never]:
        self.names.push(v.info.name)
        .Ok(())
    fn member[F](&mut self, h: Field[T, F]) -> Result[void, never]:
        self.names.push(h.info.name)
        .Ok(())

trait Fields:
    fn fields() -> List[string]

impl[T] Fields for T by Structure:
    fn fields() -> List[string]:
        let mut out = NameList { names: [] }
        _ := T::describe(&mut out)
        out.names

@derive(Fields)
enum Shape:
    Dot
    Pair(i32, i32)

fn demo() -> List[string]:
    Shape::fields()   # ["Dot", "Pair", "_0", "_1"]
```

#### Build

1. r[annot.build.enum-variant] Generated `build` first calls `s.variant(choices)` once for an enum or tuple, where `choices` borrows the type's variant directory. This is a list of every variant in declaration order.
2. r[annot.build.variant-directory] A type's variant directory is built once and lives as long as the program, as a member directory does ([`annot.structure.members.key-entry`](#r-annot.structure.members.key-entry)). Every `build` of the type borrows the same directory, and none copies it.
3. r[annot.build.data-variant-hook] For a struct, generated `build` first calls `s.data_variant(choice)` with its one variant.
4. r[annot.build.next-option] It then calls `s.next(members)` with the chosen variant's members, repeatedly, until the source returns `.Ok(.None)`.
5. r[annot.build.enum-member] For each enum or tuple member key, it calls `s.member(h, previous)`, where `previous` is the value already read for that member, or `.None`.
6. r[annot.build.data-member-hook] For each struct member key, it calls `s.data_member(h, previous)`, where `previous` is the value already read for that member, or `.None`.
7. r[annot.build.missing-after-none] After `.Ok(.None)`, it calls `s.missing(h)` once for each member that the source never named.
8. r[annot.build.construct] It then constructs the chosen variant from one local per member, and returns it.
9. r[annot.build.errors] The first `.Err` from a source method ends the build and is returned. Generated code never creates an error value of its own.
10. r[annot.build.foreign-key] A key that does not name one of the chosen variant's members is a checked runtime panic with category `structure-variant-mismatch`.
11. r[annot.build.shared] `build` never reads shared constructor data: the chosen variant's `->` expression fixes it.
12. r[annot.build.data-hook-defaults] `Source`'s default `data_variant` calls `self.variant(&[choice])`, borrowing a list of its one variant, and its default `data_member` calls `self.member(h, previous)`.

```hd complete
use std.ops.Default

@derive(Default)
struct Config:
    retries: i32
    name: string

fn demo() -> Config:
    Config::default()   # Config { retries: 0, name: "" }: built member by member
```

### Members And Variants

1. r[annot.member.info] Each member has a `Member` value: its name, its zero-based position within its variant, its facts, its doc comment, and the `embedded` and `positional` flags.
2. r[annot.member.embedded] An embedded field is one member, named by its embedded type's final name, with `embedded` true.
3. r[annot.member.positional] An unnamed payload parameter is a member named `_0`, `_1`, and so on, by position, with `positional` true.
4. r[annot.variant.documented-info] Each variant has a `VariantInfo` value: its name, zero-based index, facts, variant doc, `type_doc`, `of_data`, and `shared`.
5. r[annot.variant.data] A struct's one variant has `of_data` true, and its name and doc comment are the type's.
6. r[annot.variant.data-facts] That variant's `facts` is empty: a template reads the type-level facts once, through `T::facts()`.
7. r[annot.variant.shared-pairs] `shared` holds the variant's shared constructor data as `(name, value)` pairs. An unnamed shared parameter is named `_0`, `_1`, and so on.
8. r[annot.variant.shared.no-handle] Shared constructor data is never a member: it is never passed as a handle.
9. r[annot.member.position-usize] `Member.position` has type `usize`.
10. r[annot.variant.index-usize] `VariantInfo.index` has type `usize`.
11. r[annot.member.documentation] `Member.doc` is the attached declaration documentation normalized by [`lex.doc.attach`](01-lexical-structure.md#r-lex.doc.attach), or `.None` when absent.
12. r[annot.variant.documentation] `VariantInfo.doc` is the variant's attached declaration documentation, or `.None` when absent.
13. r[annot.variant.type-documentation] Every variant of a declared type carries that type's attached documentation in `type_doc`, or `.None` when absent.
14. r[annot.variant.type-documentation-same] Every variant of the same type carries the same `type_doc`.
15. r[annot.variant.type-documentation-default] A manually constructed `VariantInfo` defaults `type_doc` to `.None`.
16. r[annot.variant.member-counts] `VariantInfo.positional` and `VariantInfo.named` are the numbers of the variant's positional and named payload members.
17. r[annot.variant.member-counts-default] A manually constructed `VariantInfo` defaults `positional` and `named` to `0`.
18. r[annot.variant.included-positional] `VariantInfo.included_positional` is the number of positional payload members that this derivation's view includes.
19. r[annot.variant.included-positional-default] A manually constructed `VariantInfo` defaults `included_positional` to `0`.

```hd complete
use std.meta.{Describer, Field, Structure, Variant}

struct Info:
    pub lines: List[string]

impl[T] Describer[T] for Info:
    type Error = never
    fn variant(&mut self, v: Variant[T]) -> Result[void, never]:
        self.lines.push("variant ${v.info.index}: ${v.info.name}")
        .Ok(())
    fn member[F](&mut self, h: Field[T, F]) -> Result[void, never]:
        self.lines.push("member ${h.info.position}: ${h.info.name}")
        .Ok(())

trait Report:
    fn report() -> List[string]

impl[T] Report for T by Structure:
    fn report() -> List[string]:
        let mut out = Info { lines: [] }
        _ := T::describe(&mut out)
        out.lines

@derive(Report)
enum Shape:
    Dot
    Pair(i32, i32)

fn demo() -> List[string]:
    Shape::report()
    # ["variant 0: Dot", "variant 1: Pair", "member 0: _0", "member 1: _1"]
```

> **Note.** An embedded member is passed as one value of its embedded
> type. The language never flattens an embedded field; a library that
> flattens reads the `embedded` flag.

See also: [Data Embedding](08-data-and-enums.md#data-embedding),
[Shared Enum Constructor Data](08-data-and-enums.md#shared-enum-constructor-data).

### Tuple Structure

A tuple type has a `Structure` for its [tuple templates](#tuple-templates).
It is traversed as a struct whose members are its elements:

```text complete lang/traits/trait-implementations/debug-trait/debug-tuple-rest.hd
fn show(t: (i32, i32, List[i32]...)) -> string:
    debug(t)
```

| Part | For `(i32, i32, List[i32]...)` |
| --- | --- |
| `T::name()` | `""` |
| the one variant | `of_data` true, named `""` |
| members | `_0: i32`, `_1: i32`, and the rest member `_2: List[i32]` |

1. r[annot.tuple.structure] The compiler generates `Structure` for a tuple type only while it instantiates a tuple template for that type.
2. r[annot.tuple.variant] A tuple's one variant has index `0`, `of_data` true, the name `""`, no facts, no doc comment, and no shared data.
3. r[annot.tuple.members] Its members are its elements in order, named `_0`, `_1`, and so on, with `positional` true, `embedded` false, no facts, and no doc comment.
4. r[annot.tuple.name] For a tuple type, `T::name()` is `""` and `T::facts()` is empty.
5. r[annot.tuple.rest] A tuple with a rest element `List[T]...` has one **rest member** for it: its last member, of type `List[T]`.
6. r[annot.tuple.self-ref] Every member of a tuple and its variant have `self_ref` `.Absent`, since a tuple type has no declaration to refer to.
7. r[annot.tuple.no-default] No member of a tuple has a default.
8. r[annot.tuple.build] Generated `build` constructs the tuple from one value per member. The rest member's list becomes the rest element's items.
9. r[annot.tuple.no-type-documentation] A tuple's variant has `type_doc` `.None`.

> **Why.** One `List` member keeps a rest tuple's `Structure` the same
> size for every value, as its type is. A walker that needs the items one
> by one, as text does, implements `rest`.

### Self References

A member's or variant's **self reference**, its `self_ref`, tells a
template whether the member's type refers to the type being derived. It
also tells whether the member's type needs that type. Both follow from the
member's declared type
alone, by the rules below.

1. r[annot.self-ref.enclosing] The enclosing type of a member or a variant is the struct or enum that declares it.
2. r[annot.self-ref.enclosing.arguments] In these rules, the enclosing type is its declaration applied to any type arguments. Inside `enum Nest[T]`, `Nest[List[T]]` is the enclosing type.
3. r[annot.self-ref.refers] A type refers to the enclosing type when it is that type, or has a type argument or a tuple element that refers to it.
4. r[annot.self-ref.refers.members] A struct or enum also refers to the enclosing type when one of its members has a type that refers to it.
5. r[annot.self-ref.refers.reference] A reference type, `*T`, `*mut T`, `&T`, or `&mut T`, refers to the enclosing type when `T` does.
6. r[annot.self-ref.needs.self] A type needs the enclosing type when it is the enclosing type.
7. r[annot.self-ref.needs.compound] A tuple or struct needs it when one of its element or member types needs it, with the struct's type arguments substituted.
8. r[annot.self-ref.needs.result] `Result[T, E]` needs it when `T` does.
9. r[annot.self-ref.needs.reference] A reference type, `*T`, `*mut T`, `&T`, or `&mut T`, needs it when `T` does, since a reference always refers to a value.
10. r[annot.self-ref.needs.enum] Any other enum type needs it when each of its variants has a member whose type needs it, with the enum's type arguments substituted.
11. r[annot.self-ref.needs.stop] A `List`, `Map`, or optional type never needs the enclosing type, whatever its type arguments.
12. r[annot.self-ref.needs.only] No other type needs the enclosing type.
13. r[annot.self-ref.member] A member's `self_ref` is `.Required` when its type needs the enclosing type, `.Optional` when its type refers to it without needing it, and `.Absent` otherwise.
14. r[annot.self-ref.variant] A variant's `self_ref` is the strongest of its members' values, where `.Required` is stronger than `.Optional` and `.Optional` than `.Absent`.
15. r[annot.self-ref.variant.empty] A variant with no members has `self_ref` `.Absent`.
16. r[annot.self-ref.variant.omitted] A variant's `self_ref` also counts every member that the derivation omits with `= pass`, so it reflects the declaration rather than one derivation's view.

```text complete lang/annotations/typed-derivation/self-references/structure-self-ref.hd|lang/annotations/typed-derivation/self-references/structure-self-ref-enum.hd
enum Expr:
    Num(value: i32)
    Add(left: *Expr, right: *Expr)
    Block(items: List[Expr])
    Wrap(inner: Inner)
    Pick(choice: Choice)

enum Inner:
    Only(expr: *Expr)

enum Choice:
    Skip
    Take(expr: *Expr)

struct Node:
    label: string
    parent: *Node?
```

| Variant or member | `self_ref` |
| --- | --- |
| `Num` and `value`; `label` | `.Absent` |
| `Add`, `left`, and `right` | `.Required` |
| `Wrap` and `inner`, since `Inner`'s every variant needs `Expr` | `.Required` |
| `Pick` and `choice`, since `Choice`'s `Skip` does not | `.Optional` |
| `Block` and `items`; `Node`'s one variant and `parent` | `.Optional` |

> **Why.** One enum, not two flags. A type that needs the enclosing type
> also refers to it, so two independent flags would allow a state that
> cannot occur.

> **Note.** In `struct Node` with `parent: &Node?` and a block line
> `parent = pass`, the one variant of `Node` still has `self_ref`
> `.Optional`, although its derivation walks only `label`.

> **Note.** Templates other than `Arbitrary` may read `self_ref` too, as
> library design. When any `self_ref` is not `.Absent`, a codec may add a
> nesting-depth limit, and a schema generator may emit a named definition
> with a `$ref`. `Debug` may truncate deep output.
> The archived STDLIB draft sketches these.

### Handles

A **handle** is a compiler-generated constant that names one member or
variant of a derivation's target.

1. r[annot.handle.constants] Each member has one constant handle of type `Field[S, F]`, and each variant one of type `Variant[S]`. A handle refers to a record that lives as long as the program.
2. r[annot.handle.member-type] `walk`, `describe`, and `build` pass handles whose `F` is the member's declared type: for `hits: *mut Counter`, it is `*mut Counter`.
3. r[annot.handle.field-variance] `Field` is invariant in `S` and `F`, and `Variant`, `Members`, and `Key` are invariant in `S`, as a counted reference is in its referent ([`ref.type.kind-distinct`](13-values-and-references.md#r-ref.type.kind-distinct)).
4. r[annot.handle.get-borrowed] For `h: Field[S, F]`, `h.get(x)` takes `x: &'a S` and returns `&'a F` into that member.
5. r[annot.handle.get.variant] `h.get(x)` on a payload member, when `x` holds another variant, is a checked runtime panic with category `structure-variant-mismatch`.
6. r[annot.handle.holds] `v.holds(x)` is true exactly when `x` holds the variant `v`.
7. r[annot.handle.default] `h.has_default()` is true when the member declares a default. `h.default()` evaluates that default, or returns `.None` when there is none.
8. r[annot.handle.escape] Handles are ordinary values and may escape the traversal that passed them.
9. r[annot.handle.fact.typed] `h.fact::[D]()` reads the member's fact of the [typed fact type](#member-typed-facts) `D`, or `.None`.
10. r[annot.handle.fact.pattern] It matches `D`'s pattern against the handle's `F` exactly as the attach-time check does, by [`annot.typed-fact.infer`](#r-annot.typed-fact.infer). Its type is `D[A]?`, where `A` holds the inferred arguments.
11. r[annot.handle.fact.pattern.example] So under `@annotate::[List[T]](.Field) struct MaxLen[T]`, `h.fact::[MaxLen]()` on the handle of `tags: List[string]` has type `MaxLen[string]?`.
12. r[annot.handle.fact.pattern.mismatch] An `F` that does not fit `D`'s pattern is an error, as it is at attach time. Error: `type-mismatch`.
13. r[annot.handle.fact.pattern.written] `D` may be written with its type arguments, as in `h.fact::[Fallback[F]]()`. They must be the arguments that the match infers. Error: `type-mismatch`.
14. r[annot.handle.fact.exact] It finds only a fact whose type is exactly `D[A]`.
15. r[annot.handle.fact.key] The type parameters that `D[A]` mentions follow [`annot.structure.find-key`](#r-annot.structure.find-key), except the handle's own `F`, which needs no runtime identity. Error: `unsatisfied-trait-bound`.
16. r[annot.handle.shared-target] Traversals using the same `Structure` at the same concrete target type share its constant handles.

```text illustrative-pseudocode
struct Counter:
    count: i64

@derive(Duplicate)
struct Stats:
    hits: *mut Counter
    label: string

struct CopySource[S]:
    old: S

impl[S] Source[S] for CopySource[S]:  # variant, next, and missing elided
    type Error = never

    fn member[F < Clone](&mut self, h: Field[S, F], previous: F?) -> Result[F, never]:
        .Ok(h.get(&self.old).clone())
```

> **Note.** A walker that holds a second value, such as a diff, checks
> `v.holds(other)` in `variant` before any `h.get(other)`. The derived
> [`Clone`](13-values-and-references.md#clone) reads each member from the
> value through its handle, as `CopySource` does.

> **Note.** Handles are constants, and each generated call passes a
> constant dictionary, so a traversal allocates nothing per member.

> **Why.** The handle already fixes `M`'s argument for its target
> parameter to `F`, so the lookup matches that part without a runtime key.
> A walker's `member[F]` therefore reads a typed fact with no extra bound.

### Walkers, Describers, And Sources

A walker, describer, or source is an ordinary type that implements
`Walker`, `Describer`, or `Source`:

```text fragment lang/annotations/typed-derivation/typed-derivation.hd
impl[S] Walker[S] for Encoder:
    type Error = never

    fn variant(&mut self, v: Variant[S]) -> Result[void, never]:
        if !v.info.of_data:
            self.out = self.out + self.style.tag + "=" + v.info.name + ";"
        .Ok(())

    fn member[F < Encode](&mut self, h: Field[S, F], value: &F) -> Result[void, never]:
        self.out = self.out + key_for(self.style, h.info) + "=" + value.encode() + ";"
        .Ok(())
```

1. r[annot.walker.strengthen-member-hook] An implementation of `Walker`, `Describer`, or `Source` may strengthen the bound on a generic parameter that stands for a walked member's type. This applies to `member`, `data_member`, and `rest`; it does not apply to `missing`.
2. r[annot.walker.missing-fixed] A `Source` implementation must not strengthen the bound on `missing[F]`: it keeps the trait's unbounded `F`, so a member of any type may be missing.
3. r[annot.walker.missing-fixed.error] A strengthened bound on `missing[F]` is an error, reported at the implementation method. Error: `trait-method-signature`.
4. r[annot.walker.not-sealed] `Walker`, `Describer`, and `Source` are not sealed. Any package may implement them.
5. r[annot.walker.obligation] Every member that a derivation walks, describes, or builds must satisfy the strengthened bounds of the walker, describer, or source that the template passes.
6. r[annot.walker.obligation.rest] For a rest member, a walker that implements `rest` puts the obligation on the item type `T`, by `rest`'s bound. Otherwise the obligation is on `List[T]`, by `member`'s bound.
7. r[annot.walker.obligation.error] The obligation is checked at the opt-in. A member that fails it is an error, reported at the opt-in and naming the member. Error: `member-not-derivable`.
8. r[annot.walker.generic-member-hook-call] Consider a member hook whose generic parameter represents the walked member's type. Only generated code or a protocol default body may call it through a generic walker, describer or source type. Any other such call is an error. Error: `generic-member-call`.
9. r[annot.walker.generic-missing] Code outside generated code may call `missing` through a generic source type.
10. r[annot.walker.concrete-call] A call on a concrete walker, describer, or source type applies that type's own bounds.

```text error-fragment lang/annotations/typed-derivation/walkers-describers-and-sources/derive-member-not-derivable.hd|lang/annotations/typed-derivation/walkers-describers-and-sources/generic-member-call.hd|lang/annotations/typed-derivation/walkers-describers-and-sources/generic-missing-call.hd|lang/annotations/typed-derivation/walkers-describers-and-sources/strengthened-missing-bound.hd
@derive(Show)  # error: member-not-derivable
struct Label:
    text: string

fn forward[S, W < Walker[S]](w: &mut W, h: Field[S, i64], value: i64) -> void:
    _ := w.member(h, value)  # error: generic-member-call

fn fill[S, F, R < Source[S]](r: &mut R, h: Field[S, F]) -> Result[F, R::Error]:
    r.missing(h)  # valid: `missing` may be called through a generic source

impl[S] Source[S] for Strict:  # variant, next, and member elided
    type Error = never

    fn missing[F < Display](&mut self, h: Field[S, F]) -> Result[F, never]:  # error: trait-method-signature
        panic("missing ${h.info.name}")
```

> **Why.** A strengthened bound becomes one obligation per member, checked
> where both the member types and the walker are known. A generic call
> could bypass that check. The bound on `missing` stays fixed, so a generic
> `missing` call is always checked against the trait's own signature.

#### Implementation Facts

A fact on a source implementation tells generated `build` which members
the source never receives:

```hd fragment lang/annotations/typed-derivation/walkers-describers-and-sources/source-fills-defaults.hd
use std.meta.{Source, Variant, Field, Members, Key, fills_defaults}

trait Zero:
    fn zero() -> Self

struct Zeroes[S]:
    pub at: usize

@fills_defaults()
impl[S] Source[S] for Zeroes[S]:  # variant, next, and missing elided
    type Error = never

    fn member[F < Zero](&mut self, h: Field[S, F], previous: F?) -> Result[F, never]:
        .Ok(F::zero())
```

A template that passes `Zeroes` to `build` gives a member written
`label: Name = Name { text: "none" }` its declared default, so `Name` need
not implement `Zero`.

1. r[annot.impl-fact.fills-defaults.decl] `std.meta` declares the fact type `FillsDefaults`, limited to implementations by `@annotate(.Impl)`, and `fills_defaults() -> FillsDefaults`. The compiler recognizes `std.meta.fills_defaults` by its qualified name.
2. r[annot.impl-fact.fills-defaults] When a template's `build` call passes a source whose implementation carries `fills_defaults()`, generated `build` fills each member that declares a default from that default. It never offers such a member to the source.
3. r[annot.impl-fact.fills-defaults.exempt] Such a member's type need not satisfy that source's bounds.
4. r[annot.impl-fact.fills-defaults.scope] The fact changes only that derivation. Every other derivation of the type still walks, describes, and builds the member.
5. r[annot.impl-fact.fills-defaults.other] On any other implementation, `fills_defaults()` changes nothing.

A walker, describer, or source may also name a field fact whose members it
never receives:

```hd fragment lang/annotations/typed-derivation/walkers-describers-and-sources/walker-skips-fact.hd
use std.meta.annotate
use std.meta.{Walker, Variant, Field, skips}

@annotate(.Field)
struct Skip: pass

fn skip() -> Skip:
    Skip {}

@skips::[Skip]()
impl[S] Walker[S] for Writing:  # variant elided
    type Error = never

    fn member[F < Write](&mut self, h: Field[S, F], value: &F) -> Result[void, never]:
        self.out = self.out + value.write()
        .Ok(())
```

A template that passes `Writing` never sees a member marked `@skip()`, so
that member's type need not implement `Write`.

6. r[annot.impl-fact.skips.decl] `std.meta` declares the fact type `Skips[F]`, limited to implementations by `@annotate(.Impl)`, and `skips[F]() -> Skips[F]`. The compiler recognizes `std.meta.skips` by its qualified name and reads its type argument.
7. r[annot.impl-fact.skips] Suppose a template passes a walker, describer, or source whose implementation carries `skips::[F]()`. A member whose known facts hold a value of type `F` is omitted. It is omitted as `= pass` omits it, by [`annot.omit.skip`](#r-annot.omit.skip) and [`annot.omit.default`](#r-annot.omit.default).
8. r[annot.impl-fact.skips.known] A member's **known facts** are its decorators' values and the elements of the list literals its member lines write. A fact that a named list or a spread brings is not known, as [`annot.line.duplicate`](#r-annot.line.duplicate) states.
9. r[annot.impl-fact.skips.exempt] An omitted member's type need not satisfy any bound of that derivation's walkers, describers, or sources.
10. r[annot.impl-fact.skips.scope] The omission affects only this derivation. Other derivations keep the member as in [the scope rule for defaults](#r-annot.impl-fact.fills-defaults.scope).
11. r[annot.impl-fact.skips.no-default] In a derivation whose template calls `build`, an omitted member that declares no default is an error, reported at the opt-in and naming the member. Error: `omitted-member-without-default`.

> **Note.** Derived serde deserialization gives a skipped positional payload
> the separate type-level [`Default` rule](../std/serde.md#r-std-serde.skip.positional-read-default).
> Named members and other derivation protocols still use the declared-member
> rule above.

> **Why.** The source knows that it would answer a defaulted member with
> its default anyway. Saying so on the source keeps that knowledge in the
> library, instead of a compiler rule about one trait.

See also: [Omitted Members](#omitted-members).

### Derived Bounds

1. r[annot.bound.params] A derived implementation for a generic type gets `T < Trait` for each type parameter `T` that appears in a walked, described, or built member.
2. r[annot.bound.declared] A derived implementation also keeps every bound the type declares on its parameters. So `@derive(Eq) struct Pair[T < Eq & Debug]` derives `impl[T < Eq & Debug] Eq for Pair[T]`.
3. r[annot.bound.omitted] An omitted member contributes no bound.
4. r[annot.bound.recursive] Recursion is checked coinductively: while checking the members of `Tree[T]`, its own derived implementation is assumed to hold.
5. r[annot.bound.recursive.flag] A **flag method** is a static method with no parameters, no requirement row, and a `bool` result. A call of a flag method made while the same instance is still evaluating evaluates to `true`, in every build mode. So a cycle of flag calls joined by `&&` and `||` evaluates to its greatest fixpoint.
6. r[annot.bound.more] When a member needs more than `T < Trait`, as a `Map[T, V]` member needs `T < Hash`, the error suggests a derivation block whose header states the bounds. Error: `member-not-derivable`.

```hd complete
@derive(Eq, Debug)
struct Box[T]:
    value: T

fn same(a: Box[i32], b: Box[i32]) -> bool:
    a == b   # the derived implementation has T < Eq, and i32 meets it
```

```hd complete lang/annotations/typed-derivation/derived-bounds/a-cycle-of-flag-calls-is-its-greatest-fixpoint.hd
trait Fast:
    fn regular() -> bool

struct Leaf:
    x: i32

struct Tree:
    x: i32

impl Fast for Leaf:
    fn regular() -> bool:
        true

impl Fast for Tree:
    fn regular() -> bool:
        Leaf::regular() && Tree::regular()   # the inner call is true, so this is true
```

> **Why.** A derived per-type flag, such as a format's "this type writes
> directly", asks each member's flag; a recursive type asks its own. Rust
> answers its coinductive auto traits (`Send`, `Sync`) the same way.

> **Note.** A derived bound names the trait, as `T < Encode`. When a
> walker's strengthened bound asks for more, that bound is the obligation
> checked at the opt-in, and the diagnostic names it.

> **Note.** The stdlib's [typed CLI records](../std/cli.md#typed-records)
> use the same strengthened member bounds to require `Cli` at a derive.
> Their typed `Short[F < Cli]` field fact also requires a CLI-readable field.
> The typed `Positional[F < Cli]` field fact has the same bound.

See also: [`trait.derive.bounds`](09-traits.md#r-trait.derive.bounds),
[Derived Newtypes](09-traits.md#derived-newtypes).

### Limits

1. r[annot.limit.in-place] There is no in-place traversal: generated code never assigns a member of an existing value. A derived merge returns a new value.
2. r[annot.limit.interfaces] A package interface carries each template's body, the walker, describer, and source bodies it names, and the functions its facts call.
3. r[annot.limit.specialize] Each (target, walker) pair is one specialization of the generated traversal.

```hd complete
use std.ops.Default

@derive(Default)
struct Cart:
    items: List[string]

fn demo() -> Cart:
    Cart::default()   # a new value: a traversal never edits an existing one
```

> **Note.** A template declares no compile-time constants of its own, and
> shared constructor data has no typed handles. A wrapper walker cannot
> forward to a generic inner walker's `member`, as
> [`annot.walker.generic-member-hook-call`](#r-annot.walker.generic-member-hook-call)
> states.

> **Note.** Wire stability is documented, not checked. Reordering or
> renaming members or variants changes derived formats, `VariantInfo.index`,
> and derived `Ord`. A library may require explicit tags as facts.

### Undecided Parts

These parts of typed derivation are open design questions. An
implementation must not guess them:

| Part | State |
| --- | --- |
| Non-escaping handles | Whether a future non-escaping trait design makes handles non-escaping. |
| `Clone`'s module | Which standard module declares `Clone`. It is chosen with the standard library. |
| Derived-function cache | The API of the standard cache for derived associated functions. It is chosen with the standard library. |
| Function targets | Deriving for functions, as tool adapters need. A decorator before a function attaches a value, as [Prefix Decorators](#prefix-decorators) defines. |

## Serialization

A type opts into serialization for all formats by deriving or implementing
two `std.encoding` traits. They write and build values, including private members.

```text complete std/json/typed-json/json-serde-private-round-trip.hd
use std.encoding.{Serialize, Deserialize}

@derive(Serialize, Deserialize)
struct Session:
    pub user: string
    token: string
    expires_at: i64
```

1. r[annot.serde.definition] A type opts into serialization when it implements `std.encoding.Serialize`, and into deserialization when it implements `std.encoding.Deserialize`.
2. r[annot.serde.private-library-view] The opt-in covers private members, as [`annot.structure.private`](#r-annot.structure.private) allows.
3. r[annot.serde.derivable] `std.encoding` declares the [template](#templates) of each trait. So `@derive(Serialize)`, `@derive(Deserialize)`, and a derivation block for either trait are valid.
4. r[annot.serde.members] Every member that a derived `Serialize` walks must implement `Serialize`, and every member that a derived `Deserialize` builds must implement `Deserialize`.
5. r[annot.serde.members.error] A member that does not is an error, reported at the opt-in and naming the member. Error: `member-not-derivable`.
6. r[annot.serde.by-hand] A type may implement either trait by hand instead. A written implementation opts in too.
7. r[annot.serde.no-dyn] No format selects a type from the data: deserialization never constructs a polymorphic or `dyn` value from a payload. A payload that names its own type is data, not instructions: Java's gadget chains show where trusting it leads.
8. r[annot.serde.unique-wire-name] Within a derived record or a single named variant, two fields with the same statically known [wire name](../std/serde.md#r-std-serde.member-name.precedence) are an error at the later field. The check applies separately to the effective `Serialize` and `Deserialize` views. Error: `duplicate-wire-name`.

```text mixed lang/annotations/serialization/serde-derive-member-not-serialize.hd
use std.encoding.Serialize

struct Secret:
    value: i32

@derive(Serialize)  # error: member-not-derivable
struct Account:
    id: i32
    secret: Secret
```

> **Why.** Rust's serde and Swift's `Codable` work this way. A type
> opts in once, and each format is a writer or reader that the type's
> implementation drives. Adding a format then needs no change to any type.

> **Note.** A format declares no trait of its own for types to implement,
> so a type has exactly one serialized form for all formats. A derivation
> block's member lines, such as `cache = pass`, configure that one form.
> Per-format overriding is open.

> **Note.** Document member names may be configured by the ordinary
> [`std.encoding.Rename` field fact](../std/serde.md#member-names).
> It adds no language annotation form.

See also: [Boundary Encoding](10-modules.md#boundary-encoding),
[Serde](../std/serde.md), [Typed JSON](../std/json.md#typed-json).

### The `std.encoding` Module

The module `std.encoding` declares the two serialization traits and the format
protocol they drive. The block below is abridged: it shows the core of each
trait. [Serde](../std/serde.md) lists every method, with the data-type,
variant-form, keyed-reading and `skip` hooks it leaves out.

```text type-fragment
pub trait Serialize:
    fn serialize[W < Serializer](&self, out: &mut W) -> Result[void, W::Error]
    fn is_absent(&self) -> bool:
        false

pub trait Deserialize:
    fn deserialize[R < Deserializer](input: &mut R) -> Result[Self, R::Error]

pub trait Serializer:
    type Error
    fn null(&mut self) -> Result[void, Self::Error]
    fn bool(&mut self, value: bool) -> Result[void, Self::Error]
    fn int(&mut self, value: i64) -> Result[void, Self::Error]
    fn uint(&mut self, value: u64) -> Result[void, Self::Error]
    fn float(&mut self, value: f64) -> Result[void, Self::Error]
    fn text(&mut self, value: string) -> Result[void, Self::Error]
    fn begin_list(&mut self, len: usize) -> Result[void, Self::Error]
    fn end_list(&mut self) -> Result[void, Self::Error]
    fn begin_map(&mut self, len: usize) -> Result[void, Self::Error]
    fn key(&mut self, key: string) -> Result[void, Self::Error]
    fn end_map(&mut self) -> Result[void, Self::Error]
    fn begin_variant(&mut self, facts: Facts, v: &VariantInfo) -> Result[void, Self::Error]
    fn member(&mut self, m: &Member) -> Result[void, Self::Error]
    fn end_variant(&mut self) -> Result[void, Self::Error]

pub enum ValueKind:
    Null
    Bool
    Int
    Uint
    Float
    Text
    List
    Map
    Bytes

pub trait Deserializer:
    type Error
    type Mark < Copy
    fn mark(&mut self) -> Self::Mark
    fn reset(&mut self, to: Self::Mark) -> void
    fn release(&mut self, saved: Self::Mark) -> void:
        pass
    fn peek(&mut self) -> Result[ValueKind, Self::Error]
    fn is_null(&mut self) -> Result[bool, Self::Error]
    fn bool(&mut self, expected: string) -> Result[bool, Self::Error]
    fn int(&mut self, expected: string) -> Result[i64, Self::Error]
    fn uint(&mut self, expected: string) -> Result[u64, Self::Error]
    fn float(&mut self, expected: string) -> Result[f64, Self::Error]
    fn text(&mut self, expected: string) -> Result[string, Self::Error]
    fn begin_list(&mut self) -> Result[void, Self::Error]
    fn next_item(&mut self) -> Result[bool, Self::Error]
    fn begin_map(&mut self) -> Result[void, Self::Error]
    fn next_key(&mut self) -> Result[string?, Self::Error]
    fn begin_variant(&mut self, facts: Facts, choices: List[VariantInfo]) -> Result[usize, Self::Error]
    fn member(&mut self, m: &Member) -> Result[void, Self::Error]
    fn end_variant(&mut self) -> Result[void, Self::Error]
    fn invalid(&mut self, expected: string) -> Self::Error
    fn is_absent(&mut self) -> bool:
        false
```

1. r[annot.serde.module.v3] The standard module `std.encoding` declares `Serialize`, `Deserialize`, `Serializer`, `Deserializer`, and `ValueKind`, as above. `Facts`, `VariantInfo`, and `Member` are those of [`std.meta`](#the-stdmeta-module).
2. r[annot.serde.known] The compiler knows `Serialize` and `Deserialize` by name, for the boundary rule [`module.boundary.out`](10-modules.md#r-module.boundary.out). It knows no other part of `std.encoding`.
3. r[annot.serde.not-sealed] None of the five items is sealed. Any package may implement the four traits.

> **Why.** `Structure` may be named only inside a template, so a format
> cannot walk a type itself. The derived templates walk it once, for
> every format, and pass each member to the format's writer or reader.

> **Note.** The meaning of each `Serializer` and `Deserializer` call, the
> templates, and the standard implementations are library behavior, in
> [Serde](../std/serde.md).

## Error Derivation

**Error derivation** implements `Display`, `std.error.Error`, and `From`
for an error type from its `@error` lines. It is Rust's `thiserror` in hd:
messages, `@from`, `@source`, and transparent errors.

```text complete lang/annotations/error-derivation/error-derivation.hd
use std.error.Error

struct YamlError:
    line: i64

impl Display for YamlError:
    fn to_string(&self) -> string:
        "bad yaml at line ${self.line}"

impl Error for YamlError

@error
enum FsError:
    @error("not found: $path")
    NotFound(path: string)
    @error("permission denied: $_0")
    Denied(string)
    Busy

@error
enum LoadError:
    @error("cannot read $path")
    Read(path: string, @source error: FsError)
    @error("bad config")
    Yaml(@from error: YamlError)
    @error(transparent)
    Fs(@from error: FsError)

@error("config $name is missing")
struct MissingConfig:
    name: string

fn parse(text: string) -> Result[i64, YamlError]:
    .Err(YamlError { line: 1 })

fn load(text: string) -> Result[i64, LoadError]:
    value := parse(text)?
    .Ok(value)
```

`load` converts a `YamlError` through the generated
`impl From[YamlError] for LoadError`. `FsError.Busy` displays as `Busy`.

### Error Types

1. r[annot.error.intrinsic] `@error` is a compiler intrinsic, as `@derive` is. It is not an ordinary decorator and attaches no value.
2. r[annot.error.name] `@error` always means the intrinsic. A binding named `error` in scope, such as an import, does not change it.
3. r[annot.error.type] An **error type** is an enum with a bare `@error` line, or a struct with an `@error("...")` or `@error(transparent)` line.
4. r[annot.error.generates] For an error type `E`, the compiler generates `impl Display for E`, `impl Error for E`, and one `impl From[P] for E` for each `@from` member.
5. r[annot.error.ordinary] The generated implementations are ordinary implementations, under the ordinary rules for coherence and overlap.
6. r[annot.error.hand-written] A hand-written implementation of `Display`, `Error`, or a generated `From[P]` for an error type is an error, reported on that implementation. Error: `overlapping-impl`.

The forms are:

| Rule | Form | Written before | Meaning |
| --- | --- | --- | --- |
| r[annot.error.form.enum] Error enum | `@error` | an enum | makes the enum an error type |
| r[annot.error.form.variant-message] Variant message | `@error("...")` | a variant of an error enum | the variant's message |
| r[annot.error.form.variant-transparent] Transparent variant | `@error(transparent)` | a variant of an error enum with one payload member | forwards the message and the cause to that member |
| r[annot.error.form.data-message] Error struct | `@error("...")` | a struct | makes it an error type with that message |
| r[annot.error.form.data-transparent] Transparent struct | `@error(transparent)` | a struct with one field | makes it an error type that forwards to that field |
| r[annot.error.form.from] Conversion marker | `@from` | the only payload parameter of a variant of an error enum, or the only field of an error struct | generates `From` and marks the cause |
| r[annot.error.form.source] Cause marker | `@source` | one payload parameter of a variant of an error enum, or one field of an error struct | marks the cause |

7. r[annot.error.form.other] Any other `@error` line is an error, and so is any other `@from` or `@source` line inside an error type. A form on the wrong target is `decorator-target-kind`; an invalid argument or marker argument is `invalid-error-marker`, as the rules below specify.
8. r[annot.error.form.misplaced] A form written before a target that the table does not list for it is an error, reported on the form. Error: `decorator-target-kind`.
9. r[annot.error.form.misplaced.examples] So `@error` before a function or a newtype, and a bare `@error` before a struct, are each `decorator-target-kind`. So are `@error("...")` before an enum, and `@from` beside a second payload member.
10. r[annot.error.form.argument] An `@error` line whose arguments are neither one message nor `transparent` is an error, reported on the line. Error: `invalid-error-marker`.
11. r[annot.error.form.argument.examples] So `@error(opaque)`, `@error(42)`, and `@error("closed", "shut")` are each `invalid-error-marker`.
12. r[annot.error.form.marker-argument] An `@from` or `@source` line with arguments inside an error type, such as `@from(yaml)`, is an error, reported on the line. A marker takes no value. Error: `invalid-error-marker`.
13. r[annot.error.marker] Inside an error type, `from`, `source`, and `transparent` in these forms are markers, not names. A binding with the same name does not change them.
14. r[annot.error.marker.no-value] A marker attaches no value, so it is neither member metadata nor a fact.
15. r[annot.error.marker.outside] Outside an error type, `@from` and `@source` have no special meaning: each is an ordinary decorator.
16. r[annot.error.no-use] Writing `@error`, `@from`, or `@source` needs no `use std.error.Error`, as [`annot.derive.no-use`](#r-annot.derive.no-use) needs none for `Structure`. Code that names `Error` itself still imports it, as [`trait.error.import`](09-traits.md#r-trait.error.import) states.

```text mixed lang/annotations/error-derivation/error-hand-written-display.hd|lang/annotations/error-derivation/error-marker-outside.hd|lang/annotations/error-derivation/error-before-function.hd|lang/annotations/error-derivation/error-argument-identifier.hd|lang/annotations/error-derivation/error-from-marker-argument.hd
@error
enum ReadError:
    @error("closed")
    Closed

impl Display for ReadError:  # error: overlapping-impl
    fn to_string(&self) -> string: "read error"

enum Plain:
    Wrap(@from error: ReadError)  # error: unknown-name

@error("no tool")  # error: decorator-target-kind
fn tool() -> string:
    "hammer"

@error
enum WriteError:
    @error(opaque)  # error: invalid-error-marker
    Full
    @error("read failed")
    Read(@from(strict) error: ReadError)  # error: invalid-error-marker
```

> **Why.** Typed derivation generates one implementation per trait. An
> error type needs one `From` per marked variant, each a different
> instantiation, and `Display`, `Error`, and `From` all come from the same
> markers. One intrinsic generates them together.

> **Why.** Error derivation has no error codes. Inside a program the
> variant is the code: code finds it with `find::[T]()` and matches it. Codes
> for logs and APIs belong to a boundary-safe report type.

### Error Messages

1. r[annot.error.message.string] A message is an ordinary interpolated string, as [String Interpolation](05-expressions.md#string-interpolation) defines. A prefixed string is not a message, since it would run a user function each time the error is shown. Error: `invalid-error-marker`.
2. r[annot.error.message.scope] A variant's message sees the variant's named payload members by name, and its unnamed payload members as `_0`, `_1`, and so on. The message reads the value through `&self`, so a member whose type is not copied is bound as `&F`, as [`ref.match.borrow`](13-values-and-references.md#r-ref.match.borrow) binds it.
3. r[annot.error.message.unnamed] Unnamed payload members are numbered from zero, in declaration order.
4. r[annot.error.message.shared] A variant's message also sees the enum's named [shared fields](08-data-and-enums.md#shared-fields) by name.
5. r[annot.error.message.shared-unnamed] Unnamed shared data is not in scope, so `$_0` and `$_1` always name the variant's unnamed payload members.
6. r[annot.error.message.data] A struct's message sees the struct's fields by name.
7. r[annot.error.message.checked] A message is type-checked as ordinary code in that scope. A name that resolves to nothing is an error. Error: `unknown-name`.
8. r[annot.error.message.display] Each interpolated value must implement `Display`, as [`expr.interp.no-display`](05-expressions.md#r-expr.interp.no-display) requires. Error: `unsatisfied-trait-bound`.
9. r[annot.error.message.no-self] A message is not inside a method, so `self` names nothing there, and `$self` in a message is an error. Error: `unknown-name`.
10. r[annot.error.message.eval] The generated `to_string` evaluates the value's message each time it is called, with the value's members bound.
11. r[annot.error.message.absent] A variant without a message displays as its variant name, as `FsError.Busy` displays as `Busy`.

```text mixed lang/annotations/error-derivation/error-message-unknown-name.hd|lang/annotations/error-derivation/error-message-not-display.hd|lang/annotations/error-derivation/error-message-self.hd|lang/annotations/error-derivation/error-message-shared-unnamed.hd
struct Span:
    start: i64

@error
enum ParseError:
    @error("bad token $token")  # error: unknown-name
    BadToken(text: string)
    @error("bad span $span")  # error: unsatisfied-trait-bound
    BadSpan(span: Span)
    @error("bad $self")  # error: unknown-name
    Other

@error
enum HttpError(i32):
    @error("denied: $_0")
    Denied(string) -> HttpError(403)
    @error("status $_0")  # error: unknown-name
    Missing -> HttpError(404)
```

In `HttpError`, `$_0` names `Denied`'s payload member, never the shared
status code, so `Missing` has no `_0` in scope.

> **Why.** `$self` would call the generated `to_string` from inside itself
> and never finish.

### Error Causes

1. r[annot.error.source.reference-result] The generated `Error.source` returns a shared reference to the cause member, or `.None` when it has none.
2. r[annot.error.cause.member] A variant's or struct's cause member is its `@from` or `@source` member.
3. r[annot.error.cause.explicit] A variant or struct without `@from` or `@source` has no cause. There is no automatic cause and no field-name convention.
4. r[annot.error.cause.one] A variant or struct has at most one `@from` or `@source` member. A second one is an error, reported on that member. Error: `invalid-error-marker`.
5. r[annot.error.cause.one-marker] A member carries at most one of `@from` and `@source`; `@from` already marks the cause. A second cause marker on one member is an error, reported on that marker. Error: `invalid-error-marker`.
6. r[annot.error.cause.type] A cause member's type must implement `Error`. Error: `unsatisfied-trait-bound`.
7. r[annot.error.cause.optional] A `@source` member may instead have the type `E?`, where `E` implements `Error`. A `.None` member gives no cause.
8. r[annot.error.cause.lent] The generated `source` lends the cause member from `self` as `&dyn Error`, by [`trait.error.reference-source`](09-traits.md#r-trait.error.reference-source). It never copies or moves the member, so a cause need not be `Copy`.

```text mixed lang/annotations/error-derivation/error-derivation.hd|lang/annotations/error-derivation/error-second-cause.hd|lang/annotations/error-derivation/error-cause-not-error.hd
@error("disk full")
struct DiskError:
    free: i64

@error
enum SaveError:
    @error("cannot save $path")
    Write(path: string, @source error: DiskError?)
    @error("save failed")
    Other(@source error: DiskError)
    @error("two causes")
    Both(@source first: DiskError, @source second: DiskError)  # error: invalid-error-marker
    @error("bad path")
    Path(@source reason: i64)  # error: unsatisfied-trait-bound
```

### Error Conversions

1. r[annot.error.from.generate] `@from` on a variant's only payload member of type `P` generates `impl From[P] for E`, whose `from` builds that variant.
2. r[annot.error.from.data] `@from` on an error struct's only field generates the same implementation, whose `from` builds the struct value.
3. r[annot.error.from.unmarked] A member without `@from` generates no `From`, so `Invalid(reason: string)` never yields `From[string]`.
4. r[annot.error.from.same-type] Two `@from` members of one type `P` generate overlapping implementations of `From[P]`. The later one is an error, reported on its member. Error: `overlapping-impl`.
5. r[annot.error.from.type-parameter] A `@from` member whose type is a bare type parameter is an error. Error: `invalid-error-marker`.

```text mixed lang/annotations/error-derivation/error-from-same-type.hd|lang/annotations/error-derivation/error-from-type-parameter.hd
@error("bad yaml")
struct YamlError:
    line: i64

@error
enum RuleError:
    @error("bad utils")
    Utils(@from error: YamlError)
    @error("bad rule")
    Rule(@from error: YamlError)  # error: overlapping-impl

@error
enum AppError[E]:
    @error("inner failed")
    Inner(@from error: E)  # error: invalid-error-marker
```

> **Why.** `impl[E] From[E] for AppError[E]` would overlap every other
> `From` of `AppError`, as a generic `#[from]` field does in Rust. Code
> converts such an error explicitly, as in `map_err(AppError.Inner)`.

### Transparent Errors

1. r[annot.error.transparent.display] A transparent variant or struct displays as its one member displays.
2. r[annot.error.transparent.source] Its `source` returns that member's own `source`, so a chain does not repeat the inner message.
3. r[annot.error.transparent.type] The member's type must implement `Error`. Error: `unsatisfied-trait-bound`.

```text complete lang/annotations/error-derivation/error-derivation.hd
@error
enum RepoError:
    @error("missing $_0")
    Missing(string)

@error(transparent)
pub struct PublicError:
    @from
    repr: RepoError
```

`PublicError` hides `RepoError` behind a stable public type, and `?`
converts a `RepoError` into it.

> **Note.** Because a transparent value's `source` skips the inner error,
> `find::[Inner]()` does not see that inner error itself, as in Rust.

### Generated Error Bounds

1. r[annot.error.bound.display] For a generic error type, the generated `Display` gets `P < Display` for some type parameters. That is each `P` that is the type of an interpolated member or a transparent member.
2. r[annot.error.bound.error] The generated `Error` gets `P < Error` for each type parameter `P` that is the type of a `@from` or `@source` member.
3. r[annot.error.bound.display-carried] The generated `Display` gives no bound to a type parameter that is only carried.
4. r[annot.error.bound.transparent-source] The generated `Error` gets `P < Error` for each type parameter `P` that is the type of a transparent member, so its `source` can forward.
5. r[annot.error.bound.carried] The generated `Error` gets `P < Inspectable` for each type parameter `P` that is only carried. Such a `P` is the type of no interpolated, transparent, `@from`, or `@source` member.
6. r[annot.error.bound.interpolated] The generated `Error` gets `P < Display & Inspectable` for each type parameter `P` that only interpolated members have as their type. That is, an interpolated member has the type `P`, and no transparent, `@from`, or `@source` member does.

```text complete lang/annotations/error-derivation/error-generated-bounds.hd|lang/annotations/error-derivation/error-interpolated-bound.hd
@error
enum TaskError[E, T]:
    @error("task $name failed")
    Failed(name: string, @source error: E, input: T)

@error
enum Wrapped[P]:
    @error(transparent)
    Inner(error: P)

@error
enum Named[T]:
    @error("got $value")
    Got(value: T)
```

`TaskError[E, T]` gets `impl[E < Error, T < Inspectable] Error for
TaskError[E, T]`, and its `Display` needs no bound on `E` or `T`.
`Wrapped[P]` gets `impl[P < Display] Display for Wrapped[P]` and
`impl[P < Error] Error for Wrapped[P]`. Its transparent member has no
`@from`, since a `@from` member of a bare type parameter is invalid.
`Named[T]` gets `impl[T < Display] Display for Named[T]` and
`impl[T < Display & Inspectable] Error for Named[T]`.

> **Why.** An `impl Error` needs an inspectable target, as
> [`trait.error.not-inspectable`](09-traits.md#r-trait.error.not-inspectable)
> states, and an unbounded type parameter is not inspectable. `Display`
> needs no such bound, so it keeps none.

See also: [Error Trait](09-traits.md#error-trait),
[Conversion Trait](09-traits.md#conversion-trait),
[Propagation](05-expressions.md#propagation).
