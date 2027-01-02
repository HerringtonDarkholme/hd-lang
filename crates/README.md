# The hd Compiler

The compiler is written in hd ([`selfhost/`](../selfhost)). The Cargo workspace
at the repository root runs it: the threads, files and store of a run, the
`hd` command's process, and the hosts that run a compiled program on V8 through
Node, or in process on hd's own engine. Rust commands below run from the
repository root. The toolchain is pinned in
[`rust-toolchain.toml`](../rust-toolchain.toml).

The [architecture map](../docs/compiler/ARCHITECTURE.md) explains the
pipeline, the crate boundaries, and the design docs. Direct dependencies are
in each crate's `Cargo.toml`.

## Crates

| Crate | Role | Design |
| --- | --- | --- |
| `hd_base` | Hashes, hash tables of a fixed order, sorts, and the codec of the wire forms; leaf crate | [Core data structures](../docs/compiler/data-structures.md#3-core-data-structures) |
| `hd_project` | The source sets that a run reads: in memory, with unsaved text over another set, and std on disk (`deps`). `selfhost/src/modules` finds the modules and units in them | [Discovery and units](../docs/compiler/resolution.md#47-discovery-module-identity-and-units), [dependencies](../spec/cli/command-line.md#dependencies) |
| `hd_host_abi` | Host import and ABI descriptions | [Host interface](hd_host/DESIGN.md#17-host-interface-and-embedding) |
| `hd_cache` | Cache keys, entry framing, memory and disk stores | [Cache](hd_cache/DESIGN.md#5-cache) |
| `hd_run` | Engine-neutral program loading and run outcomes | [Runtime](hd_host/DESIGN.md#16-runtime), [execution engines](../docs/compiler/engines-and-test-runner.md#18-execution-engines-and-tiers) |
| `hd_host` | The host of the native engine: its providers, and the runs of programs, tests and stages | [Runtime and host interface](hd_host/DESIGN.md) |
| `hd_engine` | (the package `hd_native_engine`) hd's own engine for Wasm modules: machine code by the vendored QBE, and the runtime that runs it | [Native Engine](#native-engine) |
| `hd_driver` | The host of a run, whose steps `selfhost/src/driver` decides: the sources, the bytes and the store (`host`), the threads (`sched`), and the instances of the stages (`selfhost`) | [Pipeline and task graph](../docs/compiler/design-overview.md#1-overview), [resolution](../docs/compiler/resolution.md), [TIR](../docs/compiler/tir.md#41311-the-typed-ir-tir), [optimizer](../docs/compiler/optimizer.md), [Wasm](../docs/compiler/wasm.md#23-linear-memory-layout), [scheduler](../docs/compiler/scheduler.md) |
| `hd_features` | No code: the one set of features every test build asks for | [One Feature Set](#one-feature-set) |
| `hd_testkit` | Determinism and incremental-test support, and what starts the test suites whose runners are hd (`selfhost/src/cases`, `selfhost/src/testkit`) | [Testing the compiler](../docs/compiler/testing-the-compiler.md) |
| `hd_stages` | The compiler stages written in hd, as the Wasm modules the last release built, and their runner on Node | [Stage0](#stage0) |
| `hd_stages_code` | No code: the published package that holds two of the stages, as crates.io takes 10 MB at most | [Stage0](#stage0) |
| `hd_native` | The stages of a build as machine code, which the shipped `hd` runs in place of their modules | [Stages As Machine Code](#stages-as-machine-code) |
| `hd_stages_native` | The stages' runner on the native engine, in process | [What Runs In hd](#what-runs-in-hd) |
| `hd_command` | The `hd` command as a library and the developer `hd` binary: commands, disk sources and cache, Node engine, REPL | [Command flows](hd_command/DESIGN.md) |
| `hd-lang` | The crate users install: the `hd` binary over `hd_command` with the shipped features, and std's sources in `~/.hd` | [Publishing](#publishing) |

## Build And Run

```sh
cargo build -p hd_command
./target/debug/hd examples/contracts.hd
(cd examples/package && ../../target/debug/hd run)
(cd examples/package && ../../target/debug/hd build)
```

`hd help` lists the commands and `hd help COMMAND` a command's flags. The
rules for each command are in [spec/cli/](../spec/cli/README.md), and the
day-to-day use is in [The `hd` Command](../website/guide/COMMANDS.md).
`--release` selects the release profile, whose integer arithmetic wraps and
whose shift counts are masked; `hd test --release` stays checked.

## Native Engine

The engine `native` is hd's own, `hd_engine`, and runs a program in the process
of `hd` (#3384). It is the default of the shipped binary. Build that with
`cargo build --profile dist -p hd_command --features dist`; it is written to
`target/dist/hd`. The binary has the Node host too, and `--engine node` selects
it. A package host trait selects Node before startup, unless an explicit
`--engine` names an engine, or every one has a C provider, which selects
`native`.

Developer and test builds default to Node, also optimized builds with only the
feature `native` and debug builds with all features. The cargo feature `native`
of `hd_command` adds the engine (`--engine native`, `HD_ENGINE=native`). It is
off by default, since a build of it compiles QBE and the compiler's stages.
`hd_engine`, `hd_host` and `hd_stages_native` are outside the
workspace's `default-members`, so plain `cargo build`, `cargo test` and
`cargo clippy` never compile them.

```sh
cargo build --bin hd                     # Node only
cargo build --bin hd --features native   # Node and native
```

An `hd` built without the feature refuses the engine when it reads the name,
with ``this build of hd has no native engine; rebuild with `--features
native` ``. It never falls back to Node.

Every build that runs is tuned for the engine that runs it
([optimization pipelines](../docs/compiler/optimizer.md), §5): `hd run`,
`hd FILE`, `hd test` and `hd build` take the engine from `--engine`, else
`HD_ENGINE`, else that compiler build's default, so `hd build --engine native`
writes a module tuned for `native`, which `hd --engine native FILE.wasm` runs.
Every target's module runs on every engine; a mismatch costs only speed. The
REPL builds for `native`, and the playground's compiler for the browser.

The REPL (`hd` with no arguments on a terminal, `selfhost/src/command/repl.hd`)
runs on `native` only, so its line editor (`rustyline`) and Ctrl-C handler
(`ctrlc`) come with the feature too. An `hd` without it says so and exits with
status 101; piped standard input still runs as a program.

The tests that need the engine run only with the feature. `hd_driver` has a
feature `native` of its own for them: the native modes of its conformance test
(`HD_CONFORMANCE_ENGINE=native` and `native-only`) and the float text
comparison. In those modes each engine runs a build for its own target, so the
compare mode builds each program for `V8` and for `Native`; CI runs it, and a
local run without the variable tests the `V8` target on Node only. The native
modes of the CLI cases' runner (`hd-tools.sh cli-conformance`) need an `hd`
built with the feature. Without it those modes are refused and the other tests
run unchanged.

```sh
cargo test --workspace --all-features    # everything, as CI runs it
cargo test --features native             # default members plus the engine
cargo test -p hd_native_engine           # each instruction against Node, and traces
cargo test -p hd_host            # the host alone
HD_CONFORMANCE_ENGINE=native cargo test --features native -p hd_driver --test conformance
```

### How It Works

QBE ([`vendor/qbe`](../vendor/qbe/README.md)) makes the machine code. The
engine runs on x86-64 Linux and Windows, on a CPU with SSE4.2, `popcnt`,
`lzcnt` and `tzcnt`, and on arm64 macOS and Linux
(`hd_engine/build.rs`). A build for another system stops with an error that
says so; `hd` without the feature runs there on Node. The build compiles QBE,
so it needs a C compiler.

1. The compiler stage `qbe` (`selfhost/src/qbe`), written in hd, translates the
   module to QBE's input: words, which QBE takes without reading any text. The
   stage runs on the engine itself. `target/stages/qbe.files` has what it
   answers for its own module, so nothing else is needed to start it.
   Its machine code goes to a file beside the other stages' images, which the
   next process maps (`hd_engine::keep_stage`), and a release holds that file.
   It writes the body of a small function, or of one with a single caller, in
   place of a call (`selfhost/src/qbe/uses.hd`). A stack trace names those
   functions all the same. A module can hold how often each part of its code
   ran (`Config::record`). Then only the calls that ran most are replaced, and
   code that never ran is apart from the rest.
2. QBE compiles each function by itself, on as many threads as the build has,
   and `hd_engine/src/compile` checks the module and links the code. A function's
   words do not say where it is in the module, so a store that keeps its code
   by their hash has it again after an edit elsewhere
   (`hd_engine/src/compile/units.rs`,
   [compile caches](../docs/compiler/engines-and-test-runner.md#182-compile-caches)).
3. The rest of `hd_engine` is what running needs: memories, tables, traps,
   calls both ways, epochs, counts of what ran, stack traces and profiles.

## Publishing

The version-cut command, binary workflow, draft validation and recovery
procedure are in [RELEASING.md](../RELEASING.md).

Release archives contain `hd`, `.node-version`, the original plain
`lib/std` tree with `hd-std.manifest`, and `stages/` in its `lib/`, the machine code of
the compiler's own stages (`crates/hd_command/DESIGN.md`). The binary contains
no std sources.
The manifest supplies source hashes and lexical facts generated at build
time, and the hashes of the files std's documentation includes
(`cli.doc.include.std`); native commands read only the files they need. `HD_STD`
overrides the matching tree; shipped binaries otherwise use `lib/std`
beside the executable. Developer builds use the checkout and build output.

`cargo install hd-lang` builds the `hd-lang` wrapper over `hd_command`.
It enables `dist`, which has the native engine, and is outside `default-members`.
Every published crate shares `[workspace.package].version`; exact
`=X.Y.Z` internal dependencies name one compiler source set. Its
`build.rs` copies the std tree a published hd_driver carries, with that
build's manifest, to `$HD_HOME/std/<hash>/` (`~/.hd` by default), through a
temporary sibling and one rename. `hd` looks there after `HD_STD` and
`lib/std` beside itself. A checkout's hd_driver passes no tree, so
checkout builds and release archives never write there.

A published hd-lang makes the images of the compiler's own programs as well, in
`$HD_HOME/stages/`, which a release has beside its std: its first command
compiles none. Its build script runs the engine for that. What only the
published manifest has is in `hd-lang/published.toml`: that dependency, and a
`release` profile like `dist`, since `cargo install` reads the profile of the
package that it installs.

`tools/tasks/publish-crates.hd` stages packages under `target/publish/`.
It copies `lib/std` into hd_driver and the stripped Node host into
hd_command, because registry packages cannot read sibling directories. It
copies the stages' profile into hd_native from `target/profile/`, where
`scripts/hd-profile.sh` writes it, and an upload needs it.
It packages every crate, `cargo install`s the hd-lang package against the
other packages with HOME and HD_HOME inside the run, runs that `hd` without
Node from an unrelated directory, checks that this first run compiled no
stage, and checks its errors once the std tree is gone. No source checkout is rewritten.

```sh
bash scripts/hd-tools.sh publish-crates             # package and verify, without upload
bash scripts/hd-tools.sh publish-crates --publish   # verify, then upload in dependency order
```

Publishing requires crates.io authentication. Existing crate versions are
skipped so interrupted uploads can resume. A first publication can wait
for crates.io's new-name limit. The release workflow uses the owner-provided
`CARGO_REGISTRY_TOKEN` secret and skips registry publication with a notice
when it is absent.

## Inspection Examples

```sh
# Parse a file or directory; add --tree to print the green tree. It prints
# each diagnostic as hd check does and exits 101 when any file has one.
scripts/hd-conformance.sh parse examples/package/src
scripts/hd-conformance.sh parse --tree examples/contracts.hd
```

## Tests And Stage Cases

The checked-body TIR verifier runs in debug compilers and allocation/count
audit builds (`F_CHECKED` of `selfhost/src/driver/request.hd`). Set `HD_VERIFY=1` for native CLI builds
with debug assertions disabled; CI's conformance job does this, and
`F_VERIFY_TIR` asks for the same check. The policy is captured
once per run and follows forked contexts and generated methods. Explicit
verification bypasses the whole-result cache and uses distinct module
check keys, so it cannot reuse an unchecked result.

- Unit tests live beside each crate's source. Integration tests live under
  `crates/*/tests/`. A large crate keeps its unit tests in `tests/unit`
  instead, so a test build compiles the library once, not again in test
  mode: `[lib] test = false`, and a `testing` feature, which the crate's
  dev-dependency on itself turns on, exports what they reach
  (`hd_driver/src/testing.rs`, and `hd_host/src/internals.rs`, whose
  crate already has a public `testing` module). Run them with
  `cargo test -p <crate> --test unit`.
- Compiler output is tested with stage cases: a plain `.hd` file under
  `crates/hd_driver/tests/cases/<topic>/` with its generated output under
  `tests/baselines/<topic>/`. All are `hd_driver`'s: `tests/syntax/` (tokens,
  tree), `tests/wasm/` (wat) and `tests/` itself (the rest); run them with
  `cargo test -p hd_driver --test stages`. The runner is hd,
  [`selfhost/src/cases`](../selfhost/src/cases/mod.hd), which every test
  build holds: run `scripts/build-stages.sh` after an edit there. It makes
  every view, from what
  [`hd_testkit/src/stages.rs`](hd_testkit/src/stages.rs) answers of a build
  and of a run of its program. The header's directives are in
  [`case.hd`](../selfhost/src/cases/case.hd); the views and how to write a
  case are in the
  [compiler-tests skill](../.agents/skills/compiler-tests/SKILL.md).
- The parser's corpus and cases are under `crates/hd_driver/tests/syntax/`; the
  tests that run over them are `selfhost/tests/{lexer,parser,syntax,skim}.hd`.
  Checker, runtime, incremental, and standard-library tests are under
  `crates/hd_driver/tests/`.
- The self-hosted compiler's stages are the `selfhost/` hd package (#3384).
  Its own tests are `hd test` in `selfhost/`, which CI runs with the `hd` of
  the commit, so the compiler that it tests has compiled itself.
- CLI compile/run fixtures are in `hd_command/tests/cases/samples/` and exercised by
  `hd_command/tests/command/tests/run.hd`; documented programs remain in `../examples/`.
- The implementation-neutral suite is in `spec/conformance/`. Every
  indexed case must pass except a row of
  [`KNOWN_FAILURES.tsv`](../KNOWN_FAILURES.tsv) (`path`, `issue`,
  `engine`, `reason`), and a listed case that passes fails too. Both
  tiers (`hd_driver/tests/conformance.rs`,
  `../tools/src/conformance/cli_suite.hd`) print their counts. The driver tier's runner is hd
  (`../selfhost/src/conformance`): the Rust test runs an instance of it per
  case and does what it asks, a build or a run. The test's module
  documentation lists the variables that both read.
  Both build with the linear backend, the default.
  `HD_CONFORMANCE_CHECKED=1 cargo test -p hd_driver --test
  conformance` builds every case in checked mode instead, so a leak or a
  count change on a freed block fails it.

From the repository root, `cargo test` runs the default members, which
leave out `hd_host` and the tests that need it. `cargo test --workspace
--all-features` runs everything (see [Native Engine](#native-engine)).
Only update checked-in output after reviewing the diff. `HD_BLESS=1` is the
one variable that accepts new output: stage baselines, `.tree` snapshots
and the generated host ABI files
(`cargo test -p hd_host_abi --test abi_model`, after
`scripts/build-stages.sh` when their table in
`selfhost/src/host_abi/table.hd` changed).

```sh
HD_BLESS=1 cargo test -p hd_driver --test stages
```

While you edit, name the cases that you work on, and run the stages in
process with `native`:

```sh
HD_STAGE_ONLY=own/,iteration/heap-pop-descends-to-leaf.hd \
  cargo test -p hd_driver --features native --test stages
HD_CONFORMANCE_ONLY=lang/references/matching-through-a-reference/ \
  cargo test -p hd_driver --features native --test conformance \
  specification_conformance_passes_except_known_failures -- --exact
```

`HD_STAGE_ONLY` runs only the stage cases whose path in a suite's folder
(`tests/cases/` for the first suite) starts with one of its comma-separated
prefixes, and no other test of the file. It checks and blesses only those
cases' baselines, and fails when no suite has such a case.
`HD_CONFORMANCE_ONLY` takes the cases whose path or rule contains a part.

Such a run keeps the parts that it compiled in `target/tests-kept`, so the next
one starts with std checked. It finds a part only under the same compiler
(every crate's sources and the driver, front, optimizer and code stages), the
same std and the same engine sources, so an edit of any of these compiles std
again. It links and runs each case again. A run of all cases, one with
`HD_CONFORMANCE_DETERMINISM` and one with `CI` set start from nothing and keep
nothing. To start from nothing yourself, set `CI=true` or delete the folder.

A checked run also audits dynamic retain/release pairs. Set
`HD_COUNT_AUDIT_REPORT` to a JSONL file while running explicitly selected
checked conformance cases; reports contain function, source line, reason
and dynamic pair count. Repeated test snapshots contribute deltas. Only the
Node host writes them, which conformance runs on. For example:

```sh
mkdir -p target/count-audit
HD_CACHE=target/count-audit/cache HD_COUNT_AUDIT_REPORT=target/count-audit/cases.jsonl \
HD_CONFORMANCE_ONLY=lang/references/matching-through-a-reference/projected-view-binding-keeps-owner.hd \
HD_CONFORMANCE_CHECKED=1 cargo test -q -p hd_driver \
  --test conformance specification_conformance_passes_except_known_failures -- --exact
HD_CACHE=target/count-audit/cache cargo run -q -p hd_driver \
  --example count_audit -- bench/programs/structure-walk/main.hd > target/count-audit/benches.jsonl
bash scripts/hd-tools.sh count-audit target/count-audit/cases.jsonl target/count-audit/benches.jsonl
```

The example accepts individual program paths; with no arguments it runs every
study and runtime benchmark, for CI's complete audit. Local checks stay focused.
The detector ends an object's pending pairs on a count-word read, a view read,
heap/global publication or free. Raw memory stores conservatively treat any
bits naming a live object as a possible pointer; this can suppress a candidate.
Fixture-only stage dumps and REPL extensions omit audit instrumentation.
Entry-generated counts without an expression anchor use the body's first
source instruction. Generated helpers inherit their source caller's site.
An entry with no source instruction keeps line 0 rather than inventing a line.

## One Feature Set

Every test build asks for the same features of the crates it shares with
the others, so cargo keeps one copy of each and an edit compiles it once.
Cargo turns on what the packages named by `-p` ask for. A crate with other
features, or above one with other features, is another copy, which compiles
hd_base and every crate above it twice.

`hd_features` asks for the union, of the hd crates and of the third-party
crates below them. `hd_testkit`, a dev-dependency of the crates these builds
test, has it, so no shipped build does, and CI's `--all-features` build always had
these features. `scripts/feature-set.sh` checks the sets and names what is
missing.

A build without tests, clippy and the release profile keep copies of their
own.

## Stage0

The last release builds the parts of this compiler that are written in hd.
Before the first cargo command in a checkout, and after an edit of a listed
source or of `lib/std`, run:

```sh
bash scripts/build-stages.sh --hd   # what `hd` holds; without --hd, the website's too
```

- [`selfhost/STAGES`](../selfhost/STAGES) lists the stages and their sources.
  To add one, add its line and register it in `hd_stages::Program`.
- The `std` line names no stage: that release also lexes `lib/std`, and writes
  std's manifest and the browser's bundle (`target/stages/std.files`), which
  `hd_driver`'s build script and `tools/src/web_build.hd` only check and copy.
- [`selfhost/STAGE0`](../selfhost/STAGE0) pins the release by the SHA-256 of
  its archives. `scripts/stage0.sh` downloads it once, keeps it in
  `target/stage0/` and prints the path of its `hd`. With no network, set
  `HD_STAGE0_ARCHIVE` to the archive's path; the script's header has the rest.
- `hd` and tests load the modules from files via `hd_stages::StageDir`
  (`HD_STAGES`, a release's `stages/` in the `lib/` beside its binary, `$HD_HOME/stages/<hash>/`
  for `cargo install`, or `target/stages/` in a checkout), verified against
  `hd-stages.manifest`. The published crates `hd_stages` and `hd_stages_code` hold those
  that `hd` runs (`tools/src/publish_crates.hd`). Run
  `bash scripts/build-stages.sh --check` (also run by `.githooks/pre-commit`)
  to fail when any stage is missing or older than its sources.
- `hd_native` is the program `hd` with the compiler in itself, for the
  system's memory, where that release cannot run a compiler on threads. So it
  builds `selfhost/src/bin/bootstrap.hd`, this commit's compiler on one thread
  (`selfhost/src/unified/alone.hd`), and that compiles the program: 3 minutes and
  6 GB after an edit of a source of it. Its module is the same for every machine, and
  the same bytes as the program makes of itself on any number of threads. Go's
  toolchain1 builds its toolchain2 so.
- The code in `selfhost/` and `tools/` must compile with that `hd`: it uses a
  new feature only after a release has it and the pin has moved. CI builds
  every stage with it on each push.

## What Runs In hd

The lexer, the parser, the skims, the resolver, the emitter, the optimizer of
Wasm and the linker are written in hd alone (`selfhost/src/`), and every `hd`
runs their stages from files (`hd_stages::StageDir`): the front stage
([docs/compiler/resolution.md §4.13](../docs/compiler/resolution.md#413-the-stage-frame)),
the optimizer stage and the code stage. To try an edit of one, run
`scripts/build-stages.sh`: no Rust crate needs rebuilding.

The compiler's package calls C functions and uses `std.rt`
(`module.rt.own-compiler`), which `hd` takes from it alone and only with
`HD_BOOTSTRAP=1` in the environment: `cd selfhost && HD_BOOTSTRAP=1 hd check`.
`scripts/build-stages.sh` and CI set it. Its results have keys of their own in
the cache.

- **Nothing stands in for a stage.** What it fails on is an internal error
  that names the stage and the file or the unit.
- **Without `--features native`** the stages run in one Node process, which
  starts with the first file to parse (`hd_stages/src/node/stages.rs`,
  `host/stage-node.ts`). Build their modules with `--engine node`: V8 lacks
  the wide arithmetic that a module for `native` may use.
- **The ownership passes**, the bounds proofs and selects over an owned body,
  its verifier and the SIMD legalization run in the optimizer stage
  (`selfhost/src/program/job.hd`) in every build, native and web. The Rust
  they replaced is gone, so they have no feature.
- **Tests** that parse without a run call `hd_testkit::file`, which asks the
  front stage; one that only reads names calls `install_lexer` before what it
  tests (`hd_stages/src/testing.rs`).
- **The driver's tests with `--features native`**, as CI runs them, have the
  front, optimizer and code stages as machine code in process
  (`hd_driver::selfhost::embedded`), as `hd` does. Without the feature they
  run on Node, which takes a tenth longer for the stage cases and 1.6 times as
  long for a conformance sample (4 cores). The images are in
  `target/stages/native`, with the machine code of each function. So the first
  run after an edit of one function takes 3 s more, and the first of all 13 s
  more.

## Stages As Machine Code

A shipped `hd`, and one that `cargo install` builds, runs the stages of a
build as machine code that `rustc` made (`hd_native`): the front, optimizer and
code stages, and those of packages and of host bindings. Their modules are the ones that other builds run, so there is
one source and one compiler. The profiles `dev` and `release` do not make it
(the workspace's `Cargo.toml`), so no daily build or test waits for it.
`cargo test -p hd_native --profile dist` tests it, and so does CI: its Linux
build turns it on (`.github/cargo-tests.toml`), where it saves about a quarter
of a conformance run's processor time. The stages on `hd_engine` are tested by
the scale check and the tests of `HD_WORK`, and by the Windows and macOS jobs.

- **The build.** `hd_native`'s build script writes each module as Rust
  (`codegen/translate.rs`), as library crates of about 800 KB of Wasm each, and
  compiles them with cargo's own `rustc` (`codegen/compile.rs`). It needs no
  tool beside `rustc`, so `cargo install hd-lang` has it too.
- **The rules of Wasm hold.** A trap ends the instance with the stage's
  message, by a jump past its frames (`run` in `codegen/rt.rs`), so they need no
  unwind tables. Arithmetic wraps, and an address reaches only the instance's own
  reservation, as on `hd_engine`. `crates/hd_native/tests/instructions.rs` runs each instruction
  that the translator knows, on Node too, and compares the results; the
  translator refuses a module with any other.
- **An instance** waits on a stack of its own (`src/instance.rs`), a
  fiber of the crate `wasmtime-internal-fiber`. Its memory comes from the
  system in steps of 2 MB, and Linux backs each step that the heap
  grows by with a huge page. An instance that ends leaves its memory and stack
  to the next one, up to a cap, and that one clears only what it must find
  empty (`Kept`). An access outside those steps, or a full stack,
  ends `hd` with an internal error that names the stage (`src/fault.rs`).
- **A release has a profile** (`scripts/hd-profile.sh`): `rustc` lays `hd` out
  by how often each branch ran while it checked and built `selfhost`. The cost
  of these stages is spread over thousands of small functions, which is where a
  profile helps: a check takes a fifth less time. A published `hd_native`
  holds the part of it that is the stages', and its build script gives it to
  `rustc`, so `cargo install` has it too. A `rustc` that cannot read it builds
  without it.
- **A release copies less code** than LLVM does by itself with a profile. The
  flags and their reasons are in `scripts/hd-profile.sh --flags`. `cargo
  install` takes none of them, as no published crate can set them.
- **CI's Linux tests have one too**, of an earlier commit. Twice a day, the job
  Stages' profile on `main` counts the branches of the stages alone
  (`scripts/hd-profile.sh --stages`) and keeps the result in the repository's
  cache, and each Build takes the newest. Samples of the conformance suite
  take 9% less processor time with it, and 7% less once it is ten hours old.
  `rustc` finds a function in it by its symbol, so a symbol is the function's
  name in the source and a hash of its control flow (`codegen/names.rs`), and
  an edit elsewhere leaves it alone. To try one locally, run that command and
  copy `target/profile/stages.profdata` to a folder `profile` of
  `crates/hd_native`.
- **A work report** (`HD_WORK`) counts the instructions of the modules, so it
  runs them on `hd_engine`. So does every other stage, such as the formatter: it is
  small, and its command compiles it once.

So the first check of a small program by a new `hd` has no module to compile.

## Pre-Commit Hook

The repository hook is [`.githooks/pre-commit`](../.githooks/pre-commit).
`pnpm install --frozen-lockfile` runs the root `prepare` script, which sets
`core.hooksPath` to `.githooks`. When staged Rust or compiler manifest files
change, the hook runs `cargo fmt --all --check` and
`cargo clippy --all-targets -- -D warnings` on the default members, so a commit
never builds the engine. CI lints with `--workspace --all-features`. The hook
does nothing for a documentation-only commit, nor for a merge of a commit on
`origin/main` that leaves every Rust and Cargo file as that commit has it.

## Disk Cache

The CLI stores compiled objects in an `obj` directory:

| Environment | Location |
| --- | --- |
| `HD_CACHE` set | `$HD_CACHE/obj` |
| macOS default | `$HOME/Library/Caches/hd/obj` |
| Other Unix with `XDG_CACHE_HOME` | `$XDG_CACHE_HOME/hd/obj` |
| Other Unix fallback | `$HOME/.cache/hd/obj` |

`hd cache gc` evicts the least recently used entries down to the size cap
(10 GiB, or `HD_CACHE_MAX_SIZE`). `hd clean --cache` removes fetched
dependency versions, not compiled objects. To drop compiled objects, stop
running `hd` and delete only the `obj` directory. For disposable development
runs, make the target unambiguous:

```sh
HD_CACHE=/private/tmp/hd-cache ./target/debug/hd examples/contracts.hd
rm -rf /private/tmp/hd-cache/obj
```

A diagnostic stage case with `# @build: std` can add
`# @std-module: num.hd` to prepend its declarations to an existing std
module. This preserves the case's source offsets while testing inherent
implementations in their required home. The directive requires only the
`diagnostics` view and std builds; other std cases keep the isolated
`std.rt_tests.stage_case` module. Additional `# @file:` sections in a
`@std-module` case prepend declarations to those existing std files too.

### Measured conformance shards (#3130)

CI keeps two shards and every selected case. Their checked-in assignments are
`hd_driver/tests/data/conformance-shards.tsv`, generated from the complete
Compare logs of green run 52964081893. The runtime cases and the others are
assigned independently, and so is each path-hash quarter of them: a mode builds
one quarter twice and audits it, which takes several times as long. Within one
group each next case, by descending measured microseconds, goes to the lighter
shard. So each mode's two shards are even, whichever quarter is its own. This
changes neither manifest order within a shard nor the determinism quarter, case
selection, or time limit.

Measured worker-time estimates from that run (not predicted CI elapsed time):

| Selection | Shard 0 | Shard 1 |
| --- | ---: | ---: |
| All cases / Compare | 684.1 s | 684.0 s |
| Runtime cases / the other modes | 647.2 s | 647.1 s |

When timings drift or many cases are added/changed, download both **completed**
Compare job logs from a green run and regenerate (it needs `xxhash`):

```sh
python3 scripts/conformance-shards.py --run RUN_ID --logs JOB0.log JOB1.log
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts/tests -p test_conformance_shards.py
```

Incomplete logs and duplicate completions are rejected. Missing/new cases use
the stable path hash modulo2, independent of manifest positions and filtering;
obsolete table rows are ignored. The table is parsed once only when sharding is
requested. Regeneration costs O(N log N) time and O(N) storage; shard retention
costs O(selected path bytes), with O(table bytes) one-time parsing/storage.
Unsharded focused runs do not load the table. LLVM lit likewise retains prior
test durations and orders long tests first (`llvm/utils/lit/lit/main.py`,
`determine_order`); hd materializes the two-bin assignment for reproducible CI.
