# Module `std.testing`

Testing: `it`, `it_each`, `it_prop`, assertions, snapshots, and the runner capabilities.

<a id="CaseRequest"></a>
## `CaseRequest`

```hd
pub struct CaseRequest:
    pub example: usize?
    pub seed: i64
    pub size: i32
    pub replay: List[i64]
    pub mode: i32
```

The case an execution instance runs, which the property engine chose.
See [std-testing.runner.case-type-struct](spec/std/testing.md#r-std-testing.runner.case-type-struct).

<a id="CaseRequest.example"></a>
### `CaseRequest.example`

```hd
pub example: usize?
```

The index of the example that the case runs, or `.None` for a generated case.
See [std-testing.runner.case.example](spec/std/testing.md#r-std-testing.runner.case.example).

<a id="CaseRequest.seed"></a>
### `CaseRequest.seed`

```hd
pub seed: i64
```

The seed of the case's fresh draws.
See [std-testing.runner.case.seed](spec/std/testing.md#r-std-testing.runner.case.seed).

<a id="CaseRequest.size"></a>
### `CaseRequest.size`

```hd
pub size: i32
```

How far the case's fresh draws reach, which grows from case to case.
See [std-testing.runner.case.size](spec/std/testing.md#r-std-testing.runner.case.size).

<a id="CaseRequest.replay"></a>
### `CaseRequest.replay`

```hd
pub replay: List[i64]
```

The recorded draws that the case replays or shrinks, in order; empty for a fresh case.
See [std-testing.runner.case.replay](spec/std/testing.md#r-std-testing.runner.case.replay).

<a id="CaseRequest.mode"></a>
### `CaseRequest.mode`

```hd
pub mode: i32
```

How the case reads `replay`: 0 draws fresh, 1 guided by node keys, 2 exactly, node by node.
See [std-testing.runner.case.mode](spec/std/testing.md#r-std-testing.runner.case.mode).

<a id="Choices"></a>
## `Choices`

```hd
pub struct Choices:
    # private fields omitted
```

The source of one case's drawn values, which the runner records so it can replay and shrink the case.
A case has limits of 256 draws or 16,384 draw-buffer bytes. An overrun drops
the case without running the property body, and the result reports it.
Twenty overruns before ten valid cases fail the generation health check.
For long inputs, draw a seed and expand it with a deterministic generator.
After half the draw limit, recursive members and their containers stop growing.
The limit cannot be changed through `Choices`.
See [std-testing.choices.declare-ref](spec/std/testing.md#r-std-testing.choices.declare-ref).

`impl Choices`

<h3 id="Choices.int"><code>pub fn int[N &lt; Integer](&amp;mut self, range: Range[N]) -&gt; N</code></h3>

Draws an integer of `range`.
See [std-testing.choices.int-range](spec/std/testing.md#r-std-testing.choices.int-range).

<h3 id="Choices.float"><code>pub fn float[F &lt; Float](&amp;mut self, range: Range[F]) -&gt; F</code></h3>

Draws a finite float of `range`.
See [std-testing.choices.float-range](spec/std/testing.md#r-std-testing.choices.float-range).

<h3 id="Choices.bool"><code>pub fn bool(&amp;mut self) -&gt; bool</code></h3>

Draws a `bool`.
See [std-testing.choices.bool](spec/std/testing.md#r-std-testing.choices.bool).

<h3 id="Choices.choose"><code>pub fn choose[T](&amp;mut self, mut items: List[T]) -&gt; T</code></h3>

Draws one of `items`; earlier items shrink first.
See [std-testing.choices.choose](spec/std/testing.md#r-std-testing.choices.choose).

<h3 id="Choices.list"><code>pub fn list[T](&amp;mut self, max: usize, item: fn(&amp;mut Choices) -&gt; T) -&gt; List[T]</code></h3>

Draws at most `max` items, each drawn by `item`.
See [std-testing.choices.list-max-ref](spec/std/testing.md#r-std-testing.choices.list-max-ref).

<h3 id="Choices.map"><code>pub fn map[K &lt; Copy &amp; Eq &amp; Hash, V](
    &amp;mut self,
    max: usize,
    key: fn(&amp;mut Choices) -&gt; K,
    value: fn(&amp;mut Choices) -&gt; V,
) -&gt; Map[K, V]</code></h3>

Draws at most `max` entries, each key drawn by `key` and its value by `value`.
See [std-testing.choices.map-max-ref](spec/std/testing.md#r-std-testing.choices.map-max-ref).

<h3 id="Choices.string"><code>pub fn string(&amp;mut self, max_chars: usize) -&gt; string</code></h3>

Draws a string of at most `max_chars` chars.
See [std-testing.choices.string-max-chars](spec/std/testing.md#r-std-testing.choices.string-max-chars).

<h3 id="Choices.assume"><code>pub fn assume(&amp;mut self, ok: bool) -&gt; bool</code></h3>

Discards the case when `ok` is false, and returns `ok`.
See [std-testing.choices.assume](spec/std/testing.md#r-std-testing.choices.assume).

<h3 id="Choices.draw"><code>pub fn draw[T &lt; Arbitrary](&amp;mut self) -&gt; T</code></h3>

Draws `T::arbitrary(self)`, the type's default generator.
See [std-testing.choices.draw](spec/std/testing.md#r-std-testing.choices.draw).

<a id="TestRunner"></a>
## `TestRunner`

```hd
pub trait TestRunner:
    fn row(&mut self, count: usize) -> usize
    fn report_timeout(&mut self, millis: i64) -> void
    fn snapshot_check(&mut self, text: string) -> string
    fn temp_dir(&mut self) -> string
    fn skip(&mut self, reason: string) -> never
```

The host capability of the test runner: it reports the run and answers the checks of a test case.
See [std-testing.runner.declares-ref.reference-values](spec/std/testing.md#r-std-testing.runner.declares-ref.reference-values).

<a id="TestExecution"></a>
## `TestExecution`

```hd
pub trait TestExecution:
    fn request(&mut self, cases: usize, shrink: usize, examples: usize) -> CaseRequest
    fn buffer(&mut self, address: usize) -> void
    fn show(&mut self, text: string) -> void
```

The host capability of a property test's execution instance: it reads the case to run and exposes the case's draws.
See [std-testing.runner.declares-ref.reference-values](spec/std/testing.md#r-std-testing.runner.declares-ref.reference-values).

<a id="Arbitrary"></a>
## `Arbitrary`

```hd
pub trait Arbitrary:
    fn arbitrary(c: &mut Choices) -> Self
```

A type's default generator, which `it_prop` and `Choices.draw` use.
See [std-testing.arbitrary](spec/std/testing.md#r-std-testing.arbitrary).

<a id="it_each"></a>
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

Registers one test case for each element of `rows`, named `name[i]`, which runs `body` with that element.
See [module.testing.reg.calls-clone-input](spec/lang/10-modules.md#r-module.testing.reg.calls-clone-input).

<a id="it_prop"></a>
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

Registers one property test case, whose inputs `T`'s `Arbitrary` draws.
After half the draw limit, derived recursive members take their simplest
values, and containers in those members stop at their next continuation.
See [module.testing.reg.calls-clone-input](spec/lang/10-modules.md#r-module.testing.reg.calls-clone-input).

<a id="it_prop_with"></a>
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

Registers one property test case, whose inputs `gen` draws.
Each generated case has limits of 256 draws or 16,384 draw-buffer bytes. An overrun drops
that case; the result names the dropped count and limits. Twenty overruns
before ten valid cases fail the test. Draw a seed and expand it into a
long input when the input needs more than 256 choices.
See [module.testing.reg.calls-clone-input](spec/lang/10-modules.md#r-module.testing.reg.calls-clone-input).

<a id="assert"></a>
## `assert`

```hd
pub fn assert(condition: bool, reason: string = "") -> void
```

A false `condition` is a failed assertion: a checked runtime panic that shows a nonempty `reason`.
See [module.testing.assert-panic](spec/lang/10-modules.md#r-module.testing.assert-panic).

<a id="assert_equal"></a>
## `assert_equal`

```hd
pub fn assert_equal[T < Eq & Debug](actual: T, expected: T, reason: string = "") -> void
```

Compares two values and fails the assertion when they are unequal.
See [module.testing.assertions.signatures](spec/lang/10-modules.md#r-module.testing.assertions.signatures).

<a id="snapshot"></a>
## `snapshot`

```hd
pub fn snapshot(text: string, expect: string = "") -> void
```

Compares `text` with `expect`, the expected text written in the source; a difference is a failed assertion.
See [std-testing.snapshot](spec/std/testing.md#r-std-testing.snapshot).

<a id="snapshot_file"></a>
## `snapshot_file`

```hd
pub fn snapshot_file(text: string) -> void $ TestRunner
```

Compares `text` with the snapshot file the runner names from the running test case; a mismatch or a missing file is a failed assertion.
See [std-testing.snapshot-file](spec/std/testing.md#r-std-testing.snapshot-file).

<a id="hd_run"></a>
## `hd_run`

```hd
pub fn hd_run!(command: Command) -> ProcessOutput $ Process
```

Runs `command` and returns the program's output and exit status.
See [std-testing.hd-run.command-runs](spec/std/testing.md#r-std-testing.hd-run.command-runs).

<a id="temp_dir"></a>
## `temp_dir`

```hd
pub fn temp_dir() -> Path $ TestRunner
```

Returns the absolute path of a fresh, empty directory that belongs to the running test case alone.
See [std-testing.temp-dir.decl](spec/std/testing.md#r-std-testing.temp-dir.decl).

<a id="skip"></a>
## `skip`

```hd
pub fn skip(reason: string) -> never $ TestRunner
```

Ends the running test with an ignored outcome and the given reason.
See [std-testing.skip.outcome](spec/std/testing.md#r-std-testing.skip.outcome).

<a id="commands"></a>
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

Draws a bounded command history while advancing a pure model.
`next` chooses a command valid for its model, or returns `.None` to stop.
Replay regenerates the model and commands from the same choices.
See [std-testing.commands.declare](spec/std/testing.md#r-std-testing.commands.declare).

The same recipe can be written directly with `Choices` and `it_prop_with`:

Example `doc std.testing.commands[0]`:
```hd
use std.testing.{Choices, it_prop_with}

fn increments(c: &mut Choices) -> List[usize]:
    let mut history: List[usize] = []
    let model: usize = 0
    count := c.int(0..=8usize)
    for _ in 0..count:
        model += 1
        history.push(model)
    history

tests:
    it_prop_with("counter follows its model", gen=increments, prop=fn!(history: List[usize]):
        let system: usize = 0
        for expected in history:
            system += 1
            assert_equal(system, expected, reason="the command's expected count")
    )
```

## Structs

- [`With`](spec/std/testing.md#r-std-testing.arbitrary.with.module-typed-struct.generic): The typed fact type of `@arbitrary.with(gen)`: it holds the generator `gen`.

## Functions

- [`with`](spec/std/testing.md#r-std-testing.arbitrary.with.capture-free): Returns the `@arbitrary.with(gen)` fact: the member is drawn by `gen` instead of its type's `Arbitrary`.

Reference: [std.testing](spec/std/testing.md)
