# Module `std.testing.engine`

The property-test engine that `hd test` runs beside the test module.

## Structs

- [`PropertySpec`](#PropertySpec): A property the engine starts: its caps and example count, which its first execution reports, its base seed, its saved regression file, and what the test command says about it.
- [`CaseRecord`](#CaseRecord): How one run of a case ended, as the host saw it: the request it ran, `.None` when it never asked for one; its draw buffer's bytes, header first, `.None` when the heap could not be read; whether it trapped or exited nonzero; whether it found no case left to run; its panic; its trap's frames, innermost first, each `function << 32 | offset`; its input's text; and whether it ran in an instance an earlier run had used.
- [`BatchResult`](#BatchResult): How a batch of generated cases ended: the cases that passed, and the run that stopped it, `.None` when every case passed.
- [`PropertyReport`](#PropertyReport): A property's report: the record the test command judges.
- [`RunRequest`](#RunRequest): A case to run: its request, whether it needs a fresh instance, whether the host keeps the run that just ended (each kept run is numbered from 0, in order), and the report to give if the worker stops before shrinking ends.

## Enums

- [`EngineInput`](#EngineInput): One input of a step.
- [`EngineStep`](#EngineStep): The engine's answer: a case to run, a batch of generated cases, or the property's report.

## Traits

- [`TestEngine`](#TestEngine): The host capability of the property engine: the host's input for one step, and the engine's answer.

<a id="TestEngine"></a>
## `TestEngine`

```hd
pub trait TestEngine:
    fn input(&mut self) -> EngineInput
    fn answer(&mut self, step: EngineStep) -> void
```

The host capability of the property engine: the host's input for one step, and the engine's answer.
See [std-testing.runner.declares-ref.reference-values](../../../spec/std/testing.md#r-std-testing.runner.declares-ref.reference-values).

<a id="PropertySpec"></a>
## `PropertySpec`

```hd
pub struct PropertySpec:
    pub cases: usize
    pub shrink: usize
    pub examples: usize
    pub seed: i64
    pub saved: string?
    pub expect_panic: string?
    pub classes: string
    pub strict: bool
```

A property the engine starts: its caps and example count, which its first execution reports, its base seed, its saved regression file, and what the test command says about it.
See [std-testing.runner.engine.steps](../../../spec/std/testing.md#r-std-testing.runner.engine.steps).

<a id="PropertySpec.cases"></a>
### `PropertySpec.cases`

```hd
pub cases: usize
```

The number of generated cases that must pass.

<a id="PropertySpec.shrink"></a>
### `PropertySpec.shrink`

```hd
pub shrink: usize
```

The property's `shrink` cap.

<a id="PropertySpec.examples"></a>
### `PropertySpec.examples`

```hd
pub examples: usize
```

The number of explicit examples, which run first.

<a id="PropertySpec.seed"></a>
### `PropertySpec.seed`

```hd
pub seed: i64
```

The base seed (`cli.test.seed`).

<a id="PropertySpec.saved"></a>
### `PropertySpec.saved`

```hd
pub saved: string?
```

The text of the property's regression file, `.None` when it has none.

<a id="PropertySpec.expect_panic"></a>
### `PropertySpec.expect_panic`

```hd
pub expect_panic: string?
```

The panic category the property expects (`expect_panic`).

<a id="PropertySpec.classes"></a>
### `PropertySpec.classes`

```hd
pub classes: string
```

The program's frame classes, one byte per function: `h` hidden, `s` std, `p` the property's case, `u` user code.

<a id="PropertySpec.strict"></a>
### `PropertySpec.strict`

```hd
pub strict: bool
```

`hd test --shrink-fresh`: every shrink attempt runs fresh.

<a id="CaseRecord"></a>
## `CaseRecord`

```hd
pub struct CaseRecord:
    pub request: CaseRequest?
    pub buffer: List[u8]?
    pub failed: bool
    pub ended: bool
    pub skipped: string? = .None
    pub category: string?
    pub message: string?
    pub frames: List[i64]
    pub shown: string?
    pub reused: bool
```

How one run of a case ended, as the host saw it: the request it ran, `.None` when it never asked for one; its draw buffer's bytes, header first, `.None` when the heap could not be read; whether it trapped or exited nonzero; whether it found no case left to run; its panic; its trap's frames, innermost first, each `function << 32 | offset`; its input's text; and whether it ran in an instance an earlier run had used.
See [std-testing.prop.outcome](../../../spec/std/testing.md#r-std-testing.prop.outcome).

<a id="CaseRecord.skipped"></a>
### `CaseRecord.skipped`

```hd
pub skipped: string? = .None
```

A runtime ignored outcome, distinct from exhausting the case plan.

<a id="BatchResult"></a>
## `BatchResult`

```hd
pub struct BatchResult:
    pub passed: usize
    pub stopped: CaseRecord?
```

How a batch of generated cases ended: the cases that passed, and the run that stopped it, `.None` when every case passed.
See [std-testing.runner.engine.steps](../../../spec/std/testing.md#r-std-testing.runner.engine.steps).

<a id="PropertyReport"></a>
## `PropertyReport`

```hd
pub struct PropertyReport:
    pub keep: bool
    pub failed: bool
    pub run: usize?
    pub panicked: bool
    pub stderr: string
    pub input: string?
    pub skipped: string? = .None
    pub failure: string?
    pub notice: string?
    pub overruns: string? = .None
    pub regression: string?
    pub shrink: string?
```

A property's report: the record the test command judges. A passing report is the property's first run's, passed; a failing one shows the kept run `run`, with its panic when `panicked`, or the stderr text alone when `run` is `.None`.
See [std-testing.prop.generate-and-shrink](../../../spec/std/testing.md#r-std-testing.prop.generate-and-shrink).

<a id="PropertyReport.keep"></a>
### `PropertyReport.keep`

```hd
pub keep: bool
```

Keep the run that just ended before reporting, as for `RunRequest.keep`.

<a id="PropertyReport.stderr"></a>
### `PropertyReport.stderr`

```hd
pub stderr: string
```

Text before the run's standard error.

<a id="PropertyReport.skipped"></a>
### `PropertyReport.skipped`

```hd
pub skipped: string? = .None
```

The reason when the property ended with a runtime skip.

<a id="PropertyReport.overruns"></a>
### `PropertyReport.overruns`

```hd
pub overruns: string? = .None
```

Cases dropped past the draw limit, when any occurred in this run.

<a id="PropertyReport.regression"></a>
### `PropertyReport.regression`

```hd
pub regression: string?
```

The regression file's new text, `.None` to leave the file alone.

<a id="PropertyReport.shrink"></a>
### `PropertyReport.shrink`

```hd
pub shrink: string?
```

The shrink session's counters (`std-testing.prop.counters`).

<a id="RunRequest"></a>
## `RunRequest`

```hd
pub struct RunRequest:
    pub request: CaseRequest
    pub fresh: bool
    pub keep: bool
    pub fallback: PropertyReport?
```

A case to run: its request, whether it needs a fresh instance, whether the host keeps the run that just ended (each kept run is numbered from 0, in order), and the report to give if the worker stops before shrinking ends.
See [std-testing.prop.shrink-fresh](../../../spec/std/testing.md#r-std-testing.prop.shrink-fresh).

<a id="EngineInput"></a>
## `EngineInput`

```hd
pub enum EngineInput:
    Start(spec: PropertySpec)
    Ran(record: CaseRecord)
    Batched(result: BatchResult)
```

One input of a step.
See [std-testing.runner.engine.steps](../../../spec/std/testing.md#r-std-testing.runner.engine.steps).

<a id="EngineInput.Ran"></a>
### `EngineInput.Ran`

```hd
Ran(record: CaseRecord)
```

How the run the last answer named ended.

<a id="EngineInput.Batched"></a>
### `EngineInput.Batched`

```hd
Batched(result: BatchResult)
```

How the batch the last answer named ended.

<a id="EngineStep"></a>
## `EngineStep`

```hd
pub enum EngineStep:
    Run(run: RunRequest)
    Batch(request: CaseRequest, count: usize)
    Report(report: PropertyReport)
```

The engine's answer: a case to run, a batch of generated cases, or the property's report.
See [std-testing.runner.engine.steps](../../../spec/std/testing.md#r-std-testing.runner.engine.steps).

<a id="EngineStep.Batch"></a>
### `EngineStep.Batch`

```hd
Batch(request: CaseRequest, count: usize)
```

Run up to `count` generated cases: the `i`th is `request` with its seed and its size `i` more, and the first that does not pass stops the batch.

Reference: [std.testing.engine](spec/std/testing.md)
