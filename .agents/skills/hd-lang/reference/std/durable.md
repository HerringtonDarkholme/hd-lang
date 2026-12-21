# Module `std.durable`

Durable steps: functions whose results a run keeps, so a resumed run does
not repeat them.

Mark a `!` function with `@step`, or wrap a block in [`step_do!`], and each
call runs as one named step. A host that supports durable runs saves each
step's result and runs it in an instance of its own; anywhere else the step
runs in place, so the same code works in a test. A step's parameters and
result are [`Wire`]. A step may not start another step.

Most code needs `@step` on the functions that must run once, and [`step_key`]
to build idempotency keys for outside services.

## Examples

```hd
use std.durable.{step_do, step_key}

assert_equal(step_key(), .None)
total := step_do!("add", fn!() -> i32: 2 + 3)
assert_equal(total, 5)
```

<a id="Step"></a>
## `Step`

```hd
pub struct Step
```

The fact that `@step` attaches to a step function.


**Fact type.**

```hd
@annotate(.Fn, .Method)
```

A value of this type is a fact: it annotates functions and methods, written as a decorator on the target. Its values are not checked against the target's type.

<a id="step"></a>
## `step`

```hd
pub fn step() -> Step
```

The `@step` decorator: it makes a `!` function or method a step.

Each call runs its body as one step named by the function's path, and its
parameters and result must be [`Wire`].


<a id="step_do"></a>
## `step_do`

```hd
pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R
```

Runs `body` as one step named `name`, and returns its result.

Use it for a block that is not a function. Outside a durable run, `body`
runs in place under the caller's providers.

### Panics

Panics when a step starts inside a step of a durable run.

### Examples

```hd
use std.durable.step_do

total := step_do!("add", fn!() -> i32: 2 + 3)
assert_equal(total, 5)
```

<a id="step_key"></a>
## `step_key`

```hd
pub fn step_key() -> string?
```

Returns the key of the running step, as `RUN/NAME/COUNT`, or `.None` outside
a step of a durable run.

The key stays the same when a resume runs the step again, so use it to make
an outside call safe to repeat. A provider key covers one request, so build
one key per request from it, such as `"${key}/create"`.

### Examples

```hd
use std.durable.step_key

assert_equal(step_key(), .None)
```

Reference: [std.durable](https://herringtondarkholme.github.io/hd-lang/std/durable.html)
