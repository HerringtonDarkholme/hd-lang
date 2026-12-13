# What hd cannot do yet

hd is experimental. This page lists what the compiler or standard library
does not do today, what to write instead, and where the work is tracked. It
was checked against the installed compiler. When a row looks wrong, try the
code: the compiler is the authority, and a limit here may have been lifted.

## Language and standard library

| You want | Today | Write instead | Tracked in |
| --- | --- | --- | --- |
| Hold invalid UTF-8 in a `string` | `string` is always valid UTF-8, by decision | keep the data as `List[u8]`; `string::from_utf8(bytes)` returns a `Result` and fails on bad bytes | not planned; `string::from_utf8_lossy(bytes)` replaces bad bytes with U+FFFD |
| Take a slice that shares memory with its list | `xs.slice(a, b)` copies, so repeated slicing is quadratic | index into the list, or read `xs.view(a, b)` ([performance](../scenarios/performance.md#when-copies-happen)) | no issue: slices are independent owned values |
| Share a list or map between two holders by assigning it | assignment moves ownership | `box(list)`, a `*mut List[T]`, or lend `&mut` ([porting](../scenarios/porting.md#ownership-sharing-is-explicit)) | no issue: value semantics are the design |

What does work, so you do not give up early: a named function or a closure
written in place fits a plain `fn(...)` field, including one that captures
values. The `local-reference-escapes` error is only for a closure that came
in as a parameter.

## Workflows, closures that travel, and hosts

These come from the
[Using hd guide](https://github.com/HerringtonDarkholme/hd-lang/blob/main/website/guide/USING_HD.md)
and [Use Scenarios](https://github.com/HerringtonDarkholme/hd-lang/blob/main/docs/use-scenarios.md).
Plugins and sandboxes work today; the rows below do not.

| You want | Today | Write instead | Tracked in |
| --- | --- | --- | --- |
| A durable workflow host: sleeping runs unloaded, idempotency keys injected into HTTP, outside signals, several machines | `hd --durable FILE` and `hd resume` resume a run on one machine; `@step` on a `!` function or `std.durable.step_do!` makes a step, and `step_key()` gives a key that stays the same when the step runs again | send `step_key()` as the idempotency key of a request that must not repeat | the guide, "As a workflow"; [Use Scenarios](https://github.com/HerringtonDarkholme/hd-lang/blob/main/docs/use-scenarios.md#durable-workflows-and-recovery) |
| A closure stored as a durable job that runs later (`$.use(Jobs).after!(delay, fn!() ...)`) | deferred; closures do cross to threads (`std.thread`, `+ Send`) and workers (`std.remote.Workers`) | store plain data (a struct or enum) and run a named function from it | not planned |
| A host calling any exported hd function directly | the host runs the module's entry point, and the plugin calls back through `@host` traits | define the host API as an `@host` trait ([capabilities](../design/capabilities.md)) | the guide, "As a plugin": not designed yet |
| Derive a tool adapter for a function (an agent tool, a service endpoint, a job) | undecided; a decorator attaches a plain value that an adapter reads with `facts_of` | register each tool by hand | no open issue |
| Deploy or synchronize code to a provider through generated adapters | the same registration model is planned for endpoints, jobs and workflows | register and deploy outside hd | [Use Scenarios](https://github.com/HerringtonDarkholme/hd-lang/blob/main/docs/use-scenarios.md) |

When you hit a limit not listed here, run the code, read the diagnostic,
and look in [explore](explore.md) for where to find the answer.
