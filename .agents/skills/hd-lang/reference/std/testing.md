# Module `std.testing`

Write assertions, table tests, property tests and snapshots.

## Choosing a test

Start with `it("name"):` and a body. Use `std.testing.assert_equal` to compare
the result with an expected value or `std.testing.assert` to check a condition.
Both fail the test with a clear message.

| When you need to | Use |
|---|---|
| Run the same body for each row of a table | `std.testing.it_each` |
| Try many generated inputs and shrink a failure to a small example | `std.testing.it_prop` |
| Generate inputs with a shape the type's default does not provide | `std.testing.it_prop_with` and a function over `std.testing.Choices` |
| Compare text with a copy in the source | `std.testing.snapshot` |

Run `hd test --update` to rewrite snapshots in the source.

## Files and other effects

- Give a test its own scratch directory with `std.testing.temp_dir`.
- Declare the capability for any files, clock or network access in the
  test body. A program run by `hd` gets the real provider. In tests,
  install a provider such as `MemoryFs`.

## Examples

```hd
use std.testing.{assert, assert_equal}

assert_equal(1 + 1, 2)
assert("hd".len() == 2, "two letters")
```

## `CaseRequest`

```hd
pub struct CaseRequest:
    pub example: usize?
    pub seed: i64
    pub size: i32
    pub replay: List[i64]
    pub mode: i32
```

The case the property engine chose for an execution instance.

The runner reads it; tests do not use it.


### `CaseRequest.example`

```hd
pub example: usize?
```

The index of the example that the case runs, or `.None` for a generated case.

### `CaseRequest.seed`

```hd
pub seed: i64
```

The seed of the case's fresh draws.

### `CaseRequest.size`

```hd
pub size: i32
```

How far the case's fresh draws reach, which grows from case to case.

### `CaseRequest.replay`

```hd
pub replay: List[i64]
```

The recorded draws that the case replays or shrinks, in order; empty for a fresh case.

### `CaseRequest.mode`

```hd
pub mode: i32
```

How the case reads `replay`: 0 draws fresh, 1 guided by node keys, 2 exactly, node by node.

- `impl Debug for CaseRequest` (derived)

## `Choices`

```hd
pub struct Choices:
    # private fields omitted
```

The source of generated values for a property test.

A generator is a function over `&mut Choices` that draws the pieces of its
input: `std.testing.Choices.int`, `std.testing.Choices.float`, `std.testing.Choices.bool`, `std.testing.Choices.choose`, `std.testing.Choices.list`, `std.testing.Choices.map` and `std.testing.Choices.string`, or
`std.testing.Choices.draw` for any type with `std.testing.Arbitrary`. The runner records the draws, replays
a failing case and shrinks it by moving the draws toward their simplest
values, so draw through `Choices` and not through `std.random`.

A case has limits of 256 draws or 16,384 bytes of draws. An overrun drops
the case, and twenty overruns before ten valid cases fail the test. To build
a long input, draw a seed and expand it with a deterministic generator.

### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn pair(c: &mut Choices) -> (i32, string):
    (c.int(0..100), c.string(5))

tests:
    it_prop_with("pairs are in range", gen=pair, prop=fn!(value: (i32, string)):
        assert(value._0 < 100)
    )
```

### `Choices.int`

```hd
pub fn int[N < Integer](&mut self, range: Range[N]) -> N
```

Draws an integer in `range`, such as `0..10` or `0..=255`.

Shrinking moves the value toward the range's low end.

#### Panics

An empty range panics.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn digit(c: &mut Choices) -> i32:
    c.int(0..=9)

tests:
    it_prop_with("a digit", gen=digit, prop=fn!(n: i32):
        assert(n >= 0 && n <= 9)
    )
```

### `Choices.float`

```hd
pub fn float[F < Float](&mut self, range: Range[F]) -> F
```

Draws a finite float in `range`.

Never returns NaN or an infinity; use `draw::[f64]()` when those matter.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn unit(c: &mut Choices) -> f64:
    c.float(0.0..1.0)

tests:
    it_prop_with("a unit float", gen=unit, prop=fn!(x: f64):
        assert(x >= 0.0 && x < 1.0)
    )
```

### `Choices.bool`

```hd
pub fn bool(&mut self) -> bool
```

Draws a bool; `false` is simpler, so it is what a failure shrinks
toward.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn flag(c: &mut Choices) -> bool:
    c.bool()

tests:
    it_prop_with("a flag", gen=flag, prop=fn!(on: bool):
        assert(on || !on)
    )
```

### `Choices.choose`

```hd
pub fn choose[T](&mut self, mut items: List[T]) -> T
```

Draws one of `items`; earlier items are simpler, so list the simplest
first.

#### Panics

Panics when `items` is empty.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn color(c: &mut Choices) -> string:
    c.choose(["red", "green", "blue"])

tests:
    it_prop_with("a color", gen=color, prop=fn!(name: string):
        assert(name.len() >= 3)
    )
```

### `Choices.list`

```hd
pub fn list[T](&mut self, max: usize, item: fn(&mut Choices) -> T) -> List[T]
```

Draws a list of at most `max` items, each drawn by `item`.

Shrinking removes items and simplifies the rest.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn numbers(c: &mut Choices) -> List[i32]:
    c.list(5, fn(inner: &mut Choices) -> i32: inner.int(0..10))

tests:
    it_prop_with("short lists", gen=numbers, prop=fn!(xs: List[i32]):
        assert(xs.len() <= 5)
    )
```

### `Choices.map`

```hd
pub fn map[K < Copy & Eq & Hash, V](
    &mut self,
    max: usize,
    key: fn(&mut Choices) -> K,
    value: fn(&mut Choices) -> V,
) -> Map[K, V]
```

Draws at most `max` entries, each key drawn by `key` and its value by `value`.

### `Choices.string`

```hd
pub fn string(&mut self, max_chars: usize) -> string
```

Draws a string of at most `max_chars` chars.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn word(c: &mut Choices) -> string:
    c.string(8)

tests:
    it_prop_with("short words", gen=word, prop=fn!(text: string):
        assert(text.chars().count() <= 8)
    )
```

### `Choices.assume`

```hd
pub fn assume(&mut self, ok: bool) -> bool
```

Discards the case when `ok` is false, and returns `ok`.

Use it to skip inputs a property does not cover. Discarding too many
cases fails the test, so prefer generating valid inputs.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn nonzero(c: &mut Choices) -> i32:
    n := c.int(-10..10)
    c.assume(n != 0)
    n

tests:
    it_prop_with("nonzero", gen=nonzero, prop=fn!(n: i32):
        assert(n != 0)
    )
```

### `Choices.draw`

```hd
pub fn draw[T < Arbitrary](&mut self) -> T
```

Draws a `T` with the type's own `std.testing.Arbitrary` generator.

#### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn small(c: &mut Choices) -> (u8, bool):
    (c.draw::[u8](), c.draw::[bool]())

tests:
    it_prop_with("drawn pair", gen=small, prop=fn!(value: (u8, bool)):
        assert(value._0 <= 255)
    )
```

## `TestRunner`

```hd
pub trait TestRunner:
    fn row(&mut self, count: usize) -> usize
    fn report_timeout(&mut self, millis: i64) -> void
    fn snapshot_check(&mut self, text: string) -> string
    fn temp_dir(&mut self) -> string
    fn skip(&mut self, reason: string) -> never
```

The capability the test runner provides to a test case.

Most code uses it through `std.testing.temp_dir`, `std.testing.skip` and `std.testing.snapshot_file`, not directly.


## `TestExecution`

```hd
pub trait TestExecution:
    fn request(&mut self, cases: usize, shrink: usize, examples: usize) -> CaseRequest
    fn buffer(&mut self, address: usize) -> void
    fn show(&mut self, text: string) -> void
```

The capability a property test's execution instance uses to read its case.

The runner provides it; tests do not call it.


## `Arbitrary`

```hd
pub trait Arbitrary:
    fn arbitrary(c: &mut Choices) -> Self
```

A type's default generator, used by `std.testing.it_prop` and `std.testing.Choices.draw`.

Numbers, bool, char, string, List, Map, Option, Result and tuples have one.
Derive it for your own struct or enum with `@derive(Arbitrary)`, and the
fields are drawn in order. Pick another generator for one field with
`@arbitrary.with(gen)`.

### Examples

```hd
use std.testing.{Arbitrary, assert, it_prop}

@derive(Arbitrary, Clone, Debug)
struct Point:
    x: i16
    y: i16

tests:
    it_prop("points", prop=fn!(point: Point):
        assert(i32(point.x) + i32(point.y) == i32(point.y) + i32(point.x))
    )
```

## `it_each`

```hd
pub fn it_each[A, T < Termination, $ R](
    name: string,
    rows: List[A],
    ignore: string? = .None,
    expect_panic: string? = .None,
    timeout: Duration? = .None,
    body: fn!(A) -> T $ R,
) -> void $ R
```

Registers one test case for each element of `rows`, named `name[i]`, which
runs `body` with that element.

Use it for a table of inputs and expected results. A failing row names its
index. It registers cases at the top level of a test module only; calling it
anywhere else is an error.

### Panics

Give `ignore` a reason to skip the cases, `expect_panic` a message to
require a panic, and `timeout` to bound each one.

### Examples

```hd
use std.testing.{it_each, assert_equal}

fn double(n: i32) -> i32:
    n * 2

tests:
    it_each("doubles", rows=[(1, 2), (2, 4)], body=fn!(row: (i32, i32)):
        assert_equal(double(row._0), row._1)
    )
```

## `it_prop`

```hd
pub fn it_prop[T < Arbitrary & Clone & Debug, R < Termination, $ Q](
    name: string,
    ignore: string? = .None,
    expect_panic: string? = .None,
    timeout: Duration? = .None,
    cases: usize = 100,
    shrink: usize = 500,
    examples: List[T] = [],
    prop: fn!(T) -> R $ Q,
) -> void $ Q
```

Registers a property test: the body runs on many generated values of `T` and
must hold for all of them.

On a failure the runner shrinks the input to a small one and reports it. By
default it runs 100 cases and spends up to 500 steps shrinking; change them
with `cases` and `shrink`. `examples` lists inputs that always run first,
such as past failures. After half the draw limit, derived recursive members
take their simplest values. Use `std.testing.it_prop_with` for a custom generator. It
registers cases at the top level of a test module only.

### Examples

```hd
use std.testing.{it_prop, assert_equal}

tests:
    it_prop("reversing twice is the identity", examples=[[1, 2, 3]], prop=fn!(xs: List[i32]):
        let mut copy = xs.clone()
        copy.reverse()
        copy.reverse()
        assert_equal(&copy, &xs)
    )
```

## `it_prop_with`

```hd
pub fn it_prop_with[T < Clone & Debug, R < Termination, $ Q](
    name: string,
    gen: fn(&mut Choices) -> T,
    ignore: string? = .None,
    expect_panic: string? = .None,
    timeout: Duration? = .None,
    cases: usize = 100,
    shrink: usize = 500,
    examples: List[T] = [],
    prop: fn!(T) -> R $ Q,
) -> void $ Q
```

Registers a property test whose inputs come from `gen`, a function over
`std.testing.Choices`.

Use it when the type's `std.testing.Arbitrary` is too wide, such as a list that must be
sorted or a string in a format. It takes the same options as `std.testing.it_prop`. Each
generated case is limited to 256 draws or 16,384 bytes of draws; an overrun
drops the case, and the result reports the count. It registers cases at the
top level of a test module only.

### Examples

```hd
use std.testing.{Choices, assert, it_prop_with}

fn ports(c: &mut Choices) -> u16:
    c.int(1024..=65535)

tests:
    it_prop_with("ports are unprivileged", gen=ports, prop=fn!(port: u16):
        assert(port >= 1024)
    )
```

## `assert`

```hd
pub fn assert(condition: bool, reason: string = "") -> void
```

Fails the test when `condition` is false.

`reason` is shown in the failure message; an empty reason is allowed. Use
`std.testing.assert_equal` to compare two values, so the failure shows both.

### Examples

```hd
use std.testing.assert

assert("hd".starts_with("h"))
assert(1 < 2, "one is less than two")
```

## `assert_equal`

```hd
pub fn assert_equal[T < Eq & Debug](actual: T, expected: T, reason: string = "") -> void
```

Fails the test when `actual` and `expected` differ, and shows both.

Pass the value you computed first and the expected one second. Compare
collections by reference, `assert_equal(&xs, &[1, 2])`, to keep them usable.

### Examples

```hd
use std.testing.assert_equal

assert_equal(2 * 3, 6)
assert_equal("a" + "b", "ab", "concatenation")
```

## `snapshot`

```hd
pub fn snapshot(text: string, expect: string = "") -> void
```

Compares `text` with `expect`, written in the source, and fails on a
difference.

Use it for output that is long or awkward to write by hand. Run
`hd test --update` to rewrite `expect` in place to the actual text, and
review the change like any other.

### Examples

```hd
use std.testing.snapshot

snapshot("a\nb", expect="a\nb")
```

## `snapshot_file`

```hd
pub fn snapshot_file(text: string) -> void $ TestRunner
```

Compares `text` with the snapshot file the runner names for this test case.

Use it for large output. A mismatch or a missing file fails the test;
`hd test --update` records the file.


## `hd_run`

```hd
pub fn hd_run!(command: Command) -> ProcessOutput $ Process
```

Runs a program of the package, such as an executable or task, and returns its output and exit status.

Use it to test a command-line program end to end.

### Panics

Panics when the package has no program named `command.program`, or it did not start.


## `temp_dir`

```hd
pub fn temp_dir() -> Path $ TestRunner
```

Returns a fresh, empty directory that belongs to this test case alone.

The runner removes it when the test ends, so tests that write files do not
collide.

### Examples

```hd
use std.testing.temp_dir

dir := temp_dir()
assert(dir.is_absolute())
```

## `skip`

```hd
pub fn skip(reason: string) -> never $ TestRunner
```

Ends the running test with an ignored outcome and `reason`.

Use it when a test cannot run here, such as a missing tool. It does not
return.

### Examples

```hd
use std.testing.{it, skip}

tests:
    it("needs a network"):
        skip("no network in this environment")
```

## `commands`

```hd
pub fn commands[M, C < Copy](
    c: &mut Choices,
    max: usize,
    initial: M,
    next: fn(&mut Choices, &M) -> C?,
    advance: fn(&M, &C) -> M,
) -> List[C]
```

Draws a bounded history of commands, advancing a model as it goes.

`next` chooses a command that is valid for the model, or `.None` to stop,
and `advance` applies it. Use it for model-based tests: replay the history
against the system and the model and compare. The same recipe can be written
directly with `std.testing.Choices` and `std.testing.it_prop_with`.

### Examples

```hd
use std.testing.{Choices, assert_equal, commands, it_prop_with}

fn increments(c: &mut Choices) -> List[usize]:
    commands(c, 8, 0usize, fn(_c: &mut Choices, _model: &usize) -> usize?: .Some(1), fn(model: &usize, _command: &usize) -> usize: *model + 1)

tests:
    it_prop_with("counter follows its model", gen=increments, prop=fn!(history: List[usize]):
        let system: usize = 0
        for _ in &history:
            system += 1
        assert_equal(system, history.len())
    )
```

## Modules

- `std.testing.arbitrary`: The fact that a derived `Arbitrary` reads.

## Structs

- `std.testing.With`: The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.

## Functions

- `std.testing.with`: Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.
