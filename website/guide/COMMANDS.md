# The `hd` Command

This page is the task-oriented guide to the `hd` command. The normative
reference is [Command Line](../../spec/cli/command-line.md); this page shows
each job the way you would do it, with real output.

## Install

```sh
$ curl -fsSL https://raw.githubusercontent.com/HerringtonDarkholme/hd-lang/main/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/HerringtonDarkholme/hd-lang/main/install.ps1 | iex
```

This installs the latest [release](https://github.com/HerringtonDarkholme/hd-lang/releases/latest).
Set `HD_VERSION=v0.0.16` to pin one. On GitHub Actions, use
`HerringtonDarkholme/setup-hd@v1`. With Rust 1.98 or newer, `cargo install hd-lang`
also works.

`hd help` lists every command. `hd --version` prints the installed compiler release version.

## Start A Project

You want a new package. `hd new` needs to know which kind: `--app` for an
application, `--lib` for a library:

```sh
$ hd new orders --app
created application package `orders` in /home/you/orders
```

The layout is small: an `hd.toml` manifest, `src/main.hd` for the entry
point, and `tests/` for integration tests:

```sh
orders/hd.toml
orders/src/main.hd
orders/tests/orders.hd
```

Package names may contain hyphens, but not dots: `.` separates modules.
Dependency keys also reject dots. The manifest names the package:

```toml
[package]
name = "orders"
```

Read next: [Package Mode](../../spec/cli/command-line.md#package-mode).

## Run A Program

You want to see it run. Inside a package, `hd run` runs its executable;
`hd FILE` runs one file anywhere:

```sh
$ hd run
hello, world
```

With several executables or a task, name it: `hd run NAME` runs the
executable or the `tasks/NAME.hd` script. `hd run --release` runs the
release build. In a workspace, `-p NAME` selects the member, from the root
or inside another member:

```sh
$ hd run seed    # runs tasks/seed.hd
seeded
```

Read next: [Running A Package](../../spec/cli/command-line.md#running-a-package)
and [Tasks](../../spec/cli/command-line.md#tasks).

An implementation may offer more than one engine to run programs on.
`hd FILE`, `hd run`, `hd build` and `hd test` take `--engine NAME`, and
`HD_ENGINE` gives the name when the flag is absent. The released binary
defaults to Wasmtime in process; developer and test builds default to Node.
A package that needs its own host trait selects Node before startup,
unless every such trait has a C provider, which selects Wasmtime.
Explicit `--engine node` works in the released binary too. On x86-64 Linux,
`--engine native` selects hd's own engine, which also runs in process and
takes what Wasmtime takes. A program behaves the same
on each; only speed and memory use differ. One difference is security:
the `wasmtime` engine opens files relative to each granted directory, so
a grant holds even if another process swaps a link inside it while the
program runs. The `node` engine checks a path and then opens it by name,
so a local process that swaps a link between the two can reach outside the
grant. Run untrusted programs on `wasmtime`. A name your `hd` does not
offer is a usage error that exits 101 and runs nothing:

```sh
$ hd run --engine no-such-name
$ echo $?
101
```

Read next: [Engines](../../spec/cli/command-line.md#engines).

Engine selection is not backend selection. Every build uses hd's one code
generator: values live in WebAssembly linear memory, and counted objects use
reference counting plus cycle collection. Node and wasmtime execute the same
module.

A long run, such as one that charges a card and sends a reminder a day
later, can be durable. `hd --durable FILE` and `hd run --durable` record
each host call on the Wasmtime engine. A run that Ctrl-C, a crash or its
time limit stops then continues with `hd resume`, and does not repeat
what it already did:

```sh
$ hd --engine wasmtime --durable order.hd
durable run 7f3a...; continue it with `hd resume 7f3a...`
charge
^C
$ hd resume
remind
```

`hd resume --list` lists the runs, and `hd resume --cancel ID` ends a
stopped one. A resume keeps the program, arguments and grants the run
started with.

Read next: [Durable Runs](../../spec/cli/command-line.md#durable-runs).

## Parse Your Program's Arguments

`std.cli.ArgParser` declares your program's options and provides `-h` and
`--help`. Return `error.exit()` from `main` to use its command-line policy:
help goes to standard output with status 0, and usage errors go to standard
error with status 2.

Save this as `volume.hd`:

```hd
use std.cli.{Arg, ArgParser}
use std.cli.Args
use std.process.ExitCode

pub fn main() -> ExitCode $ Args + Console:
    parser := ArgParser::new("volume").arg(Arg { name: "level", help: "how loud" })
    parsed := match parser.parse_args():
        .Ok(parsed) => parsed
        .Err(error) => return error.exit()
    println(parsed.value("level").unwrap_or("quiet"))
    ExitCode(0)
```

Pass its arguments after `--`:

```sh
$ hd volume.hd -- --level 3
3
$ hd volume.hd -- --levl 3
unknown option --levl
$ echo $?
2
$ hd volume.hd -- --help >help.txt
$ echo $?
0
```

`help.txt` contains the generated usage. The exit policy belongs to
`CliError`, and `main` selects it by returning `error.exit()`. Propagating a
parse error with `?` instead uses the ordinary `Result` entry behavior.

Read next: [Argument Parser](../../spec/std/cli.md) and
[Exit Status](../../spec/std/cli.md#exit-status).

## Check And Build

You want to know it compiles, without running it. `hd check` type-checks
the package, and `hd build` writes the Wasm:

```sh
$ hd check
check result: ok. errors: 0; warnings: 0
$ hd build
$ hd build --release
```

The outputs land in `build/debug/` and `build/release/`:

```sh
build/debug/orders.wasm
build/release/orders.cwasm   # Wasmtime and native; Node and --format wasm produce .wasm
```

Release builds and installs for Wasmtime or `native` produce native `.cwasm` artifacts that start without translating Wasm.
Such an artifact runs only on the engine it was built for.
Use `--format wasm` for portable output; dev and Node builds also use `.wasm`.
Portable modules record their optimization level; older modules without that metadata use dev engine optimization.
Run a native artifact with `hd FILE.cwasm`; `hd run --release` reuses it while its inputs are unchanged.

Read next: [Building And Checking](../../spec/cli/command-line.md#building-and-checking).

## Lint Accepted Code

You want optional advice after the program compiles. Ordinary checking,
building, testing, REPL evaluation, and the playground report errors only;
`hd lint` is the explicit read-only advice pass:

```sh
$ hd check count.hd
check result: ok. errors: 0; warnings: 0
$ hd lint count.hd
warning: count.hd:2:9: redundant-let-mut: `let mut` on a primitive is needed only when `&mut` of it is taken; a plain `let` is already reassignable
    fix: remove `mut`
check result: ok. errors: 0; warnings: 1
```

Lint levels are exact names. `--allow CODE` suppresses one, `--warn CODE`
reports it without failing, and `--deny CODE` reports it as an error. The
package can put the same names in `[lint]`; a command-line level overrides the
package for that run. Site-specific `# lint-allow: CODE` suppresses that code
for calls directly owned by the next statement.

Read next: [Linting](../../spec/cli/command-line.md#linting).

## Format Source

You want every review to see the same layout. `hd fmt` is deliberately
opinionated, like `gofmt`: its one style uses four-space indentation and a
100-column width, with no style settings.

```sh
$ hd fmt                  # rewrite every package source, test, and task
$ hd fmt src/cart.hd      # rewrite one file
$ hd fmt src/cart.hd src/item.hd  # rewrite the named files
$ hd fmt -p shop          # rewrite one workspace member
$ hd fmt --check          # write nothing; list files that differ
```

Formatting depends on syntax, comments, and authored sibling blank lines, not
on the spacing or wrapping it replaces. It keeps comments and meaning, and is
idempotent. A syntax-error file is left untouched while the other selected
files are formatted.

At a workspace root, bare `hd fmt` formats every member. From inside a member,
it formats that package; `-p NAME` can select any workspace member from either location.
Shell globs work too: `hd fmt src/*.hd`.

Read next: [Formatting](../../spec/cli/command-line.md#formatting).

## Test

You want the tests. `hd test` runs every test of the package; `--filter`
runs only the cases whose name contains a word:

```sh
$ hd test
test result: ok. 1 passed; 0 failed; 0 ignored
$ hd test --filter "prints"
test result: ok. 1 passed; 0 failed; 0 ignored
```

A unit test runs on fakes alone; an integration test under `tests/` gets
the real system and can run the built program with `hd_run!`. A doc test
is a fenced `hd` block in a `##` doc comment. A snapshot test compares
with a recorded file, and `hd test --update` records it. For agents, `hd
test --format json` prints one JSON line per case plus a summary:

```sh
$ hd test --format json
{"kind":"test","name":"prints a greeting","outcome":"passed","message":""}
{"kind":"summary","errors":0,"warnings":0,"passed":1,"failed":0,"ignored":0,"status":0}
```

You edit one module and want feedback in seconds, not the whole suite.
After a full pass, `hd` records each test program's fingerprint: its
sources, dependencies, manifest settings, and `hd` version. `hd test
--affected` then runs only the programs whose fingerprint changed, and the
summary counts the rest:

```sh
$ hd test --affected
test result: ok. 0 passed; 0 failed; 0 ignored; 1 program skipped
```

A filtered run or a failing program records nothing, so `--affected` never
skips a test that failed or did not run. `hd clean` removes the records.

A runaway loop should fail, not hang. `--time-limit` gives each test case,
and `hd run` and `hd FILE` give the program, a deadline; past it the
program panics with `time-limit`:

```sh
$ hd test --time-limit 5s
$ hd run --time-limit 30s
panic: time-limit: the program exceeded its time limit
```

A Ctrl-C ends the program at once, and any process it started, whether
it computes or waits. A program that must clean up first waits for the
signal with `Signals` (`std.host`), and a Ctrl-C then completes that wait
instead:

```sh
$ hd run
^C
$ echo $?
130
```

Read next: [Test Runs](../../spec/cli/command-line.md#test-runs),
[Affected Tests](../../spec/cli/command-line.md#affected-tests),
[Program Limits](../../spec/cli/command-line.md#program-limits), and
[Interrupting A Run](../../spec/cli/command-line.md#interrupting-a-run).

## Dependencies And Workspaces

You want another package's code. A requirement is a minimum version of a
host path, or a local path while you develop:

```toml
[dependencies]
json = "github.com/acme/json@2.1.0"
billing = { path = "../billing" }
```

`hd add`, `hd update`, `hd remove`, and `hd fetch` manage the table and
`hd.sum`, the recorded hashes beside the manifest. Several packages of one
repository share one selection through a workspace manifest:

```toml
[workspace]
members = ["libs/ui", "libs/shared"]
```

Read next: [Dependency Commands](../../spec/cli/command-line.md#dependency-commands)
and [Workspaces](../../spec/lang/10-modules.md#workspaces).

## Debug And Explore

You want to see a value while it runs, or read what a function promises.
`dbg(x)` prints the value with its source location on standard error.
`hd doc NAME` prints one item's documentation, and no file is written:

````sh
$ hd doc std.text.split
```text
pub fn split(self, separator: string) -> List[string]
```

Splits the string around each occurrence of `separator`, in order.

Reference: std.text.string.split in the standard library reference
````

NAME is a module path and an item, as in `text.slugify` for your own
package, or `std.text.split` for the standard library, where the output
is the signature, a summary, and a reference link. A module name
alone, as in `hd doc std.text`, prints the module's page. `hd help
COMMAND` prints one command's usage and flags.

`hd` with no arguments on a terminal opens the interactive session; each
line is evaluated and printed with its type. Text piped into `hd` runs as
a program instead, so a session cannot be scripted through standard input.
A later input may use the top-level bindings and declarations of earlier
ones, but may not redeclare a name an earlier input declared
(`duplicate-binding`, `duplicate-type`); to change a declaration, start a
new session or give the new one another name. An input that panics adds
nothing to the session, and the session goes on. An input that starts with
`:` is a command: `:help` lists them, `:quit` (or `:q`, `:exit`) ends the
session, and `:reload` reads the package's files again after you edit
them, keeping the inputs that still check.

```sh
$ hd
1 + 2
3 : usize
```

Every diagnostic command takes `--format json` for one JSON object per
diagnostic. Read next:
[Machine Output](../../spec/cli/command-line.md#machine-output).

## Common Errors And Their Fixes

- `missing-requirement`: the call needs a capability, such as `Console`,
  that the enclosing signature does not grant. Add it to the row, as in
  `pub fn main() -> void $ Console`, or bind a provider in a test.
- `invalid-result-propagation`: `?` needs the function's own result type
  to be a compatible `Result`; the note names the type to write.
- `non-reassignable-binding`: `:=` bindings are fixed; write `let` for a
  name you reassign.
- `type-mismatch` on `usize` versus `i32`: literals default to `usize`;
  write `+N` for a signed one.
- `mixed-signedness`: an unsigned `usize`, which `len()` and literals
  give, does not mix with a signed `i32`. Declare the configurable count
  `usize`, or cast one side with `usize(n)` or `i32(n)`.
- `bang-call-outside-suspension`: the call suspends, so its caller must be
  a suspending function: `fn!`, or `main!`.

Each message names its code, and the rule IDs it cites are in the specification.

## Profile A Program

On Wasmtime, `--profile[=FILE]` writes guest stack samples as Firefox
profiler JSON, with hd function names. It defaults to `profile.json` in
the working directory. Release programs keep names. A `.cwasm` from
`hd build --release` has no sampling checks: it refuses `--profile` and
`--time-limit` with status 101, so profile it through `hd run --release`.

```sh
hd run --release --engine wasmtime --profile=cpu.json -- -n 'reduce range(1000000) as $i (0; . + $i)'
hd src/main.hd --engine wasmtime --profile
hd build/release/app.wasm --engine wasmtime --profile=cpu.json   # a --format wasm build
```

Load the JSON into Firefox Profiler to inspect sampled stacks. Sampling
uses the existing 10 ms guest epoch checks; very short runs may have no
samples. Node reports an error pointing to `--engine wasmtime`.
