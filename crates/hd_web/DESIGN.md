# Compiler: The Playground on Wasm

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

How the website playground compiles and runs hd with the Rust compiler
in the browser. The general design is in
[docs/compiler/design-overview.md §2.1-§2.2](../../docs/compiler/design-overview.md),
[crates/hd_sched/DESIGN.md §6.2](../hd_sched/DESIGN.md) (the serial
executor) and [crates/hd_cache/DESIGN.md §5.8](../hd_cache/DESIGN.md)
(browser store).

## 1. Building For wasm32

`hd_web` is a `cdylib` (`--profile web`: release plus LTO, one codegen
unit, `opt-level = "z"` for every crate, `panic = "abort"`, `strip`), linked with
`--compress-relocations` by `tools/tasks/build-web-compiler.hd`. It depends on
`hd_driver` with `default-features = false`, so the driver's `threads`
feature (which enables `hd_sched/threads` and `Executor::Pool`) and
rayon stay out of the wasm tree; `hd_command` turns the feature on. The driver's
default-enabled `fixtures`, `host-artifacts` and `checked-builds` features
also stay off: the browser does not request stage fixtures, TIR text views,
or checked (count-audit, ownership-verifying) builds, and its wire results
do not consume the native host JavaScript generator. Program,
test, check and REPL compilation still use the same generic compiler code
and optimization settings. The Wasm retains its checked host contract and
imports; the browser supplies their implementations through its own host.

A type check is not enough on `wasm32-unknown-unknown`: several `std`
calls compile but fail at run time.

| Hazard | On wasm32-unknown-unknown | How the browser path avoids it |
|---|---|---|
| `rayon` threads | builds; spawning threads fails | not a dependency (above) |
| `std::fs`, `std::process` | always `Err` | `hd_cache::DiskStore` is behind the `disk` feature; `hd_web` does not depend on `hd_run` |
| `Instant::now()` | **panics** | `hd_driver` takes a `Clock`; `hd_web` passes `NoClock` |
| `thread::scope` | panics | tests only |
| panics | abort (no unwinding) | an internal error kills the instance; the page restarts the worker |
| wasmtime | not built | `hd_run_wasmtime` is not a dependency |

LTO with abort-on-panic deletes everything after a panicking call, so an
`Instant::now()` that slips into the browser path produces a tiny wasm
rather than a build error. The size gate in
`website/test/web-compiler-smoke.ts` has a floor as well as a ceiling to catch
that shrink.

The web build script builds both modules with the same web profile and
relocation compression, and copies them beside the worker. The compiler
has no normal dependency on `wasmprinter`; native tests use a dev dependency.

## 2. How Std Reaches the Compiler

`hd_driver/build.rs` emits a separate browser source bundle. The asset
builder names it by its SHA-256 and writes `hd-std.json` for consumers.
Comments, tests and native-only sections are stripped. The worker fetches
the bundle in parallel with the compiler, copies it with `hd_input`, then
calls `hd_std` before compiling. A mismatched bundle is rejected.

`Session` receives an explicit `StandardLibrary`. Its `MemoryStore` stays
alive across compiles, so interfaces and checks for reached std units are
reused. The bundle is independently cacheable and contains no native
manifest's lexical metadata. Compiler-generated `rt/entry/mod.hd` glue is
still supplied by the driver.

## 3. The JS API and the Host

### 3.1 Compiler API (`hd_web`)

A `Session` is one worker's state: the playground's files, one
`MemoryStore` kept across compiles, and at most one REPL session. Each
compile is one serial driver run (`Executor::Serial`) with `NoClock`, on
the browser pipeline (`EngineTarget::Browser`, `OptLevel::Dev`).

```ts
type Goal = "run" | "check" | "test" | "wat" | "replStart" | "replInput" | "replOutcome" | "replRebuildInput";
interface CompileRequest {
  files: Record<string, string>;  // "src/main.hd" -> text (playground paths as they are)
  entry: string;                  // "src/main.hd"
  goal: Goal;
}
interface CompileResult {
  wasm?: Uint8Array;              // run and test, when there are no errors; test: the programs one after another
  diagnostics: RunDiagnostic[];   // path, code, severity, message, line, column, endLine, endColumn
  programs?: { file: string | null; size: number }[];  // goal "test": the unit-test program, then each tests/ file's
  tests?: TestCase[];             // goal "test": hd_driver::TestCase, in hd test's report order
}
```

- `run` is `Goal::Program { entry }`, over the library, the executables
  and the entry, as `hd run FILE` narrows a package. A file without
  `main` compiles as a script, whose top-level statements run as its
  init. One file outside the `src` layout is a single-file program.
  `check` is `Goal::Analyze`, which is `hd check`. `test` builds the
  programs `hd test` builds (`hd_driver::test_programs`): the unit-test
  program, then each integration test file as its own `Goal::Tests`
  build.
- The worker's `wat` request compiles as `run`, then prints the same
  program bytes with the independent `hd_wat.wasm`. Only that request
  loads the printer; Run, Check, Test and REPL do not. The WAT panel
  shows “Loading WAT printer…” during the first load. The printer uses
  the same folded `wasmprinter` configuration, with no default features.
  Names come from the name section `hd_wasm` writes.
- `hd_wat` owns its input and output buffers. `hd_input(len)` gives the
  input address; `hd_print()` returns 0 for success or 1 for an error.
  `hd_output()` and `hd_output_len()` describe UTF-8 WAT or error text.
  Like the compiler exports, they have no unsafe blocks or raw-pointer
  dereferences. JS takes fresh memory views after calls. A failed
  download can be retried; a successful instance is reused.
- `hd_project::Root::of` maps `src/`, `tests/` and `tasks/` paths, so
  playground paths pass through unchanged.
- Diagnostics use `hd_driver::diagnostics::from_output`, the shape the
  CLI's JSON output uses, with end positions.
- `MemoryStore` never evicts, and no host writes its entries back.
  So the session drains the new-entry list after each call and drops the
  store once its entries pass 64 MiB (`STORE_CAP_BYTES`); the next
  compile is then cold.

**Wire format** (`hd_web::wire`, which documents each goal's fields and
answers). Requests are LEB128 length-prefixed UTF-8: the file count,
then path and text pairs, then the entry, then a goal byte (0 run,
1 check, 2 test, 4 repl start, 5 repl input, 6 repl outcome,
7 repl rebuild input, 8 hover, 9 completion, 10 completion resolve,
11 parse),
then the goal's own fields. A response is JSON text, written by hand
(rule 2.2.4: no serde), plus the program bytes in a second buffer. The
exports are `hd_input(len) -> ptr`, `hd_std() -> status`, `hd_compile() -> status`,
`hd_engine() -> status` (the property engine's module for the held std,
built once by the web build), `hd_output(kind) -> ptr` and
`hd_output_len(kind) -> len`. They work over
buffers the crate owns, so Rust reads through no raw pointer (§6).
While a compile runs, the page answers the front stage through three more:
`hd_ask_input(len) -> ptr`, `hd_ask() -> len` and `hd_ask_output() -> ptr`
([Web Front Stage](#web-front-stage)).

**Hover** (goal 8) takes the playground's files, the hovered file as the
entry, then its 0-based line and UTF-16 character, and answers
`{"hover":M}`: `hd lsp`'s hover Markdown, or `null` at no name
(`src/lsp.rs`,
[language-server.md](../../docs/compiler/language-server.md#4-the-playground)).
**Completion** (goal 9) takes the same fields and answers
`{"completion":[{"label","kind","detail","key"}]}`, sorted by label.
**Resolve** (goal 10) takes the two numbers of an item's key, and answers its
documentation. **Parse**
(goal 11) takes one file and answers the parser's diagnostics as a
compile does, without std or a check: the website asks it of every
fenced block, to know which are hd.

**REPL goals** drive one REPL session per worker through
`Session::repl_start`, `repl_input`, `repl_rebuild_input_as` and
`repl_outcome`. Each request builds or settles one module; JS links it.

| Goal byte | Request after the goal byte | Response JSON | Output kind 1 |
| --- | --- | --- | --- |
| 4 repl start | nothing; the files are the session's package, entry empty | `{"diagnostics","input":0}` | empty |
| 5 repl input | the input's text, then optionally its number N; no files, entry empty | `{"diagnostics","input":N}` | base or extension, when it built |
| 6 repl outcome | module number, then outcome byte (0 joined, 1 dropped, 2 failed); no files, entry empty | `{"diagnostics":[],"input":N,"outcome"}` | empty |
| 7 repl rebuild input | the input's text, then its number N; no files, entry empty | `{"diagnostics","input":N}` | a whole linked base for historical replay |

- Repl start drops the previous compiler session and records its package.
- Repl input builds a base on the first input, then extensions importing
  completed inputs' storage and functions through the private session ABI.
  The host executes only the new input. Completed boundaries above the
  active journal threshold produce a memory/global checkpoint and archive
  the historical call rows.
- Rebuild input instead compiles the whole kept prefix as a fresh base.
  The host replays recorded results with output muted, then adopts the
  initialized base before any later extension. A divergent suffix is
  removed from both the compiler ABI and runtime state.
- **Outcomes travel as their own request.** A module that built waits
  until JS reports its outcome. Byte 0 commits its initialized ABI and
  visible declarations. Byte 1 drops an unexecuted, stopped or cancelled
  input without committing code or bindings. Byte 2 commits completed
  failed code and mutations while hiding its declarations from later
  inputs (`cli.repl.panic.binding`).
- While a module waits, another repl input is refused. So is an
  outcome for another module, or any REPL request before a start.
  These answer status 2 with `{"error"}`, as a malformed request does.

**Worker.** `website/playground/src/worker.ts` runs the compiler wasm;
`rust-runner.ts` turns a compile into a `RunResult` with
`RunDiagnostic`s; `compiler-wire.ts` encodes requests; the `repl-*.ts`
files drive the REPL panel.

### 3.2 Running the Output

The output follows `hd_host_abi` (crates/hd_run_wasmtime/DESIGN.md §17):
each trait is its own `hd:<Trait>` import module, with `.start` and
`.finish` pairs for methods that may wait; arguments cross the `hd.x`
exchange buffer; the exports are `hd.init`, `hd.poll` and `hd.wake`, plus
`hd.test(i, ctx)` and `hd.test.init(j)` for tests.

The JS host is split, not forked:

- `host/core.ts`, the platform-neutral core, holds the import object
  built from the generated codecs and method descriptors
  (`host/gen/abi.ts` over `host/wire.ts`'s `Enc`/`Dec`), the grant,
  the `rt`, `prim`, `Console`, `Clock`, `Random`, `Args`, `TestRunner`
  and `TestExecution` providers, and the entry driver. It
  uses only web-standard APIs. Its synchronous sleep uses `Atomics.wait`
  where `SharedArrayBuffer` exists and spins otherwise, since GitHub
  Pages cannot serve the cross-origin-isolation headers
  `SharedArrayBuffer` needs.
- `host/node.ts` adds `Fs*`, `Process`, `Net`, `Http`, `Env`, `Sys` and
  `ConsoleInput`; `hd_command/src/node.rs` embeds it.
- `host/web.ts` adds the playground's `Http`, a synchronous
  `XMLHttpRequest` limited to the page's own origin, `Workers` on a
  browser `Worker`, and `TestRunner.temp_dir`. The program runs in a dedicated worker, which
  still allows a synchronous request.
- `host/cases.ts` holds the test case loop (a fresh instance per case
  and per row, the property runner and shrinking), shared by
  `host/test.ts` and the playground.

Before it instantiates a program, the runner reads
`WebAssembly.Module.imports` (`unboundTraits`). A `hd:<Trait>` module the
playground does not bind is refused: "main needs FsRead, which the
playground does not provide". This mirrors the CLI's startup refusal
(`hd_command::caps::refusal`).

The output uses scalar Wasm, linear memories and a function table. The
browser must support the emitted multi-memory and multi-value features.

## 4. Cost Model

- **Size.** The compiler wasm is gated by
  `website/test/web-compiler-smoke.ts` (a gzip ceiling and a raw floor);
  that script records each raise and its cause. The build is all-z with fat LTO
  plus pinned Binaryen 132.0.0 `-O1 --duplicate-function-elimination`,
  which trades slower compilation for a smaller download. No size change
  may slow or grow the native compiler.
- **Build work.** Binaryen's output is cached by the linked bytes, tool version, features and
  passes, following [ccache's input-and-options key](https://ccache.dev/manual/latest.html#_how_ccache_works).
  A hit hashes and copies the current module, O(B) for B bytes, with one
  direct cache lookup and no scan of earlier builds. Cache files live
  under `CARGO_TARGET_DIR` and leave with target cleanup.
- **Attribution.** LLD's map and per-crate/function bytes describe the
  linked module before Binaryen. The artifact labels that stage and records
  final download raw/gzip bytes separately; merging changes function indices.
- **Granularity:** one compile is one call, within the page's 15 s run
  limit; no stepping scheduler splits it.
- **Incremental work** comes from the kept `MemoryStore`: Run after
  Check, or an edit, reuses every entry that did not change.
- **I/O:** none; the store lives in the worker, so a page reload
  compiles cold.
- **Restart:** a Stop or a request over 15 s terminates the worker
  (`compiler-client.ts`). The fresh worker costs a compile from the HTTP
  cache plus one cold compile, cheap enough to keep one worker.

## 5. What the Playground Lacks

1. **Script semantics.** A file without `main` runs as a script: its
   top-level statements run and print only what they print; a bare
   expression echoes nothing (unlike the REPL panel).
2. **Panic source lines.** Diagnostics keep their positions, but a
   runtime panic's report has no source position: its frames need
   `Output::positions`, which the session does not expose.
3. **Per-case test `timeout` for busy loops.** A case past its `timeout`
   while it waits is cut at its deadline; a body that never yields is
   cut only by the 15 s run limit. Snapshot and regression files live in
   memory for one run (`memoryFiles`).
4. **Formatting.** The playground has no Format button.

## 6. Exports

The nine hand-written exports carry `#[unsafe(no_mangle)]` in one
`exports` module of `hd_web`, the only module with
`#[allow(unsafe_code)]`. No wasm-bindgen. Its one pair of unsafe blocks is
`front_job` and `hd_ask`: JS calls the second inside the first, which lends
it the closure that answers a stage, and no safe type spans that call.

## Web Stages

The parser, the resolver and the checker, the optimizer, and the emitter with
the linker are the stages of one hd program (`selfhost/`,
`bin/page_stage.hd`). An instance is one of them: its first job names which.
This module's data holds the program, so the page downloads and versions one
file. A Wasm module
cannot run another, so the page does, through four imports:

- `hd_web.start_stage(frame, frame_len, at, len) -> instance` starts an
  instance of the module at `at` in the unpacked frame. The first call unpacks
  the frame and a module's first call compiles it, in the worker, which keeps
  both.
  A compile starts one instance of the front stage and keeps it to its end, so
  the parse of a file and what its unit's resolution reads stay in the stage.
  It keeps one of the optimizer too, which each of its bodies is a job of.
- `hd_web.run_job(instance, job, len) -> len` gives the instance its next
  job and returns the length of the answer. The stage waits for a job in
  `Page.next!()` (`selfhost/src/host.hd`).
- `hd_web.take_answer(output)` writes the answer into a buffer of that
  length: each column as its tag, element width, length and bytes, or why
  the stage failed, which is an internal error of the compiler.
- `hd_web.end_stage(instance)` drops the instance.

**Questions.** A job asks the compiler for a file's text or another unit's
interface while it runs. The page writes the question into the buffer that
`hd_ask_input` gives, `hd_ask` answers it inside the call of `run_job`, and
`hd_ask_output` is the answer's address. An answer never asks another.

**The editor.** A job that begins `lsp ` is the editor's
(`selfhost/src/lsp/page.hd`): the place of a hover or a completion in the text
to analyze, or what to show of the run's answer.

The module is held packed: `scripts/pack-stage.ts` drops the sections that
say where its code came from, which no page reads, and stores the rest in a
Zstandard frame whose window is the whole of it. gzip, which servers send the
page with, looks back only 32 KB, while a module repeats itself over its whole
length. The stages share code, such as the types', the TIR's and std's, so one
module of the three is 58 KB smaller in its frame than a module each.
A browser has no synchronous decoder of any wide-window format, and the
compiler asks for a stage in the middle of a call, so the page brings one of
4 KB, `fzstd`. It unpacks the frame in about 0.15 s, once, and keeps it, since
which stages a compile needs is not known before.

`host/stage.ts` is the stage's own host, the one an `hd` without Wasmtime
runs in Node (`startStage`). `src/stage.rs` reads the answer. The page's
optimizer and linker hold what a dev build runs alone, the only one the page
makes (`selfhost/src/opt/dev_builds.hd`).

## Web Unicode Normalization

The front stage checks identifiers with its own tables
(`selfhost/src/unicode/`). On wasm32, module-path checks use `hd_syntax`'s
installed NFC callback. The existing exports state installs it before
compiling. Native builds keep `unicode-normalization`; the web build's Rust
holds no Unicode normalization tables. Case-fold data remains in `hd_project`, and its NFC
step uses the same callback as the identifier predicate.

The `hd_web.nfc_utf8(input, input_len, output, capacity)` import
returns the required normalized UTF-8 length. A zero-capacity call queries
it; the caller allocates an owned Rust buffer, then calls again to fill
it. JS uses `String.prototype.normalize("NFC")`, writes only when the
buffer fits, and takes fresh memory views on every call. Rust verifies
the returned length and UTF-8 before taking the buffer as a String.
No input reference or memory view is retained across calls.

ASCII paths return before the callback.
`compiler-host.ts` supplies the same imports to workers, the synchronous
website syntax checker, and the smoke/REPL tests. Guest program imports
are unchanged. The web smoke checks ASCII host-call count, composed and
decomposed identifiers, raw identifiers, and module collisions; native
lexer/project tests retain the Rust-normalizer checks.
