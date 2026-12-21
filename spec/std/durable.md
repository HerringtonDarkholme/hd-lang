# Durable

Status: standard library specification draft.

This chapter defines `std.durable`, the steps of a
[durable run](../cli/command-line.md#durable-runs). It is ordinary std code
over the steps of [Remote](remote.md#steps). The compiler recognizes its
`step` as [Step Functions](../lang/14-annotations.md#step-functions) defines.

## Steps

A **step** is a block of work that `step_do!` names. Its body is a
crossing closure whose marker is `Wire`
([`fn.crossing.lift`](../lang/07-functions.md#r-fn.crossing.lift)):

```hd complete
use std.durable.step_do
use std.time.{Clock, ms, sleep}

fn charge!(cents: u32) -> u32 $ Clock:
    step_do!("charge", fn!() -> u32:
        sleep!(ms(1))
        cents * 2
    )
```

1. r[std-durable.step-do] `std.durable` declares `pub fn step_do![T < Wire, $ R](name: string, body: fn!() -> T + Wire $ R) -> T $ R`, which runs `body` as one step named `name` and returns the value `body` returned.
2. r[std-durable.step-do.in-place] Outside a durable run and `hd test --durable`, `step_do!` calls `body` in the caller's instance, under the caller's providers, so `$.with` providers serve it and the caller sees what it changes.
3. r[std-durable.step-do.isolated] In a durable run, `step_do!` runs `body` by [`step_run!`](remote.md#r-std-remote.steps.run.named), with its name, in a step instance that starts from the program's initial globals, as [`cli.durable.step`](../cli/command-line.md#r-cli.durable.step) says. Under `hd test --durable`, it runs `body` the same way, by [`cli.test.durable`](../cli/command-line.md#r-cli.test.durable).
4. r[std-durable.step-do.nested] In a step instance, `step_do!` panics before it runs `body`, with the message ``nested step `NAME` `` for the step's name. By [`cli.durable.step.panic`](../cli/command-line.md#r-cli.durable.step.panic), the call of the step that runs in that instance panics with it. In place, a nested step runs as plain code. Panic: `durable-unsupported`.

5. r[std-durable.step-key] `std.durable` declares `pub fn step_key() -> string?`. In a step of a durable run, it returns the step's key: the run's id, the step's name and the count of earlier steps of that name in the run, joined by `/`. Elsewhere, including under `hd test --durable`, it returns `.None`.
6. r[std-durable.step-key.stable] A step that a resume runs again keeps its key, since the key holds no count of runs ([`cli.resume.step.again`](../cli/command-line.md#r-cli.resume.step.again)).

```hd complete
use std.durable.{step_do, step_key}

fn charge!(cents: u32) -> string:
    step_do!("charge", fn!() -> string:
        key := step_key().unwrap_or("local")
        "${key}/create ${cents}"
    )
```

> **Why.** A test runs a step in place, with the fakes its `$.with`
> installs, as Vercel's steps run outside a workflow.

### Step Functions

`@step` makes a whole `!` function a step, named by its path:

```hd complete std/durable/steps/a-step-function-attaches-its-step.hd
use std.durable.{step, step_key}

@step
fn charge!(order: string, cents: i64) -> string:
    key := step_key().unwrap_or("local")
    "${key}/create ${order} ${cents}"

fn checkout!() -> string:
    charge!("order 42", 1999)
```

1. r[std-durable.step] `std.durable` declares `pub struct Step`, limited to functions and methods by `@annotate(.Fn, .Method)`, and `pub fn step() -> Step`. A function or method written with `@step` is a [step function](../lang/14-annotations.md#r-annot.step.function).
2. r[std-durable.step.call] Each call of a step function runs its body as one step, by [`std-durable.step-do`](#r-std-durable.step-do), named by the function's [name](../lang/14-annotations.md#r-annot.step.name). Its key's name is that name, so the step of `charge!` above in package `shop`'s module `orders` has a key such as `RUN/shop.orders.charge/0`.

> **Why.** One decorator covers the common case, a whole function that is
> one step, and the function's path names it, so a step needs no string
> written by hand.
