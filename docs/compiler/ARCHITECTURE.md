# Compiler Architecture

A code map of the compiler and its Rust hosts, in the style of rust-analyzer's
`architecture.md`: where things live and which rules hold across crates.
The crates are in [`crates/`](../../crates); [`crates/README.md`](../../crates/README.md)
covers building, testing and the disk cache. The [specification](../../spec/README.md)
defines the language; when this map or a design doc disagrees with the code
or the spec, the code and the spec win.

## Pipeline

The driver (`selfhost/src/driver`), on the host that `hd_driver` gives it, runs
one task graph per package. Each source file is skimmed
for its imports and header, and parsed on demand into a green tree
(`hd_base::syntax`). `selfhost/src/modules` maps files to modules, units and packages.
The front stage's resolver (`selfhost/src/resolve`) builds each unit's
interface: names, signatures, impl tables and content hashes, whose bytes the
host keeps. The checker (hd code in `selfhost/src/check`) checks each module's bodies against
those interfaces and emits one typed IR (TIR, `selfhost/src/tir`) per body; jobs over
several modules (`selfhost/src/check/together.hd`) add the overlap and
initialization-order results. For a program, `selfhost/src/mono` collects the
reachable instances from the TIR, with the body passes of the pipeline
that `selfhost/src/opt/pipeline.hd` picks by engine target and level. The optimizer stage then instantiates
each instance's body and runs the folds, the inliner and the ownership
passes on it, and `selfhost/src/emit` and `selfhost/src/link` emit and link one RC-managed Wasm module.
The CLI runs it on V8 through Node (`host/*.ts`), or in process on
hd's own engine (`hd_engine`, hosted by `hd_host`) when built with the `native` feature. Every stage boundary goes through the caller's cache store.

## Crates

Direct workspace dependencies are in each crate's `Cargo.toml`.

Shared base:

- `hd_base`: IDs, spans, stable hashes, wire helpers, and the build
  profile, engine target and level. Leaf crate.
- `hd_host_abi`: the one host ABI table: capability traits, methods,
  codecs, wait flags and import names. It is written in hd
  (`selfhost/src/host_abi/table.hd`), and this crate holds the copy the
  Rust crates read.

Front half:

- `hd_base::syntax`: a parsed file's bytes and diagnostics, as the lexer,
  the skim and the parser give them, which are written in hd
  (`selfhost/src/syntax/`). [Syntax](syntax.md)
- `hd_project`: a manifest's data, and the modules, units and package
  graph as data, which `selfhost/src/modules` finds in the front stage as a run opens
  (`selfhost/src/graph/open.hd`).
  `selfhost/src/project` reads and edits the `hd.toml`
  text, in the program `hd`.
- `selfhost/src/resolve`: name resolution, header lowering, ownership of
  implementations, visibility, and the interface's encoding and hashes, in
  the front stage's program that `hd_stages` holds. [Resolution](resolution.md)
- `selfhost/src/structure`: the bodies the compiler writes itself, as TIR:
  the `Structure` methods of derivations and tuples, `dbg`'s printers, wire
  codecs, the `Unique` walk, and the methods of remote traits. The front
  stage makes a derivation's, the opt stage the others.
- `selfhost/src/check`: the checker, which gives the errors, typed bodies
  and facts. [Type checking](type-checking.md)
- `hd_driver::tir`: a typed body as its bytes, for the tests and the tools.
  Its builder, verifier and printer are `selfhost/src/tir`. [TIR](tir.md)

Back half:

- `selfhost/src/mono`: reachable-instance collection and monomorphization.
  [Back half](back-half.md#13-monomorphization-and-merging)
- `selfhost/src/opt`: the pipelines by engine target and level, the body
  passes they plan and the whole-program analyses; the inliner is
  `selfhost/src/inline`. [Optimizer](optimizer.md)
- `hd_driver::wasm`: the engine's features and what tools read of a module.
  Emission and linking are `selfhost/src/emit` and `selfhost/src/link`.
  [Wasm](wasm.md)

Services, driver and runtime:

- `hd_cache`: the `CacheStore` interface, its memory and disk stores,
  entry framing and key rules. [DESIGN.md](../../crates/hd_cache/DESIGN.md)
- `hd_driver::sched`: the threads of a run and the batched maps of a task.
  [Scheduler](scheduler.md)
- `selfhost/src/driver`: the order of a run's stages, what a stored link or
  check answers at once, and the state of a REPL session. Each stage has the
  loop of its own jobs: `selfhost/src/front`, `selfhost/src/program` and
  `selfhost/src/link/host.hd`.
- `hd_driver`: the host of the driver: the sources, bytes, store and threads of
  a run, and the compiler as a Rust library.
- `hd_stages`: the compiler stages written in hd, as Wasm modules, what the
  driver asks of a stage's runner, the runner on Node, and the engine of a
  durable run on such a stage.
- `hd_stages_code`: no code; two of the stages' modules, in a published
  package of their own.
- `hd_run`: the engine-neutral embedding API, the poll and wake driver, the
  test runner core, the live-execution journal, and what a host and the
  engine of a durable run say to each other.
- `hd_qbe`: the vendored QBE as a C library, which `hd_engine` makes machine
  code with. Only an edit of QBE compiles it.
- `hd_host`: the host of hd's own engine and its providers; outside the
  default members. [DESIGN.md](../../crates/hd_host/DESIGN.md)
- `hd_stages_native`: the runner of `hd_stages`' programs on it, in
  process, for `hd` and for the driver's tests.

Tools and front ends:

- `hd_command`: the `hd` command as a library and the developer binary:
  commands, disk sources and cache, the Node engine, the REPL.
  [DESIGN.md](../../crates/hd_command/DESIGN.md)
- `hd-lang`: the crate `cargo install hd-lang` builds: the `hd` binary
  over `hd_command` with the `dist` feature, and a build script that puts
  std's sources in `~/.hd/std/<hash>/`. Release binaries are built directly
  from `hd_command` with `dist`.
- `selfhost/src/deps`: version selection, fetching with `git`, tree
  hashes, `hd.sum` and the version cache, in the program `hd`, which gives
  the driver what it loaded. `hd_project::deps` reads that, and loads native std
  sources lazily from their generated manifest. Rust tests, which have no
  program `hd`, load packages with its `testing` stage.
- `selfhost/src/fmt`: the formatter, in the program `hd`.
- `selfhost/src/lint`: the linter. Its rules run in a module's check, in the
  front stage; its levels and `# lint-allow:` comments in the program `hd`.
- `selfhost/src/diag`: the words of what `hd` reports and the rounds of
  `--fix`, another such program.
- `selfhost/src/doc`: the pages of `hd doc` and the editor's hover text, an
  hd program that `hd_stages` holds.
- `selfhost/src/host_abi`: the host call table, the program that writes the
  files of the ABI model from it, and the generators of a package's
  JavaScript glue, Rust companion and C header, an hd program that
  `hd_stages` holds.
- `selfhost/src/durable`: a durable run's journal, what it records, replays
  and repairs, and its directory, an hd program that `hd_stages` holds.
  [durable-runs.md](durable-runs.md)
- `selfhost/src/ide` and `selfhost/src/lsp`: an editor's questions, the
  language server behind `hd lsp` and the REPL's rules. The front stage
  answers the questions; the rest is an hd program that `hd_stages` holds.
  [language-server.md](language-server.md)
- `hd_web`: the playground's compile session for `wasm32`, over an
  in-memory store. [DESIGN.md](../../crates/hd_web/DESIGN.md)
- `hd_wat`: the playground's lazily loaded WAT printer; independent of
  the compiler.
- `hd_testkit`: the tests' builds of the stages, test scratch directories and the
  `KNOWN_FAILURES.tsv` reader (dev only).

## Invariants

- **TIR is the contract between the halves.** The back half (`selfhost/src/mono`,
  `selfhost/src/emit`, `selfhost/src/link`) reads typed bodies, never a
  parse.
- **Deterministic output.** Diagnostics are reported in a sorted order,
  and Wasm bytes do not depend on the executor, the thread count
  or task order ([testing](testing-the-compiler.md#81-determinism)).
- **Content-addressed cache keys.** Every key is a hash of a tag and
  content fields, never a run ID. A key must cover everything its entry
  depends on, so that a hit is sound.
- **The driver does no I/O of its own.** Sources, the cache store, the
  executor and the clock come from the caller, so `hd_command`, `hd_web` and
  the tests share one driver.
- **`unsafe_code` is denied** workspace-wide. It is allowed per item only
  where code touches memory or the OS directly: `hd_base`'s `AppendVec`;
  the wasm exports of `hd_web` and `hd_wat`, and in `hd_web` the borrow
  that a running stage's questions are answered from; in `hd_run`, its run lock files, signal handlers and group slots; in `hd_command`, the counting
  allocator (`work.rs`), the load average and the run on `native`; in
  `hd_stages`, the Node process's owner (`node/job.rs`); in
  `hd_stages_native`, mapping a stage's image and lending a job's answers; and in `hd_host`, running
  compiled code, host replies, the native C providers and the code cache.

## Cross-Cutting Design Docs

- [design-overview.md](design-overview.md): the pipeline, task graph and
  crate rules (§1 to §2).
- [data-structures.md](data-structures.md): IDs, interners, types, arenas,
  the data-oriented encoding and IR contracts (§3).
- [std-bootstrap.md](std-bootstrap.md): the prelude, compiler-supplied
  std names, intrinsics and std's layers.
- [lowering-catalog.md](lowering-catalog.md): the lowering of each data
  type and syntax form, with its cost.
- [engines-and-test-runner.md](engines-and-test-runner.md): engines, tiers
  and the test runner (§18, §19 and §22).
- [testing-the-compiler.md](testing-the-compiler.md): determinism and
  soundness tests (§8, §21).
- [tiering.md](tiering.md): the dev and optimized pipelines and the pass
  architecture.
- [goals.md](goals.md): the owner's goals, the metrics and feature triage.
- [tir-v2.md](tir-v2.md): TIR's places, reads and ownership statements,
  the ownership passes and the inliner.
- [ownership.md](ownership.md): counts per instance, pointer loans
  (model A) and raw buffers.
- [language-server.md](language-server.md): `hd lsp`, what an editor asks
  the compiler, the REPL's rules and the playground's editor.
- [live-execution.md](live-execution.md): the REPL, the execution journal
  and replay.
- [durable-runs.md](durable-runs.md): durable runs: the journal on disk,
  the engine on the import boundary, resume, steps and durable time.
- [package-host-capabilities.md](package-host-capabilities.md): `@host`
  traits an SDK maps to JavaScript providers, consent and generated glue.
- [native-ffi.md](native-ffi.md): C libraries as providers of package
  `@host` traits, their tables, header, native binding and completions.

Open designs stay in [`docs/future-work/`](../future-work/README.md).
