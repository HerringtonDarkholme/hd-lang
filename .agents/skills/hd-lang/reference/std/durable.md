# Module `std.durable`

Durable steps.

- [`step_do`](#step_do): Runs `body` as one step named `name`, and returns its result.

<a id="step_do"></a>
## `step_do`

```hd
pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R
```

Runs `body` as one step named `name`, and returns its result.

Outside a durable run, `body` runs in place, under the caller's
providers. In a durable run, a step started inside a step panics.
See [std-durable.step-do](spec/std/durable.md#r-std-durable.step-do).

Reference: [std.durable](spec/std/durable.md)
