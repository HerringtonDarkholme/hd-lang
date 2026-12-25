# Diagnostic Notes

Findings about error messages, codes, positions and fix-its, gathered while
building the Rust compiler. Owner rule: log them here; do not
change the spec or the conformance fixtures for them. The compiler does what
it does until the owner picks items from this list.

| Where | Finding | Behavior |
| --- | --- | --- |
| Native syscall cancellation (`cli.limit.time`) | Epochs interrupt Wasm instructions; reactor and network waits use the absolute wall deadline. Unix and Windows Process/filesystem pipe I/O use nonblocking polling without pending I/O or detached mutation workers. A single blocked kernel filesystem call, remote SMB pipe open, blocking output write, or entropy syscall remains an OS limitation. Windows mode changes can require extra attribute rights; refusals remain OS errors, never blocking fallbacks. | Windows source and cross-target checks do not replace native Windows execution; platform-specific pipe tests require a Windows runner |
| Darwin descriptor exhaustion (`cli.limit.time`) | When every descriptor below 1024 is occupied, safe select or low-descriptor duplication cannot detect an empty FIFO writer disconnect. Poll fallback may return the wall timeout instead of empty EOF; data remains readable. Ordinary descriptor cases use select and pass native tests. | Owner accepted documenting this rare edge; no unsafe dynamic-select wrapper |
| Duration constructors take a signed count | `Duration::milliseconds(n)` and `Duration::seconds(n)` keep their `i64` parameter, since the suffixes pass an `i64`. A negative `n` panics with `explicit-panic` in every build. Rust's constructors take unsigned counts, which the suffix signature would not match. | Panic on a negative count |
| Duration `-` always panics | `a - b` with `a` shorter than `b` panics with `explicit-panic` in every build, as Rust's `Duration` does, so a release build cannot wrap to a negative value. | Panic in every build |
| Duration text keeps a leading `+` | Duration text has no `-` sign. The optional `+` stays, as in Go, so `"+2s"` still parses. `"-5s"` and `"-0"` give `InvalidCharacter` at 0. | `+` kept, `-` an error |
| Net timeout rule keeps its old ID | `std-net.timeout.zero` says only that a zero timeout ends a wait at once. Renaming it to a zero-timeout ID touches `host/net.ts` and `hd_run_wasmtime` comments, so the name stays stale. | ID kept |
| `using!` outside a bang function (`flow.using.async.driver`) | The binding's `dispose!` is the bang call, so the error is `bang-call-outside-suspension`, on the `using!` statement, with the generic text "a bang call needs a suspending function or closure". The text does not say that the dispose is the call. | Generic message |
| `using` of an integer literal | `using n = 5` reports "usize does not implement Disposable": the literal takes its default type before the bound is checked, and the message does not name `using`. | Default-type message |
| A discarded cold cancel (`req.cancel.cold.discard`) | `job.cancel()` as a statement reports "a mut Suspend[CleanupEnd] value is discarded; handle it or write `_ := ...`". Code that meant to cancel wants `job.cancel!()`, and the text does not suggest the bang. | Generic must-use message |
| `&mut T` to `&T` inside a type (`ref.convert.weaken`) | Only an outer `&mut T`, or one in an optional, converts. Passing a `List[&mut User]` where a `List[&User]` is expected is `type-mismatch`, though a read through `&T` gives that very type. | Outer conversion only |
| `is` on `dyn Any` values that hold references (`expr.is.conversion`) | A reference converted to `dyn Any` is its `Ref` object, so `a is b` on two `dyn Any` values made from two references to one place compares the objects and is false. `ref.type.any-ref` makes a reference `AnyRef`, but no `is` rule lists references. | Emulation gap; no rule names it |
| `recursive-value-type` for a group (`data.enum.no-recursion.group`) | Structs and enums that contain one another are one error, reported at the member whose module path, then name, sorts first, so the error may sit on a later declaration than the one a reader would fix. The fix-it writes `&` only in that member. | Name order |
| Generic key solved from the provider scope (`req.with.nearest`) | `total([1, 2])` for `fn total[T](xs: List[T]) -> i32 $ Repo[T]` inside `$.with(Repo[i32]=...)` is `missing-requirement` ("this needs `$ Repo[?]`"): the call's `T` is not solved from the list literal before the row check, so the message prints an unsolved key. `total::[i32]([1, 2])` checks. Data and reference providers alike. | Unsolved key |
| `&mut` written for a binding that never changes | `t := Tally { n: 0 }` then `count(t)` with `count(c: &mut dyn Counter)` offers `&mut t`, which then reports `non-reassignable-binding` with its own fix-it, `let mut t = ...`. Two rounds of `hd check --fix`, and the first one is rejected as unsafe since it brings a new diagnostic, so `hd check --fix` applies neither. | Two-step fix |
| `use std.rt.memory.{Ptr}` then a `Ptr { address: 0 }` literal in user code (seen adding typed memory, `module.rt.ptr.decl`) | After the expected `std-only-use`, the literal also reports a cascaded `unknown-type` for `Ptr`; the second error is only a consequence of the first. | Cascaded error |
| Rust checker: a guarded arm on a tuple that lends a place (`#3384`) | `match (&t.data, node):` with an arm `(.Struct(fields, _), .Some(at)) if block => f(fields)` stops the build: "the compiler hit a bug in stage Body (TIR verifier: invariant 1 at %4: `LoanBegin` of %20, after it)". hd v0.0.14 takes it. The guard, the bound reference and the tuple are all needed. | `internal-error` |
| Rust checker: `&P` and `&mut P` for one type parameter (`types.generic.infer.join`) | `one(shared, mutable)` for `fn one[T](a: T, b: T)` is refused in either order, though the rule lets a borrowed `&mut` weaken. hd weakens it. | `type-mismatch` |
| `crates/hd_check/src/body.rs`, `ReturnStmt` | A bare `return` in a function whose result is not `void` is accepted (`flow.return.bare`). | Rust hd checks `fn f(b: bool) -> i32:` with `if b: return` and says nothing; the self-hosted checker reports `type-mismatch` at the `return`. |

## Deferred diagnostics

Checks that belong at compile time but run at run time.

| Case | Behavior | Desired diagnostic |
| --- | --- | --- |
| Nested record field in `@derive(Cli)` | Parsing returns `CliError.InvalidValue` naming the field and explaining that subcommands are an enum. | Reject the record-typed field at the derive with the same field name and guidance; an explicit flattening fact needs a separate decision. |
| Multiple command fields at one CLI level | Parsing returns `InvalidValue` naming both fields; one parser can select only one command. | Reject the two command-typed fields at the derive with both field names. |
| Repeated command fields, including wrapped lists | Parsing returns `InvalidValue` naming the field; repeated commands lack a child-argument delimiter. | Reject the repeated subcommand field at the derive, including a list inside a wrapper. |
| Non-record root passed to `env_decode[T < Deserialize]` | Reading returns `HostError.Other("env_decode needs a struct with named fields")`; the public helper needs no `Inspectable` bound. | Reject a root without named struct fields at the call, with the same guidance; retain the ordinary `Deserialize` bound. |
| Passing a started call to `all!` / `race!` (tour lesson 17) | `all!(first!(), …)` reports `expected a cold suspension, found string`, and `race!(first!(), …)` reports `expected mut Suspend[?], found string`. Both name internal concepts a newcomer hasn't met. | Say the combinator needs the call without `!` (`first()`), and offer a fix-it that drops the `!`. |
