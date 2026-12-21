# Conformance Fixtures

These fixtures turn normative specification examples into parser,
type-checker, and runtime tests. They do not define semantics independently
of the specification.

This file is the complete definition of the fixture format, and of the
command contract a conformance runner uses. An implementation needs nothing
outside `spec/` to run the suite.

## Terms

- **Fixture:** one UTF-8 `.hd` file under `spec/conformance/lang/` or
  `spec/conformance/std/`, outside the tier's `packages/` and `trees/`, the
  single primary input of one case.
- **Case:** one row of `cases.tsv`. It names a fixture, a phase, and an
  expectation.
- **CLI case:** one row of `cli-cases.tsv`. It names a directory under `cli/`
  that holds input files and an `expect.txt`. See [CLI Cases](#cli-cases).
- **Implementation under test:** a command prefix, such as `hd` or
  `scripts/hd-conformance.sh`, the repository's Rust `hd`. The runner appends an action,
  if any, options, and the fixture path. See [Command Contract](#command-contract).
- **Runner:** the tool that reads `cases.tsv`, invokes the implementation,
  and judges each case by the rules below.
- **Selection manifest:** an optional list of case paths that an
  implementation claims to support. See [Case Selection](#case-selection).

## Layout

`spec/conformance/` holds three tier folders, as the specification does:
`lang/` for the language, `std/` for the standard library and `cli/` for
the command line, beside the manifests and this README.

Inside `lang/` and `std/`, fixtures live in topic folders, as the stage
tests under `crates/` do. A folder is one topic of the specification: a
chapter, such as `lang/traits/` or `std/json/`, then a section or rule
family inside it, such as `lang/traits/bounds/`. The topic comes from what the case tests and the rule its
row cites. Accept, reject and panic cases of one topic sit
together.

A folder that grows past what a reader can scan splits by sub-topic.

The directory carries no phase or expectation. A case's phase and
expectation come from its `cases.tsv` row alone. The tier is the first
folder of a case's path.

Each of `lang/` and `std/` also holds the package sources of its own
cases: `trees/` for [package trees](#package-trees) and `packages/` for the
[multi-package environment](#package-roles).

`cli/NAME/` holds the inputs and the `expect.txt` of one CLI case. It holds no
fixture of the `cases.tsv` suite, and `cases.tsv` has no row for it.

## Formatting Fixtures

Lexical and layout fixtures test their exact source spelling, whitespace,
line endings, parentheses, and commas. Do not run `hd fmt` over this suite
with a shell loop or glob. To format the suite, use the repository batch
formatter, which keeps those inputs intact:

```sh
cargo run -j 2 -p hd_fmt --example conformance -- --write
```

Without `--write`, it checks eligible fixtures without changing them, and
`bash scripts/hd-tools.sh check-spec` runs that check, so a fixture that needs formatting fails it.
It excludes every case whose primary specification is `lang/01-*` or
`lang/02-*`, plus the paths in `format-exempt.tsv`. Add a path and reason to
that table when another chapter tests a source form that formatting erases.
Fixtures that do not parse remain unchanged. Direct `hd fmt FILE` still formats FILE;
the exemptions belong to this repository workflow, not the language or CLI.
The BOM and CRLF fixtures also use Git's `-text` attribute so checkouts keep
their bytes.

## Self-Containment and Determinism

A fixture may rely only on:

- primitive types and prelude names
  ([Modules](../lang/10-modules.md#prelude));
- the standard items its [tier](#tiers) allows, listed below;
- its own declarations;
- the environment its fixture directives name (see
  [Fixture Environments](#fixture-environments)), including the package
  sources a package role or a package tree supplies.

Every other user-defined type, trait, and function must be declared in the
fixture, including every requirement key.

The standard items split by tier. **Language-tier items** are usable by
every fixture. They are the items a numbered chapter specifies:

- the harness from `std.testing`: `it`, `assert`, `assert_equal`, and a
  literal `snapshot`, and the functions of the test registration calls
  `it_each`, `it_prop`, and `it_prop_with`;
- the lang items and traits of `std.task`, `std.convert`, `std.error`,
  `std.meta`, `std.ops`, `std.process`, `std.ops`, `std.num`,
  `std.meta`, `std.meta`, and `std.format`
  (`Display`, `Debug`, `DebugWriter`, and `debug`), and `Iterable` and
  `Iterator` from `std.iter`;
- the markers of `std.meta`, and the items of `std.remote` that
  [Remote Built-Ins](../lang/10-modules.md#remote-built-ins) and
  [Crossing Errors](../lang/10-modules.md#crossing-errors) declare;
- the intrinsics of built-in types, such as `List.push`, `string.len`,
  and `string.slice`.

**Stdlib-tier items** are usable only by a stdlib-tier fixture. They are the
items a [stdlib chapter](../std/README.md#chapters) specifies, and
[`stdlib-items.tsv`](stdlib-items.tsv) lists the import path of each.
A std method, such as `string.trim` or `Iterator.filter`, has no import
path, so the list cannot name it; a language-tier fixture still does not
call one.

A numbered chapter still specifies an item until a migration task moves it
into `spec/std/`, and until then any fixture may use it. Every planned
move is done.

A fixture must not depend on:

- its file name, its directory, the working directory, or other files,
  except the package sources its package role or package tree supplies;
- the clock, randomness, or timing;
- diagnostic message text;
- map or set iteration order, beyond its being the same in every run;
- any value rendering the specification does not define.

Runtime results are observed with `assert` and `assert_equal` from
`std.testing`, inside test cases (`it("name"):` calls in the fixture's
`tests:` block), and console output is observed with `# expect-stdout:` (see
[Standard Output](#standard-output)).

A fixture is a single ordinary module, never a
[test module](../lang/10-modules.md#test-modules) or an integration test module,
whatever its file name, unless a `# fixture-test-layout:` header places it
as one (see [Test Layouts](#test-layouts)).

A fixture with no package role, test layout, or package tree header is a
[single-file program](../lang/10-modules.md#single-file-programs): it is in no
package, whatever directory holds the suite.

## Comment Directives

A directive is a line comment that the runner reads. It has no meaning to the
language. There are two forms:

- **Header directives** occupy a whole line: `# `, the directive name, `: `,
  and a value. They may appear on any line; by convention they come first.
  Each appears at most once per fixture, except `# expect-stdout:`, which
  may repeat.
- **Line markers** end a source line, in the form `# KIND: CODE`. `KIND` is
  `diagnostic` or `panic`, and `CODE` matches `[a-z0-9-]+`,
  followed by optional trailing whitespace and the line end. The marker names
  the source line it ends.

A reject or panic fixture has exactly one line marker. An accept
fixture has none. `bash scripts/hd-tools.sh check-spec` enforces both rules, and rejects any header
directive not listed below. A warning is no case's expectation: a lint
finding is tested by the `cli/lint-*` case of its lint, so `bash scripts/hd-tools.sh check-spec`
rejects a `# warning:` marker and a `warn:` expectation.

For a multi-line call, its frame names the line that closes the argument
list. If the panic-marker rules below put a marker on that call, put it
on that line. A panic in an argument names that argument's expression instead.

A panic marker sits on the line that raises the panic, inside the function
that raises it, not on the call that reaches that function. `bash scripts/hd-tools.sh check-spec`
rejects a panic marker on a statement that is one call of a function the
fixture declares, when its receiver and arguments are only literals and
names. Such a call evaluates nothing that can panic before its callee's body
runs. Three kinds of panic come from the call itself, so the check skips
them: `borrow-conflict`, from lending a pointer argument; `stack-exhausted`,
from the call's frame; and the `suspension-*` categories, from polling a bang
call. It skips a call of a `@track_caller` function too, whose panic report
names the call site ([`fn.caller.frames`](../lang/07-functions.md#r-fn.caller.frames)).

| Directive                                   | Form        | Meaning |
| ------------------------------------------- | ----------- | ------- |
| `# diagnostic: CODE`                        | line marker | The case's error category, reported on this line. `CODE` is in an Error row of [the diagnostic table](../README.md#diagnostics). |
| `# panic: CODE`                             | line marker | The case's panic category, raised by this line. `CODE` is a stable category from [Runtime Panics](../lang/06-control-flow.md#runtime-panics). |
| `# test: NAME`                              | header      | Optional human-readable name. Cases are identified by path, never by name. |
| `# expect: parse`, `accept`, or `test`      | header      | Optional restatement of a `parse`, `type`, or `runtime` accept case. If present, it must agree with `cases.tsv`. |
| `# fixture-runtime-profile: NAME`           | header      | Selects a named host profile. See [Runtime Profiles](#runtime-profiles). |
| `# fixture-runtime-scenario: NAME`          | header      | Replaces ordinary execution with a named driving procedure. See [Runtime Scenarios](#runtime-scenarios). |
| `# fixture-runtime-pending-function: NAME`  | header      | Holds the named suspending function pending. Valid only with the `cancellation-cleanup` scenario. |
| `# fixture-package-role: ROLE`              | header      | Selects the synthetic multi-package environment. See [Package Roles](#package-roles). |
| `# fixture-test-layout: LAYOUT`             | header      | Places the fixture as a test module or an integration test module. See [Test Layouts](#test-layouts). |
| `# fixture-package-tree: TREE/PATH`         | header      | Places the fixture in a package of several files. See [Package Trees](#package-trees). |
| `# fixture-target: TARGET`                  | header      | Runs the case only on target `TARGET`, which is `wasm32`. See [Fixture Targets](#fixture-targets). |
| `# expect-stdout: TEXT`                     | header      | One line of the entry point's exact standard output, in order. Valid only in a `runtime` `accept` case. See [Standard Output](#standard-output). |
| `# expect-empty-stdout: true`               | header      | Running the fixture as a single file exits 0 and writes nothing to standard output. Valid only in a `runtime` `accept` case. See [Standard Output](#standard-output). |

## Case Index

`cases.tsv` is the authoritative fixture index. Its header is
`path	phase	expectation	specification`, and each row has four non-empty
tab-separated fields:

- `path`: the fixture path relative to this directory;
- `phase`: `parse`, `type`, or `runtime`;
- `expectation` records `accept`, `reject`, or `panic`. For `reject`, read
  `CODE` from the fixture's single `# diagnostic: CODE` marker. For
  `panic`, read it from the single `# panic: CODE` marker.
- `specification`: the one primary section, as `lang/NN-chapter.md#anchor`, or
  as `std/MODULE.md#anchor` for a stdlib chapter. The anchor may instead
  name one rule, as `r-` followed by its [rule ID](../STYLE.md#rule-ids).
  This column sets the case's [tier](#tiers).

Every fixture has exactly one row.

A reject or panic case that cites a heading rather than a rule cites one
whose section names its code. `bash scripts/hd-tools.sh check-spec` enforces
this, with no exceptions.

`examples.tsv` inventories every `hd` and `text` code fence in the
numbered, stdlib, and CLI chapters, with the classifications that
[Examples](../STYLE.md#examples) defines. `bash scripts/hd-tools.sh check-spec` verifies that
every named fixture is indexed. The repository's conformance harness
verifies that every fence has exactly one inventory entry, and that every
example is checked as its classification says.

## Tiers

The suite covers both tiers of the specification
([spec/std](../std/README.md#tiers)).

1. A case's tier is the tier of its `specification` column. A value that
   starts with `std/` makes the case stdlib tier. Every other case is
   language tier. A [CLI case](#cli-cases) is CLI tier.
2. There is no tier column, directive, or directory. The fixture's
   directory stays informative.
3. A language-tier fixture uses only language-tier standard items (see
   [Self-Containment and Determinism](#self-containment-and-determinism)).
   A stdlib-tier fixture may use items of both tiers.
4. [`stdlib-items.tsv`](stdlib-items.tsv) lists the stdlib-tier items by
   import path. Its header is `item	specification`. `item` is a module
   path, such as `std.time`, or an item path, such as `std.time.s`.
   `specification` is the `std/` section that specifies the item. Each
   migration task that moves a section adds its items.
5. `bash scripts/hd-tools.sh check-spec` rejects a language-tier fixture whose `use` line imports
   a listed item, or a member of a listed module.
6. [`tier-crossings.tsv`](tier-crossings.tsv) lists the language-tier
   fixtures that still use a stdlib-tier item, until a migration task fixes
   each one. Its header is `path	items	reason`. `items` is a
   comma-separated list of import paths, such as `std.time.s`, and method
   calls, such as `string.trim`. The check allows a listed import.
7. `bash scripts/hd-tools.sh check-spec` rejects a crossing row whose case is stdlib tier,
   whose fixture no longer imports or calls one of its items, or that
   lists a `std.` item `stdlib-items.tsv` does not: a language-tier item
   is no crossing.
8. A `parse`-phase fixture resolves no names, so a name it uses selects no
   item of either tier. Such a fixture may call a method or apply a prefix,
   such as `r"..."`, that is stdlib tier elsewhere. It needs no crossing
   row, and it runs in `--tier language` unchanged.

An implementation with a different standard library runs the stdlib-tier
cases alone with `--tier std`. A new compiler whose standard library has
only the language tier runs `--tier language`, which needs no stdlib-tier
item once `tier-crossings.tsv` is empty.

## Case Selection

An implementation that supports only part of the language may give the
runner a selection manifest: a text file listing one case path per line.
The runner then runs only the listed cases, and reports pass and fail counts
for them. Unlisted cases are not run and are not reported as passing. Without
a manifest, the runner runs every case.

A selection manifest names a [CLI case](#cli-cases) by its directory,
`cli/NAME`, in the same list as the fixtures.

A runner may also select cases by [tier](#tiers) with `--tier language`,
`--tier std`, or `--tier cli`, and by phase with `--phase parse`, `type`, or
`runtime`. A CLI case has no phase, so `--phase` leaves it out. Each
option narrows a manifest's selection further. Without them, the runner
runs cases of every tier and phase. Its summary line reports passes per
tier, as `language: X of Y; stdlib: X of Y; cli: X of Y`.

There is no "unsupported" result. A case that an implementation runs is
judged only by the rules below.

## Judging a Case

`check` and `test` receive the [runner options](#runner-options) the
fixture's directives select, and `check` always receives `--tests` (see
[Command Contract](#command-contract)).

| Phase     | Expectation   | Steps                          | Passes when |
| --------- | ------------- | ------------------------------ | ----------- |
| `parse`   | `accept`      | `parse FILE`                   | exit 0 |
| `parse`   | `reject`      | `parse FILE`                   | exit 101, a located `CODE` on the marker line, and no other located error |
| `type`    | `accept`      | `check FILE`                   | exit 0 (warnings allowed) |
| `type`    | `reject`      | `check FILE`                   | exit 101, a located error `CODE` on the marker line, and no other located error |
| `runtime` | `accept`      | `check FILE`, then `test FILE` or the entry run | both exit 0 |
| `runtime` | `accept` with `# expect-stdout:` | `check FILE`, `test FILE`, then `FILE` | all exit 0, and the stdout of the last equals the expected text |
| `runtime` | `accept` with `# expect-empty-stdout:` | `check FILE`, `test FILE`, then `FILE` | all exit 0, and the last writes no standard output |
| `runtime` | `accept` with the `pending-first-poll` scenario | `check FILE`, `test FILE`, then `test FILE` with the `pending-first-poll` scenario | all exit 0 |
| `runtime` | `panic`       | `check FILE`, then `test FILE` or the entry run | `check` exits 0; `test` exits 1, or the entry run exits nonzero but not 101, and it reports panic category `CODE` |

Rules that apply to every case:

- **Codes and lines, not wording.** The runner judges only codes, lines, and
  exit statuses. Diagnostic wording is not normative.
- **Marker line.** A located diagnostic counts for the marker when its
  `LINE` equals the marker's line number. Its column is not judged. The line
  is the one given by the location rule in
  [Diagnostics](../README.md#diagnostics). A [package tree](#package-trees) case
  judges the code and not the line.
- **No other errors.** A reject case fails if any error other than its
  marked one is reported. Warnings never fail a case.
- **Phase is the latest point.** The phase names the latest command at which
  a rejection must appear. A `type`-phase rejection may also be reported by
  `parse`. A `parse`-phase rejection must be reported by `parse`.
- **Runtime cases type-check first.** A runtime case whose `check` fails,
  fails.
- **Panics are judged by category.** The reported category must equal
  `CODE` exactly. The panic marker documents the intended line, but the line
  is not judged, because [Runtime Panics](../lang/06-control-flow.md#runtime-panics)
  requires a location only when one is available. There is no wildcard
  category.

## Writing a Case

The runner judges codes, lines and exit statuses. These rules keep that
judgment tied to the rule a case cites:

1. **One rule per case.** A case tests the one rule its `specification`
   column cites. A second rule, or a second form of the same rule, gets its
   own case.
2. **A reject case breaks only its rule.** The marked line is the only
   violation in the fixture. With that violation removed, the fixture is
   accepted, or reports a different code. A case whose code a second,
   unmarked violation also produces passes for the wrong reason.
3. **Titles name the case.** A `# test:` title says what the case tests. An
   accept twin of a reject case, such as `NAME-legal.hd` beside `NAME.hd`,
   says what is accepted; it never keeps the reject case's title.
4. **Expected values are fixed by the specification.** A check does not
   depend on map or set iteration order: sort the keys, or compare as sets.
   It does not depend on the target's width, except in a case with a
   [`# fixture-target:`](#fixture-targets) header. It does not compare a
   float the specification leaves inexact for equality; it uses inputs whose
   results are exact.
5. **A runtime case runs something.** It declares a public entry point,
   registers a test case, or names a runtime scenario (see
   [Runtime Execution](#runtime-execution)). Its checks can fail: a wrong
   implementation of the rule under test changes a checked value or the
   output. Expected output goes in `# expect-stdout:`, never in a plain
   comment.

## Runtime Execution

`test FILE` runs steps 2 and 3, the fixture's test cases, and never step 1.
Step 1 is `IMPL FILE`:

1. If the module declares an entry point `main` or `main!`
   ([Entry Point](../lang/10-modules.md#entry-point)),
   `IMPL FILE` runs it in a fresh program instance, after module
   initialization, with its requirement row supplied by the selected runtime
   profile. Its return value is not judged.
2. Each test case of its `tests:` block runs in its own fresh program
   instance, after module initialization, as
   [Test Outcomes](../lang/10-modules.md#test-outcomes) describes. `main` does not
   run in that instance. A test case with the `ignore` option does not run.
3. The command succeeds when every test case that ran passed: nothing
   panicked except as a case's `expect_panic` option expects, and every
   result reported `ExitCode(0)`. A failed `std.testing` assertion is a
   panic.

`test FILE` is an error when FILE registers no test case
([`cli.test.file-empty`](../cli/command-line.md#r-cli.test.file-empty)), so the
runner runs `test FILE` only when the fixture registers one. A fixture
registers a test case when its source has a line that starts with `tests:`
or with `## ` and a fenced `hd` block (a [doc test](../lang/10-modules.md#doc-tests)),
or when a [test layout](#test-layouts) or a [package tree](#package-trees)
whose package path starts with `tests/` or ends in `_test.hd` places it as a
test module. Otherwise the runner runs only the entry, as `IMPL FILE` with the
fixture's [runner options](#runner-options): step 1 above, with no step 2. The
case passes when that run exits 0. For `panic`, the entry run must exit
nonzero but not 101, because [`module.entry.panic`](../lang/10-modules.md#r-module.entry.panic)
leaves the status to the runtime profile, and it must report panic category
`CODE`.

Only entry points and test cases execute. A fixture that needs to observe a
function's result calls it from a test case and checks the result with
`assert_equal`.

A fixture with a `# fixture-runtime-scenario:` directive other than
`pending-first-poll` replaces steps 1 and 2 with that scenario's procedure,
and the runner runs it as `test` whether or not the fixture registers a test
case. The `pending-first-poll` scenario runs steps 1 and 2 with its hook, so it
follows the rule above.

## Fixture Environments

### Runtime Profiles

A runtime profile is a named set of host capability traits and the providers
that implement them ([Wasm Boundary](../lang/10-modules.md#wasm-boundary)). With
`# fixture-runtime-profile: NAME`, the runner passes the profile to both
`check` and `test`. The profile's traits become host capabilities that may
appear in entry-point rows. A fixture declares every trait a profile
implements, with the exact method signatures below, and the profile supplies
one provider value per trait. Each provider has the access its trait gives
([Mutable Providers](../lang/11-requirements-and-suspension.md#mutable-providers)):
mutable when the trait has a `mut self` or `&mut self` method, readonly
otherwise. A trait with a `&self` or `&mut self` method gets its provider
behind a trait value reference
([`req.ref.host.reference-values`](../lang/11-requirements-and-suspension.md#r-req.ref.host.reference-values)).

- `console` is the profile a fixture gets when it names no profile. The
  runner selects no runtime profile for it. It implements the prelude
  `Console` ([Prelude](../lang/10-modules.md#prelude)): each
  `write_sync(text)` writes the UTF-8 encoding of `text` unchanged to
  standard output and returns `.Ok(())`.
- `serde-vault` implements the fixture's
  `trait Vault: fn keep(self, token: Token) -> Token`, where `Token` is the
  fixture's own data type. `keep` returns its argument's boundary value
  unchanged, so a `Token` crosses out of hd and back in
  ([Private Fields At A Boundary](../lang/10-modules.md#private-fields-at-a-boundary)).
- `disposed-file` implements the fixture's `Files` and `FileHandle` traits.
  The fixture declares exactly these three methods, where `E` is the
  fixture's own error enum, whose second variant is the payload-free
  `Closed`:

  ```text
  trait Files:
      fn open!(&self) -> *mut dyn FileHandle

  trait FileHandle:
      fn read!(&mut self) -> Result[string, E]
      fn close(&mut self) -> Result[void, E]
  ```

  - `open!` completes on its first poll with a fresh open handle.
  - Before the handle is closed, `read!` completes on its first poll with
    `.Ok("")`.
  - The first `close` returns `.Ok(())`.
  - After a successful close, every operation on that handle, including a
    second `close`, returns `.Err(E.Closed)` and must not trap.
- `pending-gate` implements the fixture's
  `trait Gate: fn wait!(&self) -> void`. Every poll of `wait!` stays pending.
- `tick` implements the prelude `Console`, as `console` does, and the
  fixture's `pub trait Tick: fn tick!(&mut self, note: string) -> void`.
  Each `tick!` call completes on its first poll and ignores `note`.
- `pending-tick` implements the same `Tick` as `tick` does, except that
  each `tick!` call is pending on its first poll and completes on its
  second.
- `raw-character-host` implements the fixture's
  `trait CharSource: fn character(self, bits: u64) -> char`. It returns the
  argument's raw unsigned encoding as its result, so the guest adapter
  checks whether those bits name a Unicode scalar value
  ([Host Results](../lang/10-modules.md#host-results)).
- `misbehaving-host` implements the fixture's
  `trait Gauge: fn level(self) -> u8` with a host that breaks its contract.
  Every call of `level` returns the integer 300, which no `u8` holds, so
  the boundary check of [Host Results](../lang/10-modules.md#host-results)
  fails.
- `special-float-host` implements the fixture's
  `trait Sensor: fn reading(mut self) -> f64`. Its first call of `reading`
  returns a NaN, its second positive infinity, and its third and every
  later call `-0.0`, each as a raw IEEE 754 value, so the
  [float row](../lang/10-modules.md#r-module.profile.host-result.float)
  of the boundary check accepts them.

Implementations may define more profiles for their own tests. A conformance
fixture may name only the profiles listed here.

### Runtime Scenarios

A scenario is a fixed host procedure for protocol states that
single-threaded source cannot create by itself. Each scenario but
`pending-first-poll` starts from a fresh instance, with the entry `main!` and
its row supplied by the selected profile. Its steps use only host operations on the `main!` suspension: poll
it with a `PollContext`, cancel it, and abandon it
([`Suspend[T]` Protocol](../lang/11-requirements-and-suspension.md#suspendt-protocol)).
It also uses two actions of the deterministic fixture runtime:

- **Hold** a suspending call: answer every poll of that call's suspension
  with pending, without evaluating its body and without a host call.
- **Intercept** a suspension point: when the body of the `main!` suspension
  first reaches a bang call, give control to the scenario before the callee's
  suspension is polled. The scenario's next step runs there, inside the poll
  that reached the bang call.

A **driver** is one host drive loop that owns a suspension from its first
poll until the suspension completes or is cancelled. Each driver polls with
its own `PollContext`.

- `cancellation-cleanup`:
  1. Construct the `main!` suspension.
  2. Poll it once. The poll must return pending: it stays pending at the
     first `pending-gate` `wait!`, or at the function named by
     `# fixture-runtime-pending-function:`.
  3. Cancel the suspension as the host cancels the entry, by
     [`req.entry.cancel`](../lang/11-requirements-and-suspension.md#r-req.entry.cancel),
     and drive it on until its cleanup has ended, under a
     [cleanup bound](../lang/11-requirements-and-suspension.md#r-req.entry.cancel.bound)
     of 500 ms. The run must end cancelled, by
     [`req.entry.cancelled`](../lang/11-requirements-and-suspension.md#r-req.entry.cancelled).
  4. Call the fixture's top-level `cleanup_ran() -> bool` in the same
     instance. The case passes when it returns `true`.
- `competing-drivers`:
  1. Construct the `main!` suspension `S`.
  2. Driver A polls `S` once, holding the first suspending call that `S`'s
     body reaches. The poll returns pending. A still owns `S`, which is
     unfinished but not active.
  3. A second driver B, which has never polled `S`, polls `S` with its own
     `PollContext`.
  4. The case passes when the poll in step 3 raises
     `suspension-competing-driver`.
- `reentrant-poll`:
  1. Construct the `main!` suspension `S`.
  2. Driver A polls `S` once, intercepting the first suspension point that
     `S`'s body reaches.
  3. At that interception, while A's poll of `S` is still active, A polls `S`
     again with the same `PollContext`.
  4. The case passes when the poll in step 3 raises
     `suspension-reentrant-poll`.

- `pending-first-poll`:
  1. Run steps 1 and 2 of [Runtime Execution](#runtime-execution), the entry
     and then the test cases, in one run under the `pending-tick` profile.
     The fixture names the `tick` profile, so the ordinary run's `tick!`
     calls complete at once, and this run's are pending on their first
     poll.
  2. The case passes when that run exits 0, as the ordinary `test FILE` run
     of the same fixture does. The runner runs the ordinary `test FILE`
     first, so the case passes only when both runs succeed.

`pending-first-poll` is a fixture format, not a language rule: it shows that
a program's observable result does not depend on whether a host call
completes at once or after one pending poll. The fixture is a `runtime`
`accept` case, names the `tick` profile, and reaches every suspension point
through a `tick!` call, because only host calls become pending.

`# fixture-runtime-pending-function: NAME` makes the deterministic runtime
hold every call of the named suspending function. The directive is valid only
with `cancellation-cleanup`.

### Package Roles

`# fixture-package-role: standard-library` compiles the primary file as a
fresh module `std.conformance.NAME`, where `NAME` is the file's stem.
The module belongs to the implementation's standard library and can use
its declarations; it does not replace any existing standard-library module.
This role tests restrictions on declarations inside the standard library.


`# fixture-package-role: library` and
`# fixture-package-role: root-application` select the synthetic
multi-package environment. The primary file is compiled as the root module
of a package in the named role. That package depends on every package under
its tier's `packages/` ([`lang/packages/`](lang/packages); the std tier has
none since the server SDK moved to its own repository), each in the library role:

- Each directory `TIER/packages/NAME/` is the source root of one package, used as
  `dep.NAME` ([Use Roots](../lang/10-modules.md#use-roots)). Its `lib.hd` is the
  package's root module.
- A directory containing `package-root.txt` instead names a packaged library
  by the file's relative path, resolved from that directory. The package's
  `hd.toml` and `src/` supply its declarations and library sources; its own
  tests, tasks and JavaScript providers are not fixture inputs. The adapter
  receives that package directory, including its manifest. This form lets an
  SDK fixture import the shipped library rather than a copy.
- [`dep.models`](lang/packages/models/lib.hd) declares `data User` with one
  public `name: string` field.
- [`dep.members`](lang/packages/members/lib.hd) declares the public traits
  `Tagged` (method `tag`) and `Stamped` (method `mark`), the public data
  types `Inner` and `Outer`, and the public function `make_outer`. `Outer`
  embeds `Inner` (embedded fields are always public), has private fields
  `code` and `revision` and a private inherent method `stamp`, and
  implements `Tagged` and `Stamped`. `Inner` has a public field `note`, a
  private field `serial`, public inherent methods `tag` and `code`, and a
  private inherent method `audit`. It also declares the public data types
  `CreatedBySystem`, with a public field `id` and a public inherent method
  `label`, and `ReviewDraft`, which embeds `CreatedBySystem` and hides both
  members with a public field `id` and a public inherent method `label`,
  and the public function `make_draft`.

- [`dep.markers`](lang/packages/markers/lib.hd) has an empty root module; its
  [`marks`](lang/packages/markers/marks.hd) module publicly re-exports
  `std.ops.num_suffix` and `std.ops.str_prefix`, so marker identity can be
  checked through a qualified dependency name.

Package files are not cases. They have no row in `cases.tsv`, carry no
directives, and are never judged on their own.

The runner gives `check` and `test` the package role as a
[runner option](#runner-options). It also gives one dependency for each
package directory, in ascending order of `NAME`, where `DIR` is the absolute
path of `TIER/packages/NAME`.

### Test Layouts

`# fixture-test-layout: LAYOUT` places the primary file in a synthetic
package, as Package Roles does for the multi-package environment
(Testing T53). `LAYOUT` is one of:

| Layout | The file is compiled as | Its module |
| --- | --- | --- |
| `test-module` | `src/NAME_test.hd`, a [test module](../lang/10-modules.md#test-modules) | `NAME_test` |
| `integration` | `tests/NAME.hd`, an integration test module | `tests.NAME` |

- `NAME` is the fixture's file name without `.hd`. The package holds no
  other source file.
- The runner gives `check` and `test` the layout as a
  [runner option](#runner-options).
- A fixture with this header names no package role.

### Package Trees

`# fixture-package-tree: TREE/PATH` places the primary file in a package
of several files (Dependency Cycles DC11), as Package Roles does for the
multi-package environment:

- `TREE` names a directory `TIER/trees/TREE/` of the fixture's own tier
  ([`lang/trees/`](lang/trees) or [`std/trees/`](std/trees)), which is the root of one
  package: its files are `src/...` and `tests/...` paths, as
  [Path-Inferred Modules](../lang/10-modules.md#path-inferred-modules) and
  [Test Modules](../lang/10-modules.md#test-modules) place them.
- `PATH` is the package path the primary file takes, such as
  `src/shop/mod.hd`. The tree holds no file at that path.
- The package has the tree's files and the primary file, and no
  dependencies. Its module under test is the primary file's module.
- Tree files are not cases. They have no row in `cases.tsv`, carry no
  directives, and are never judged on their own.
- A fixture with this header names no package role and no test layout.

The runner gives `check` and `test` the package tree as a
[runner option](#runner-options): `DIR`, the absolute path of `TIER/trees/TREE`,
and `PATH`.

A tree case differs from the Judging a Case table in two points:

- **Codes, not lines.** A located error in any file of the tree
  counts for the marker, whatever its line, as a panic's line is not judged.
  A rule about several files, such as a loop of folders, does not say which
  file reports it. The marker documents one intended line.
- **Paths.** A located diagnostic's `PATH` names the primary file, as
  `FILE` or another path to it, or a file under `DIR`.

`test FILE` runs the primary module's entry point and test cases, after
initializing that module and the modules it uses, as
[Runtime Execution](#runtime-execution) describes. Its test cases include
the [doc tests](../lang/10-modules.md#doc-tests) of the primary file, and
`check FILE` covers them as `hd check --tests` does.

### Fixture Targets

A case whose result depends on the target names the one target it holds
on with `# fixture-target: TARGET`. Such a case tests the width of `usize`
([`types.usize.width`](../lang/04-type-system.md#r-types.usize.width)), a
value that fits one width only, or how much memory a program can take. The
only `TARGET` is `wasm32`, the target the specification defines.

The runner knows the target of the implementation under test. It runs a
case with this header when that target is `TARGET`. On any other target it
skips the case, as it skips a case a selection manifest leaves out: the
case is not run and not reported. Any other `TARGET` is an error of the
fixture. `bash scripts/hd-tools.sh check-spec` rejects it, and the runner stops with an error
instead of running or skipping the case.

### Standard Output

A `runtime` `accept` case may state the exact standard output of its entry
point with one or more `# expect-stdout: TEXT` lines. Such a fixture names no
runtime profile and no scenario, so it runs under the `console` profile, and
it declares an entry point.

- Each directive is one output line. The directives are read in source
  order.
- `TEXT` is the rest of the line after `# expect-stdout: `. It is taken
  literally, except for three escapes: `\\` is one backslash, `\t` is
  U+0009, and `\u{H}` is the scalar value with 1 to 6 hexadecimal digits
  `H`. Any other backslash sequence makes the fixture invalid.
- `TEXT` may not end in whitespace; write a trailing space as `\u{20}`. The
  line `# expect-stdout:` with nothing after the colon is an empty line.
- The expected output is each decoded `TEXT` followed by one U+000A,
  concatenated in order. Output that does not end in U+000A cannot be
  expected.

A `runtime` `accept` case may instead state that running it writes no
standard output, with the one header `# expect-empty-stdout: true`. The
value is always `true`. Such a fixture names no runtime profile, no
scenario, and no `# expect-stdout:` line, and it need not declare an
entry point, so a script with no entry behavior can be run.

After `check` and `test` pass, the runner invokes `FILE` with no action,
as `hd FILE` runs a single file ([Single Files](../cli/command-line.md#single-files)).
The case passes when that run exits 0 and its standard output, decoded as UTF-8, equals
the expected output exactly, or is empty for `# expect-empty-stdout:`. No
carriage return, trailing newline, or whitespace is normalized. Standard
error is not judged.

## Command Contract

The runner invokes the implementation as:

```text
IMPL ACTION [OPTION]... FILE
IMPL FILE
```

- `FILE` is the path to the fixture, and is always the last argument.
- The second form, with no action, runs the fixture as a single file.
- `parse` also covers the fixture's `tests:` block.
- The runner always passes `check` the `--tests` option, so `check` also
  covers the fixture's test code, as a test build does. Without `--tests`,
  `hd check` does not check test code, while `hd test` always compiles it.
- The working directory is not part of the contract. A [CLI case](#cli-cases)
  is the exception: it runs each command in the case's own directory.
- stdin is closed. stdout and stderr are both read.

| Action  | Command-line options | Used for |
| ------- | -------------------- | -------- |
| `parse` | none                 | `parse` phase |
| `check` | `--tests` (always)   | `type` phase, and the first step of `runtime` |
| `test`  | none                 | `runtime` phase |
| none    | none                 | `runtime` cases with `# expect-stdout:` or `# expect-empty-stdout:` |

`IMPL FILE` executes only the entry point, in a fresh program instance under
the `console` profile, as in step 1 of
[Runtime Execution](#runtime-execution). Its standard output is exactly the
program's console output.

### Runner Options

A fixture's directives select options for `check` and `test` that no `hd`
command line has: the runtime profile, the runtime scenario, the pending
function, the package role with its dependencies, the test layout, and the
package tree. The runner passes them to the implementation together with
the command line, and never as command-line options. An implementation
takes them as it chooses, and its `hd` command does not accept or mention
them.

| Option | Given to | From |
| ------ | -------- | ---- |
| profile `NAME` | `check`, `test` | `# fixture-runtime-profile:` |
| scenario `NAME` | `test` | `# fixture-runtime-scenario:` |
| pending function `NAME` | `test` | `# fixture-runtime-pending-function:` |
| package role `ROLE`, and dependencies `NAME` with `DIR` | `check`, `test` | `# fixture-package-role:`, and the directories of the tier's `packages/` |
| test layout `LAYOUT` | `check`, `test` | `# fixture-test-layout:` |
| package tree `DIR` with package path `PATH` | `check`, `test` | `# fixture-package-tree:` |

Exit statuses and limits:

- Exit status 0 means success.
- Exit status 101 means rejection: `hd` reports an error
  ([`cli.exit.hd-failure`](../cli/command-line.md#r-cli.exit.hd-failure)). It
  always comes with at least one located diagnostic.
- Exit status 1 means that `test` ran and a test case failed
  ([`cli.exit.test-failure`](../cli/command-line.md#r-cli.exit.test-failure)).
  It always comes with at least one panic report.
- Any other status, a signal, or running longer than 60 seconds fails the
  case. The limit only catches a command that hangs; it is not a speed
  check.

Output lines the runner reads:

- **Located diagnostic:** `PATH:LINE:COL: CODE: message`. `PATH` names the
  same file as `FILE`, either as given or as any other path to that file,
  or, in a [package tree](#package-trees) case, a file under the tree.
  `LINE` and `COL` are 1-based. The message is free text.
- **Located warning:** `PATH:LINE:COL: warning: CODE: message`.
- **Panic report:** `CODE: message`, optionally prefixed by
  `PATH:LINE:COL: `.

The runner ignores all other output.

## CLI Cases

A CLI case judges the `hd` command line itself: exit statuses, the files a
command writes, and the machine output of `--format json`. It covers the
`cli.*` rules of [Command Line](../cli/command-line.md) that have such an
observable contract. A REPL session is a CLI case too, in the form of
[Session Cases](#session-cases). The wording of messages and agent tooling
are not CLI cases.

The CLI tier is separate from the `cases.tsv` suite. A CLI case needs a
runner that starts the implementation in a directory, so an implementation
may run the language and stdlib tiers without it.

### Layout and Index

- `cli/NAME/` holds the input files of one case, such as an `hd.toml` and
  a source tree, and one `expect.txt`. `NAME` matches
  `[a-z0-9][a-z0-9-]*`. The case's path is `cli/NAME`.
- `cli-cases.tsv` is the index. Its header is `case	rules`, and each row
  has two non-empty tab-separated fields:
  - `case`: the directory name `NAME`;
  - `rules`: the comma-separated IDs of the `cli.*` rules the case checks,
    such as `cli.new.app,cli.new.test-name`. Each ID is defined in
    [`command-line.md`](../cli/command-line.md).
- Every directory under `cli/` has exactly one row, and every row has a
  directory with an `expect.txt`. `bash scripts/hd-tools.sh check-spec` enforces both.
- The `.hd` files of a case are inputs. They carry no fixture directives and
  have no row in `cases.tsv`.
- A case may hold a `remotes/` directory of [local remotes](#local-remotes).
  It is no input of the case.
- A case's tier is CLI. A [selection manifest](#case-selection) lists it
  as `cli/NAME`.

### Running a Case

The runner:

1. copies the case directory, without `expect.txt` and `remotes/`, to a
   fresh directory named `NAME`, so a package that a command creates there
   takes the name `NAME`;
2. makes the case's [local remotes](#local-remotes), outside that
   directory;
3. runs each `run:` line of `expect.txt` in order, in that directory, with
   standard input closed. The first word, `hd`, stands for the
   implementation under test; the runner passes the other words as
   arguments, split at spaces, with no quoting;
4. after each command, judges the lines that follow its `run:` line, and
   stops the case at the first failure;
5. removes the directory and the local remotes.

A command that runs longer than 60 seconds, or ends with a signal, fails the
case. An implementation command that names a file by a relative path must
work from any directory, so the runner makes such a path absolute. A case
that expects a `.git` entry, or has local remotes, needs `git` on the
`PATH`.

### Local Remotes

A case that fetches a dependency serves its repositories from files, so
it needs no network:

```text
cli/dep-add-latest/
  expect.txt
  hd.toml
  src/main.hd
  remotes/github.com/acme/json.fi    # serves https://github.com/acme/json
```

- `remotes/REPOSITORY.fi` holds one repository. `REPOSITORY` is the
  [repository part](../lang/10-modules.md#host-paths) of a host path, such
  as `github.com/acme/json` or `git.example.com/shop/billing.git`.
- The file is a [`git fast-import`](https://git-scm.com/docs/git-fast-import)
  stream. The runner makes a new bare repository with the SHA-1 object
  format, whose `HEAD` names `refs/heads/main`, and imports the stream into
  it as it is.
- The stream fixes every identity and date, so each commit hash, and each
  pseudo-version made from it, is the same on every run. It writes a file's
  data in the delimited form `data <<END`, and it may start with `#`
  comment lines.
- A lightweight tag is `reset refs/tags/TAG` and `from :MARK`. An
  annotated tag is a `tag` command with a fixed `tagger` line.
- The implementation runs with no global or system git configuration. Every
  URL it fetches by the HTTPS or SSH form of
  [`cli.dep.repo-url`](../cli/command-line.md#r-cli.dep.repo-url) reaches
  the local repository of the same `REPOSITORY`, by git's
  `url.<base>.insteadOf`. A repository that the case holds no stream for
  cannot be fetched, so naming one is the error `fetch-failed`.

```text
# A file of remotes/github.com/acme/json.fi: one commit, tagged v2.3.0.
commit refs/heads/main
mark :1
author Fixture <fixture@example.com> 1790000000 +0000
committer Fixture <fixture@example.com> 1790000000 +0000
data <<END
json 2.3.0
END
M 644 inline hd.toml
data <<END
[package]
name = "json"
END

reset refs/tags/v2.3.0
from :1
```

### expect.txt

Blank lines and lines that start with `#` are ignored. Every other line is
`KIND: VALUE`. A `run:` line starts a step, and the lines after it, up to
the next `run:`, are that step's assertions. A line before the first
`run:` is invalid.

| Line | Meaning |
| --- | --- |
| `run: hd WORDS` | Starts a step. `WORDS` uses POSIX shell word splitting (single/double quotes and backslash escapes), and may be empty. |
| `exit: CODE` | The step's exit status, from 0 to 255. A step with no `exit:` line must exit 0. At most one per step. |
| `stdout: TEXT` | One line of the step's exact standard output. `TEXT` follows the escapes of [Standard Output](#standard-output). The expected output is each `TEXT` followed by U+000A, in order. May repeat. Excludes `stdout-json:`. |
| `stdout-json: JSON` | The step's standard output is JSON lines that match `JSON`, as below. At most one. Excludes `stdout:`. |
| `stderr: TEXT` | One line of the step's exact standard error, as `stdout:` states for standard output. May repeat. Excludes `stderr-json:`. |
| `stderr-json: JSON` | The same, for standard error. At most one. Excludes `stderr:`. |
| `transcript: PATH` | The step's standard output is exactly the text of the file `PATH`, as [Session Cases](#session-cases) state. `PATH` is relative to the case directory and has no `..`. At most one. Excludes `stdout:` and `stdout-json:`. |
| `lsp-session: PATH` | The step's standard input is the messages of the file `PATH`, framed, as [LSP Session Cases](#lsp-session-cases) state, and its standard output is judged unframed. `PATH` is relative to the case directory and has no `..`. At most one. |
| `file: PATH` | After the step, `PATH` exists, as a file or a directory. `PATH` is relative to the case directory and has no `..`. |
| `no-file: PATH` | After the step, `PATH` does not exist. |
| `same-text: PATH WANT` | After the step, the file `PATH` holds the same text as the file `WANT`, with each CRLF read as LF. Both paths are relative to the case directory and have no `..`. May repeat. |

For example, `run: hd test --filter 'equal with reason'` passes the filter
as one argument. Empty quoted words are empty arguments. Unclosed quotes
and a trailing unescaped backslash are invalid. An unquoted `#` at the
start of a word begins a comment. Word splitting performs no shell
execution, variable expansion, globbing, or redirection.

A step with none of `stdout:`, `stdout-json:`, and `transcript:` does not
judge standard output, and one with neither `stderr:` nor `stderr-json:` does not judge
standard error.
Diagnostic message text is free text and no line asserts it.

In CLI stream and transcript comparisons, virtual std frame locations
`<std>/FILE.hd:N` normalize to `<std>/FILE.hd:LINE` on both sides.
User-file line numbers and all columns stay exact.
Engine-to-engine comparison still uses raw status and bytes.

**JSON lines.** The runner splits the stream at U+000A, drops the empty
piece after the last U+000A, and parses each remaining line as JSON. Every
line must be a JSON object, and a blank line is an error. This is
[`cli.json.lines.build`](../cli/command-line.md#r-cli.json.lines.build)'s
"no other text".

**Matching.** `JSON` is an array with one element per line, and the stream
must have exactly that many lines. `[]` means no output. Element `i` matches
line `i` by these rules, where `E` is the expected value and `A` the actual
one:

| `E` is | `E` matches `A` when |
| --- | --- |
| an object | `A` is an object, and for each key of `E`, `A` has the key and the values match |
| an array | `A` is an array of the same length, and the elements match in order |
| `null` | `A` is any value, so the key must exist and nothing more is checked |
| a string, number, or boolean | `A` equals it |

Keys of `A` that `E` does not name are ignored. A field of free text, such as
`message`, is written `null` to require that it exists.

```text
run: hd check --format json src/cart.hd
exit: 101
stdout-json: [{"kind":"diagnostic","code":"type-mismatch","message":null,"file":"src/cart.hd","line":3},{"kind":"summary","errors":1,"status":101}]
```

### Native Release Fixtures

A CLI case may hold `native-release.json` to test release delivery without
committed binaries or external network access. The runner builds one
small native C-ABI provider locally: trait `Probe` has the method
`fn read(&self) -> i32`. Its table uses the declared library name, current
ABI version and contract hash; `read` returns the configured value.
The runner may use any local toolchain which emits this C ABI.

| Key | Meaning |
| --- | --- |
| `repository`, `tag` | The repository host path and complete release tag, including any subdirectory prefix |
| `library`, `trait`, `method`, `value` | The probe library and interface names and its integer return value |
| `response` | `ok` serves the probe bytes; `mismatch` corrupts them; `missing` omits them; `hash-missing` omits their checksum; `changed` changes bytes and checksum after the first download; `no-checksums` serves the probe but omits `SHA256SUMS` |
| `requests` | Cumulative HTTP request counts expected after each `run:` step |
| `error_url`, `error_asset` | A failing step must name the canonical asset URL or asset filename in a diagnostic; its surrounding message wording is unconstrained |
| `error_hashes` | A failing step must show the actual and expected hashes in `sha256:<hex>` form |
| `committed_path` | An optional local package directory where the runner places the probe as its committed target library |
| `pin_source` | Seed only source-tree and manifest pins from the local remote before commands, leaving the native asset unpinned |
| `pins` | Whether the consumer must hold the original asset hash after each step |
| `without_wasmtime` | The case applies to a build without Wasmtime support, and is excluded from a Wasmtime-enabled run |

The runner starts a loopback HTTP server for that case and redirects only
that test command's release requests through
[`cli.host.c.asset.test-hook`](../cli/command-line.md#r-cli.host.c.asset.test-hook).
The server accepts the configured repository/tag routes for the asset and
`SHA256SUMS`. Checksums use `sha256sum` format and include an unrelated
target, which must not cause another download. The `changed` response
serves different bytes and their matching checksum after two requests. It
counts every request, including wrong routes, so offline and consent
cases fail if they attempt a download.

Before importing that case's local remotes, the runner expands these
placeholders in `.fi` data and paths:

| Placeholder | Value |
| --- | --- |
| `@TARGET_TRIPLE@` | The target triple of the tested implementation |
| `@C_LIBRARY@` | The committed library filename for that target |
| `@NATIVE_SHA256@` | The SHA256 of the correct probe bytes |
| `@NATIVE_LIBRARY@` | The correct probe bytes, when it is the entire blob data |

Expansion also applies to copied case text files. Binary blobs use git
fast-import's counted `data N` form. Release checksums are served over
HTTP, never placed in the dependency tree. The `.fi` files contain no
machine-specific library bytes.

A case may also hold `repository.fi`, a local repository imported into
the case directory and checked out at `main`, for testing tag creation.
`working-directory.txt` may name a relative subdirectory for every
command; file expectations remain relative to the case directory.
Neither setup file is part of the tested package.

### Session Cases

A session case judges one REPL session. Its directory holds the inputs of the
session in a file and the expected transcript in another, and its
`expect.txt` has a step that runs
[`hd --repl`](../cli/command-line.md#r-cli.repl.script) on the first
and judges standard output against the second:

```sh
cli/repl-value/
  expect.txt       # run: hd --repl session.in
                   # transcript: transcript.txt
  session.in       # one line typed at the prompt per line
  transcript.txt   # the expected standard output
```

- `NAME` is any [CLI case](#cli-cases) name, and the case has a row in
  `cli-cases.tsv` that cites the `cli.repl.*` rules the session checks.
- The inputs file holds UTF-8 text. Each line is one line typed at the
  prompt ([`cli.repl.script.lines`](../cli/command-line.md#r-cli.repl.script.lines)).
  A case never relies on the line end of the file: a Windows checkout may
  have CRLF there, and the implementation strips it.
- The transcript file is the exact standard output of the step, which
  [`cli.repl.script.echo`](../cli/command-line.md#r-cli.repl.script.echo)
  defines: each line read after its prompt, and what its input writes to
  standard output after it. A runner replaces each CRLF with LF in the
  transcript file and in the output before it compares them, and compares
  the rest byte for byte.
- A session writes standard error as a terminal session does. A step that
  names no `stderr:` line leaves it unjudged, and messages are free text, so
  a case shows that an input failed by what the later lines of the transcript
  show.
- The step's exit status is 0, by
  [`cli.repl.script.exit`](../cli/command-line.md#r-cli.repl.script.exit),
  even when an input panicked, so a case seldom names an `exit:` line.
- The case's working directory is the case directory, so its files form the
  package or the files that the session reaches: a case without an `hd.toml`
  is a session outside any package, and a case with one is a session in that
  package. The inputs file is among them and is no part of the package's
  sources.
- A runner that tests one engine at a time puts `--engine NAME` after `repl`.
  An implementation whose engine does not run sessions fails the case.

A session that needs a host effect writes it to the case directory and reads
it back in a later input, since the directory is the working directory
([`cli.repl.host.cwd`](../cli/command-line.md#r-cli.repl.host.cwd)). A case
never asserts what a panic report, a diagnostic, or a `dbg` line says.

### LSP Session Cases

An LSP session case judges one [`hd lsp`](../cli/command-line.md#language-server)
session. Its `expect.txt` has a step `run: hd lsp` with a `lsp-session:`
line, which names a file of the client's messages, and a `stdout-json:`
line, which matches the server's messages:

```sh
cli/lsp-hover/
  expect.txt       # run: hd lsp
                   # lsp-session: session.jsonl
                   # stdout-json: [{"id":1,"result":{...}},...]
  session.jsonl    # one client message per line
  hd.toml, src/    # the package the session reads
```

- Each line of the messages file is one JSON message body. The runner
  replaces each `${ROOT}` in it with the case directory's `file` URI, with
  no final `/`, frames it by
  [`cli.lsp.transport.framing`](../cli/command-line.md#r-cli.lsp.transport.framing),
  writes every message to standard input, then closes it.
- The URI is `file://` and the directory's canonical absolute path, each
  byte other than ASCII letters, digits, `-`, `.`, `_`, `~` and `/` written
  `%XX` in upper-case hex. A Windows path starts with `/` and its drive,
  as `file:///C%3A/Users`, the form VS Code sends.
- The runner splits standard output into the messages' bodies, by the same
  framing, and writes each as one line, with each occurrence of the URI
  replaced by `${ROOT}`. `stdout-json:` judges those lines. Output that is
  not framed fails the step.
- The server answers requests in the order they came and sends no
  notification, so the lines' order is fixed.
