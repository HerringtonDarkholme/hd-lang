# Compiler: The Playground on Wasm

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

How the website's playground compiles and runs hd in the browser. The compiler
there is one hd program, `selfhost/src/bin/page_stage.hd`. The general design is in
[docs/compiler/design-overview.md §2.1-§2.2](../../docs/compiler/design-overview.md)
and [docs/compiler/scheduler.md §6.2](../../docs/compiler/scheduler.md) (a run on
one thread).

## 1. Building It

`pnpm run build:web-compiler` (`tools/src/web_build.hd`) builds the page's compiler
with this checkout's `hd`, as `hd build --release --engine node --format wasm` does. No
Rust and no optimizer of Wasm but hd's own takes part. It is not one of the
stages of `selfhost/STAGES`: those are built with stage0, and nothing but the
page needs this one.

The program is the compiler in one process (`selfhost/src/unified`), with two
modules of its own in the place of the command's:

| Module | In a page | Why |
|---|---|---|
| `unified/stages.hd` | `lsp/web_stages.hd` | One thread, links whole programs, no linter, and the driver of §3.1. A browser's stack is small, so a source there chains fewer links (`grammar.limit.chain`) |
| `opt/builds.hd` | `opt/dev_builds.hd` | A page makes dev builds alone, so the optimizer of a release build is not in the download |

Nothing of it starts a thread, reads a file or a clock, or asks its host for
anything but the next job. The linker of a program leaves out what nothing
reaches, so the page's module has none of the code that does.

The build drops the sections that say where the module's code came from, which no
page reads, and writes four files to `assets/`: the compiler, std's sources, the
engine of property tests for that std, and `hd-std.json`, which names the three.
Each name has the SHA-256 of its file. So a page never loads a compiler with the
std of another build, and a browser may keep each file for ever.

The website's build writes the compiler as one Zstandard frame whose window is the
whole module (`served` of `host/web-build.ts`). gzip looks back only 32 KB, while a
module repeats itself over its whole length, since the code of a generic function is
there once for each type. gzip's file is 1.7 times as large. The worker unpacks the
frame with `fzstd`, 4 KB of code, since a browser has no decoder of its own.

## 2. How Std Reaches the Compiler

`std_files.hd` writes std's bundle beside its manifest
(`scripts/build-stages.sh`), without comments, tests and native-only sections.
The worker fetches it in parallel with the compiler and gives it as the first job.
`pkg.syntax.std_manifest.read_bundle` reads it; the bundle's own hash is its
identity in the keys of the cache.

## 3. The JS API and the Host

### 3.1 The Compiler's Jobs

An instance of the program is one worker's compiler. `pkg.lsp.web_page` holds what
stays between jobs: std, the entries of the cache, and the state of at most one
REPL session. Each compile is one run of the compiler on one thread, as a dev build.

**Jobs.** A page's Wasm cannot wait inside a call for what its caller has yet to
do, so the program suspends for each job in `Page.next!()`
(`selfhost/src/host.hd`), and `src/compiler-host.ts` wakes it with one and polls it
(`startStage` of `host/stage.ts`). The first job is the bundle of std. The last
byte of each after it says what it is:

| Last byte | Job | Answer |
|---|---|---|
| 0 | a request, in the wire format below | a status, JSON, each program, and the names of the modules that the run checked |
| 1 | the property engine's module for this std, which the web build asks for once | a status and the module |
| 2 | a module | a status and its text in the WebAssembly text format |

An empty job ends the program. An answer is columns, each a call of the host during
which it may read the program's memory.

**Failures.** A panic or a stack overflow is a trap, which ends the instance. The
host answers that job with a refusal that says why, and the next job starts
another instance: it has no entries and no REPL session, which the panel then
rebuilds from its journal.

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
  tests?: TestCase[];             // goal "test": PlannedCase of selfhost/src/driver/done.hd, in hd test's report order
}
```

- `run` is `Goal::Program { entry }`, over the library, the executables
  and the entry, as `hd run FILE` narrows a package. A file without
  `main` compiles as a script, whose top-level statements run as its
  init. One file outside the `src` layout is a single-file program.
  `check` is `Goal::Analyze`, which is `hd check`. `test` builds the
  programs `hd test` builds (`selfhost/src/modules/test_programs.hd`): the unit-test
  program, then each integration test file as its own `Goal::Tests`
  build.
- The WAT view compiles as `run`, then gives the program's bytes back to the
  compiler, whose printer (`selfhost/src/wat`) writes folded text. Its names are
  those of the name section that `selfhost/src/link` writes. `HD_WAT` has the same
  printer write flat text. It reads the module once and recurses on nothing, so its
  time is linear in the text and deep nesting takes no stack.
- `Root::of` of `selfhost/src/modules/paths.hd` maps `src/`, `tests/` and `tasks/` paths, so
  playground paths pass through unchanged.
- Diagnostics are those of `pkg.driver.done.reports`, the shape the
  CLI's JSON output uses, with end positions.
- The cache is in memory and no page writes it anywhere. It has two turns of
  entries: a request that finds one in the older turn moves it to the newer, and
  when the newer has 32 MiB (`FRESH_BYTES`), the older one goes. So what the
  last requests used stays, and an edit never starts cold.

**Wire format** (`selfhost/src/lsp/web_wire.hd` and `selfhost/src/lsp/web_session.hd`,
which decode each goal's fields and format its JSON answer). Requests are LEB128 length-prefixed UTF-8: the file count,
then path and text pairs, then the entry, then a goal byte (0 run,
1 check, 2 test, 4 repl start, 5 repl input, 6 repl outcome,
7 repl rebuild input, 8 hover, 9 completion, 10 completion resolve,
11 parse),
then the goal's own fields. A response is JSON text, and
the program's bytes beside it.

**Hover** (goal 8) takes the playground's files, the hovered file as the
entry, then its 0-based line and UTF-16 character, and answers
`{"hover":M}`: `hd lsp`'s hover Markdown, or `null` at no name
(`selfhost/src/lsp/web_session.hd`,
[language-server.md](../../docs/compiler/language-server.md#4-the-playground)).
**Completion** (goal 9) takes the same fields and answers
`{"completion":[{"label","kind","detail","key"}]}`, sorted by label.
**Resolve** (goal 10) takes the two numbers of an item's key, and answers its
documentation. **Parse**
(goal 11) takes one file and answers the parser's diagnostics as a
compile does, without std or a check: the website asks it of every
fenced block, to know which are hd.

**REPL goals** drive one REPL session per worker
(`handle_repl_start`, `handle_repl_input` and `handle_repl_outcome` in
`selfhost/src/lsp/web_session.hd`). Each request builds or settles one module; JS links it.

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

**Worker.** `website/playground/src/worker.ts` runs the compiler (`compiler-host.ts`);
`project-runner.ts` turns a compile into a `RunResult` with
`RunDiagnostic`s; `compiler-wire.ts` encodes requests; the `repl-*.ts`
files drive the REPL panel.

### 3.2 Running the Output

The output follows `hd_host_abi` (crates/hd_host/DESIGN.md §17):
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
  `ConsoleInput`; `hd_command/src/node.rs` embeds it, and
  `selfhost/src/unified/node.hd` starts it.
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
(`selfhost/src/command/denied.hd`).

The output uses scalar Wasm, linear memories and a function table. The
browser must support the emitted multi-memory and multi-value features.

## 4. Cost Model

- **Size.** `website/test/web-compiler-smoke.ts` gates the compiler as it is
  served, and records each raise and its cause.
- **Start.** A worker compiles the module and hashes std once. The first
  check after it also checks the modules of std that the program reaches.
- **Granularity:** one compile is one call, within the page's 15 s run
  limit; no stepping scheduler splits it.
- **Incremental work** comes from the cache: Run after Check, or an edit, reuses
  every entry that did not change. An edit of one body checks its module alone.
- **Memory:** the entries of the last requests, at most 64 MiB, std's texts, and
  for a REPL session what each input that stays in it left. What a run puts aside
  goes when it ends. `test/compiler.test.ts` holds a hundred edits and a
  hundred inputs to that.
- **I/O:** none; the cache lives in the worker, so a page reload
  compiles cold.
- **Restart:** a Stop or a request over 15 s terminates the worker
  (`compiler-client.ts`). The fresh worker costs a compile from the HTTP
  cache plus one cold compile, cheap enough to keep one worker.

## 5. What the Playground Lacks

1. **Script semantics.** A file without `main` runs as a script: its
   top-level statements run and print only what they print; a bare
   expression echoes nothing (unlike the REPL panel).
2. **Panic source lines.** Diagnostics keep their positions, but a
   runtime panic's report has no source position: its frames need the
   program's table of positions, which the page does not ask for.
3. **Per-case test `timeout` for busy loops.** A case past its `timeout`
   while it waits is cut at its deadline; a body that never yields is
   cut only by the 15 s run limit. Snapshot and regression files live in
   memory for one run (`memoryFiles`).
4. **Formatting.** The playground has no Format button.
