# Repository tools

The existing `tools/` directory is one hd package. Named tasks live in
`tasks/`; shared document, inventory and reporting code lives in `src/`.
The tasks require released hd v0.0.8. Release packaging uses its process environment-removal API.

From the repository root:

```sh
bash scripts/hd-tools.sh lane-gate --plan origin/main...HEAD none
bash scripts/hd-tools.sh check-spec
bash scripts/hd-tools.sh diagnostic-codes --check
bash scripts/hd-tools.sh gen-std-api [--check] [--hd /path/to/current-main/hd]
bash scripts/hd-tools.sh spec phase-audit --json
bash scripts/hd-tools.sh spec counts --by kind
bash scripts/hd-tools.sh spec refs data.embed.width
bash scripts/hd-tools.sh spec coverage --compiler
bash scripts/hd-tools.sh check-host-sources
bash scripts/hd-tools.sh check-typescript-sources
bash scripts/hd-tools.sh check-cost
bash scripts/hd-tools.sh build-web-compiler
bash scripts/hd-tools.sh count-audit target/count-audit/cases.jsonl
bash scripts/hd-tools.sh rebar-report /path/to/measurements.csv
bash scripts/hd-tools.sh release-workflow gate
bash scripts/hd-tools.sh release-workflow pack TARGET
bash scripts/hd-tools.sh release-workflow smoke-native BUILD_JSON
bash scripts/hd-tools.sh release-workflow publish
bash scripts/hd-tools.sh count-operations --compiler /absolute/path/to/count_ops
bash scripts/hd-tools.sh conservative-sites --input /path/to/corpus/reports
bash scripts/hd-tools.sh check-bench-packages --hd /absolute/path/to/compiler
bash scripts/hd-tools.sh check-metrics-fixtures --hd /absolute/path/to/compiler
bash scripts/hd-tools.sh generate-bench [OUTPUT_DIRECTORY]
bash scripts/hd-tools.sh json-decode /absolute/base/hd /absolute/new/hd [ROUNDS]
bash scripts/hd-tools.sh string-literal-census
bash scripts/hd-tools.sh check-budget check:types -- pnpm run -s check:types
bash scripts/hd-tools.sh check-sloppy
bash scripts/hd-tools.sh check-sloppy --update
bash scripts/hd-tools.sh check-rule-citations
bash scripts/hd-tools.sh check-removed-forms
bash scripts/hd-tools.sh ledger --hd /absolute/path/to/instrumented/hd
```

The launcher selects `HD` when set, then `target/release/hd`,
`target/debug/hd`, and `hd` on PATH. It uses Wasmtime and optimized guest
code by default, with two jobs and a ten-minute command limit.
`build-web-compiler` has a forty-minute overall limit for its two existing
fifteen-minute Cargo links and bounded optimizer.
`fuzz-programs` keeps its debug profile and one-hour limit.
`HD_CACHE` selects a cache; the default is
`target/tools-cache`. `HD_TOOLS_TIME_LIMIT` changes the command limit.

CI installs `HerringtonDarkholme/setup-hd@v1` once, pinned to v0.0.8,
and sets `HD=hd` so the tasks use stage0 independently of main's build
artifacts.

Inside `tools/`, use `hd check --all`, `hd lint --all`, `hd test --engine
wasmtime`, and `hd fmt --check`. Tests live in the modules' `tests:` blocks. CI runs them on pinned stage0 in
release mode, matching the task launcher.

`generate-bench` creates the existing 10,000-line benchmark package:

```sh
bash scripts/hd-tools.sh generate-bench # default output: bench/generated/out/package
```

An explicit output directory is resolved from the launcher's invocation
directory. Generation does not compile or run the package.

`json-decode` runs the existing JSON-decode A/B benchmark with two compiler
binaries. It copies the real three-file package into separate temporary
workspaces, builds both release programs with each compiler, and alternates
runs through the existing Node engine host. It reports per-cell medians and
Wasm sizes, then removes its workspaces, including on failure. Build and run
children retain their five- and ten-minute deadlines. Set
`HD_TOOLS_TIME_LIMIT` above the launcher's ten-minute default for longer runs;
`HD_CACHE` is inherited by both measured compilers.

These tasks replace the corresponding TypeScript entry points; shared document
handling is `src/doc_files.hd`.

See [Spec Text Tools](spec.md) for the specification task options and examples.
Chapter prefix metadata lives in `tools/chapter-prefixes.json`.

`gen-std-api` writes the skill's std pages: `reference/std/MODULE.md` is
exactly what `hd doc std.MODULE` prints, for every std module but the root
and the std-only `std.rt`, and `reference/std/README.md` indexes them with
each module's documentation summary. It runs one `hd doc` per module and
removes a page whose module is gone. `--check` changes nothing and fails on
a differing, missing or extra file. Local `check-spec` checks the pages
when an SDK matches `lib/std`, and prints one skip notice otherwise. CI's
**Test / Build** job runs the strict `gen-std-api --check` after packaging
the main SDK. The dependent **Test / Checks** job uses
`check-spec --skip-std-api` to avoid repeating that check.
The task runs on stage0 but selects an existing current-main SDK for `hd doc`:
`target/tools/hd`, then `target/release/hd`, then `target/debug/hd`. `--hd` or
`HD_DOC` overrides the binary; `HD_DOC_STD` overrides its adjacent `lib/std`.
Relative overrides use the repository root. The SDK's source files must match
`lib/std`; neither this task nor `check-spec` builds a compiler. For a local
native build, use `std-assets native BUILD_JSON DESTINATION` to prepare its
matching adjacent std tree when necessary.

Removed-forms uses `std.url.Url.path`, as the owner chose: escapes are decoded,
queries are excluded, and a literal `+` is preserved. It does not contain its
own URI decoder.

Ledger's `--hd` selects the compiler being measured, separately from the
compiler running the task. Supply an absolute path to a compiler built with
`hd_driver/ledger` to avoid its default instrumented compiler build. The task
runs on Wasmtime. Its `hd build --engine node` calls compile modules for the
same target measured by the previous ledger, without executing Node.
Each measured build owns a fresh temporary directory and removes it on every
exit, with at most two builds and their workspaces active at once.

Budget wraps one child with inherited standard streams. The launcher preserves
the caller's working directory before entering `tools/`, so relative commands
and files retain their meaning. Child exit codes propagate; signal termination
uses std.process's existing `128 + signal` convention. Successful children print
the elapsed-time report and warn or fail at the recorded budget thresholds.

Bench-package smoke checks use the compiler selected by `--hd` (default
`target/tools/hd` in the invocation directory), separately from the stage0
compiler running the task. They check every discovered bench package and run
those with `expected.out`, preserving the existing smoke target and limits.

Count-audit merges JSONL reports with exact u64 counts and rejects overflow.
Equal totals sort by function, file, line and reason using hd byte order.
Both behaviors follow the owner decisions on #2467 and #2466.

Lane-gate runs through `bash scripts/hd-tools.sh lane-gate STEP [CASES]`.
`--plan [A..B] [CASES]` prints the selected commands without executing them.
The planner reads Git changes and Cargo metadata once, then follows reverse
workspace dependencies with an explicit stack. Execution stops at the first
failed status or literal failure marker and records both streams in each step's
log. `GATE_RANGE` and `GATE_STAGES_DONE` retain their existing meanings.

`check-spec` replaces the former shell check and five specification checker
entry points. It preserves their order and diagnostics, reuses fixture text
between inventory, header and tier checks, and shares the directory walker.
The pointer-matrix generator and rule-reference checks run directly in hd.
The existing fixture formatter retains its original position.

`spec counts [--by chapter|prefix|topic|kind] [--json]` counts rule markers in hd,
sharing the prose scanner and preserving JSON member order.
`spec audit [--strict] [--list] [--json]` reports the existing prose, rule and
diagnostic warnings in hd, sharing corpus metadata and report tables with counts.
`spec glossary [--markdown|--json|--check]` generates the glossary and its
missing-term or duplicate reports. The website consumes its Markdown through
the shared launcher, using an installed Wasmtime-enabled hd (`HD`, or `hd` on PATH).
`spec phase-audit [--json]` runs phase ownership checks in hd. Other `spec`
subcommands retain their direct TypeScript route until their migration batch,
so routing through the shared launcher adds no intermediate hd process.

`diagnostic-codes [--check]` generates or verifies `crates/hd_diag/src/codes.rs`
from the normative diagnostic table. The website keeps its small TS selector
for parse diagnostic names; it imports no tooling generator.

`release X.Y.Z` prepares a local release commit and annotated tag in the
invocation directory. It preserves strict numeric version ordering, updates
workspace versions and exact dependency pins, and groups notes by Fixes
trailers. Historical rule reads share the batched HD spec reader. Failures
before the commit restore the three original files and their index state;
a tag failure keeps the already-created commit. The task never pushes or
publishes.

`release-workflow` is the release workflow driver. `gate` checks the tag and
main ancestry and reports main's Test status as a notice. `pack TARGET` bundles
the already-built native binary, std and Node version; `smoke-native BUILD_JSON`
uses the ordinary CI build through the same packaging path. Both unpack the
archive and run its binary with empty PATH and no external `HD_STD`.
`publish` verifies all five checksums before creating or updating a release;
workflow-dispatch runs remain drafts. These commands do not build a compiler.

`std-assets native BUILD_JSON DESTINATION` packages the complete std source
and matching build manifest. `artifacts BUILD_JSON` prints the two generated
sidecars for CI transfer. `browser BUILD_JSON [ASSETS]` writes the whole
bundle under its SHA-256 name and updates `hd-std.json`; `output BUILD_JSON`
prints the selected driver build directory. All operations reject duplicate
or absent Cargo driver outputs. The browser keeps its read-only bundle
reader in `website/src/std-assets.ts`.

## Random hd programs

The `fuzz-programs` task generates deterministic, bounded programs and compares their
checksums across dev, checked, and release profiles on Wasmtime and Node. It follows the
typed generation and checksum approach of [Csmith](https://github.com/csmith-project/csmith)
and [YARPGen](https://github.com/intel/yarpgen). Expression trees carry one of all nine integer types. Ordinary masked
arithmetic stays in range; wrapping arithmetic explores the full range. Selected
seeds deliberately overflow in dev and checked builds and compare release output
with an explicitly wrapping reference. List indices and loop bounds are valid
by construction.

Run from the repository root with an **existing Wasmtime-enabled hd**:

```sh
bash scripts/hd-tools.sh fuzz-programs --count 1000
HD=/absolute/path/to/hd bash scripts/hd-tools.sh fuzz-programs --seed 123 --count 1
bash scripts/hd-tools.sh fuzz-programs --count 10000 --minutes 10 --keep-going
# Optional package-manager alias for the same shell launcher:
pnpm fuzz:programs --count 1000
```

The launcher selects `HD` when supplied, otherwise `target/release/hd`, then
`target/debug/hd`, then `hd` on PATH. It never builds or installs the compiler.
The driver runs through native hd and Wasmtime; generated programs are compared
on Wasmtime and Node. Node uses the version in `package.json` engines. An
incompatible compiler fails the preflight.
The generator package uses hd's normal cache; `HD_CACHE` overrides its location.
`HD_TOOLS_TIME_LIMIT` changes the outer hd deadline (default `1h`);
`HD_FUZZ_TIME_LIMIT` remains its fallback. The driver keeps the debug profile
for checked arithmetic. Each child
compiler command has a 30-second deadline and each program a 5-second deadline.

To bypass the launcher, run inside `tools/`:

```sh
hd run fuzz-programs --engine wasmtime --time-limit 1h -- --hd /absolute/path/to/hd --count 1000
```

Options are derived with `std.cli`; `--help` lists them. `--seed` defaults to 1,
`--count` to 1000, and `--minutes` to 0 (no additional time bound). With both
limits, the first one reached stops the campaign. The time bound includes
reduction; saved original findings and counts survive cancellation.
`--keep-going` continues after findings. `--hd` can select a compiler under test
separately from the driver. Both explicit relative `--hd` and `--directory`
paths resolve against `tools/`, following the normal task working-directory
rule; absolute paths are recommended. `--directory` defaults to
`../target/fuzz`, keeping the actual corpus in repository `target/fuzz`.

Every seed shuffles twenty-six construct families and adds up to seven extra
blocks. They combine struct/enum/tuple/optional values, lists, maps, UTF-8
strings, loops, generic `F < Fn` calls, borrowed mutation and box aliasing with:

- generic packets over nested packet, tuple, optional, list and map types;
- generic and dynamic trait dispatch;
- closures captured in loops, stored in structs, copied and invoked later;
- a random cyclic function graph, with alternate and self edges;
- ready and pending bang calls, `join!`, virtual-clock sleeps and wide captured parameter cells;
- named local generic functions, captured defaults, and local types/traits/impls;
- repeated indexed reads in nested loops around borrowed mutation;
- closures with plain and counted captures, returned by functions and by
  other closures, stored in struct fields and lists, coerced to `fn(..)`, and
  passed to `Fn` and `FnMut` bounds;
- generic local functions nested in one another, recursive, with closures
  inside;
- suspending closures with counted captures and cells, run directly, through
  `!` calls of a suspending function, and under `join!`;
- trait objects whose `*mut self` methods store `self`, on a struct and an
  enum, through `*mut dyn` and on the box;
- generic methods bounded by a trait and by `Fn`, at several type arguments.

Deep random expression trees are interleaved with those blocks. Every program
uses `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64` and `usize`, and later
blocks consume earlier witnesses. Tree budgets sample 63–191 nodes and depth 6–20;
planning and rendering use explicit worklists. Recursive generated calls decrease
a fuel argument and execute one successor per level. These are sampling bounds,
not limits of the hd language.

For ordinary seeds, dev and release execute the same source on each engine,
and every output and exit status must equal dev's on Wasmtime. Checked
captures the same `main` through `MemoryConsole` and asserts its output equals
that checksum; on each engine exactly one checked case must pass and its count
audit must report nothing (`count-audit`: a leak or a double free). Every eighth seed deliberately
adds one to its chosen integer type's maximum: dev and checked must report
`integer-overflow`, while release must match a fourth execution whose probe uses
`wrapping_add`. Other panics, missing panics and differing checksums are findings.

For a three-hour campaign, set the outer engine deadline beyond the
campaign's own deadline, so its cancellation cleanup can save the final counts:

```sh
HD_FUZZ_TIME_LIMIT=181min bash scripts/hd-tools.sh fuzz-programs --count 10000 --minutes 180 --keep-going
```

The output directory contains:

- `corpus/seed-N.hd`: the exact generated source; checker rejections also have
  `seed-N.rejected.txt`. Rejections are generator defects, counted separately.
- `findings/seed-N.original.hd` and `.original.txt`: evidence saved before reduction.
- `findings/seed-N.hd` and `.txt`: reduced source, compiler, signature, and outputs.
- `summary.txt` and `compiler.txt`: campaign counts and compiler identity.

Reproduce a seed with `HD=/absolute/path/to/hd bash scripts/hd-tools.sh fuzz-programs --seed N --count 1`.
Reproduce a saved source with `hd check --format json FILE`, then
`hd FILE --engine wasmtime` and `hd FILE --release --engine wasmtime`, and the same with `--engine node`.
The campaign's `checked.hd` contains the most recent checked wrapper.
Exit status is 1 for findings, 2 for setup errors or a rejection rate at least
10%, and 0 otherwise. File each reproducible compiler or std defect with its
reduced source and a failing stage case; also file defects encountered while
implementing or using the fuzzer.

Reduction preserves the failure signature, following the property-preserving
approach of [C-Reduce](https://github.com/csmith-project/creduce). It tries
hierarchical line deletion, then replaces each recorded
expression with a zero of its own type. It preserves the failure signature,
including panic categories and the overflow oracle's raw/wrapping probe pair. It tries typed AST subtree cuts without storing copies of every subtree. Two
line passes surround expression simplification. They visit at most
`4L - 2 + E + N` candidates for L original lines, E legacy expressions and
N expression-tree nodes;
candidate rendering and compilation cost their actual source size. There is
no recursive traversal or unbounded fixpoint. The generator's work is
proportional to tree nodes, emitted text and recorded expressions. Each planned
node is visited once; each rendered node pushes at most five pieces. Counted
work tests cover 1,001 and 10,001-node budgets at depth 20. Campaign work is one
check and three profile runs on each of two engines per seed, with two more
wrapping-reference runs for intentional overflow, plus reduction for findings. Output
writes are proportional to the current seed, without rescanning the corpus.

Focused checks, from `tools/`:

```sh
hd check --all
hd lint --all
hd test src/fuzz_expression.hd --engine wasmtime
hd test src/fuzz_generate.hd --engine wasmtime
hd test src/fuzz_runner.hd --engine wasmtime
hd fmt --check
```

`metrics-store RUN.json DIRECTORY` writes daily goal-metric JSON, history and
README files to the explicit data directory and prints the change summary.
It shares `bench/metrics/pillars.json` with the measurement dispatcher.

`metrics-errors -- HD [ARGS...]` measures independent diagnostic reporting on
the two existing errors-per-run fixtures, returning result rows as JSON. It
uses the common HD fixture, process and diagnostic helpers.

`wasm-size FILE.wasm` reports encoded section and function sizes, imports,
exports, data previews and the existing padded-call/ref.func reachability
heuristic as JSON. It reads the named artifact and never compiles or runs it.

`metrics` runs selected goal metrics with the existing `pnpm run metrics` flags.
The HD controller invokes native measurements directly and shares one temporary
Node worker across the remaining TypeScript measurements.

`metrics-conformance [--suite] [--keep-temp]` emits the conformance metric
results as JSON. The main metrics controller calls its module directly. The
optional suite mode keeps the existing two Cargo tiers and their deadlines.

The `answer-size` goal metric runs directly in the HD metrics controller.
Its shared capture helper retains partial stdout/stderr at a deadline; its JSON
byte counter preserves the previous JavaScript number layout.

The `dead-code` metric uses the native artifact builder, sharing one release-flag
probe per compiler command and cleaning its build directories at controller exit.
It checks encoded import/export names without validating instruction bodies.
Artifact ties use deterministic byte order, as approved on #2514.

The `mistakes`, `diag-location` and `fixit-safety` metrics share one native
`metrics-mistakes` task and one cached set of corpus results. It preserves the
four-case pool, two checks per case and optional fix recheck. The metrics launcher
builds then executes its native artifact, letting the compiler process exit before
a metric task compiles. No Node adapter executes this corpus.

The `disk` metric runs in its native task through the shared task cache. It counts
new package artifacts separately from the fresh measurement cache, and identifies
the toolchain through file metadata. Hard links count once within each tree;
symlinks are not traversed. Its MB labels preserve the previous JS tie rounding.

The `fmt` metric uses its native task to generate the same 10k-line package,
run the formatter twice and compare file snapshots. Elapsed time uses the
approved whole-millisecond clock; changed paths retain UTF-16 ordering.

The `cache-growth` metric uses a native task and preserves the 100-edit fixture.
Capability probes share two named memo records with the remaining TS metrics.
Their directory is separate from `HD_CACHE` and ends with the suite; no previous
run is consulted. Native task arguments carry the measurement cache explicitly,
so formatter children use that cache rather than the SDK build cache.

The native `cache-contention` task preserves the dependency/compilation cache
checks with eight concurrent copies and an offline second pass. Its temporary
trees retry removal with the existing writable-tree walk when cached entries
are read-only. Local Git setup is shared with the diagnostic dependency check.

`build-web-compiler` runs Cargo once for `hd_web` and once for `hd_wat`,
retains the web profile, and publishes the compiler, std bundle and property
engine using the `build-web-compiler` task. `CARGO_TARGET_DIR` selects Cargo and
optimizer output. `HD_WEB_SIZE_REPORT=DIR` adds linked-module attribution;
`LLVM_CXXFILT` selects its demangler. HD owns orchestration, content keys,
link-map parsing, attribution and reports. `host/web-build.ts` supplies
Node package resolution, zlib gzip and WebAssembly loading. Table rendering lives in hd.
