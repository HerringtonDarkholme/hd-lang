# Command Flows

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

## 7. Command Flows

### 7.1 `hd check` (Package Mode)

1. Find the package or workspace ([Package Mode](../../spec/cli/command-line.md#package-mode)).
   Parse `hd.toml`, select dependency versions, verify `hd.sum`, and
   fetch what is missing ([Fetching](../../spec/cli/command-line.md#fetching)).
   A manifest error is reported here and stops the run, before any cache
   lookup. `hd --version` and `hd help` return before any of this.
2. Open the session: `toolchain_key` and the disk store. The thread pool
   is used when the thread count is above 1, and `hd check` creates no
   Wasm engine.
3. Read and skim every source file; build the module graph and its units
   from the skims' use lists.
4. Bottom-up over units: read the unit's row of its source set's
   record, compute `iface_key` from its read list, and on a miss parse
   the unit's files and run `UnitIface`.
5. For each module, compute `check_key`; on a hit take its result, on a
   miss parse it and run M1 to M3.
6. Run `HeaderCheck` per unit, and the jobs that judge several modules
   together (`Together`), each looked up by its key first.
7. Print diagnostics in content order once every task that can add one
   is done (§6.5). A clean check prints `check result: ok.`; a default
   check with diagnostics needs no summary. `--summary`
   prints one line per severity, file and code instead, in path then
   code order. `--max-errors N` stops printing after the Nth error;
   the counts and the exit status still cover everything. Eviction, if a
   shard is over budget, runs when the store is dropped (§5.7).

Touched: `iface`, `parse`, `check` and `graph` entries. Dependency
bodies are never parsed: interfaces come from syntax alone.

A warm run reads only the source files that changed (§5.5 of
docs/compiler/cache.md). A warm run with no change replays its kept
report instead: the key is `disk::Program::key`, all that the program is
made of, with the scope, the FILE, the flags of `hd lint` and the program `hd`;
one lookup, no doc-test skim, source-allow parse, rendered docs or build. A report holding an internal or command-line error is not
stored.

### 7.2 `hd check FILE`

The driver checks FILE's module, its doc tests and the modules they use,
deeply (`check_roots` of a `DriverReq`). It builds the
interfaces of their closures' units, including all modules of each unit.
The overlaps of units that do not name each other are found over those
interfaces. `selfhost/src/command/check_plan.hd` keeps the reports of the
reached modules.

A FILE under no root is a single-file program
([`cli.package.no-root`](../../spec/cli/command-line.md#r-cli.package.no-root)):
one module, std only, no manifest.

### 7.3 `hd test`

`selfhost/src/command/test.hd` reads the command line, chooses the cases,
judges and reports them. It asks the driver for the plan and the runs
(`test_cmd.rs`, "What `hd test` asks" below).

1. Check with test code: `tests:` blocks, test modules, integration test
   programs (each its own root over the package's public interfaces,
   [`module.test.integration.view`](../../spec/lang/10-modules.md#r-module.test.integration.view)),
   and doc tests.
2. On errors, print them and stop with status 101.
3. Build the **test plan** (`Plan` of `command/test_jobs.hd`): the list of
   test programs and their cases. One unit-test program per package,
   holding every module's `tests:` cases and every integration test
   file's, with an init export per module (§19.1), built as chunks when
   the suite is large enough (§19.1 Chunks); one program per doc test.
   Registration names are string literals
   ([Registration Calls](../../spec/lang/10-modules.md#registration-calls)),
   so the checker lists each program's cases without running anything.
   Only the row count of an `it_each` case is learned at run time.
   `--filter` is applied to this list.
4. Build and run the plan. The package's executables are built first
   ([`cli.test.builds-executables`](../../spec/cli/command-line.md#r-cli.test.builds-executables)).
   §20.1 continues this flow.

### 7.4 `hd test --affected`

Each **case group** has a record of the fingerprint of the last run in
which every case of that group ran and passed. A case group is one
module's unit cases and doc tests, or one integration test file. With
one unit-test program per package (§19.1), a program-wide fingerprint
would rerun every unit test after any edit, so the fingerprint is per
group.

`selfhost/src/command/test_records.hd` stores records in
`build/test-records`, one file per program id. A fingerprint hashes the source text of reached files,
plus the `hd` binary and engine, environment variables, manifests and
dependency set, executables a test may start, and data files it may read
(`cli.test.fingerprint`). A comment edit therefore reruns the affected
tests.

1. Check with test code as `hd test` does, and list the cases without
   linking any (`Goal::Tests` without `link`). What a fingerprint holds is
   known then: the files that each group reaches, and, from the rows of its
   cases, whether it reads the environment, reads files or starts a program.
   The list is kept in the cache, so a run with nothing changed reads that
   alone.
2. Select each case group whose fingerprint differs from its record or
   has no record. A group that failed, or ran only partly under a filter,
   has no record, so it is selected until it passes in full.
3. Build the package's unit-test program filtered to the selected
   groups' cases, as `--filter` does (§19.1), plus the selected
   integration programs, and run them. After the run, write a record for
   each group that ran in full and passed, and remove the record of each
   group that failed.

Removed modules need no old graph edges: the fingerprint of every group
that reached them changes.

### 7.5 `hd run`, `hd build`

- **`hd run [NAME]`:** check the package without test code, then build
  the chosen executable's entry module from its reachable items and run
  it under the default profile.
- **`hd build`:** check the whole package. On errors, stop. Otherwise
  write `build/debug/NAME.wasm` per executable, or a standalone executable at
  `build/release/NAME` (`NAME.exe` on Windows) with `--release` on `native`.
- **A library-only package**: `hd build` checks it and writes only its
  cache entries. It writes no `.wasm` file.
- **A script**: an entry module with top-level statements and no `main`
  runs its module initialization as the whole entry behavior
  (`Goal.Script` of `selfhost/src/mono/starts.hd`).
- **A FILE with no `hd.toml` above it is a one-file program**
  ([`cli.file.run`](../../spec/cli/command-line.md#r-cli.file.run)):
  only FILE is its source, not its siblings.

§20.2 to §20.4 continue these flows.

### 7.6 `hd fmt`, `hd check --fix`, `hd lint --fix`

**`hd fmt`** (`selfhost/src/command/fmt.hd`). Per file, one after another (`--jobs` is
accepted and ignored):

1. Full parse. A file with a syntax error is not formatted; its first
   syntax error is printed.
2. Lower the green tree to a Wadler-style document and print it within
   the line width (`selfhost/src/fmt`). Comments are trivia in gaps and are
   kept.
3. Write changed files. `--check` lists files that would change.

No type checking and no cache entries. On std and every fixture,
`selfhost/src/bin/format.hd` checks that formatting keeps the tree and the
comments and that a second run changes nothing (`selfhost/src/fmt/verify.hd`).

**`hd lint`** (`selfhost/src/command/check_plan.hd`, `asked.rs` `"driver-batch"`) is `hd
check` with levels. The package is checked first; what has an error is not
linted. Then:

1. The program gives the package's levels: its `[lint]` table, under the
   command's flags.
2. The package is checked with the linter in the check itself: the job that
   checks a root module also finds what the linter says of it, from the tree,
   the types and the declarations it already holds
   (`selfhost/src/check/linted.hd`). Nothing is checked twice and no facts
   leave the instance. The findings, before any level, are cached under the
   module's Check key.
3. The program judges all findings at once (`selfhost/src/lint/policy.hd`): the
   levels, then the `# lint-allow:` comments of the selected files.

A module costs its text and its own items, and one lookup per name it asks
about; the unit's derives are indexed once per unit. The modules are linted
in parallel, as they are checked.

**Reporting** (`selfhost/src/command/report.hd`, `selfhost.rs`). Commands
format diagnostics and JSON summaries directly in `hd`
(`selfhost/src/diag/render.hd`). Once a user's program has ended (`asked/run.rs`), `hd`
starts again as `hd --epilogue` (`selfhost/src/command/epilogue.hd`) for what is left
to say: a panic's frames, an error of `hd` itself, the `--format json` summary, and the
profile of `--profile`, which the engine only took samples for. A normal run has none of
them, and never starts it, and every diagnostic and summary shares one wording.

**Where the programs' images are** (`selfhost.rs`). `hd` keeps the image of
each hd program it runs in `selfhost/` of the cache directory, one file per
program and version. A cache changes no command's result
(`cli.cache.obj.derived`), so when it takes no file, the command warns once,
keeps its images in a new folder of the system's temporary directory that
only its user can open, and removes that folder when it ends. A folder
serves both engines: Node reads a module only from a file. A use marks an
image with its time, at most once an hour, and a command that makes an image
removes those that nothing has used for five days, as Go's build cache does:
each version of `hd` makes images of its own. `hd clean --cache` runs from that
temporary folder too: its image would else be the one entry of the cache that
it empties, and Windows removes no file that runs.

A release holds the images too, in `stages/` of the `lib/` beside `hd`, and there `hd`
makes none: making them was 8.5 of the 9.2 seconds of a first `hd FILE` (4
cores). The release's own `hd` writes `hd-stages.manifest` and the `.native`
images (with no `.wasm` stage files) with `hd --stage-images DIR`,
and the smoke test of the archive fails when a command made one. An image is for
a level of processors, not for the machine that made it
(`hd_host/src/precompiled.rs`, `FEATURES`), so its key is the same on a
user's machine. One without that level and a run under `HD_WORK` find no image
of their key and compile metered or host-specific images from `.wasm` modules,
so they need `HD_STAGES` pointing at a folder with the `.wasm` files (such as a
checkout's `target/stages`). `cargo install hd-lang` makes the
images in its build script and keeps them (and `hd-stages.manifest`, with no
`.wasm` files on native host builds) in `$HD_HOME/stages/`
(`crates/hd-lang/build.rs`).
rustc and Go ship a compiler that is ready to run too; hd keeps the images
beside the program, not in it, since a mapped file costs a run only the pages
that it touches.  The image of the program `hd`, which has the compiler in itself,
is 47 MB, and those of the others are 2.3 MB.

**The program `hd`** (`launcher.rs`, #3384). The commands that are written in
hd are one program, a module per command in `selfhost/src/command`, and `hd`
starts it as `hd run` starts a program, on `native` in this process, on every
build. That is `selfhost/src/bin/hd_native.hd`, which has the compiler in itself
and keeps its heap in the system's memory (`hd_program::HD`). Its module holds
it in the low-level IR, and the engine's code of it is an image like a stage's.
It counts its work for `HD_WORK` (`pkg.unified.trace`), and then its image counts
the instructions that it runs. Its files,
processes, clock and terminal are std's traits. What std has no name for is the
one host trait `host.Launcher`: this toolchain's version, lock files that an
`hd` of another version sees too, and the runs of programs. The program loads every package itself and hands it to the
compiler, which asks the disk for the listed files alone; a job may ask the
program something while it runs (`asked.rs`). The
launcher answers it and decides nothing. A wait for a lock takes a thread, so it
stops one task of the program alone. Go's `go` command and Zig's `zig` are one program in
their own language too, but need no launcher, since they compile to native
code; this one goes when `hd` does (piece 21 of #3384).

**Its workers** (`launcher/native/crew.rs`, `selfhost/src/command/crew.hd`). A
command that computes on several cores (`cli.jobs`) has more instances of the
program do it, each on a thread and with a memory of its own. The command's
instance alone reads, writes and prints: `Crew.run!` sends a worker a value and
the name of a function, `Work`, and gets the function's value back. A worker
starts with its first job and runs the program with the command line
`--worker`, so it may keep what it made for the jobs after. A crew of one calls
the function in the command's instance, and no value is encoded. A worker that
ends reports why, and its job's caller gets an error. Go compiles packages in
separate processes that read each other's export data; these are the same idea
in one process. Threads on one heap would copy nothing, but no closure that
crosses to a thread or a worker of std may read a top-level `let`, which every
public constant is ([`fn.crossing.global`](../../spec/lang/07-functions.md#r-fn.crossing.global)).
`hd fmt` was the first to have workers. On the 14 MB of `selfhost/` it takes
1.6 s with one job, 0.88 s with two and 0.54 s with four, on 4 cores.

**What it asks of the compiler** (`asked.rs`, `asked/`,
`selfhost/src/command/compile.hd`). Each compile is one job for the driver,
`"driver"`, or several that may wait for each other, `"driver-batch"`. A job
names the source sets that it reads, which `"sets"` and `"single"` registered,
and holds the request (`CmdReq`, `selfhost/src/driver/request.hd`), which the
launcher hands on unread but for the target: that chooses the stages. The
driver's answer has one form for every mode: a byte that says whether there is
a result, then that or its reports. The reports have the form of
`selfhost/src/diag/record.hd`. A run that stops with no report is a report of a
bug, so no command ends without saying why. The Wasm of a build never enters the
program: the launcher keeps it in a table (`asked/build.rs`, `test_cmd.rs`) and
gives its number. The program reads the command line, words the report and picks
the exit status.
The compiler runs on a thread with a pool worker's stack, and the program's
other tasks run on. Its new cache entries reach the disk when the program has
ended, so after the report (`publish_last`). A check with nothing to do takes
5 ms longer than when the command was in Rust, the start of the program: 26 ms
in place of 21 for a package of one file, in a development build.

**What `hd check` asks** (`asked.rs` `"driver-batch"`,
`selfhost/src/command/check_jobs.hd`). The program decides which files a check
covers and in which roles, and one job looks for a kept report of each package.
The next runs the roles that have none, on `cli.jobs` threads, and gives what
the compiler found, with the texts, the findings of the linter and what the
links of the documentation need, when the role asks for them. The program
narrows that to FILE, applies the levels and the comments, moves the reports of
doc tests to their sources, joins those of two roles, and has the last job keep
the report.

**What `hd test` asks** (`test_cmd.rs`, `asked.rs`,
`selfhost/src/command/test_jobs.hd`). The program asks which test programs a
package has (`CMD_TEST_PROGRAMS`), then builds each (`CMD_TEST_PROGRAM`). The
Wasm stays in `test_cmd.rs`, which holds that of the last package built and
makes the table of the lines of its panics when a case fails (`"test frames"`).
The plan and its programs are kept in the forms that this `hd` writes. Their key
has the hash of `hd` and that of the stages (`test_plan.hd` `place_of`), so a
later `hd` with other forms looks for other entries and never reads them. Go and
Bazel key an action by its tool in the same way.

**The run of the test cases** (`test_run.rs`, `test_run/in_process.rs`,
`selfhost/src/command/{test_run,test_bodies,node,limits}.hd`). The program says for each
case what it may do and which programs it may start. For `native` a job holds
that, and the cases run on `cli.jobs` threads. The state of each case is the
program's: a thread asks it for the rows of a table, the next cases of a
property, a snapshot's comparison and a directory, and the next `tested` job
hands on the answers. That job looks for the next question for a moment before
it sleeps, as one comes within microseconds of an answer. For Node the program writes it as JSON in a directory of
the run, adds the modules there and starts one process (`unified/node.hd`), whose
lines come back as they are. Either job returns at once. After it, each `tested` job waits for a result
and gives every result that is there, so a slow case holds back no line of
those before it, and a thousand short ones take a few jobs and not a thousand.
The program judges the results, prints them in order, keeps the records of
`--affected` and rewrites snapshots. Node's own runner and Vitest stream the
events of their workers to a reporter so too; they push each event, where a
job that takes all that wait needs no second channel between the program and
its launcher.

**Running and installing** (`selfhost/src/command/{build,run,resume,install}.hd`).
These read the command line, choose the package, the program, the engine, the
grants and the time limit, and refuse what cannot run. They word every message
and pick the status. They resolve what the program may do
(`command/limits.hd`): the package's table, the flags, and the real path of
each path entry, which one job looks up for all. For Node they also write the
directory of the run (`command/node.hd`): the module, the glue of its host
traits and its configuration. It then starts Node (`native/child.hd`), hands its
signals on, waits for its end, says that, and removes the directory. `hd` stays in memory
meanwhile; most of that is its code, which the system can drop. Node dies with `hd`: on
Linux by the parent's death signal, which `hd --owned` asks for before it becomes Node
(`node/owned.rs`), and on macOS by a pipe that it watches. Windows needs a Job for
that, so there Rust starts Node (`node/windows.rs`). What Rust keeps is a job each: a module's compile, its
image, its write, a run on an engine, the C libraries that a module needs, the
hash of a file, and a durable run's record. A module stays in Rust under a
number from its compile to its run, so no program byte crosses twice. `hd install`
reads and writes its registry, launchers and payloads through std's traits.

**Fixing** (`selfhost/src/command/check.hd`, `cli.check.fix.*`,
`cli.lint.fix.*`). `selfhost/src/diag/fix.hd` picks the fix-its and runs the
rounds. Each check is one job for the compiler, with only the texts that
changed. `hd check --fix` and `hd lint --fix` are package mode only; they take
no FILE, no `-p` and no `--format`, as the Commands table and
`cli.json.commands` leave them out.

1. Read every source file and the package manifest once. Checks run in memory: a
   tried state's texts go to the driver with the check's job (`asked.rs`),
   and nothing is written until the end.
2. Check every entry as `hd check --all` does. Lint fixing reruns the same
   explicit lint policy and admits only rules whose edit is proven
   behavior-preserving: `redundant-let-mut`.
3. Of each diagnostic, in output order, take its first `Exact` fix-it
   whose edits fit package source files, or a missing-capability fix
   that inserts grants into `hd.toml`. An overlapping edit waits
   (`cli.check.fix.overlap`); the taken edits are counted by file and
   start in a Fenwick tree, so each test is O(log n), and a fix-it whose own edits
   overlap is not taken. Other manifest fixes, dependencies and `std` are
   never edited. Capability fixes insert all missing grants together, so
   the round bound does not limit how many capabilities can be listed.
4. Apply the round's fix-its together and check again. The round is safe
   when no diagnostic key (code, severity, file, message) occurs more
   often than before; positions are not in the key, since edits move
   them. When it is not safe, try each half in output order on top of
   the fix-its kept, and split a half that adds a diagnostic again, down
   to one fix-it, which is rejected. So an added diagnostic is charged to
   the fix-it that brought it, and k unsafe fix-its among n cost
   O(k log n) checks. A rejected fix-it is skipped in later rounds, which
   lets one it overlapped have its turn.
5. Repeat with the last check, at most 3 rounds (`cli.check.fix.rounds`).
6. Write each changed file through a temporary file and a rename, unless
   it changed on disk meanwhile. Print each change (`fixed: FILE:L:C:
   CODE: MESSAGE`), the diagnostics of the last check, and the command's result
   with the counts, all on standard error. Status 101 when an error
   remains (`cli.check.fix.status`).

Stage-A diagnostics are re-emitted from interface rows on a warm run, so
those rows keep the fix-its too, anchored like their diagnostics:
each edit is an anchor of its first token plus byte distances from it.

### 7.7 `hd doc`

- **Whole package** (`selfhost/src/command/doc.hd`): check the package as
  `hd check` does; when that reports no error, write its pages, HTML and
  Markdown together (`selfhost/src/doc`). The driver does two jobs for it
  (`asked.rs`): the check, whose answer has the files, the units'
  interfaces and the scopes, and the check of the examples. The first is a
  `"driver-batch"` role (`CMD_CHECK_ROLE`), or for std a `"driver"` call with
  `F_STD_AS_ROOT`; the second is a `"driver"` call with `CMD_IDE_ANALYZE`. The page
  templates are those of `doc-ui/`, whose [DESIGN.md](doc-ui/DESIGN.md)
  specifies the pages. The program reads the sources and each included file.
- **`hd doc NAME`:** check the package the same way, then print one item,
  module or standard library entry to standard output and write no file.

`hd doc` runs the full check, not interfaces alone, because `cli.doc.*`
asks for it.

### 7.8 The REPL

`hd` with no arguments on a terminal opens the REPL
(`selfhost/src/command/repl.hd`). The
terminal REPL runs on `native`; a scripted session (`hd --repl FILE`)
takes `--engine` and also runs on Node (`cli.repl.script.engine`). Its
rules are `selfhost/src/lsp/repl.hd`, which says what to read, build and run
next. `repl.rs` holds the session, on a thread of its own, and `prompt.rs` the
terminal's line editor. Where `hd` compiles in its own process
(`src/bin/hd_native.hd`) `selfhost/src/unified/repl_desk.hd` has the sources,
the builds and what each leaves, and `repl.rs` runs what the job `guest` hands
it.

1. In package mode the session acts as code inside `src/lib.hd`
   ([`cli.repl.package.lib`](../../spec/cli/command-line.md#r-cli.repl.package.lib)):
   the driver adds `lib.hd`'s private items to each input's scope.
2. Each input is a synthetic file `repl#n` in unit `src`, built with
   `Goal::ReplInput`. Its scope is `lib.hd`'s scope, the uses of every
   earlier input, and the earlier inputs' top-level bindings with their
   fixed types
   ([`cli.repl.input-types`](../../spec/cli/command-line.md#r-cli.repl.input-types)).
3. A session thread with a guest-sized stack owns the engine's session
   (`NativeSession`, or the Node session). The main thread reads
   inputs and, on Ctrl-C, stops an input that computes or cancels one
   that waits on the host (`cli.repl.stop`, `cli.repl.cancel`).
4. Each input builds a linked module importing the initialized storage
   and functions of earlier inputs. Only its numbered `hd.init.N` and
   `hd.poll.N` entries run live. The build checks and owns that input
   alone (`repl_from` is its own number): the earlier
   inputs' interfaces and checked entries come from the session
   (`selfhost/src/driver/session.hd`), so an input's build and the memory it leaves
   do not grow with the inputs before it. A completed outcome commits the new
   compiler ABI. A panic keeps its mutations and code, with its declarations
   hidden from later inputs (`repl_failed`); a stop or cancel
   commits neither code nor bindings, and the next input restores the last
   completed boundary.
5. `:reload` reads the package from disk and compiles a fresh linked base
   for the longest checking prefix. It replays recorded host results,
   drops the first divergent input and its suffix, and adopts a base for
   exactly the surviving inputs (`cli.repl.rebuild.prefix`).
6. When the active journal exceeds its threshold, the runtime snapshots
   completed memory/global state and archives the call rows. Ordinary
   continuation imports the initialized epochs without replay; historical
   results remain available for reload (`cli.repl.checkpoint.history`).

### 7.9 The Playground

```text
 page (main thread)          compiler worker (page_stage.hd)  run worker (JS host)
 ──────────────────          ─────────────────────────────    ────────────────────
 editor ─ "check" / "run" ─► one run of the compiler, on one thread
                             ◄── diagnostics JSON, built Wasm
 "run" ──────────────────────────────────────────────────────► instantiate on V8
                                                                with host/web.ts
 console, http ◄────────────────────────────────────────────── host calls
 "stop" / 15 s ──────────────────────────────────────────────► terminate the run
                                                                worker only
```

1. The compiler worker loads the compiler's Wasm and the separate std bundle
   in parallel, then initializes std once (website/playground/DESIGN.md).
2. Each request sends every file; the compiler keeps its entries in memory, so
   unchanged ones are reused.
3. "Run" hands the built Wasm bytes to a separate program worker, which
   instantiates them with the JS host. Stopping or timing out a program
   terminates that worker only, so the compiler's warm state survives.
   The compiler worker answers Run and Test with what it built
   (`compileProject`, website/playground/src/project-runner.ts), and the
   page's client hands that to `run-worker.ts`. A Stop or the run limit
   during a compile still restarts the compiler worker.

### 7.10 Build Profiles: What Release Changes

Every rule in `spec/` that differs by build mode already says what
release does, so the compiler needs no spec decision. The full table:

| Rule | Debug / test | Release |
| --- | --- | --- |
| `types.arith.checked` / `types.arith.release` | `+`, `-`, `*`, `**`, unary `-` overflow panics (`integer-overflow`) | wraps two's complement |
| `types.arith.failure`, `types.arith.shift-count.debug` / `shift-count.release` | invalid shift panics (`invalid-shift`) | count masked to the value width |
| `types.arith.always` (division by zero, `MIN / -1`, OOB index, conversions, `checked_*`/`wrapping_*`/`saturating_*`) | same in every build | same in every build |
| `expr.arith.int.checked` | defers to `types.arith.checked` | defers to `types.arith.release` |
| `flow.for.range.from-overflow` | panics, as `a + 1` does | wraps, as `a + 1` does |
| `flow.panic.sources` | summary: overflow and invalid shifts panic in debug/test only | same summary |
| `module.dbg.release` / `release.debug-build` | `dbg` accepted, no warning | `dbg` is an error (`dbg-in-release`) |
| `module.test.code`, `cli.check.default`, `cli.check.tests` | test code compiles only in test builds (`hd test`); `hd check` skips it unless `--tests` | same: release builds compile executables/library, no test code |
| `cli.profile.default` / `release` / `release.file` | `hd FILE/run/build/test`, REPL: debug (checked) | `--release` on `hd FILE/run/build`: wrapping profile |
| `cli.profile.test` / `test.release` | `hd test`: always checked; `--release` keeps checks, selects pipeline only | n/a (test stays checked) |
| `cli.profile.release.source-commands` | — | only `hd FILE.hd/run/build/test` take `--release` |
| `cli.profile.pipeline.*` | dev pipeline (fast builds) | optimized pipeline; unobservable except speed, memory, stack/heap depth, backtraces |
| `cli.build.output.artifact` | `build/debug/` | `build/release/` |
| `types.generic.instantiation-depth` / `cli.build.depth-error` | `instantiation-too-deep`: limit is implementation-defined, same in every build | same in every build |

### 7.11 `hd lsp`

`selfhost/src/command/lsp.hd` reads standard input, and asks `asked.rs` for
one run of the driver per question
([language-server.md](../../docs/compiler/language-server.md),
[`cli.lsp.*`](../../spec/cli/command-line.md#language-server)).

1. A message is answered before the next is read, so each is handled in the
   order it came.
2. A document's project is chosen as `hd check FILE` chooses it: the
   package that holds it under a root, else the file alone.
3. A request loads the project from the disk, as `hd check` does, and
   runs `Goal::CheckTests` over an overlay of the open documents' text
   (`selfhost/src/unified/package_sources.hd`) with the open documents as check roots and the
   request's position as the driver's query. What it
   computed is published on a thread after the run. The
   next request reads from memory what this one read or wrote (`Recent`).

## 20. Command Flows Completed

Programs run on one of two engines (`engine.rs`): Node with the JS host
(`host/*.ts`), or hd's own, `native`, in process
(`engine/in_process.rs`, `test_run/in_process.rs`). `--engine NAME` picks
one, else `HD_ENGINE`, else the compiler build's default. The shipped binary
(`--profile dist --features dist`) defaults to `native`;
developer and test builds default to Node. A package host trait selects
Node before startup unless the engine flag explicitly names `native`,
which needs an embedding Rust program with a native provider.

### 20.1 `hd test`

Continuing §7.3 at step 4:

1. Build the executables in the test profile, then the test programs
   (§19.1).
2. Refuse a program whose import list needs a totally denied trait, with
   status 101 ([`cli.cap.total.test`](../../spec/cli/command-line.md#r-cli.cap.total.test)).
3. List cases, apply `--filter` (§19.2). `hd test FILE` with no case, or
   a filter that matches nothing in FILE, is an error.
4. Run the cases (§19.3) on `--jobs` workers, stream results in content
   order through the release cursor, print the summary, and update the
   `--affected` records.
5. Exit 0 when every case passed, 1 when one failed, 101 when `hd` itself
   failed.

### 20.2 `hd run` And `hd FILE`

1. Check (§7.5), build the program in the dev pipeline, or with
   `--release` in the optimized pipeline and the release profile, and
   make its image in process, which takes each function's machine code
   from the program's `clpack` entry when an earlier run compiled it
   (docs/compiler/engines-and-test-runner.md §18.2), so a warm run
   of the same module translates and compiles none, and a run after an
   edit only what changed. This describes the
   portable-Wasm path. Built native release artifacts instead map the
   precompiled image without reading Wasm (§20.3); their unsafe
   loading contract is confined to the native-artifact boundary.
2. Read the import list; refuse a totally denied need with status 101.
3. Instantiate with the default profile's providers and the grant.
4. Call `hd.init`, then drive `hd.poll` and the reactor (§14.4).
5. Exit with the program's status: the entry's `ExitCode`, 1 for an
   `.Err`, or the profile's panic status.

Under `--durable` (`selfhost/src/command/durable_run.hd`, `asked/durable.rs`), step 3 first publishes the run
under the package's `.hd/runs`, or the working directory's outside a
package (`selfhost/src/durable/runs.hd`): the module's bytes, the resolved grant, the
arguments, the working directory, the time limit, and the identities of
the selected package providers with the entry whose loading selected
them.
`hd` prints the run's id, and its program stays while the guest runs: it holds
the lock and journals each call, a package provider's included
(`asked/talk.rs`, `selfhost/src/command/serving.hd`).
A durable run needs `native` and the portable module. `hd resume` opens
a stopped run, selects its providers again from the pinned package and
checks their identities, enters its pinned directory, and runs its
pinned module with its pinned configuration; only `--time-limit`
replaces the pinned limit.

### 20.3 `hd build`

- Dev, Node, and explicit `--format wasm` builds write portable Wasm to
  `build/{debug,release}/NAME.wasm`, or `files/STEM.wasm` for `hd build FILE`.
  Release builds for `native` instead write standalone executables at
  `build/release/NAME` (`NAME.exe` on Windows) or `files/STEM`, bundling
  `hd-runtime` (or, for a program that imports no `Http`, `HttpServer` or
  `Net`, the smaller `hd-runtime-offline`, which a release for Linux has as a
  static executable, so a program with a C provider gets `hd-runtime` there), the `.native` image, resolved grants, and the lazy `frames`
  panic formatter (`selfhost/src/native/executable.hd`, and
  `selfhost/src/unified/executables.hd` for what goes in); `--format native` writes a bare `.native` image in either
  profile. Matching source, manifest, config, toolchain and engine keys permit
  reuse without recompilation or repacking.
- Native images include the metadata needed for imports, exports and source
  positions. Publication replaces the file atomically, preserving existing
  mappings; direct execution loads the open image without copying its code.
- A library-only package writes no `.wasm` (§7.5).
- No grant is written into the module
  ([`cli.cap.build`](../../spec/cli/command-line.md#r-cli.cap.build)).

### 20.4 `hd app.wasm`

1. Validate the bytes and check that every import is in the ABI table.
   Otherwise the module was not built by `hd`: status 101 with the
   unknown import named.
2. The grant comes from `--cap` flags alone; refuse totally denied needs.
3. Run as in §20.2.

### 20.5 The REPL

- A native session retains linked instances in one `Store` of the engine;
  a Node session retains the equivalent JS instances. Each checked input
  imports earlier initialized code and storage instead of rebuilding its
  values. Checkpoints retain the latest memory/global image and the
  archived results needed for historical reload.
- Each input runs once: its init function evaluates its statements and
  prints an expression input's value with its type
  ([`cli.repl.value`](../../spec/cli/command-line.md#r-cli.repl.value)).
  Host calls are never repeated
  ([`cli.repl.host.once`](../../spec/cli/command-line.md#r-cli.repl.host.once));
  a rebuild serves them from the journal.
- An input that fails to build, panics or is stopped adds no binding and
  no declaration to the session (`cli.repl.panic.binding`,
  `cli.repl.panic.declarations`). A panicking input's changes to earlier
  bindings and its host calls remain (`cli.repl.panic.mutations`).

### 20.6 The Playground

Continuing §7.9:

1. "Run" in the compiler worker: check, then `Collect` and `Link` on
   its one thread. Its cache holds `check`
   and `link` entries, so a second run with no edit reads the linked
   module.
2. Browser providers (`host/web.ts` over `host/core.ts`): `Console` to
   the page, `Clock`, `Random` and `Args` from the core, `Workers` on a
   browser `Worker`, same-origin `Http` as a synchronous
   `XMLHttpRequest`, `TestRunner.temp_dir`, and test snapshot files in
   memory for one run. Every other platform trait is unbound, and a
   module that imports one is refused before it starts.
3. A panic shows the category and message.
