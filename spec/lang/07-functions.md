# Functions

Status: language specification draft.

This chapter defines functions, hd-lang's primary unit of behavior.

1. r[fn.kind.ordinary] Methods, entry points, tests, tools, workflows, and generated adapters are ordinary functions with additional library metadata or calling conventions.

```hd complete
fn square(n: i32) -> i32: n * n

fn demo() -> i32:
    square(3) + square(4)   # 25
```

## Declarations

A named function declares typed parameters and a result type.

```text fragment lang/functions/functions.hd
fn add(a: i32, b: i32) -> i32:
    a + b

fn load_user!(id: UserId) -> Result[User, DbError] $ Database:
    ...
```

1. r[fn.decl.suspending] A name ending in `!` declares a suspending function.
2. r[fn.decl.requirements] A trailing `$` clause declares requirements.
3. r[fn.limit.complexity] An implementation may limit the work of checking one item, such as a function body. The limit is implementation-defined.
4. r[fn.limit.complexity.error] An item whose check exceeds that limit is an error, reported on the item. Error: `item-too-complex`.

### Parameter And Result Types

1. r[fn.decl.parameter-types] Named functions must declare every parameter type.
2. r[fn.decl.result-required-pub] A public function, a public inherent method, a trait method, and a method of a trait implementation must also declare its result type. Omitting it is an error. Error: `missing-result-type`.
3. r[fn.decl.result-omitted-private] A non-public function, a non-public inherent method, or a local `fn` declaration may omit `-> type`.
4. r[fn.decl.result-inferred] Its result type is then inferred from its body, as for a nonrecursive closure.
5. r[fn.decl.result-inferred.common] The inferred result is the [least common type](04-type-system.md#least-common-type) of the body's final value and every `return` operand.
6. r[fn.decl.result-inferred.void] The inferred result is `void` when the body produces no value.
7. r[fn.decl.row-omitted] Such a function may also omit its requirement clause. Its row is then inferred as specified in [Requirements and Suspension](11-requirements-and-suspension.md).
8. r[fn.decl.suspension-not-inferred] Suspension is never inferred: it is part of the function's name.

```text mixed lang/functions/declarations/public-function-missing-result-type.hd|lang/functions/declarations/public-method-missing-result-type.hd
pub fn identity(x: i32): x  # error: missing-result-type

struct Cart:
    count: i32

impl Cart:
    pub fn total(self):  # error: missing-result-type
        self.count
```

> **Why.** Every signature that another file can see is written out. So a
> caller in another file never waits for a callee's body to be checked.
> Files can then be checked in parallel.

### Opaque Results

```hd complete
fn coordinates() -> (impl Display, impl Display):
    (+1, "east")
```

1. r[fn.opaque.named-function] Any named function, including a trait declaration or implementation method, may declare an [opaque result](04-type-system.md#opaque-result-types).
2. r[fn.opaque.nested] A return annotation may contain multiple opaque type occurrences, including nested type arguments, tuples and optional types.
3. r[fn.opaque.occurrence-same-type] For each opaque occurrence, every value supplied at that occurrence must have the same hidden concrete type. Error: `type-mismatch`.
4. r[fn.opaque.occurrence-no-join] Distinct hidden types at one occurrence are not joined or converted to choose a common hidden type.
5. r[fn.opaque.occurrence-bound] Each hidden concrete type must satisfy its occurrence's declared trait bound and associated-type bindings. Error: `unsatisfied-trait-bound`.

### Recursion Without A Result Type

1. r[fn.decl.omitted-recursion] A function whose result type is omitted must not be recursive through functions whose result types are all omitted, itself included.
2. r[fn.decl.omitted-cycle] A cycle of functions with omitted result types that call each other, directly or through one another, is an error. Error: `recursive-function-needs-result-type`.
3. r[fn.decl.omitted-cycle.report] The error is reported once, on the member of the cycle that appears first in source order.
4. r[fn.decl.omitted-cycle.resolve] Adding a result type to any member of the cycle resolves it.

```text mixed lang/functions/declarations/mutual-recursion-omitted-results.hd
fn is_even(n: i32):  # error: recursive-function-needs-result-type
    if n == 0: true
    else: is_odd(n - 1)

fn is_odd(n: i32):
    if n == 0: false
    else: is_even(n - 1)
```

### Bodies And Control Paths

1. r[fn.body.final-value] The body's normal final value must be assignable to the declared or inferred result.
2. r[fn.body.early-return] Explicit `return` may complete the function earlier.
3. r[fn.body.paths] Every reachable control path must do one of three things. It returns a value assignable to the declared result, falls through with such a final value, or completes abruptly by propagation or panic.
4. r[fn.body.value-less-fallthrough] A non-`void` function with a reachable value-less fallthrough is an error. Error: `missing-return-value`.
5. r[fn.body.infinite-loop] A path that enters an [infinite loop](06-control-flow.md#r-flow.while.infinite) that no `break` targets never completes, so it needs no value.
6. r[fn.body.void-drops] A function or closure whose result type is `void`, written or taken from its context, drops the value of a final expression. An earlier statement's value is dropped the same way, so a final [must-use value](06-control-flow.md#must-use-values) is an error. A [test block](05-expressions.md#r-expr.try.test.final-value.dropped) is the exception.

```text mixed lang/functions/declarations/missing-return-value.hd
fn invalid(flag: bool) -> i32:
    if flag:  # error: missing-return-value
        return 1
```

```text mixed lang/functions/declarations/void-body-drops-its-last-value.hd|lang/functions/declarations/void-body-ends-in-a-must-use-value.hd
fn first() -> i32?: .Some(1)

struct Counter:
    n: i32

impl Counter:
    fn next(&mut self) -> i32:
        self.n += 1
        self.n

fn twice(counter: &mut Counter) -> void:
    counter.next()
    counter.next()  # valid: the number is dropped

fn skip() -> void:
    first()  # error: discarded-must-use-value
```

> **Why.** A call whose result nobody needs may stand on any line of a body,
> the last one included, as in Kotlin, Swift and TypeScript. A `return`
> with a value in a `void` function stays an error, since it says that the
> value matters.

### Function Names

1. r[fn.name.unique] Function names are unique in their scope.
2. r[fn.name.no-overloading] hd-lang has no function or method overloading: one name resolves to one declaration in its scope.

```text mixed lang/names/name-categories/overload.hd
fn value(input: i32) -> i32: input

fn value(input: string) -> string: input  # error: duplicate-module-name
```

### Same-Line Bodies

1. r[fn.body.same-line] A same-line body is permitted when it contains one simple statement.

```text complete lang/lexical/whitespace-and-indentation/layout.hd
fn test() -> void $ Console: println("hi")
```

### Local Functions

A named function may also be declared inside an executable block suite:

```text complete lang/functions/declarations/local-functions.hd
fn total_with_bonus(values: List[i32], bonus: i32) -> i32:
    fn add_bonus(value: i32) -> i32:
        value + bonus

    let total: i32 = 0
    for value in values:
        total = total + add_bonus(value)
    total
```

1. r[fn.local.declare] A named function may be declared inside an executable block suite.
2. r[fn.local.scope] Its name is visible from that declaration onward and within its own body.
3. r[fn.local.capture-rules] It can capture enclosing local values under the same capture rules as a closure.
4. r[fn.local.private] It cannot be marked `pub` or used from another module.

See also: [Captures](#captures).

## Parameters

This section defines how parameters are initialized and passed.

```text mixed lang/functions/functions.hd|lang/references/writing-through-a-reference/readonly-mutation.hd
fn inspect(user: User) -> string: user.name

fn rename(user: &mut User, name: string) -> void:
    user.name = name
```

1. r[fn.param.init-order] Parameters are evaluated and initialized from left to right after argument mapping.
2. r[fn.param.fixed] A parameter that is not `mut` is a non-reassignable binding: its name cannot be reassigned. Reassigning one is an error. Error: `non-reassignable-parameter-binding`.
3. r[fn.param.primitive] Primitive parameters pass by value.
4. r[fn.param.by-value] Every other parameter that is not a reference passes by value too. The callee gets its own copy of an argument whose type is `Copy`, and takes any other argument, which moves ([`ref.copy.moves`](13-values-and-references.md#r-ref.copy.moves)). A list or a map argument moves.
5. r[fn.param.reference] A `&T` parameter passes a reference, through which the callee reads the caller's place or object. Through a `&mut T` parameter it may also write.
6. r[fn.param.mut] `mut` before a parameter name, as in `mut a: S`, marks the callee's own value of the argument, which may change.
7. r[fn.param.mut.by-value] A `mut` parameter takes its argument as [`fn.param.by-value`](#r-fn.param.by-value) states. A `Copy` argument moves in at the caller's last use of it and is copied otherwise. In the copy case the caller's value is then unchanged unless the callee returns the copy and the caller keeps it.
8. r[fn.param.mut.reassign] A `mut` parameter may be reassigned as a whole, and a struct field of one is a [writable place](04-type-system.md#writable-places).
9. r[fn.param.mut.binding] `mut a: T` marks the binding, not the type, so `mut a: S` with a struct `S` is valid and `a: mut S` is the syntax error of [`grammar.type.no-mut`](02-grammar.md#r-grammar.type.no-mut).
10. r[fn.param.mut.closure] A closure parameter may be `mut` in the same way.
11. r[fn.limit.parameters] A function, a method, a local function, or a closure declares at most 32 value parameters. A function type such as `fn(i32) -> i32` has at most 32 inputs, so every function type has values. A method's receiver counts as a parameter, and so does a vararg parameter.
12. r[fn.limit.parameters.error] A declaration or function type with more is an error, reported on its 33rd parameter or input. Error: `too-many-parameters`.

```text mixed lang/functions/parameters/reassign-parameter.hd
fn normalize(value: i32) -> i32:
    value = 0  # error: non-reassignable-parameter-binding
    value
```

```hd complete
struct Counter:
    n: i32

fn bumped(mut c: Counter) -> Counter:
    c.n += 1   # changes the copy, which is returned
    c

fn bump(mut c: Counter) -> void:
    c.n += 1   # changes only the copy: the caller's value is unchanged
```

> **Note.** A `mut` parameter never changes the caller's value in place. A
> reference parameter, `&mut T`, does; [Values And
> References](13-values-and-references.md) states the syntax.

### Positional And Named Arguments

A call may mix positional and named arguments:

```text fragment lang/functions/functions.hd
resize(640, height=480)
```

1. r[fn.arg.mix] Calls may mix positional and named arguments.
2. r[fn.arg.positional-first] Positional arguments must come first.
3. r[fn.arg.positional-after-named] A positional argument must not follow a named argument.
4. r[fn.arg.labels] Named argument labels are parameter names and are part of the source-level calling interface.
5. r[fn.arg.unknown-name] A named argument that names no parameter is an error. Error: `unknown-named-argument`.
6. r[fn.arg.once] A parameter must receive one value, either explicitly or from its default.
7. r[fn.arg.duplicate] Supplying a parameter more than once is an error. Error: `duplicate-argument`.

```text mixed lang/expressions/postfix-expressions/calls/unknown-named-argument.hd|lang/expressions/postfix-expressions/calls/duplicate-argument.hd
fn resize(width: i32, height: i32) -> i32: width * height

fn area() -> i32: resize(640, depth=480)   # error: unknown-named-argument
fn twice() -> i32: resize(640, width=480)  # error: duplicate-argument
```

### Default Values

A parameter may declare a default:

```text illustrative-pseudocode
fn connect(host: string, port: i32 = 443, tls: bool = true) -> Connection:
    ...
```

1. r[fn.default.allowed] A parameter may declare a default.
2. r[fn.default.order-final-function] After the first default, each subsequent non-vararg parameter requires a default, with one exception. The final parameter may omit it for a function type or a type parameter bounded by zero-argument `Fn` or `FnMut` ([`fn.trailing.fn-bound`](#r-fn.trailing.fn-bound)). Any other missing default in that sequence is an error. Error: `default-order`.
3. r[fn.default.omit] Calls may omit only parameters that have defaults.
4. r[fn.default.eval] Defaults are evaluated for each call, in parameter declaration order, after all explicit argument expressions have been evaluated.
5. r[fn.default.scope] A default may refer to earlier parameters but not later parameters.
6. r[fn.default.later-parameter] A default that names a later parameter is an error. Error: `binding-not-yet-visible`.
7. r[fn.default.earlier-borrows] A default reads an earlier parameter as a shared borrow of that parameter's argument. A `Copy` parameter reads as its value. A use that moves a parameter that is not `Copy` out of the default is an error. The call still consumes its arguments after its defaults run. Error: `move-out-of-place`.
8. r[fn.default.final-function] A call may supply such a final function-typed parameter by a [trailing block](#trailing-callback-blocks) or a named argument, and omit the defaulted parameters before it.
9. r[fn.default.observable-effects] The observable effects of a default must occur on every call that omits its argument, even when its result is constant.

```text complete lang/functions/parameters/default-before-final-function.hd
fn retry(times: i32, backoff: i32 = 100, body: fn() -> void) -> void:
    body()

fn run() -> void:
    retry(3):
        pass
    retry(3, backoff=10):
        pass
    retry(3, body=fn(): pass)
```

> **Why.** As in Kotlin and Swift, defaulted options may come before a
> trailing body. A trailing block or a named argument always reaches
> the final parameter.

#### Requirement-Free Defaults

1. r[fn.default.requirement-free] A default expression must be **requirement-free**: it must not use a provider and must not suspend.
2. r[fn.default.requirement-free.syntax] Concretely, it must not contain `$.use`, a provider scope, or a bang call.
3. r[fn.default.requirement-free.calls] Every function, method, closure, or function value it calls must have an empty requirement row.
4. r[fn.default.requirement-free.signatures] The check reads only signatures, never function bodies, because both properties are part of every callable's type.
5. r[fn.default.requirement-free.uniform] The check applies equally to named functions, function values, and dynamic trait methods.
6. r[fn.default.effects] A default may otherwise evaluate any expression, including calls that mutate state.
7. r[fn.default.provider] A default that uses a provider, in a parameter, struct field, or shared enum constructor parameter, is an error. Error: `requirement-in-default`.
8. r[fn.default.suspends] A default that suspends is an error. Error: `suspension-forbidden-context`.

```text mixed lang/functions/parameters/parameter-default-order.hd|lang/functions/parameters/parameter-default-later-parameter.hd|lang/functions/parameters/parameter-default-requires-provider.hd|lang/functions/parameters/suspending-parameter-default.hd
trait Clock:
    fn now(&self) -> i32

fn current_time() -> i32 $ Clock:
    $.use(Clock).now()

fn wait!() -> i32: 1

fn bad(first: i32 = 1, second: i32) -> i32: second                     # error: default-order
fn span(start: i32 = finish, finish: i32 = 10) -> i32: finish - start  # error: binding-not-yet-visible
fn stamp(time: i32 = current_time()) -> i32 $ Clock: time              # error: requirement-in-default
fn late(value: i32 = wait!()) -> i32: value                            # error: suspension-forbidden-context
```

> **Note.** Because defaults run after all explicit arguments, in parameter
> declaration order, the effects of a default are ordered.

### Varargs

A final positional parameter may write `...` after its name. It collects
the call's remaining positional arguments into its declared type:

```text fragment lang/functions/functions.hd
fn sum(values...: List[i32]) -> i32:
    ...
```

1. r[fn.vararg.form] A final positional parameter may write `...` after its name, as in `values...: List[i32]`. It is then a **vararg**.
2. r[fn.vararg.type] The type after `:` is the parameter's type inside the body, as for any parameter, so `values` above is a `List[i32]`.
3. r[fn.vararg.type.kinds] A vararg whose type is not `List[T]`, a tuple type, or a type parameter bounded by `Tuple` is an error. Error: `type-mismatch`.
4. r[fn.vararg.collect] A call supplies a vararg zero or more separate positional arguments, which are collected into its type, or one [positional spread](05-expressions.md#positional-spreads) of that type.

```text fragment lang/functions/functions.hd
sum()
sum(1, 2, 3)
sum(items...)
```

1. r[fn.vararg.collect.list] For `List[T]`, each argument is checked against `T`, and the list holds the arguments in order.
2. r[fn.vararg.collect.tuple-expr] For a tuple type, the arguments are collected exactly as the tuple expression of them, against that type, by [Tuple Expressions](05-expressions.md#parenthesized-and-tuple-expressions) and [Tuple Rest Elements](05-expressions.md#tuple-rest-elements). So `call(g, 1, 2, xs...)` collects `(1, 2, xs...)`. Error: `type-mismatch`.
3. r[fn.vararg.tuple-param.expected] Another argument may solve the vararg's `Tuple`-bounded type parameter, as `f` solves `Args` below. Then the vararg's arguments are checked against that solved tuple as an expected type.
4. r[fn.vararg.tuple-param.infer] When no other argument solves it, inference solves it as the tuple of the argument types, one element per argument, with no join.
5. r[fn.vararg.no-auto-spread] A tuple argument is never spread automatically: it is one element of the collected tuple.

```text complete lang/functions/parameters/tuple-bound-vararg-call.hd|lang/functions/parameters/call-rest-inference.hd|lang/functions/parameters/tuple-vararg-infer.hd
use std.ops.{Fn, Tuple}

fn add2(a: i32, b: i32) -> i32: a + b
fn neg(a: i32) -> i32: -a
fn zero() -> i32: 0
fn g(a: usize, b: usize, xs...: List[i32]) -> usize: a + b + xs.len()

fn call[Args < Tuple, O, $R](f: Fn[Args, O, $ R], args...: Args) -> O $ R:
    f(args...)

fn pack[Args < Tuple](args...: Args) -> Args: args

fn run(pair: (i32, i32)) -> i32:
    call(add2, 1, 2) + call(neg, 5) + call(zero) + call(add2, pair...)

fn tail(xs: List[i32]) -> usize: call(g, 1, 2, 3, 4) + call(g, 1, 2, xs...)
```

| Call | `Args` |
| --- | --- |
| `call(add2, 1, 2)` | `(i32, i32)`, from `add2` |
| `call(neg, 5)` | `(i32,)` |
| `call(zero)` | `()` |
| `call(add2, pair...)` | `(i32, i32)`, which the spread matches |
| `call(g, 1, 2, 3, 4)` | `(usize, usize, List[i32]...)`, from `g`; `3` and `4` form the rest |
| `call(g, 1, 2, xs...)` | `(usize, usize, List[i32]...)`, from `g`; `xs` is the rest |
| `call(add2, (1, 2))` | `(i32, i32)`, which the one argument `(1, 2)` does not fill |
| `pack(1, "a")` | `(i32, string)`, from the arguments |

1. r[fn.vararg.final] A vararg that is not the last positional parameter is an error. Error: `nonfinal-vararg`.
2. r[fn.vararg.no-default] A vararg has no default expression.
3. r[fn.vararg.named] Passing a vararg by name passes its collected value without spread syntax, as in `sum(values=[1, 2])` or `call(add2, args=(1, 2))`.

A function value keeps a `List[T]` vararg, as [Vararg Inputs](#vararg-inputs)
states:

```text complete lang/functions/function-types-and-values/function-type-constructors/vararg-function-values.hd
fn count(values...: List[i32]) -> usize: values.len()

fn main() -> usize:
    f := count
    f(3, 4, 5)
```

Here `f` has type `fn(List[i32]...) -> usize`.

```text mixed lang/functions/parameters/nonfinal-vararg-declaration.hd|lang/functions/parameters/vararg-type-not-collection.hd|lang/types/nominal-and-structural-types/function-type-rest-not-list.hd|lang/functions/parameters/tuple-vararg-no-auto-spread.hd
use std.ops.{Fn, Tuple}

fn scaled(values...: List[i32], factor: i32) -> i32: factor  # error: nonfinal-vararg
fn count(values...: i32) -> i32: values                       # error: type-mismatch
fn apply(callback: fn(i32...) -> i32) -> i32: 0               # error: type-mismatch

fn add2(a: i32, b: i32) -> i32: a + b
fn call[Args < Tuple, O, $R](f: Fn[Args, O, $ R], args...: Args) -> O $ R: f(args...)
fn nested() -> i32: call(add2, (1, 2))                         # error: type-mismatch
```

> **Why.** Declaring `args...` mirrors spreading `args...`. The type after
> `:` is the type the body sees, so a vararg needs no type rule of its own.
> A `List[T]` vararg shows in the function's type as a rest element, so a
> function value keeps its varargs.

See also: [Positional Spreads](05-expressions.md#positional-spreads).

## Function Types And Values

Functions are values. A plain function type lists parameter types and a
result:

```text type-fragment
fn(string) -> string
fn!(UserId) -> Result[User, DbError] $ Database
```

1. r[fn.type.values] Functions are values.
2. r[fn.type.form] A plain function type lists parameter types and a result.
3. r[fn.type.no-names] Parameter names and default values are not part of a function value type.
4. r[fn.type.positional] Calling through a function value therefore uses positional arguments only and does not inherit declaration defaults. Error: `argument-count`.
5. r[fn.type.positional.named] A named argument in a call through a function value names no parameter, so it is an error. Error: `unknown-named-argument`.
6. r[fn.type.parts] Suspension and requirement rows are part of the type.

### Function Type Constructors

Every function type is exact sugar for one of two standard constructors that
`std.ops` declares:

| Sugar | Constructor form |
| --- | --- |
| `fn(A, B) -> O $ R` | `Fn[(A, B), O, $ R]` |
| `fn!(A, B) -> O $ R` | `SuspendFn[(A, B), O, $ R]` |
| `fn(A) -> O` | `Fn[(A,), O, $()]` |
| `fn() -> O $ Db + Cache` | `Fn[(), O, $ Db + Cache]` |

```text complete lang/functions/function-types-and-values/function-type-constructors/function-type-constructors.hd
use std.ops.{Fn, SuspendFn}

trait Database

fn check(id: i32, name: string) -> bool: id > 0
fn load!(id: i32) -> string $ Database: "user"

fn spelled() -> Fn[(i32, string), bool, $()]:
    check

fn sugared(callback: Fn[(i32, string), bool, $()]) -> fn(i32, string) -> bool:
    callback

fn suspending() -> SuspendFn[(i32,), string, $ Database]:
    load

fn invoke[F < Fn(i32) -> i32](f: F, value: i32) -> i32:
    f(value)

fn invoke_tuple[F < Fn[(i32,), i32, $()]](f: F, value: i32) -> i32:
    f.call((value,))
```

1. r[fn.type.ctor.decl.contextual] In type positions, `std.ops` declares `Fn[I, O, $R]` and `SuspendFn[I, O, $R]` as plain and suspending function type constructors.
2. r[fn.type.ctor.inputs] The inputs argument is one tuple type whose elements are the parameter types, such as `()`, `(A,)`, or `(A, B)`. It may also be a type parameter bounded by `Tuple`.
3. r[fn.type.ctor.no-flatten] A tuple is never flattened into parameters: `Fn[((A, B),), O, $ R]` takes one pair, and `Fn[(A, B), O, $ R]` takes two values.
4. r[fn.type.ctor.row] The row argument is row-kinded. A function type without a requirement clause has the empty row `$()`, and several keys are joined with `+`, as in `$ Db + Cache`.
5. r[fn.type.ctor.row.dollar] The row argument is a [row slot](11-requirements-and-suspension.md#row-slots), so one key or a row alias is written after `$` too, as in `Fn[(), O, $ Db]` and `Fn[(), O, $ AppRow]`. A bare one is an error. Error: `generic-kind-mismatch`.
6. r[fn.type.ctor.tuple-trait] `std.ops` also declares `Tuple`, an empty sealed marker trait that every tuple type implements, `()` and `(A,)` included.
7. r[fn.type.ctor.tuple-trait.rest] A tuple type with a [rest element](04-type-system.md#rest-elements) is a tuple type and implements `Tuple`, so `Args` may be `(i32, List[i32]...)`.
8. r[fn.type.ctor.inputs-tuple] An inputs argument that is not a tuple type or a type parameter bounded by `Tuple` is an error. Examples are `Fn[i32, i32, $()]`, and `Fn[Args, O, $ R]` with an unbounded `Args`. Error: `generic-kind-mismatch`.
9. r[fn.type.ctor.sugar] `fn(A) -> O $ R` and `Fn[(A,), O, $ R]` denote the same type, and so do `fn!(A) -> O $ R` and `SuspendFn[(A,), O, $ R]`.
10. r[fn.type.ctor.anywhere] Either spelling is valid anywhere a type may appear, including implementation targets.
11. r[fn.type.ctor.diagnostics] Diagnostics print a function type in its sugar form, as they print `T?` for `Option[T]`.
12. r[fn.type.ctor.imports] The sugar needs no import. The names `Fn`, `SuspendFn`, and `Tuple` are imported where they are written, as in `use std.ops.Fn`.
13. r[fn.type.ctor.opaque-sources] The constructors have no fields and no construction syntax. Function values come only from function names, closures, one-payload variant constructors, instantiated generic functions, and [method references](#method-references).

```text mixed lang/functions/function-types-and-values/function-type-constructors/function-type-non-tuple-inputs.hd|lang/functions/function-types-and-values/function-type-constructors/function-type-unbounded-inputs.hd|lang/functions/function-types-and-values/function-type-constructors/tuple-trait-bound.hd
use std.ops.{Fn, Tuple}

trait Describe:
    fn describe(&self) -> string

impl[Args < Tuple, O, $R] Describe for Fn[Args, O, $ R]:
    fn describe(&self) -> string: "function"

fn invalid(callback: Fn[i32, i32, $()]) -> void: pass             # error: generic-kind-mismatch
fn unbounded[Args, O](callback: Fn[Args, O, $()]) -> void: pass  # error: generic-kind-mismatch
```

#### Static Fn Bounds

```hd complete
use std.ops.Fn

fn twice[F < Fn(i32) -> i32](f: F, x: i32) -> i32:
    f(f(x))
```

The `Fn` trait describes the exact plain function type that a generic value
may hold and call.

1. r[fn.trait.decl] `std.ops` declares `trait Fn[I < Tuple, O, $R = $()]` with `fn call(&self, args: I) -> O $R`.
2. r[fn.trait.function-values-read-only] A plain function value implements `Fn` for its exact inputs tuple, output type, and requirement row. The exceptions in [`fn.trait.read-only`](#r-fn.trait.read-only) and the rules after it make it implement only `FnMut`.
3. r[fn.trait.bound-sugar] In a bound, `Fn(A, B) -> O $R` denotes `Fn[(A, B), O, $R]`, and an omitted row is `$()`.
4. r[fn.trait.bound-tuple] The tuple form `Fn[(A, B), O, $R]` remains valid in a bound.
5. r[fn.trait.call] A value of type parameter `F < Fn(A, B) -> O $R` may be called as `f(a, b)` and requires `$R`.
6. r[fn.trait.suspend-weaken] A suspending function value `fn!(A, B) -> O $R` satisfies `F < Fn(A, B) -> Suspend[O] $R` through the same weakening as an expected concrete plain function type.
7. r[fn.trait.bound.infer-instantiation] Call inference solves an `Fn` bound's input tuple, output and requirement-row arguments from a concrete function value's one `Fn` instantiation. This includes a suspending function's weakened instantiation.
8. r[fn.trait.bound.closure-inputs] An unannotated closure passed to a bare parameter `F` takes its parameter types from `F`'s `Fn` bound when those input types are known. The closure's concrete type still solves `F`.
9. r[fn.trait.bound-closure] A closure or a concrete function value passed to a bare parameter `F` has the signature of `F`'s `Fn` or `FnMut` bound, its row included. Another signature is an argument error, and the bound itself reports nothing more. Error: `type-mismatch`.
10. r[fn.trait.bound-sugar.next-bound] In a bound list, `&` after the sugar's result type starts the next bound. So `F < Fn() -> void & 'a` is `Fn() -> void` and `'a` ([Lifetime Bounds](13-values-and-references.md#lifetime-bounds)).
11. r[fn.trait.no-dyn] `Fn` and `FnMut` are the two traits with no `dyn` type, as [`ref.type.dyn.no-fn`](13-values-and-references.md#r-ref.type.dyn.no-fn) states. Error: `invalid-dyn-type`.

> **Why.** The concrete `fn(...)` type remains the dynamic function value.
> `Fn(...)` gives stored callbacks static dispatch without a second dynamic form.

#### FnMut Bounds

The `FnMut` trait describes a generic function value whose calls may change
its captures, as Rust's `FnMut` does.

```text mixed lang/functions/function-types-and-values/function-type-constructors/fn-mut-bounds.hd|lang/functions/function-types-and-values/function-type-constructors/fn-mut-call-not-writable.hd
use std.ops.{Fn, FnMut}

fn twice[F < FnMut(i32) -> void](mut f: F) -> void:
    f(1)
    f.call_mut((2,))

fn forward[F < Fn(i32) -> void](f: F) -> void:
    twice(f)

fn stuck[F < FnMut(i32) -> void](f: F) -> void:
    f(1)  # error: not-writable
```

1. r[fn.trait.mut.decl] `std.ops` declares `trait FnMut[I < Tuple, O, $R = $()]` with `fn call_mut(&mut self, args: I) -> O $R`.
2. r[fn.trait.mut.supertrait] `Fn[I, O, $R]` has the supertrait `FnMut[I, O, $R]`, so a value whose bound is `Fn` meets an `FnMut` bound of the same arguments.
3. r[fn.trait.mut.function-values] Every plain function value implements `FnMut` for its exact inputs tuple, output type, and requirement row.
4. r[fn.trait.mut.sugar] `FnMut(A, B) -> O $R` denotes `FnMut[(A, B), O, $R]`, and the bound rules for `Fn` above apply to `FnMut` alike.
5. r[fn.trait.mut.call] A value of type parameter `F` whose bound is `FnMut` and not `Fn` may be called as `f(a, b)`. The call changes `f`, so `f` must be a writable place or a temporary. Error: `not-writable`.
6. r[fn.trait.mut.not-fn] A type parameter bounded by `FnMut` only does not meet an `Fn` bound. Error: `unsatisfied-trait-bound`.

> **Why.** A callee that only reads through its function value takes `Fn`.
> One that lets the value change its state, as an iterator adapter does,
> takes `FnMut` and calls it through a writable copy.

#### Read-Only Fn Closures

A value passed or stored for a type parameter bounded by `Fn` may not change
its captures, as Rust's `Fn` closures may not.

```text mixed lang/functions/function-types-and-values/function-type-constructors/closures-that-change-no-capture-meet-fn-bounds.hd|lang/functions/function-types-and-values/function-type-constructors/fn-closure-changes-capture.hd|lang/functions/function-types-and-values/function-type-constructors/fn-value-only-fn-mut.hd
use std.ops.{Fn, FnMut}

fn check[F < Fn() -> bool](condition: F) -> bool:
    condition()

fn each[F < FnMut(i32) -> void](items: List[i32], mut f: F) -> void:
    for item in items:
        f(item)

fn ready() -> bool: true

fn demo(test: fn() -> bool) -> void:
    let count = 0
    check(fn(): count < 3)
    check(ready)
    each([1, 2], fn(x): count += 1)
    check(
        fn():  # error: not-writable
            count += 1
            true
        ,
    )
    _ := check(test)  # error: unsatisfied-trait-bound
```

1. r[fn.trait.read-only] A closure that changes a captured local implements `FnMut` but not `Fn`. Writing one where a type parameter bounded by `Fn` is expected is an error. Error: `not-writable`.
2. r[fn.trait.read-only.changes] Assigning to a captured local or one of its fields in the body counts as changing that local. So do taking `&mut` of it, changing it as a collection and calling it as an `FnMut` value. Changes in nested closures count too.
3. r[fn.trait.read-only.through] A store through a captured local `&mut` reference changes that capture too. A store through a captured counted `*mut T` does not.
4. r[fn.trait.read-only.items] A function name, a variant constructor, an unbound method reference, and a closure that changes no capture implement `Fn`.
5. r[fn.trait.read-only.bound-ref] A bound method reference implements `Fn` unless it changes its receiver: a `&mut self` method, or a list's `push` or a map's `remove`. Such a reference for an `Fn` bound is an error. Error: `not-writable`.
6. r[fn.trait.read-only.values] Any other value of a concrete `fn(...)` type implements only `FnMut`, since its body may change its captures. Passing one for an `Fn` bound is an error. Error: `unsatisfied-trait-bound`.
7. r[fn.trait.read-only.positions] These rules apply to a positional or named call argument for a bare type parameter. They also apply to a struct literal field whose type is a bare type parameter.
8. r[fn.trait.read-only.concrete] A concrete `fn(...)` parameter takes either kind of value, so a closure passed for one may change its captures.

#### Closure Types

Every closure literal has a type of its own, as a Rust closure does. A
call of a value of that type runs the closure's code directly, through a
binding, a generic instance or a field.

```text mixed lang/functions/closure-types/closures-for-bare-parameters-run-directly.hd|lang/functions/closure-types/two-closures-for-one-parameter-is-a-type-mismatch.hd|lang/functions/closure-types/an-explicit-type-argument-fixes-the-closure-type.hd|lang/functions/closure-types/a-closure-value-goes-where-its-signature-is-expected.hd
use std.ops.Fn

struct Handler:
    run: fn() -> i32

fn apply[F < Fn(i32) -> i32](f: F, x: i32) -> i32:
    f(x) + f(x + 1)

fn id[F < Fn(i32) -> i32](f: F) -> F:
    f

fn call(f: fn(i32) -> i32) -> i32:
    f(4)

fn demo(k: i32) -> i32:
    add := fn(x: i32): x + k        # `add` has the closure's own type
    kept := id(fn(x): x * k)         # so does `kept`, through `F`
    h := Handler { run: fn(): k }    # the field's `fn() -> i32` type
    let mut g: fn(i32) -> i32 = add  # the annotation's type
    g = fn(x): x - k
    add(1) + apply(kept, 2) + call(add) + g(3) + (h.run)()
```

1. r[fn.closure.own-type] A closure literal has a type of its own, distinct from every other type. It keeps that type wherever it goes: a `let` binding, a type parameter it solves, a generic result and a generic struct's field.
2. r[fn.closure.type.fixed] An explicit type argument, an earlier argument or the call's expected type may already fix the parameter. Check the closure against that type like any other value. The expected type reaches the parameter through the callee's result. It can come from a declared result, tuple element, field, `let` annotation or generic type's default.
3. r[fn.closure.type.recursive] A closure that a `let` binds and that calls its own name has its signature's `fn(...)` type instead.
4. r[fn.closure.type.distinct] Two closure literals for one type parameter, or a closure where another closure's type is expected, is an error. Error: `type-mismatch`.
5. r[fn.closure.type.distinct.fix] When the first closure initializes a binding, the diagnostic offers to annotate the binding with the signature both closures coerce to.
6. r[fn.closure.type.call] A value of a closure's own type is called as its signature, the bound's, and implements `Fn` or only `FnMut` by [`fn.trait.read-only`](#r-fn.trait.read-only).
7. r[fn.closure.type.call.writable] A call of a value that implements only `FnMut` changes it, as [`fn.trait.mut.call`](#r-fn.trait.mut.call) states, so the value must be a writable place or a temporary. Error: `not-writable`.
8. r[fn.closure.copy] A closure's own type is `Copy` when the types of its captures are: a captured `&mut T` makes it move.
9. r[fn.closure.coerce] A value of a closure's own type may be used where its signature's `fn(...)` type is expected. The function value takes the closure's captures, so a closure whose type is not `Copy` ([`fn.closure.copy`](#r-fn.closure.copy)) moves into it.

```text error-fragment lang/functions/closure-types/two-closures-for-one-binding-is-a-type-mismatch.hd|lang/functions/closure-types/calling-a-closure-that-changes-a-capture-needs-a-writable-binding.hd
fn demo() -> i32:
    let mut g = fn(x: i32): x
    g = fn(x: i32): x + 1  # error: type-mismatch
    let mut count = 0
    bump := fn(): count += 1
    bump()  # error: not-writable
    g(1)
```

> **Why.** A type per closure lets each call of it run the closure's code
> directly, as Rust's do. A `fn(...)` value is written where one value must
> hold several closures, and calls through its object.

#### Vararg Inputs

A function with a `List[T]` vararg has inputs that end in the
[rest element](04-type-system.md#rest-elements) `List[T]...`, and its
function value keeps the vararg:

```text complete lang/functions/function-types-and-values/function-type-constructors/function-value-vararg-call.hd
fn g(a: usize, b: usize, xs...: List[i32]) -> usize: a + b + xs.len()
fn h(a: usize, b: usize, xs: List[i32]) -> usize: a + b + xs.len()

fn apply(callback: fn(usize, usize, List[i32]...) -> usize) -> usize:
    f := g
    f(1, 2, 3, 4) + callback(1, 2) + h(1, 2, [3, 4])
```

| Function | Type | Constructor form |
| --- | --- | --- |
| `g` | `fn(usize, usize, List[i32]...) -> usize` | `Fn[(usize, usize, List[i32]...), usize, $()]` |
| `h` | `fn(usize, usize, List[i32]) -> usize` | `Fn[(usize, usize, List[i32]), usize, $()]` |

1. r[fn.type.vararg-rest] A `List[T]` vararg is the rest element `List[T]...` of its function's inputs tuple. So `g` above has type `fn(usize, usize, List[i32]...) -> usize`, which differs from `h`'s type.
2. r[fn.type.rest-call] Calling a function value whose inputs end in a rest element `List[T]...` treats that element as a `List[T]` vararg, as in `f(1, 2, 3, 4)` above.
3. r[fn.type.tuple-vararg-input] A vararg whose type is a tuple type or a `Tuple`-bounded type parameter is one ordinary input of its function's type. That input takes the collected tuple. `call` has type `fn(Fn[Args, O, $ R], Args) -> O $ R`.

```text mixed lang/functions/function-types-and-values/function-type-constructors/vararg-function-value-arity.hd|lang/functions/function-types-and-values/function-type-constructors/vararg-function-value-list.hd
fn sum(values...: List[i32]) -> i32: values[0]
fn apply_pair(callback: fn(i32, i32) -> i32) -> i32: callback(1, 2)
fn apply_list(callback: fn(List[i32]) -> i32) -> i32: callback([1, 2])

fn first() -> i32: apply_pair(sum)  # error: type-mismatch
fn second() -> i32: apply_list(sum)  # error: type-mismatch
```

#### No Access Permission

1. r[fn.type.no-permission] A function value carries no access permission, and calling one never needs mutable access to it.
2. r[fn.type.no-mut] `mut` applied to a function type, as in `mut (fn() -> i32)` or `mut Fn[(), i32, $()]`, is an error. Error: `syntax-error`.
3. r[fn.type.no-mut.syntax] `mut` written directly before `fn`, in a type or a closure header, is an error. Error: `syntax-error`.

```text mixed lang/grammar/types/mut-function-type.hd
fn counter() -> mut fn() -> i32:  # error: syntax-error
    fn() -> i32: 1
```

> **Why.** A function value has no fields to take a permission on. A closure
> may mutate its captures freely, so the type needs no mutation capability.

### Passing Function Values

1. r[fn.type.named-value] A named function value may be passed anywhere its function type is expected.
2. r[fn.type.variant-value] So may a variant constructor with exactly one payload field, such as `SyncError.Fs` of type `fn(FsError) -> SyncError`.
3. r[fn.type.declared-variance] Function types follow the declared variance of `Fn` and `SuspendFn`: contravariant in each input element, covariant in the output, and invariant in the row.
4. r[fn.type.variance-repr] Like every variance conversion, a function-type conversion must be representation-preserving.
5. r[fn.type.variance-repr.excluded] Trait-value construction and optional injection therefore never convert a parameter or result of a function type. Error: `variance-representation-change`.

```text mixed lang/functions/function-types-and-values/passing-function-values/function-result-representation-change.hd
fn count() -> *i32: box(1)

fn erase() -> fn() -> *dyn Display:
    count  # error: variance-representation-change
```

> **Why.** The polarity rules of [Variance](04-type-system.md#variance)
> already treat parameters as negative and results as positive. Declaring
> that variance on the constructors removes a special case.

> **Note.** A function value also fits a function type whose row is wider
> than its own. That is [row subsumption](11-requirements-and-suspension.md#row-subsumption),
> not a variance conversion, and it may adapt the value.

See also: [Enum Declarations](08-data-and-enums.md#enum-declarations),
[Representation-Preserving Variance](04-type-system.md#representation-preserving-variance).

### Lifetimes In Function Types

A function type's result may hold a local reference that borrows from its inputs, as a function's result may:

```hd complete
struct User:
    name: string

fn name_of(u: &User) -> &string:
    &u.name

fn longer['a](a: &'a User, b: &'a User) -> &'a User:
    if a.name.len() >= b.name.len(): a else: b

fn apply(f: fn(&User) -> &string, u: &User) -> usize:  # depends on its one input
    f(u).len()

fn pick['a](f: fn(&'a User, &'a User) -> &'a User, a: &'a User, b: &'a User) -> usize:
    f(a, b).name.len()

fn demo(a: &User, b: &User) -> usize:
    apply(name_of, a) + pick(longer, a, b) + apply(fn(u): &u.name, b)
```

1. r[fn.type.lifetime.result] A function type's result may hold a local reference, as a [dependent result](13-values-and-references.md#dependent-results) of a function may.
2. r[fn.type.lifetime.position] Each `&` or `&mut` in a function type's inputs and in its result is a reference position of that type.
3. r[fn.type.lifetime.written] A reference position may write a lifetime variable of the enclosing declaration, and positions that write one variable share its lifetime.
4. r[fn.type.lifetime.no-binder] A function type declares no lifetime parameters of its own.
5. r[fn.type.lifetime.elide] A result position that writes no lifetime takes the one lifetime of the input positions.
6. r[fn.type.lifetime.elide.none] Such a position with no input reference position is an error. Error: `reference-result-without-source`.
7. r[fn.type.lifetime.elide.ambiguous] Such a position under two or more lifetimes of the input positions is an error. Error: `ambiguous-reference-source`.
8. r[fn.type.lifetime.identity] Which input positions each result position depends on is part of the function type, and the names of its lifetime variables are not.
9. r[fn.type.lifetime.subtype] A function value fits when each result depends on a subset of the input positions that the expected result permits.
10. r[fn.type.lifetime.subtype.error] A result that depends on an input position the expected result does not permit is an error. Error: `type-mismatch`.
11. r[fn.type.lifetime.value] A named function's or method's value has the dependencies of its signature, after elision, with an unbound method's receiver as its first input.
12. r[fn.type.lifetime.call] A call through a function value depends on what its arguments in each result position's lifetime depend on, as [`ref.lifetime.call`](13-values-and-references.md#r-ref.lifetime.call) states for a named call.
13. r[fn.type.lifetime.call.written] When calling a function value, pass each argument at the lifetime variable written at its input position, if any. The argument must outlive that lifetime regardless of the result. The written lifetime follows the value through bindings, fields, captures and call results. Passing the value to a parameter that specifies a lifetime there makes that lifetime the value's.

    A call through a field is checked against the field's type: the function value stored in it never widens what that type allows. A call's lifetime is at least each lifetime of the arguments the call passes at it. With `f: fn(&'a Point) -> T`, `f(&q)` and `g := f; g(&q)` of a local `q` are errors. So is `(relay(Holder { f: x_of }, p).f)(&q)` with `relay['a, T](h: Holder['a, T], p: &'a Point) -> Holder['a, T]`, though `x_of` writes no lifetime. Error: `local-reference-escapes`.
14. r[fn.type.lifetime.call.written.closure] A closure parameter's type may write a lifetime of the enclosing function. The closure's value then writes it at that input position, and the parameter has that lifetime in the closure's body. So `(fn(x: &'a Point): x.x)(&q)` of a local `q` is an error. Error: `local-reference-escapes`.
15. r[fn.type.lifetime.result.param] A type parameter in a function type's result may hold the lifetimes of its input positions. An instance with a reference in its result may depend on every input position with a written lifetime. The only other possible dependencies are the positions that [`fn.type.lifetime.result.param.position`](#r-fn.type.lifetime.result.param.position) and [`fn.type.lifetime.result.param.position.shared`](#r-fn.type.lifetime.result.param.position.shared) name. A call passing a function value for that type depends on what its arguments at those lifetimes depend on. With `good['a, T](f: fn(&'a Point) -> T, p: &'a Point) -> T`, `good(ident, p)` with `ident(x: &Point) -> &Point` is a `&Point` that depends on `p`.
16. r[fn.type.lifetime.result.param.position] A reference position that a type argument adds has the caller's lifetime at that position. Rust instantiates type parameters the same way. Each position in a type argument links result and input occurrences of that parameter. The result depends on the corresponding input positions. With `T = (&'a A, &'b B)`, `fn(T) -> T` is `fn((&'a A, &'b B)) -> (&'a A, &'b B)`. Its result's first element depends on its input's first element, and its second on its second. With `app[T](f: fn(T) -> T, x: T) -> T`, `app(ident, p)` is a `&Point` that depends on `p`.
17. r[fn.type.lifetime.result.param.position.shared] Suppose an input contains a type parameter absent from the result or explicitly names a lifetime. Then all positions added by type arguments and all inputs with written lifetimes share the call's lifetime. Each result position filled by a type parameter depends on all of them, as in Rust's region inference.

    For example, take `Option::and_then`'s `fn(T) -> U?` with both parameters set to `&Node`. It accepts `fn(v): v.first_child()` and `Node::first_child`, both borrowing from their input. With `fn(T, U) -> T` at `&Point` for both, a function returning its second input fits too.
18. r[fn.type.lifetime.input] A function value fits a function type only when each input position's lifetime in that type outlives what the value needs there. A named function needs `'static` where its parameter writes `&'static`. A value from a parameter, a field or a call needs the lifetime its declared type writes, through bindings, copies and captures. An input position that writes no lifetime takes a reference of any lifetime.

    So `inspect(value: &'static i32)` is no `fn(&'a i32) -> void` result, and no argument or field of type `fn(&i32) -> void`. A `fn(&'b i32) -> void` parameter is no `fn(&'a i32) -> void` result either. Error: `type-mismatch`.

```text mixed lang/functions/function-types-and-values/lifetimes-in-function-types/lifetime-function-value-mismatch.hd|lang/functions/function-types-and-values/lifetimes-in-function-types/lifetime-function-type-ambiguous.hd|lang/functions/function-types-and-values/lifetimes-in-function-types/lifetime-function-type-no-source.hd
struct User:
    name: string

fn left['a, 'b](a: &'a User, b: &'b User) -> &'a User:
    a

fn run['a](f: fn(&'a User, &'a User) -> &'a User, u: &'a User) -> usize:
    f(u, u).name.len()

fn either['a](a: &'a User, b: &'a User) -> &'a User:
    if a.name.len() >= b.name.len(): a else: b

fn use_left['a, 'b](f: fn(&'a User, &'b User) -> &'a User, a: &'a User, b: &'b User) -> usize:
    f(a, b).name.len()

fn demo(a: &User, b: &User) -> usize:
    run(left, a) + use_left(either, a, b)  # error: type-mismatch

fn apply(f: fn(&User, &User) -> &User) -> void:  # error: ambiguous-reference-source
    pass

fn make(f: fn() -> &User) -> void:  # error: reference-result-without-source
    pass
```

> **Why.** These are Rust's elision rules, applied inside the function
> type. Without a binder of its own, a written lifetime is the enclosing
> declaration's, as in Rust, and a lifetime adds nothing at run time. A
> function type that needs its own variables, as a struct field's type
> may, comes with stored references. A value that borrows from fewer inputs
> satisfies every lifetime promise of one that may borrow from more.
>
> A type parameter is replaced position for position, as Rust substitutes
> it. Filling `T` with a tuple of references gives each element its own
> lifetime instead of one lifetime for all of `T`.
>
> Inputs are contravariant (`fn.type.declared-variance`). In Rust,
> `fn(&'static i32)` is no `for<'a> fn(&'a i32)`. A caller of the weaker
> type could pass a reference that dies before the function is done.

See also: [Lifetime Variables](13-values-and-references.md#lifetime-variables),
[Closure Annotations](#closure-annotations).

### Generic Function Values

A generic function passed as an argument takes its type arguments from the
call:

```text complete lang/functions/function-types-and-values/generic-function-values/generic-function-value-argument-inference.hd
fn identity[T](value: T) -> T:
    value

fn apply[A, B](value: A, f: fn(A) -> B) -> B:
    f(value)

count := apply(+3, identity)
```

1. r[fn.type.generic.not-polymorphic] Generic functions are not first-class polymorphic values.
2. r[fn.type.generic.instantiate-every] Referring to one as a value must instantiate every generic parameter.
3. r[fn.type.generic.instantiate-from] The type arguments come from an expected monomorphic function type, from an explicit type-argument list, or from the call the value is an argument of.
4. r[fn.type.generic.placeholder] A placeholder in that list may be solved from the expected monomorphic type.
5. r[fn.type.generic.argument] When the value is an argument of a call, its type arguments are solved together with the call's other type variables.
6. r[fn.type.generic.argument.sources] Those variables are solved from the other arguments, the expected result type, and the called function's constraints, as for the call itself.
7. r[fn.type.generic.default] A parameter that those sources leave unsolved takes its [default](04-type-system.md#type-argument-defaults), as at a call. For `fn empty[C = List[i32]]() -> C`, `make := empty` has type `fn() -> List[i32]`.
8. r[fn.type.generic.unsolved] A generic parameter of the value that remains unsolved is an error. Error: `cannot-infer-type`.
9. r[fn.type.generic.monomorphic] The resulting value has an ordinary monomorphic function type.

In `count := apply(+3, identity)`, `A` is `i32` from the first argument, and
`identity`'s `T` and the call's `B` are solved as `i32` with it.

```text mixed lang/functions/function-types-and-values/generic-function-values/generic-function-value-argument-unsolved.hd
fn identity[T](value: T) -> T:
    value

fn call_with_nothing[A, B](f: fn(A) -> B) -> void:
    pass

fn main() -> void:
    call_with_nothing(identity)  # error: cannot-infer-type
```

> **Why.** Only use sites infer. A function declaration's own generic
> parameters and signature are always written, never inferred from its body
> or its callers.

See also: [Type Inference Boundaries](04-type-system.md#type-inference-boundaries),
[Variant Constructors As Function Values](08-data-and-enums.md#variant-constructors-as-function-values).

### Suspending Function Values

1. r[fn.type.suspend.call] A value of type `fn!(A) -> T $ R` constructs `Suspend[T]` when called normally.
2. r[fn.type.suspend.bang] It may be bang-called inside a suspending body.
3. r[fn.type.suspend.weaken] It may be weakened to the lowered constructor type `fn(A) -> Suspend[T] $ R`.
4. r[fn.type.suspend.no-reverse] The reverse conversion is not implicit.
5. r[fn.type.suspend.ctor] In constructor form, the weakening converts `SuspendFn[I, O, $ R]` to `Fn[I, Suspend[O], $ R]`.

```hd complete
fn fetch!(key: string) -> string: "value of $key"

fn store() -> void:
    _ := fetch("k1")   # a Suspend[string]; nothing has run
```

### Method References

A **method reference** names a method or an associated function as a
function value. It is the qualified call without its arguments:

```text complete lang/functions/function-types-and-values/method-references/method-references.hd
struct Counter:
    value: i32

impl Counter:
    fn bump(&mut self, by: i32) -> void:
        self.value = self.value + by

    fn read(self) -> i32:
        self.value

    fn zero() -> Counter:
        Counter { value: 0 }

fn reader() -> fn(Counter) -> i32:
    Counter::read

fn maker() -> fn() -> Counter:
    Counter::zero

fn bumper(counter: *mut Counter) -> fn(i32) -> void:
    counter::bump
```

1. r[fn.ref.unbound] `Owner::name` without an argument clause, where `Owner` names a type, a trait, or a type parameter, is an **unbound method reference**.
2. r[fn.ref.unbound.receiver] For a method, the reference takes the receiver first, then the method's own parameters: `Counter::bump` has type `fn(&mut Counter, i32) -> void`.
3. r[fn.ref.unbound.value-self] A `self` method gives a `Self` first parameter, and so does the `mut self` method of a struct, a list or a map.
4. r[fn.ref.unbound.ref-self] A `&self` method gives a `&Self` first parameter, and a `&mut self` method a `&mut Self` one.
5. r[fn.ref.associated] For an associated function, the parameters are the function's own: `Counter::zero` has type `fn() -> Counter`.
6. r[fn.ref.lookup] A reference resolves `name` as the qualified call `Owner::name(...)` does. That is inherent members of a type first, then its available traits, and a type parameter through its bounds.
7. r[fn.ref.lookup.ambiguous] Two trait candidates for one name are an error. Error: `ambiguous-method`.
8. r[fn.ref.trait-self] For `Trait::name`, `Self` is inferred from the expected function type, as a generic function value's parameters are.
9. r[fn.ref.trait-self.unsolved] A trait reference whose `Self` nothing determines is an error. Error: `cannot-infer-type`.
10. r[fn.ref.generic] A generic member's reference writes its type arguments after the name, as in `Json::decode::[User]`, and the owner's before the member's `::`, as in `Box::[i32]::get`.
11. r[fn.ref.generic.instantiate] Every type parameter of the member is instantiated as for a [generic function value](#generic-function-values).
12. r[fn.ref.bound] `value::name`, where `value` names a value rather than a type or trait, is a **bound method reference**.
13. r[fn.ref.bound.capture] It evaluates `value` once, when the reference is created, and captures that receiver. Calling the reference later calls the method on the captured receiver, whatever `value` names by then.
14. r[fn.ref.bound.type] Its parameters are the method's own, without the receiver: `counter::bump` has type `fn(i32) -> void`.
15. r[fn.ref.bound.address] A bound reference to a `&self` or `&mut self` method takes the receiver's address when it is created, as a [call](#reference-receivers) does. Calling it later reads or changes that place.
16. r[fn.ref.bound.address.writable] A bound reference to a `&mut self` method needs a writable place or a `&mut` reference as its receiver, as the call does. Error: `not-writable`.
17. r[fn.ref.call] A reference followed by an argument clause is an ordinary call, so `user::domain()` calls `domain` on `user`.
18. r[fn.ref.suspending] A suspending method is referenced without `!`, as `Store::load`, and the reference has a suspending function type such as `fn!(Store, Key) -> Blob`.
19. r[fn.ref.value] A reference is an ordinary function value: it has no parameter names or defaults, and it carries the member's row and suspension.
20. r[fn.ref.no-fields] `::` names only methods and associated functions, never fields. `User::email` for a field `email` is an error. Error: `unknown-method`.
21. r[fn.ref.bound.associated] A bound reference names a method, since an associated function has no receiver to bind. `counter::zero` for an associated function `zero` is an error. Error: `unknown-method`.

22. r[fn.ref.dynamic.reference-receiver] A trait method reference may take a trait value reference as its first parameter and dispatches through its vtable.
23. r[fn.ref.dynamic.bound-reference] A bound method reference on a trait value reference captures that reference once and calls the method on its place.
24. r[fn.ref.dynamic.permission] A method reference retains the receiver permission a direct call requires. A mutating method needs `&mut dyn`, and a reference to it through `&dyn` is an error. Error: `not-writable`.

> **Note.** The writable-place comparison concerns calls on existing places.
> [Temporary receiver calls](#r-fn.method.auto-address.temporary) are separate
> from bound references, which follow `fn.ref.bound.address.writable`.

```text mixed lang/functions/function-types-and-values/method-references/field-reference.hd|lang/functions/function-types-and-values/method-references/bound-reference-readonly-receiver.hd|lang/functions/function-types-and-values/method-references/bound-reference-associated-function.hd
struct Counter:
    value: i32

impl Counter:
    fn bump(&mut self, by: i32) -> void:
        self.value = self.value + by

    fn zero() -> Counter:
        Counter { value: 0 }

struct User:
    email: string

fn emails() -> fn(User) -> string:
    User::email  # error: unknown-method

fn frozen(counter: Counter) -> fn(i32) -> void:
    counter::bump  # error: not-writable

fn restart(counter: Counter) -> fn() -> Counter:
    counter::zero  # error: unknown-method
```

> **Why.** A reference reads as the call it stands for, as in Rust, Java,
> and Go. A bound reference fixes its receiver when it is made, as Kotlin
> and Go method values do. A closure such as `fn(): counter.read()`
> instead reads the variable when it runs. Fields stay closures, so a field
> and a method may share a name without a clash.

See also: [Associated Function Calls](09-traits.md#associated-function-calls),
[Trait-Qualified Calls](09-traits.md#trait-qualified-calls).

## Closures

A closure uses `fn` without a name:

```text complete lang/functions/functions-and-closures.hd
initial := fn(text: string) -> string:
    text.slice(0, 1)
```

1. r[fn.closure.form] A closure uses `fn` without a name.
2. r[fn.closure.no-other-syntax] There is no separate arrow or shorthand-argument closure syntax.
3. r[fn.closure.one-line] A one-line closure uses the same `:` suite syntax.

```text complete lang/functions/functions-and-closures.hd
inc := fn(x: i32) -> i32: x + 1
```

4. r[fn.closure.monomorphic] A closure declares no type parameters and always has a monomorphic function type.
5. r[fn.closure.monomorphic.sources] Its parameter and result types come from its annotations or from the expected function type, as [Closure Annotations](#closure-annotations) states.
6. r[fn.closure.no-type-parameters] A closure header has no place for a type-parameter list, so `fn[T](x: T): x` is an error. Error: `syntax-error`.

```text mixed lang/functions/closures/closure-type-parameters.hd
fn run() -> i32:
    same := fn[T](value: T) -> T: value  # error: syntax-error
    0
```

> **Why.** A closure is a value, and generic functions are not first-class
> polymorphic values
> ([`fn.type.generic.not-polymorphic`](#r-fn.type.generic.not-polymorphic)).
> A method reference is instantiated the same way
> ([`fn.ref.generic.instantiate`](#r-fn.ref.generic.instantiate)).

### Patterns In Closure Parameters

A closure parameter may be a pattern, which takes its argument apart:

```text mixed lang/functions/closures/closure-parameter-patterns.hd|lang/functions/closures/closure-parameter-refutable-pattern.hd
struct Point:
    x: i32
    y: i32

fn on[T, R](value: T, f: fn(T) -> R) -> R:
    f(value)

fn first() -> i32:
    _ := on((1, 2), fn((a, b)): a + b)
    _ := on(Point { x: 3, y: 4 }, fn(Point { x, y }): x * y)
    on(.Some(1), fn(.Some(x)): x)  # error: refutable-let-pattern
```

1. r[fn.closure.param-pattern] A parameter pattern matches the argument as a `let` pattern matches an initializer of the parameter's type, under [Let Patterns](06-control-flow.md#let-patterns).
2. r[fn.closure.param-pattern.irrefutable] The pattern must be irrefutable for that type. Error: `refutable-let-pattern`.
3. r[fn.closure.param-pattern.one] A pattern is one parameter, whatever it binds, so `fn((a, b)): a` has the type of a function with one tuple parameter.
4. r[fn.closure.param-pattern.unique] A name that a parameter pattern binds may not be another parameter's name, nor one that another parameter's pattern binds. Error: `duplicate-binding`.

> **Why.** `let`, `for` and comprehensions take a pattern already. Rust,
> Kotlin, Swift and JavaScript take one in a closure's parameters too. A named
> function gives each parameter a name that callers may write, so its
> parameters stay names.

### Suspending Closures And Clauses

A suspending closure places `!` after `fn`:

```text fragment lang/requirements/requirements-and-suspension.hd
loader := fn!(id: UserId) -> Result[User, DbError] $ Database:
    db := $.use(Database)
    db.load_user!(id)
```

1. r[fn.closure.suspending] A suspending closure places `!` after `fn`.
2. r[fn.closure.requirements] A requirement clause follows its result type.
3. r[fn.closure.clause-owner] The clause directly before a header's `:` always belongs to the function or closure being declared, even when its result is a function type.
4. r[fn.closure.clause-grouped] A returned function type with its own row is parenthesized, as in `fn make() -> (fn() -> i32 $ Log) $ Console:`.

See also: [Types](02-grammar.md#types).

### Closure Annotations

When an expected function type is available, an inline closure may omit
parameter and result annotations:

```text fragment lang/expressions/comprehensions/collections.hd
fn apply_all(values: List[i32], transform: fn(i32) -> i32) -> List[i32]:
    [for value in values => transform(value)]

doubled := apply_all(counts, fn(count): count * 2)
```

1. r[fn.closure.annotations-omitted] When an expected function type is available, an inline closure may omit parameter and result annotations.
2. r[fn.closure.needs-annotation] Without a sufficient expected type, parameters must be annotated. An unannotated parameter is then an error. Error: `closure-parameter-needs-annotation`.
3. r[fn.closure.result-inferred] A nonrecursive closure may infer its result type from its body.
4. r[fn.closure.result-inferred.common] A closure infers its result as the [least common type](04-type-system.md#least-common-type) of the body's final value and every `return` operand. Incompatible closure results are an error. Error: `no-common-type`.
5. r[fn.closure.result-expected] An expected function type may instead supply the result type.
6. r[fn.closure.recursive-result] A recursive local closure must always write its result type explicitly, even if an expected function type could supply it. Error: `recursive-function-needs-result-type`.
7. r[fn.closure.lifetime] A closure's result position depends on the expected function type's input positions. Without an expected type, it depends on what its parameters' types elide as a [function type](#lifetimes-in-function-types) would.
8. r[fn.closure.lifetime.return] Each value a closure returns may depend only on the closure's parameter positions of each result position's lifetime. Error: `local-reference-escapes`.
9. r[fn.closure.lifetime.return.scoped] A closure that [`ref.generic.outlives.argument`](13-values-and-references.md#r-ref.generic.outlives.argument) lets capture local references is an exception. At a result position whose lifetime its bound does not write, it may also return what its captures hold.
10. r[fn.closure.lifetime.return.scoped.own] A captured binding is not what it holds. Returning a reference to one, as `&local` for a captured `local`, is an error. Error: `local-reference-escapes`.
11. r[fn.closure.lifetime.return.scoped.open] A position of a type parameter in its bound's result, as `R` of `F < Fn(T) -> R`, depends on the inputs [`fn.type.lifetime.result.param`](#r-fn.type.lifetime.result.param) names. The closure needs no reference parameter as its source.
12. r[fn.closure.lifetime.call] Consider a closure literal passed directly to a parameter whose function type names a callee lifetime at an input position. The corresponding closure parameter gets the call's lifetime. Through a `&mut` there, the closure may store captured references that outlive the call. It cannot store places or temporaries from its own body. Error: `local-reference-escapes`.
13. r[fn.closure.lifetime.call.loan] A loan the closure stores there lasts until the call returns. For the rest of the closure's body, a write to its place is an error. Error: `conflicting-access`.
14. r[fn.closure.lifetime.call.bound] A closure literal written for a bare type parameter takes the lifetimes that its `Fn` or `FnMut` bound writes at its inputs. The same holds for a function type.

```text mixed lang/functions/closures/closure-parameter-without-type.hd|lang/functions/closures/lifetime-closure-other-source.hd
struct User:
    name: string

fn run() -> i32:
    closure := fn(value) -> i32: value  # error: closure-parameter-needs-annotation
    0

fn other_name(u: &User) -> usize:
    local := User { name: "x" }
    f := fn(v: &User) -> &string: &local.name  # error: local-reference-escapes
    f(u).len()
```

```text mixed lang/functions/closures/lifetime-closure-call-stores-a-capture.hd|lang/functions/closures/lifetime-closure-call-stores-no-own-local.hd|lang/functions/closures/lifetime-closure-call-loan-lasts-the-call.hd
use std.ops.FnMut

struct Point:
    x: i32

struct Shelf['s]:
    count: i32

impl['s] Shelf['s]:
    fn keep(&mut self, point: &'s Point) -> void:
        self.count += point.x

fn fill['s](mut code: impl FnMut(&mut Shelf['s]) -> i32) -> i32:
    let mut shelf = Shelf { count: 0 }
    code(&mut shelf)

fn demo(start: Point) -> i32:
    let mut point = start
    first := &point
    fill(fn(shelf: &mut Shelf) -> i32:
        shelf.keep(first)                 # valid: first outlives the call of fill
        mine := Point { x: 1 }
        shelf.keep(&mine)                 # error: local-reference-escapes
        point = Point { x: 2 }            # error: conflicting-access
        0
    )
```

> **Why.** Rust gives such a parameter a lifetime of the closure's own,
> as in `thread::scope`'s `for<'scope>`.
>
> hd writes no lifetime binder on
> a function type, so the call's lifetime stands for it. The closure runs
> during the call, and everything it captured outlives the call.

### Captures

This section defines what a closure captures and how it may use its captures.

1. r[fn.capture.locals] A closure captures local bindings that it references from enclosing lexical scopes.
2. r[fn.capture.no-providers] A closure captures no provider from an enclosing `$.with` scope: each requirement key its body uses goes into its row ([`req.row.omitted.outer-scope`](11-requirements-and-suspension.md#r-req.row.omitted.outer-scope)).
3. r[fn.capture.provider-value] A provider value bound to a local by `$.use` is captured like any other local, and stays bound after its provider scope ends.

```text complete lang/requirements/provider-scopes/provider-scope-lexical-capture.hd
trait Clock:
    fn now(&self) -> i32

fn make_reader() -> fn() -> i32 $ Clock:
    let clock: *dyn Clock = $.use(Clock)
    fn() -> i32: clock.now()
```

See also: [Lexical And Dynamic Providers](11-requirements-and-suspension.md#lexical-and-dynamic-providers).

#### Copied And Shared Captures

A closure copies the immutable bindings it captures and shares the variables it captures:

```hd complete
struct Point:
    x: i32
    y: i32

fn demo() -> i32:
    fixed := Point { x: 1, y: 2 }
    let mut moving = Point { x: 1, y: 2 }
    read_fixed := fn() -> i32: fixed.x
    let mut shift = fn() -> void: moving.x = moving.x + 10
    shift()
    read_fixed() + moving.x
```

1. r[fn.capture.copy.using-split] A captured immutable binding is copied into the closure when the closure is created. The immutable bindings are `:=`, `using`, and `using!` bindings and the parameters that are not `mut`.
2. r[fn.capture.copy.value] The copy is the one `copy := binding` makes. A struct or a collection becomes the closure's own value, and a reference stays a reference to the same place.
3. r[fn.capture.copy.shadow] A binding in an inner scope that reuses the captured name is a new binding. The closure keeps the one it captured.
4. r[fn.capture.cell] A captured variable is shared with its scope through a **cell**. The variables are `let` and `let mut` bindings, `mut` parameters, and the bindings of a `for`, `match`, or `let` pattern.
5. r[fn.capture.cell.writes] Each side sees the other's writes: assignments, in-place field writes, and collection changes such as `p.x = 1` and `xs.push(1)`.
6. r[fn.capture.cell.fresh] Each run of a variable's declaration makes a new cell. A closure shares the cell that existed when the closure was created.
7. r[fn.capture.cell.closures] Closures that capture one variable share its cell with each other.
8. r[fn.capture.copies] Copying a closure value copies no cell: the copies share every cell the closure captured.
9. r[fn.capture.call.any] A closure may be called any number of times, through any copy of it.
10. r[fn.capture.reference] Capturing a counted reference copies the reference, as [`ref.capture.copy`](13-values-and-references.md#r-ref.capture.copy) states.
11. r[fn.capture.fn-static] A closure whose value is a `fn(...)` value must not capture a local reference, as the Function value capture row of [Local References](13-values-and-references.md#local-references) states. Error: `local-reference-escapes`.
12. r[fn.capture.local-field] A closure written for a struct field of a type parameter may capture local references, as [`ref.generic.outlives.field`](13-values-and-references.md#r-ref.generic.outlives.field) states.
13. r[fn.capture.local-generic] A closure written as a call argument for a bare type parameter may capture local references, as [`ref.generic.outlives.argument`](13-values-and-references.md#r-ref.generic.outlives.argument) states.

> **Why.** An immutable binding never changes, so copying it and sharing it
> look the same. A variable changes, so the closure and its scope must refer
> to one place, as Go, Swift, and Kotlin closures do.

See also: [Loops](06-control-flow.md#for-loops).

#### Plain Closures

Every closure is a plain `fn` closure, and it may mutate through its
captures:

```text complete lang/functions/closures/closure-mutable-capture-argument.hd|lang/functions/closures/closure-mutable-capture.hd
struct User:
    name: string

fn rename(user: &mut User) -> void:
    user.name = "renamed"

fn plain_closure(user: *mut User) -> fn() -> void:
    fn() -> void:
        rename(user)

fn make_appender(items: *mut List[i32]) -> fn(i32) -> void:
    fn(value: i32) -> void:
        items.push(value)
```

1. r[fn.capture.access] A closure uses each capture with the access that the captured binding has in the enclosing scope.
2. r[fn.capture.mutate] A closure may assign captured `let` storage, change a captured `let mut` binding in place, and write through a captured `*mut T` reference.
3. r[fn.capture.mutate.forms] Calling a `&mut self` method on a captured `let mut` list or through a captured `*mut T` reference is such a use. So are passing a captured `*mut T` reference to a `&mut T` parameter, and returning it.
4. r[fn.capture.readonly] A read-only capture stays read-only. Assigning a field through a captured `*T` reference is an error. Error: `not-writable`.
5. r[fn.capture.result-not-weakened] A callable's declared `*mut T` result is not weakened when the callable is read through a read-only reference.

```text mixed lang/types/value-types/readonly-closure-capture-mutation.hd
struct User:
    name: string

fn rename(user: *User) -> void:
    change := fn() -> void:
        user.name = "Grace"  # error: not-writable
    change()
```

#### Mutable Closures

A closure that mutates captured state is an ordinary closure with an ordinary
function type:

```text complete lang/functions/closures/mutable-closure-capture.hd
let count = +0

let next: fn() -> i32 = fn() -> i32:
    count = count + 1
    count
```

1. r[fn.capture.no-mut-form] There is no mutable closure type or literal. A closure that mutates captured state has an ordinary `fn(...) -> T` type.
2. r[fn.capture.storage.lifetime] If a closure outlives the original stack activation, the runtime preserves its captured storage through garbage collection.

> **Why.** hd has no unique borrows, so a mutation capability on function
> types would protect nothing. Swift, Kotlin, and Go closures also mutate
> their captures freely.

#### Scope Of This Section

1. r[fn.capture.in-process] This section defines ordinary in-process closure behavior only.
2. r[fn.capture.other-build] A closure that crosses into another domain follows [Crossing Closures](#crossing-closures). How it would name its code for a peer of another build is outside the language: such a peer refuses the crossing, by [`module.domain.other-build`](10-modules.md#r-module.domain.other-build).

```hd complete
fn apply_twice(f: fn(i32) -> i32, x: i32) -> i32:
    f(f(x))

fn demo() -> i32:
    apply_twice(fn(n) -> i32: n + 1, 10)
```

## Crossing Closures

A **crossing parameter** is a parameter whose function type ends its
result with a marker bound, `fn!() -> T + M`. A closure literal passed
for it is a **crossing closure**, which runs in another
[execution domain](10-modules.md#execution-domains):

```text complete
use std.meta.Wire

struct Image:
    width: u32
    pixels: List[u8]

impl !Copy for Image

fn run[T < Wire](code: fn() -> T + Wire) -> T:
    code()

fn shrink(photo: Image, side: u32) -> Image:
    Image { width: side, pixels: photo.pixels }

fn demo(photo: Image) -> u32:
    small := run(fn() -> Image: shrink(photo, 64))   # photo moves into the closure
    small.width
```

### Crossing Parameters

```hd complete
use std.meta.Wire

fn compute(code: fn() -> i32 + Wire) -> i32:
    code()
```

1. r[fn.crossing.parameter] A value parameter's function type may follow its result with `+` and a marker, its **marker bound**, as in `code: fn!() -> T + Wire`. Such a parameter is a crossing parameter.
2. r[fn.crossing.parameter.lifetime] A marker bound may end with `&` and a lifetime of the enclosing declaration, as in `fn() -> T + Send & 's`. [Frozen Loans](13-values-and-references.md#frozen-loans) gives its meaning.
3. r[fn.crossing.parameter.row] The function type's row follows the marker bound, as in `fn!() -> T + Wire $ Log`.
4. r[fn.crossing.parameter.marker] A marker bound that names a trait that does not extend `Marker` is an error. Error: `invalid-marker-trait`.
5. r[fn.crossing.call] A function or method with a crossing parameter is a crossing. A call that passes it a closure runs that closure in the domain the callee chooses.
6. r[fn.crossing.literal] A crossing parameter accepts a closure literal written at the call. The callee may also pass on its own crossing parameter whole if the markers match. Other arguments are errors. Error: `crossing-closure-not-literal`.
7. r[fn.crossing.parameter.uses] Inside the callee, a crossing parameter may be called or passed on whole. Any other use, such as a binding, a field, a capture or a return, is an error. Error: `crossing-closure-not-literal`.
8. r[fn.crossing.once] A crossing parameter is called at most once on each path: a call moves it. Error: `use-of-moved-value`.
9. r[fn.crossing.captures] Each capture of a crossing closure must have the parameter's marker. Error: `unsatisfied-trait-bound`.
10. r[fn.crossing.no-value] A function or method with a crossing parameter is only called. Naming it as a function value, unbound or bound, is an error, since a call through the value would pass a closure no call checked. Error: `crossing-closure-not-literal`.
11. r[fn.crossing.lift] A closure literal passed for a crossing parameter whose marker is `Wire` is lifted to a function of its captures. Every instance of the same build gives that function the same number. So a domain of separate memory runs it from that number and its encoded captures.

See also: [`grammar.fn.crossing-parameter`](02-grammar.md#r-grammar.fn.crossing-parameter),
[Markers](10-modules.md#markers).

### Capture Mode

```hd complete
use std.meta.Wire

fn run[T < Wire](code: fn() -> T + Wire) -> T:
    code()

fn next_plus_original(n: i32) -> i32:
    result := run(fn() -> i32: n + 1)  # captures a copy
    result + n
```

A crossing closure takes each capture as it is when the call evaluates
the closure. The mode is never written:

1. r[fn.crossing.mode] A crossing closure shares no cell with its scope, whatever [`fn.capture.cell`](#r-fn.capture.cell) says of other closures.
2. r[fn.crossing.mode.copy] A capture whose type is `Copy` is copied, a captured `let` variable included.
3. r[fn.crossing.mode.move] A capture whose type is not `Copy` moves into the closure, and its source binding ends there. A later use of that binding is an error. Error: `use-of-moved-value`.
4. r[fn.crossing.mode.lend] A captured `&T` is lent as a [frozen loan](13-values-and-references.md#frozen-loans).
5. r[fn.crossing.mode.apart] So a later write by the caller never reaches the closure, and the closure's changes never reach the caller.
6. r[fn.crossing.mode.unique] A closure that crosses a `Send` crossing makes each counted buffer its captures hold unique as it crosses. A buffer whose count is above 1 is copied, and the buffers inside it in turn. So the other thread owns all it got, and a unique buffer crosses as it is.
7. r[fn.crossing.no-write] A crossing closure that assigns a captured binding, or changes one in place, is an error. Error: `crossing-capture-written`.
8. r[fn.crossing.move-out] A crossing closure runs at most once, so it may move a capture out, unlike [`ref.move.out-of-place.capture`](13-values-and-references.md#r-ref.move.out-of-place.capture).

### Only The Literal Crosses

1. r[fn.crossing.fn-value] A function value that is not the crossing closure itself is neither `Send` nor `Wire`. A crossing closure that captures one, or a struct, list or `&T` that holds one, is an error. Error: `unsatisfied-trait-bound`.
2. r[fn.crossing.global] Every top-level binding that a crossing closure reaches, directly or through a callee, must be immutable. Error: `crossing-top-level-binding`.
3. r[fn.crossing.global.send] For the marker `Send`, every such binding must also be `Send` and [`Sync`](10-modules.md#r-module.marker.sync), since every thread reads it at once. Error: `crossing-top-level-binding`.
4. r[fn.crossing.global.runtime] The storage of the [runtime modules](10-modules.md#r-module.rt.modules) is not such a binding: it is the instance's own, not the program's.

```text mixed lang/functions/crossing-closures/crossing-argument-not-literal.hd|lang/functions/crossing-closures/crossing-capture-not-wire.hd|lang/functions/crossing-closures/crossing-capture-assigned.hd|lang/functions/crossing-closures/crossing-reaches-mutable-top-level.hd
use std.meta.{Send, Wire}

fn run[T < Wire](code: fn() -> T + Wire) -> T:
    code()

fn spawn[T < Send](code: fn() -> T + Send) -> T:
    code()

let total = +0

fn demo(xs: *mut List[i32]) -> i32:
    let count = +0
    read := fn() -> i32: count
    a := run(read)                       # error: crossing-closure-not-literal
    b := run(fn() -> usize: xs.len())    # error: unsatisfied-trait-bound
    spawn(fn() -> void: count += 1)      # error: crossing-capture-written
    c := run(fn() -> i32: total)         # error: crossing-top-level-binding
    a + c
```

> **Why.** A shared cell between two threads is a data race, and between
> two memories it cannot exist. A crossing copies or moves what it
> takes, as Rust's `move` closures and Swift's `sending` do. A writing
> child returns its part instead. A stored function value hides its
> captures behind `fn(A) -> R`, so only a literal can be checked.

> **Note.** Module storage is per instance
> ([`module.init.program-instance`](10-modules.md#r-module.init.program-instance)).
> A `let` top-level counter would change only one domain's copy, which
> is why a reached binding must be immutable.

## Multiple Inline Closures

Multiple multiline closures may be passed by parenthesizing each closure
expression and separating the arguments with commas:

```text fragment lang/functions/functions-and-closures.hd
choice(
    (
        fn(a):
            println(a)
    ),
    (
        fn(b):
            println(b)
    ),
)
```

1. r[fn.multi.parenthesized] Multiple multiline closures may be passed by parenthesizing each closure expression and separating the arguments with commas.
2. r[fn.multi.commas] Newlines do not replace commas in argument lists.
3. r[fn.multi.unparenthesized] Without parentheses, the line after an indented closure body must start with `,` or a closing delimiter. It must be indented no farther than the line holding the closure header.
4. r[fn.multi.next-closure] The next closure may start on that line, as in `, fn(b):`.
5. r[fn.multi.syntax-error] A later argument written at body indentation, or a closing delimiter at the end of a body line, is a `syntax-error`.

> **Why.** Parentheses make each multiline closure's boundary explicit.

See also: [Physical And Logical Lines](01-lexical-structure.md#physical-and-logical-lines).

## Trailing Callback Blocks

When the final parameter has a zero-argument function type, a call may
supply it as an indented trailing block:

```text fragment lang/functions/trailing-callback-blocks/consecutive-trailing-block-calls.hd
result := when(a, b):
    compute_result()

transaction:
    save_user()
```

1. r[fn.trailing.form] When the final parameter has a zero-argument function type, a call may supply it as an indented trailing block.
2. r[fn.trailing.arguments] Ordinary arguments remain in parentheses.
3. r[fn.trailing.empty-parentheses] If there are no ordinary arguments, empty `()` is omitted.
4. r[fn.trailing.closure] The trailing block is equivalent to a zero-argument closure whose result and behavior are contextually inferred from the final parameter.
5. r[fn.trailing.position] A trailing block call may be a complete statement or the complete right-hand side of `:=`, `let ... =`, `=`, `_ :=`, `return`, or `break`. Examples are `total = sum_of(items):` and `return retry(3):`, each followed by the block.
6. r[fn.trailing.one] Only one trailing block is permitted, and only for a zero-argument final parameter. Error: `trailing-block-position`.
7. r[fn.trailing.parameterized] Parameterized callbacks use explicit closure syntax.
8. r[fn.trailing.return] `return` inside the block returns from the generated callback, not from the enclosing function.
9. r[fn.trailing.suspending] When the final parameter has a suspending function type, as in `body: fn!() -> T`, the trailing block is a suspending closure. This holds for every callee.
10. r[fn.trailing.suspending.body] Such a block is a suspending body, so it may make bang calls.
11. r[fn.trailing.fn-bound] Suppose the final parameter has bare type `F` with a zero-argument bound `F < Fn() -> T` or `F < FnMut() -> T`. It takes a trailing block as a function type does. The block is a closure checked against that bound, so under `Fn` it changes no capture by [`fn.trait.read-only`](#r-fn.trait.read-only).

```text mixed lang/functions/trailing-callback-blocks/two-trailing-blocks.hd
fn transaction(body: fn() -> void) -> void:
    body()

fn save_user() -> void:
    return

transaction:
    save_user()
:  # error: trailing-block-position
    save_again()
```

A trailing block for an `fn!` parameter may make bang calls:

```text complete lang/functions/trailing-callback-blocks/suspending-trailing-block.hd
fn fetch_count!() -> i32: 3

fn twice!(body: fn!() -> i32) -> i32:
    body!() + body!()

fn total!() -> i32:
    count := twice!():
        fetch_count!()
    count
```

> **Why.** The `!` in the callee's parameter type marks the block as
> suspending, as a Kotlin `suspend` function-type parameter does for its
> trailing lambda.

## Generic Functions

Generic parameters follow the function name:

```text fragment lang/functions/functions.hd
fn first[T](items: List[T]) -> T?:
    ...
```

Trait bounds compose with `&`:

```text fragment lang/traits/trait-features.hd
fn audit[T < Display & Named](value: T) -> string:
    ...
```

Callers may rely on inference or write an explicit type argument list:

```text fragment lang/functions/functions.hd
first(names)
first::[string](names)
```

1. r[fn.generic.parameters] Generic parameters follow the function name.
2. r[fn.generic.bounds-and] Trait bounds compose with `&`.
3. r[fn.generic.call-list] Callers may rely on inference or write an explicit type argument list, which may omit trailing slots.
4. r[fn.generic.call-marker] In an expression, the explicit list follows `::`, as in `first::[string](names)`, while a type keeps `List[string]`.
5. r[fn.generic.erased] Generic parameters are erased.

### Explicit Type Arguments

1. r[fn.generic.explicit.trailing] An explicit type-argument list may omit trailing slots. Each omitted slot is inferred as a `_` slot is, then takes its default if inference leaves it unsolved.
2. r[fn.generic.explicit.too-long-count] A list with more slots than the function has generic parameters is an error. Error: `argument-count`.
3. r[fn.generic.explicit.row-dollar] The slot of a row parameter takes a [row type argument](02-grammar.md#row-type-arguments), written after `$` even for one key or a row alias. Examples are `::[$ Log]`, `::[$ AppRow]`, and `::[$()]`. A bare key or row alias there is an error. Error: `generic-kind-mismatch`.

```text complete lang/types/generics/type-argument-defaults/type-default-calls.hd
fn pair[Left, Right](left: Left, right: Right) -> (Left, Right):
    (left, right)

value := pair::[string]("left", 1)  # Right is inferred as usize, the fallback
```

```text mixed lang/functions/generic-functions/type-argument-list-too-long.hd
fn pair[Left, Right](left: Left, right: Right) -> (Left, Right):
    (left, right)

fn triple() -> (string, i32):
    pair::[string, i32, bool]("left", 1)  # error: argument-count
```

> **Why.** A list names only the leading arguments the reader should see or
> inference cannot find, as C++ deduces trailing template arguments. The
> rest are inferred, or take their defaults.

An explicit list may write `_` in any slot to infer that argument:

```text fragment lang/functions/generic-functions/explicit-generic-method.hd
fn convert[From, To](value: From) -> To:
    ...

user := convert::[_, User](payload)
```

1. r[fn.generic.placeholder] An explicit list may write `_` in any slot to infer that argument.
2. r[fn.generic.placeholder.solve] A placeholder is solved from call arguments, the expected result type, and the function's generic constraints.
3. r[fn.generic.placeholder.default] When those constraints do not determine one type, the parameter's default applies.
4. r[fn.generic.placeholder.unsolved] A placeholder that neither the constraints nor a default determine is an error. Error: `cannot-infer-type`.
5. r[fn.generic.placeholder.not-type] `_` is an inference instruction, not a type. In a body it may appear at any depth of an explicit list or a `let` annotation, as `collect::[List[_]]()` does ([`types.generic.placeholder.local`](04-type-system.md#r-types.generic.placeholder.local)). It cannot appear in a declaration.

```text mixed lang/functions/generic-functions/cannot-infer-type.hd
fn make[T]() -> T:
    panic("not implemented")

value := make::[_]()  # error: cannot-infer-type
```

### Generic Methods And Qualified Calls

The same explicit-list rules apply to generic methods:

```text fragment lang/functions/generic-functions/explicit-generic-method.hd
parser.parse::[User](text)
parser.convert::[_, User](payload)
```

1. r[fn.generic.methods] The same explicit-list rules apply to generic methods.
2. r[fn.generic.qualified] They also apply to qualified calls of generic associated functions and trait methods.
3. r[fn.generic.qualified.member-list] The method-level list follows the member name, as in `Type::name::[T](...)` and `Trait::name::[T](receiver, ...)`.
4. r[fn.generic.qualified.owner-list] Type arguments of the qualifying type or trait stay before the member's `::`, as in `Add::[Money]::add(left, right)`.
5. r[fn.generic.bang] A bang call keeps the `!` on the name, as the declaration does, and writes the list after it.
6. r[fn.generic.bang.examples] `fn fetch![T](...)` is called as `fetch!::[User](key)`, and suspending methods as `parser.load!::[User](text)` and `Store::load!::[User](key)`.
7. r[fn.generic.method-inference] A generic method may still rely entirely on inference by omitting the list.
8. r[fn.generic.dot-member-value] A dot member with type arguments and no call, as in `parser.parse::[User]`, is not a function value; the reference form is `parser::parse::[User]`.

## Methods And Receivers

Functions declared in `impl` blocks are methods when their first parameter
is a receiver: `self`, `mut self`, `&self`, `&mut self`, `*self`, or `*mut self`:

```text fragment lang/functions/generic-functions/explicit-generic-method.hd
impl User:
    fn domain(self) -> string:
        self.email.slice(1, self.email.len())

    fn tagged[T](self, value: T) -> T:
        value

label := user.tagged::[string]("admin")
```

1. r[fn.method.receiver-forms] A function declared in an `impl` block is a method when its first parameter is a **receiver** of a form listed below.
2. r[fn.method.no-long-form] A receiver has no long form, so `self: &mut Self` is an error. Error: `syntax-error`.
3. r[fn.method.mut-self-value] On a struct, a list or a map, `mut self` is a `mut` [parameter](#parameters) named `self`, which takes the receiver by value. It takes a copy when its type is `Copy`, and the moved receiver otherwise. A copied receiver leaves the caller's value unchanged unless the method returns the copy and the caller keeps it.
4. r[fn.method.no-ownership-receiver] There is no ownership-taking receiver form.
5. r[fn.method.associated] Receiverless members are associated functions and are called with qualified `Type::function(...)` or `Trait::function(...)` syntax.
6. r[fn.method.eval-order] Method-call syntax evaluates the receiver first and then ordinary arguments.
7. r[fn.method.equivalence] It is semantically equivalent to selecting the resolved method and supplying the receiver as its first argument.
8. r[fn.method.value-deferred] The treatment of bare `receiver.method` as a function value is deferred.

| Receiver | Type of `self` | What the method gets |
| --- | --- | --- |
| r[fn.method.receiver.by-value] `self` | `Self` | the receiver by value, which never changes: a copy, or the moved receiver when its type is not `Copy` |
| r[fn.method.receiver.mut-by-value] `mut self` | `Self` | on a struct, a list or a map, the receiver by value, which the method may change: a copy, or the moved receiver |
| r[fn.method.receiver.ref-self] `&self` | `&Self` | a read of the caller's value, with no copy |
| r[fn.method.receiver.ref-mut-self] `&mut self` | `&mut Self` | the caller's value, changed in place |
| r[fn.method.receiver.counted-self] `*self` | `*Self` | a read of the caller's value, which the method may keep |
| r[fn.method.receiver.counted-mut-self] `*mut self` | `*mut Self` | the caller's value, changed in place, which the method may keep |

### Reference Receivers

A `&self`, `&mut self`, `*self`, or `*mut self` method refers to the
caller's value, and a call takes the receiver's address for it:

```hd complete
struct Vec2:
    x: f64
    y: f64

impl Vec2:
    fn len_squared(&self) -> f64:
        self.x * self.x + self.y * self.y

    fn shift(&mut self, d: Vec2) -> void:
        self.x += d.x
        self.y += d.y

fn demo() -> f64:
    let mut p = Vec2 { x: 1.0, y: 2.0 }
    p.shift(Vec2 { x: 1.0, y: 1.0 })   # (&mut p).shift(..): p is now (2, 3)
    p.len_squared()                      # 13.0
```

1. r[fn.method.ref-self] In a `&self` method `self` is a reference `&Self`, and in a `&mut self` method `&mut Self`. Reads and writes through it follow [Values And References](13-values-and-references.md).
2. r[fn.method.ref-self.kinds] A method of any type may take `&self` or `&mut self`: a struct, an enum, or a primitive.
3. r[fn.method.ref-self.keep] `&self` and `&mut self` are local references, so the method must not store or capture `self`. It may return a value that depends on `self`, as [Dependent Results](13-values-and-references.md#dependent-results) states. Error: `local-reference-escapes`.
4. r[fn.method.ref-self.local.fix] The diagnostic's fix-it writes `*self` for `&self`, and `*mut self` for `&mut self`.
5. r[fn.method.counted-self] In a `*self` method `self` is a counted reference `*Self`, and in a `*mut self` method `*mut Self`. The method may store, return, and capture it.
6. r[fn.method.counted-self.kinds] A method of any type may take `*self` or `*mut self`, as for `&self`.
7. r[fn.method.counted-self.reference] A `*self` or `*mut self` call on a counted reference passes that reference on, so the method refers to the same object.
8. r[fn.method.counted-self.place] A `*self` or `*mut self` call on a place, such as a local, a parameter, a field, or an element, is an error. Box the value first, as in `xs := box([1, 2, 3])`. Error: `local-reference-escapes`.
9. r[fn.method.counted-self.temporary-error] A `*self` or `*mut self` call on a non-place temporary is an error too. Box the value first, as in `box(fresh()).handle()`. Error: `local-reference-escapes`.
10. r[fn.method.counted-self.local-receiver] A `*self` or `*mut self` call through a local reference is an error, since a local reference never converts to a counted one. Error: `local-reference-escapes`.
11. r[fn.method.auto-address] Calling a `&self` or `&mut self` method on a place takes the place's address. `p.shift(d)` means `(&mut p).shift(d)`, and no mark appears at the call.
12. r[fn.method.auto-address.place] A place is what `&` refers to ([Places And New Objects](13-values-and-references.md#places-and-new-objects)). It can be a binding, a struct field of a place, or a value reached through a reference.
13. r[fn.method.auto-address.reference] A receiver that is itself a reference is passed on, so through `r: &mut Vec2`, `r.shift(d)` changes what `r` refers to.
14. r[fn.method.auto-address.temporary] On a non-place temporary, a `&self` or `&mut self` call refers to a new object holding its value.
15. r[fn.method.auto-address.temporary.call] The receiver temporary is kept alive until the call returns.
16. r[fn.method.auto-address.place-writable] When a `&mut self` call addresses a place, that place must be [writable](04-type-system.md#writable-places). Error: `not-writable`.
17. r[fn.method.auto-address.fix] The fix-it writes `let mut` for a `let` or `:=` binding, `mut` before a parameter name, and `&mut self` for a `self` receiver.
18. r[fn.method.auto-address.shared-reference] A `&mut self` call through a `&T` reference is an error. Error: `not-writable`.
19. r[fn.method.auto-address.collection-element] A list element or a map value is a place for the call, as in `bodies[i].shift(d)` and `teams[name].rename(n)`. This also applies through a reference to the collection, as in `r[i].shift(d)`. The call takes an element reference ([Element References](13-values-and-references.md#element-references)) whose access lasts from before the arguments are evaluated until the call returns. A `&mut self` call needs the collection in a writable place, as `&mut xs[i]` does.
20. r[fn.method.self-struct-write] Writing a field of `self` in a struct's `self` method is an error, with a fix-it that takes `&mut self`. Error: `non-reassignable-parameter-binding`.

```text mixed lang/functions/methods-and-receivers/struct-field-write-self.hd|lang/functions/methods-and-receivers/receiver-ref-mut-on-short-binding.hd|lang/functions/methods-and-receivers/receiver-ref-mut-on-plain-let.hd|lang/functions/methods-and-receivers/receiver-ref-mut-on-call-result.hd
struct Point:
    x: i32
    y: i32

impl Point:
    fn shift(&mut self, dx: i32) -> void:
        self.x += dx

    fn reset(self) -> void:
        self.x = 0  # error: non-reassignable-parameter-binding

fn make() -> Point:
    Point { x: 0, y: 0 }

fn demo() -> void:
    origin := Point { x: 0, y: 0 }
    origin.shift(1)  # error: not-writable
    let fixed = Point { x: 1, y: 1 }
    fixed.shift(1)  # error: not-writable
    make().shift(1)  # a writable temporary, discarded after this call
```

```text mixed lang/functions/methods-and-receivers/counted-self-call-on-local.hd
struct Counter:
    hits: i32

impl Counter:
    fn handle(*mut self) -> *mut Counter:
        self

fn invalid(shared: *mut Counter) -> void:
    let mut local = Counter { hits: 0 }
    h := local.handle()  # error: local-reference-escapes
    k := shared.handle()  # valid: passes the counted reference on
```

> **Why.** A method says whether it changes its receiver, and the `let mut`
> binding says that the value may change. The call needs no mark, as in
> Go. A temporary is a fresh writable value, so a chain needs no intermediate
> binding. A `self` method that writes a field would change a copy nobody sees,
> Go's lost write through a value receiver. Such a method does not compile. A
> `*self` method may keep `self`, so its receiver must already be a box:
> every counted reference then starts at an object.

See also: [Member Resolution](03-names-and-scopes.md#member-resolution), which
defines member lookup, including promotion;
[Traits](09-traits.md), which defines dynamic dispatch;
[Member Access](05-expressions.md#member-access).

## Recursion

This section defines recursive functions and closures.

1. r[fn.recursion.named-cycle] Named functions may call themselves or other visible named functions recursively, provided at least one function in each recursive cycle has a declared result type. The others may omit theirs.
2. r[fn.recursion.closure.no-self-name] Closures do not acquire an implicit self-name.
3. r[fn.recursion.closure.binding] A closure directly initialized by a statement-form local `:=` or `let` binding may refer to that binding's name inside its body.
4. r[fn.recursion.closure.result] Its result type after `->` is mandatory.
5. r[fn.recursion.closure.parameters] Parameter types may be supplied by an expected function type or written on the closure.
6. r[fn.recursion.closure.check] The compiler checks recursive calls against that established function type, not against a result inferred from the recursive body.
7. r[fn.recursion.closure.outer] Ordinary references in the initializer outside the closure body still resolve in the outer scope.
8. r[fn.recursion.closure.ordinary-binding] The self-reference uses the ordinary binding.
9. r[fn.recursion.closure.let] With `let`, reassignment changes which function a later recursive call invokes.
10. r[fn.recursion.closure.initialized] A closure body cannot execute until its binding's initializer completes.
11. r[fn.recursion.closure.no-forward] This exception does not enable general forward references or mutual recursion between local closures.

```text mixed lang/functions/recursion/recursive-closure-inferred-result.hd
fn sum_to(limit: i32) -> i32:
    sum := fn(n: i32):  # error: recursive-function-needs-result-type
        if n == 0: 0
        else: n + sum(n - 1)
    sum(limit)
```

See also: [Declarations](#declarations).

## Program Entry Functions

This section defines program entry functions.

1. r[fn.entry.main] `pub fn main() -> void` or `pub fn main() -> Result[void, E]` is the default non-suspending entry point.
2. r[fn.entry.no-parameters] It has no source-level parameters.
3. r[fn.entry.suspending] A suspending entry point is named `main!`.
4. r[fn.entry.requirements] Entry points may declare host requirements with the ordinary `$` clause.
5. r[fn.entry.pub] `pub` controls module visibility and does not itself create a Wasm host export.

```hd complete
pub fn main() -> void:
    pass
```

## Call-Site Locations

A `@track_caller` function knows where it was called. Two accessors on
`std.meta.Location` read that call site:

```hd complete
use std.meta.Location

@track_caller
fn check_positive(value: i32) -> void:
    if value <= 0:
        at := Location::caller()
        panic("not positive at ${at.file}:${at.line}:${at.column}")

pub fn main() -> void:
    check_positive(3)  # a failure would name this line
```

1. r[fn.caller.decorator] `track_caller` is a compiler-known prefix decorator. It is not a value, needs no import, and attaches no fact.
2. r[fn.caller.target] A bare `@track_caller` line precedes only a module-level function. Any other spelling or target is an error. Error: `decorator-target-kind`.
3. r[fn.caller.duplicate] A module-level function has at most one `@track_caller` line. Error: `duplicate-fact`.
4. r[fn.caller.reads] A `@track_caller` function reads its record when its body calls `Location::caller()` or `Location::caller_args()`. It reads it too when its body makes a direct call of a `@track_caller` function that reads its record. The closures it contains count as its body.
5. r[fn.caller.site-argument] A `@track_caller` function that reads its record takes one hidden argument after its written ones: a pointer to the call site's record. Each direct call of it passes one. A call of one that does not read its record passes none. The function's type does not show it.
6. r[fn.caller.record] A call site's record is static data. It holds the call's location, whether the call site is in the user's own code, and the argument texts when the callee reads them.
7. r[fn.caller.record.args] A record holds argument texts only when its callee calls `Location::caller_args()`, directly or through a chain of `@track_caller` functions.
8. r[fn.caller.chain] Inside a `@track_caller` function, a direct call of another `@track_caller` function passes the outer call's record on. So both accessors describe the outermost call.
9. r[fn.caller.value] A `@track_caller` function used as a value binds the record of the place where the value is created, with no argument texts. A call through a function value passes no hidden argument.
10. r[fn.caller.accessor.location] `std.meta` declares `@intrinsic pub fn caller() -> Location` on `Location`. It returns the location of the call whose record the function received.
11. r[fn.caller.location] A `Location` holds the file as diagnostics name it, and the 1-based line and column where the call begins. The column counts characters.
12. r[fn.caller.accessor.args] `std.meta` declares `@intrinsic pub fn caller_args() -> List[CallArg]` on `Location`. It returns one `CallArg` for each argument of that call, in order, with its source text, `start`, and `end`.
13. r[fn.caller.accessor.args.complete] The argument texts are known for a call with no spread and no trailing block, its named arguments included. For any other call, the list is empty.
14. r[fn.caller.accessor.args.name] The list holds the call's arguments in source order, positional and named. A `CallArg`'s `name` is the parameter name of a named argument, and none for a positional one. Its text and span are the argument's value, without the name.
15. r[fn.caller.accessor.args.end] A `CallArg`'s `end` is the location just after the argument's last character.
16. r[fn.caller.accessor.inside] Either accessor is valid only lexically inside a `@track_caller` function, the closures it contains included. Error: `caller-outside-track-caller`.
17. r[fn.caller.root-package] `Location::in_root_package()` is true when the call site is in the user's own code, as [`module.dbg.own-code`](10-modules.md#r-module.dbg.own-code) defines it. It is tested at run time, and no call is compiled out.
18. r[fn.caller.frames] A panic report's frame list leaves out each frame in the body of a `@track_caller` function, the closures it contains included. So the list names the caller where the function was called.

```hd mixed lang/functions/call-site-locations/track-caller-caller-outside.hd
use std.meta.Location

fn plain() -> u32:
    Location::caller().line  # error: caller-outside-track-caller
```

> **Why.** A helper such as an assertion is most useful when its failure
> names the line that called it. Rust's `#[track_caller]` and
> `Location::caller()` do this with one hidden argument, so a call that
> never fails pays one pointer and no allocation.
>
> A failure inside such a helper is the caller's mistake, so its frame list
> starts at the call, as Rust's `#[track_caller]` reports the caller's
> location.

## Unsupported Function Extensions

1. r[fn.unsupported.features] hd-lang has no general recursive local binding facility, shorthand-argument closures, or non-local returns from closures.

```hd complete
fn double_all(items: List[i32]) -> List[i32]:
    items.map(fn(x: &i32) -> i32: *x * 2)   # the closure is written out
```

### Method Values

Method values are written as `::` [method references](#method-references).
The rules below still hold:

1. r[fn.unsupported.qualified-call] A qualified call such as `User::guest()`, `Display::to_string(&value)`, or `Add::[Money]::add(left, right)` remains an ordinary call.
2. r[fn.unsupported.closure-adapter] An explicit closure, such as `fn(user: User) -> string: user.domain()`, adapts a method where a function value is needed.
3. r[fn.unsupported.variant-value] A variant constructor with exactly one payload field, written `Enum.Variant` with a `.` and no argument clause, is already a function value.
4. r[fn.unsupported.variant-multi] A constructor with two or more payload fields stays an error. Error: `unsaturated-enum-constructor`.

```hd complete
struct Counter:
    value: i32

impl Counter:
    fn read(self) -> i32: self.value

fn demo(counter: Counter) -> i32:
    read := counter::read   # a bound method value: the receiver is fixed now
    read()
```

See also: [Enum Declarations](08-data-and-enums.md#enum-declarations).
