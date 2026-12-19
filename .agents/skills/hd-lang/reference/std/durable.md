# Module `std.durable`

Durable steps.

<a id="Step"></a>
## `Step`

```hd
pub struct Step
```

The fact `@step` attaches to a step function.

<a id="step"></a>
## `step`

```hd
pub fn step() -> Step
```

Makes a `!` function or method a step: each call runs its body as one
step named by the function's path, and its parameters and result are
`Wire`. Written `@step`.

<a id="step_do"></a>
## `step_do`

```hd
pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R
```

Runs `body` as one step named `name`, and returns its result.

Outside a durable run, `body` runs in place, under the caller's
providers. In a durable run, a step started inside a step panics.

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

Reference: [std.durable](https://herringtondarkholme.github.io/hd-lang/std/durable.html)
