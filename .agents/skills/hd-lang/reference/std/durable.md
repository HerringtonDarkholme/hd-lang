# Module `std.durable`

Durable steps.

## Structs

- [`Step`](#Step): The fact `@step` attaches to a step function.

## Functions

- [`step`](#step): Makes a `!` function or method a step: each call runs its body as one step named by the function's path, and its parameters and result are `Wire`.
- [`step_do`](#step_do): Runs `body` as one step named `name`, and returns its result.
- [`step_key`](#step_key): The key of the running step: the run's id, the step's name and the count of earlier steps of that name in the run, as `RUN/NAME/COUNT`.

<a id="Step"></a>
## `Step`

```hd
pub struct Step
```

The fact `@step` attaches to a step function.
See [std-durable.step](spec/std/durable.md#r-std-durable.step).

<a id="step"></a>
## `step`

```hd
pub fn step() -> Step
```

Makes a `!` function or method a step: each call runs its body as one
step named by the function's path, and its parameters and result are
`Wire`. Written `@step`.
See [annot.step.body](spec/lang/14-annotations.md#r-annot.step.body).

<a id="step_do"></a>
## `step_do`

```hd
pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R
```

Runs `body` as one step named `name`, and returns its result.

Outside a durable run, `body` runs in place, under the caller's
providers. In a durable run, a step started inside a step panics.
See [std-durable.step-do](spec/std/durable.md#r-std-durable.step-do).

<a id="step_key"></a>
## `step_key`

```hd
pub fn step_key() -> string?
```

The key of the running step: the run's id, the step's name and the
count of earlier steps of that name in the run, as `RUN/NAME/COUNT`.
A step that a resume runs again keeps its key. `.None` outside a step
of a durable run. A provider key covers one request, so build one key
per request from it, such as `"${key}/create"`.
See [std-durable.step-key](spec/std/durable.md#r-std-durable.step-key).

Reference: [std.durable](spec/std/durable.md)
