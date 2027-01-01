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

A test of `hd_driver` or `hd_host` picks its store by what it checks:

| The test checks | Store |
| --- | --- |
| what an edit reuses or makes again, or the program's own cold work | `hd_testkit::warm_std_store()`, empty over std's interfaces and checked bodies |
| std's own checks, a claim or the order a build runs in | `MemoryStore::default()`, empty |

The std under the first is built once a test binary, whose first
process keeps it in `target/tests-kept`: on macOS, CI runs each test of the
host crates in a process of its own. It holds no owned
body, unit, loan facts or link, so each test still makes those itself. A
test in `hd_testkit/src/stdlib.rs` compares it with what an empty store
gets, entry by entry.

A run of the stage cases or of conformance that names its cases
(`HD_STAGE_ONLY`, `HD_CONFORMANCE_ONLY`) keeps what it compiled there too, in
the store that `hd` has (`hd_cache::packed`). A key holds the compiler, its
stages and std, and each engine has a folder, so a changed one finds nothing.
No link of a program is kept. A run of a whole suite and every run on CI start
empty (`hd_testkit/src/suite.rs`).

### 8.3 Differential And Conformance Testing

- **Portable conformance suite.** `crates/hd_driver/tests/conformance.rs`
  runs every indexed case through the compiler. Every case must pass
  except a row of the root `KNOWN_FAILURES.tsv` (`path`, `issue`,
  `engine`, `reason`); a listed case that passes fails too, so the list
  is the exact spec sync. The runner is hd (`selfhost/src/conformance`):
  it chooses the cases, reads their headers, judges what they do, compares
  the engines and reports. It builds each program through the driver, as
  `hd` does. The Rust test is its host, which reads the repository's files,
  drives the stages and runs a built program.
- **CLI tier against the binary.** The CLI cases
  (`spec/conformance/cli-cases.tsv`) run by
  `bash scripts/hd-tools.sh cli-conformance` against the built `hd` binary,
  under the same rule; their rows are `cli/NAME`. Each tier prints its
  pass, known, fail and unsupported counts.
- **Skim against full parse.** `selfhost/tests/skim.hd` compares the
  declarations that the skim finds with the full parse's.
- **Checks of whole runs.** `selfhost/src/checks` holds what no stage knows
  alone, such as how much of a build a later one takes from the store. Each
  check runs the real driver, as `crates/hd_driver/tests/all/checks.rs` starts
  it. `HD_CHECK_ONLY=TEXT` runs the checks whose names have that text.
- **Parser fuzzing.** `selfhost/tests/syntax.hd` parses random text with a
  fixed seed and budget. `tools/tasks/fuzz-programs.hd` runs generated programs
  through a selected `hd` binary.

### 8.4 Stage Fixtures

A stage case is a plain hd file at `tests/cases/<topic>/<name>.hd` in
its stage crate. Generated output lives separately at
`tests/baselines/<topic>/<name>.<view>`. The runner
(`selfhost/src/cases`, which `hd_testkit::stages` starts) discovers
cases recursively; adding a file needs no registration. Under
`crates/hd_driver/tests/`, syntax cases live in `syntax/`, most WAT cases in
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
from the first caret. A case may have several marks, and the subject is all
of them. `# subject: wat counts`, or `#^^^^ wat` with carets, marks for the
views that it names and no other: the `own` view of the same case shows what
its own marks name, or the whole file if it has none. So a case keeps its
broad `tir` or `counts` baseline beside a `wat` of the one statement that it
is about. Marked cases produce only the excerpt, preserving the small exact
views. Markers are ordinary hd comments; cases can be checked and formatted
with `hd check` and `hd fmt`.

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
  by each instruction's own syntax node (`Spans::node_span`), the
  locals they use, and the body's exit set. Built with `Goal::Fixture`,
  as `wat` is.
- `wat`: normalized Wasm for the functions a case defines, emitted with
  `Goal::Fixture` without requiring `main`. Generic functions need a
  concrete call. Per-instruction origins preserve source attribution.
  Functions, globals, static data, local names/field paths and signatures
  print by name; unrelated module numbering and labels are removed.
- `low`: the low-level IR of the same functions, which the machine code
  backend compiles (`selfhost/src/low/DESIGN.md`), so every build of the
  case is `native`. A native build runs none of the Wasm that its `wat`
  shows. Functions, static data, table slots and variables print by name,
  each instruction once below its source line, and constants, parameters
  and addresses where they are used. The text leaves out what the
  backend's SSA form does too: the sets and gets of a variable with one
  value, and blocks that only jump. What QBE does with it is not here.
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
HD_BLESS=1 cargo test -p hd_driver --test stages
cargo test -p hd_driver --test stages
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
(`crates/hd_driver/tests/cases/linked-functions/`).
