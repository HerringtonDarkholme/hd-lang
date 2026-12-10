# Durable

Status: standard library specification draft.

This chapter defines `std.durable`, the steps of a
[durable run](../cli/command-line.md#durable-runs). It is ordinary std code
over the steps of [Remote](remote.md#steps).

## Steps

A **step** is a block of work that `step_do!` names. Its body is a
crossing closure whose marker is `Wire`
([`fn.crossing.lift`](../lang/07-functions.md#r-fn.crossing.lift)):

```hd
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
3. r[std-durable.step-do.isolated] In a durable run, `step_do!` runs `body` by [`step_run!`](remote.md#r-std-remote.steps.run), in a step instance that starts from the program's initial globals, as [`cli.durable.step`](../cli/command-line.md#r-cli.durable.step) says. Under `hd test --durable`, it runs `body` the same way, by [`cli.test.durable`](../cli/command-line.md#r-cli.test.durable).
4. r[std-durable.step-do.nested] In a step instance, `step_do!` panics before it runs `body`, with the message ``nested step `NAME` `` for the step's name. By [`cli.durable.step.panic`](../cli/command-line.md#r-cli.durable.step.panic), the call of the step that runs in that instance panics with it. In place, a nested step runs as plain code. Panic: `durable-unsupported`.

> **Why.** A test runs a step in place, with the fakes its `$.with`
> installs, as Vercel's steps run outside a workflow.
