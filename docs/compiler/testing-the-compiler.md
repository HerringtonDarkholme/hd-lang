# Testing The Compiler

Part of the [compiler design](ARCHITECTURE.md).

## 8. Determinism And Soundness Tests

### 8.1 Determinism

What a build makes depends on neither the order of its tasks nor the order
of a hash table: `selfhost/src/checks/order.hd` compares the bytes over both. `any_jobs.hd` of the command's tests compares what
`hd build --jobs N` and `hd check --jobs N` make. With
`HD_CONFORMANCE_DETERMINISM=1` the conformance suite builds each case again
and compares the modules.

**Impl universes in both orders.**
`crates/hd_command/tests/command/tests/any_jobs.hd`: modules A and B both ask
`Receiver: Pick[?]`, and only A's closure holds
`impl Pick[Product] for Receiver`. The case runs with A's body first and
with B's first, serially and on the pool. Every run gives A the impl and
B none, with the same diagnostics.

### 8.2 Incremental Soundness

`crates/hd_command/tests/command/tests/edit_script.hd` applies a fixed sequence of
package edits and compares each warm `hd check` with a clean check over
a cache containing std alone. It also checks a second checkout path.
`same_size_edit.hd` covers an edit through `hd build`.

The checks of whole runs (§8.3) each name the store they start from: an empty
one, or one that holds std's interfaces and checked bodies alone
(`selfhost/src/suites`), for what an edit reuses and for a program's own cold
work. The suites of cases keep the parts of std that they compiled for the
next case of their process, in memory; no link of a program is kept, and every
run starts empty.

### 8.3 Differential And Conformance Testing

- **The suites' program.** `selfhost/src/bin/suites.hd` links the suites below
  with the compiler (`pkg.unified`), so each case compiles in the process that
  judges it, from sources and a store in memory. The process splits the cases
  over copies of itself (`HD_TEST_JOBS`), since a case may stop the process it
  compiles in. `bash scripts/hd-suites.sh COMMAND` builds and runs it. A built
  Wasm program runs on Node, and on `native` in the engine's process
  (`crates/hd_host/src/bin/suite_engine.rs`), which asks the suites' program for the
  host traits that a fixture declares itself (`selfhost/src/suites/fixtures.hd`).
- **Portable conformance suite.** `hd-suites.sh conformance`
  (`selfhost/src/conformance`) runs every indexed case through the compiler.
  Every case must pass except a row of the root `KNOWN_FAILURES.tsv` (`path`,
  `issue`, `engine`, `reason`); a listed case that passes fails too, so the
  list is the exact spec sync. The runner chooses the cases, reads their
  headers, judges what they do, compares the engines and reports. It also
  checks the examples of the specification and the docs, and runs std's tests.
- **CLI tier against the binary.** The CLI cases
  (`spec/conformance/cli-cases.tsv`) run by
  `bash scripts/hd-tools.sh cli-conformance` against the built `hd` binary,
  under the same rule; their rows are `cli/NAME`. Each tier prints its
  pass, known, fail and unsupported counts.
- **Skim against full parse.** `selfhost/tests/skim.hd` compares the
  declarations that the skim finds with the full parse's.
- **Checks of whole runs.** `selfhost/src/checks` holds what no stage knows
  alone, such as how much of a build a later one takes from the store. Each
  check makes real runs of the compiler (`hd-suites.sh checks`).
  `HD_CHECK_ONLY=TEXT` runs the checks whose names have that text.
- **Parser fuzzing.** `selfhost/tests/syntax.hd` parses random text with a
  fixed seed and budget. `tools/tasks/fuzz-programs.hd` runs generated programs
  through a selected `hd` binary.

### 8.4 Stage Fixtures

A stage case is a plain hd file at `tests/cases/<topic>/<name>.hd`. Generated output lives separately at
`tests/baselines/<topic>/<name>.<view>`. The runner
(`selfhost/src/cases`, run by `hd-suites.sh cases`) discovers
cases recursively; adding a file needs no registration. Under
`tests/`, syntax cases live in `syntax/`, most WAT cases in
`wasm/`, and checker, layout and count cases in `cases/`.

Header comments select the dumps and build:

```hd
# @dump: tir wat counts
# @build: native release
fn duplicate(text: string) -> (string, string):
    (text, text)
```

`@dump` lists one or more of `tokens`, `tree`, `tir`, `own`, `wat`,
`low`, `counts`, `layout`, `diagnostics`, `spans`, `fixed`, `stdout`,
`functions`, or `tests`. `diagnostics` lists every
diagnostic of the case's `Analyze` build as
`severity: file:line:column: code: message`, in source order. `spans`
shows each diagnostic's code, primary span and the text it covers.
`fixed` applies the fix-its as `hd check --fix` plans them and shows the
edited source and its diagnostics. `tests` builds the `tests:` blocks as
`hd test` does and shows the test plan and each result. `stdout`
builds the program from `pub fn main` on the dev pipeline, runs it on the
Node host, and shows its exit status, standard output and standard error,
or its diagnostics when it does not build. `@build` is optional: engine targets are `v8`
(the default), `native`, and `browser`; levels are `dev` (the default)
and `release` (the optimized pipeline and release profile). A separate
case file chooses a different build, so each baseline has one unambiguous
build. Unknown directives/options and duplicate dumps are errors.

Without a marker, the whole main module is dumped: each source line
appears once, with its output on `> ` lines directly below it. Tokens and
syntax nodes use their source starts; TIR and Wasm instructions use their
real source spans/origins, not the closest emitted instruction. A multiline
operation belongs to its starting line; locals and function headings
accompany the first kept instruction. Layouts belong to their declarations.
Diagnostics without a per-view source attribution follow the source.
The renderer builds once per view, rather than once per source line.

The builds of a test run share one store. A case takes std's owned bodies
and compiled units from it, makes only those of its own code, and prepares
for the `own` view only the bodies that the view shows, so a case costs
its own size and not std's. The view of a body doesn't depend on whether
the build made it or took it. A case that is a module of std
(`# @build: std`) shares no body, because it changes the package that
the stored ones belong to.

An optional `# subject` immediately before a statement/item narrows the
dump to it and the lines indented deeper after it (including an `else` at
its own depth). A caret comment `#^^^^` below code selects columns of the
code line above it, from the `#` when a caret follows it directly, or else
from the first caret. Marked cases produce only the excerpt, preserving
the small exact views. Markers are ordinary hd comments; cases can be
checked and formatted with `hd check` and `hd fmt`.

For a multi-module case, `# @file: other.hd` starts an additional virtual
module; subsequent lines belong to that module until the next `@file`.
The implicit first module is `main.hd`; an explicit `# @file: main.hd`
can name it too. Module names are relative `.hd` paths with no `..`.
Every compiler view receives all modules, but dumps and subject spans
refer to `main.hd`. Such cases are compiled as virtual packages by the
harness; their physical file remains plain hd with comment separators.

A REPL session case writes `# @repl: N` in its header: its own text is
input `N` of a session, and each `# @input: K` after it starts earlier
input `K`, numbered from 1, as `@file` starts a module. The harness
builds the session through input `N` as one run, as a host rebuilds a
session. Such a case supports `tir` and `wat` views of input `N`.

The views keep their stage's evidence:

- `tokens`: each token's kind and text.
- `tree`: outlines of syntax nodes, omitting wrappers that only repeat
  a child's span.
- `tir`: checked instructions and the locals they use, by body, filtered
  with `Spans::span`; each local shows its flags (`[param read]`).
- `own`: each body collection reads, as the ownership passes leave it
  (`docs/compiler/tir-v2.md`, "Where and when the passes run"): its
  instructions with their read modes and ownership statements, filtered
  by each instruction's own syntax node, the
  locals they use, and the body's exit set. Built with `Goal::Fixture`,
  as `wat` is.
- `wat`: normalized Wasm for the functions a case defines, emitted with
  `Goal::Fixture` without requiring `main`. Generic functions need a
  concrete call. Per-instruction origins preserve source attribution.
  Functions, globals, static data, local names/field paths and signatures
  print by name; unrelated module numbering and labels are removed.
- `low`: the low-level IR of the same functions, which the machine code
  backend compiles (`selfhost/src/low/DESIGN.md`). It shows the `native`
  builds of a case and `wat` the others, as a native build runs no Wasm. A
  case of both kinds dumps both views, and one with a build that no view
  shows, or a view with no build, is an error. Functions, static data, table
  slots, parameters and variables print by name, each instruction once below
  its source line, and constants, parameters and addresses where they are
  used. The text leaves out what the backend's SSA form does too: the sets
  and gets of a variable with one value, and blocks that only jump. The QBE
  stage still copies small functions into their callers, joins tests and
  turns products into shifts after this view, so what it leaves is no proof
  that machine code has it.
- `counts`: surviving retain/release/free sites, with counted type/value
  labels; a `native` inline fast path and fallback are one static site.
- `layout`: concrete struct fields, offsets, sizes/alignment, counted
  leaves (including conditional variant payloads), and cycle capability.

A normal run compares against baselines and prints a short line diff on
mismatch. A missing baseline fails with a blessing hint. `HD_BLESS=1`
writes generated baselines in place, each with a `do not edit` banner;
it **never rewrites source cases**. There is no local/reference split or
accept-copy step. For example:

```sh
HD_BLESS=1 bash scripts/hd-suites.sh cases
bash scripts/hd-suites.sh cases
```

Execution assertions stay in conformance; stage dumps do not replace a
runtime oracle.

## 21. Back-Half Determinism And Soundness Tests

### 21.1 Byte-Identical Wasm

The determinism matrix (§8.1) compares the linked Wasm across executors.
`HD_CONFORMANCE_WASM_DIGEST=record|check` records the hash of every Wasm
module the runtime conformance cases run and fails a later run on any
difference, so a refactor can prove it leaves emitted code unchanged.
The cache needs this internally too: equal keys must give equal bytes.

### 21.2 Cross-Engine Conformance

The runtime cases run on Node (V8) and, with
`HD_CONFORMANCE_ENGINE=native`, on `native` too, each with a build
tuned for its own engine target. There is **one** `KNOWN_FAILURES.tsv`.
A case that passes on one engine and fails on the other is a bug with
its own issue, and its row names that engine.

CI runs the runtime conformance cases on Node and `native`, in the dev
and the optimized pipeline each and in dev with the checked runtime, and
on Node in optimized with it too. It does not run that suite in Firefox
or a browser JSPI configuration.

### 21.3 Module Checks

The command's tests read the sections of a linked module in hd
(`crates/hd_command/tests/command/src/wasm.hd`). A stage case that
only asks which functions a program links uses the `functions` view
(`tests/cases/linked-functions/`).
