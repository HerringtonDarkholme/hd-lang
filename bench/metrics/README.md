# Goal Metrics

Scripts that check the goal metrics of the new compiler, as listed in the
Goal Metrics section of
[docs/compiler/goals.md](../../docs/compiler/goals.md).
Each metric is one script, judged against its target with no AI and no
agent run.

The owner's rules shape every script:

- **Scripts only.** A metric measures and reports pass or fail.
- **Read-only.** A script never writes to the repository or to the program
  under test. Generated packages, edited copies, applied fix-its and caches
  live in temporary directories, removed at the end of the run.
- **Neutral.** A script takes the `hd` to test as a command and runs it as
  a child process. It imports no compiler code.

## Running

```sh
pnpm run metrics                                  # every metric
pnpm run metrics -- --only mistakes               # one metric
pnpm run metrics -- --only fmt --json /tmp/fmt.json # machine-readable results
pnpm run metrics -- --only edit-latency,fmt       # several
pnpm run metrics -- --pillar 1                    # one pillar
pnpm run metrics -- --list                        # list the metrics
pnpm run metrics -- --hd "/path/to/hd" --only cold-check
pnpm run metrics -- --pillar 2 --max              # with the large runs
pnpm run metrics -- --pillar gate --suite         # the gate, importing CI conformance
pnpm run metrics -- --only long-run-memory --long # the 10-minute soak
```

- `--hd COMMAND` is the `hd` under test. The default is
  `target/release/hd`, the Rust compiler; build it first with
  `cargo build --release -p hd_command`. The daily run measures the shipped
  binary, `--hd target/dist/hd` from `cargo build --profile dist -p hd_command`
  (stripped, ThinLTO). A word of the
  command that names an existing file is made absolute, so relative paths
  work from the repository root. `HD_METRICS_COMMAND` also sets it.
- `--json FILE` writes `{ hd, commit, finished, results, machine }` alongside
  the table, including failed and n/a targets. `finished` is an ISO UTC
  timestamp; `machine` records runner, CPU count and CPU model. Target
  failures still exit 1 after the file is written. A scalar result with a
  matching numeric goal also carries `comparison` with a normalized
  `amount`, `unit`, `direction` (`max` or `min`) and `limit`. The page
  takes status from the result. It draws no ratio for mixed units,
  compound text, zero denominators or legacy rows without a comparison.
- `--keep-temp` keeps the temporary directories, for debugging a script.
- `--suite` reads the Test workflow summaries from the file named by
  `HD_METRICS_CI`. The daily job collects them with `scripts/metrics-ci.sh`.
  Each mode needs the exact checkout commit, all its partitions and the
  expected case count. Missing evidence gives `unknown` (status `n/a`).
  The local known-failure count is always available.
- `--max` adds the largest scale: 64 concurrent checks in `concurrency`.
- `--long` runs `long-run-memory` for 10 minutes instead of 60 s.
  Scheduled jobs run it, the REPL session and the release test comparison on Sundays at 00 UTC and mark it unavailable
  between samples. Explicit selections still run on demand.
- Startup wall time and peak RSS use five samples. CPU uses one timed
  batch of 20 sequential launches, including shell overhead. A zero CPU
  reading is below timer resolution.

The runner prints one line per target as it is judged, then a summary
table, then the counts. It exits 1 when any target fails, and 2 on a usage
error. An `n/a` target never fails the run.

## Daily Publishing

The [daily metrics workflow](../../.github/workflows/metrics.yml) runs on
GitHub's `ubuntu-latest` each day and can be dispatched manually. It builds
the release CLI and runs `--suite --json metrics.json`; failed targets do
not prevent publishing. The explicit JSON output is the runner's only
write outside its temporary measurement directories.

[The metrics-data branch](https://github.com/HerringtonDarkholme/hd-lang/tree/metrics-data#readme)
contains `daily/YYYY-MM-DDTHH.json`, `history.tsv`, and a regenerated README.
The workflow runs at 00:00 and 12:00 UTC, and each run keeps its own file,
named by the UTC date and hour it finished. History retains one row per
run, including repeated runs that day, with value and status columns per
target. Missing targets have empty cells. Each `family <metric>` column
records one vote per run. A failure wins over missing measurements,
which otherwise yield `unknown`. Only a fully passing family earns a pass.
The trend uses stored votes for current catalogue families, so rotating
targets cannot rewrite earlier scores. Legacy votes stay blank.
Adding a target preserves older rows and expands the columns.
Republishing the same `finished` timestamp is idempotent.

The README groups targets by pillar, records the runner and CPU count, and
links the last 28 run files. Its comparison and the Actions summary
list status flips and numeric movements greater than 10%. Smaller timing
changes are marked as noise. The comparison uses the previous history row,
including when both runs share a date. Comparable time, byte and throughput
units are normalized before comparing.

The `metrics-store RUN.json DIRECTORY` hd task writes only the specified
data worktree. Both the remaining TS dispatcher and this renderer read pillar
metadata and lazy measurement routing from `pillars.json`. The workflow creates an orphan `metrics-data` branch on its
first run, then commits and pushes there. A concurrent push is rebased and
retried once, regenerating history from the newly fetched branch so no
concurrent row disappears. Nothing commits daily measurements to main.

For a focused investigation, dispatch the workflow with `only` set to the
comma-separated metric groups. Focused runs upload evidence when
`verify-repeatability` is enabled and do not append partial rows to daily
history. The repeatability mode runs the same built compiler twice on one
runner, then applies `metrics-verify FIRST.json SECOND.json`: every restored
size, dead-code and memory row must have a value, and the
paired targets (check-cost, `list_dir!`, JSON encode and JSON decode)
must agree within 15%. Other paired timing changes remain visible in the report.
A target may exceed its unchanged goal and still be a valid measurement.

Timing comparisons use a warm-up followed by seven interleaved repeats,
reversing their order on alternate rounds. Check-cost and throughput take
the median of ratios computed within each repeat, so the comparison uses
the same runner and local system state. This follows [Google Benchmark's
interleaving guidance](https://google.github.io/benchmark/user_guide.html#random-interleaving).
Throughput calibrates the HD large-minus-small work interval toward a 0.5-second
sample, using a fixed pilot and at most one rebuilt fixture. Node times
one batch of at least 0.5 seconds per paired HD sample and divides by
the number of calls. The outer seven pairs supply the repeated samples.
This keeps faster operations above millisecond timer resolution and
process-startup noise; the document and per-operation throughput goal stay
unchanged. Both encode and decode use the same sampling policy.

The machine record retains the CPU model; `ubuntu-latest` alone does not
identify a CPU. Repeatability comparisons require matching compiler,
commit, CPU model and CPU count.

## Status Of A Target

| Status | Meaning                                                                               |
| ------ | ------------------------------------------------------------------------------------- |
| `PASS` | the measured value meets the target                                                   |
| `FAIL` | it does not, or the measurement failed: a timeout, a crash, or a wrong answer         |
| `N/A`  | this `hd` lacks the feature the target needs, such as `hd fmt`; never a made-up value |

Every script stops a run that exceeds its timeout, kills it, and fails the
target with the timeout in the note. The timeouts are 10x to 50x the
target, so a slow `hd` fails fast instead of holding the run for minutes.

## Pillar 1 Metrics

| Script              | Measures                                                                                                                                                                                                           | Target                                                                                                                               | n/a when                                 |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------- |
| `edit-latency`      | 10k-line package, settled: warm-up `hd check`, then 20 body edits and 20 signature edits, each followed by `hd check`                                                                                               | p50 ≤ 50 ms, p95 ≤ 200 ms                                                                                                            | never                                    |
| `cold-check`        | `hd check` of a fresh copy of the 10k-line package with an empty `HD_CACHE`, median of 3                                                                                                                           | ≤ 1 s                                                                                                                                | never                                    |
| `build-latency` | Pinned num-hd bench executable, dev build with two workers, cold, warm and after a main body edit | Record successful wall time | pinned workspace unavailable |
| `test-latency` | Full num-hd workspace, cold, warm and after a test body edit, plus five generated filtered edits. Weekly release comparison | Record full suite wall time and passing count. Filtered median ≤ 300 ms | pinned workspace unavailable |
| `proptest-perf`         | `hd test` of 3 `it_prop` properties over derived `Arbitrary` types, at 100 and 2,100 `cases`; a failing property with `shrink=500` against `shrink=0`                                                                  | ≥ 100k cases/s; shrink ≤ 1 s                                                                                        | never                                              |
| `unit-test-perf`        | warm `hd test` of 0 selected, 100 and 1,000 generated unit tests, half in `tests:` blocks, half in `_test.hd` modules                                                                                                              | 1,000 tests ≤ 1 s; ≤ 1 ms per test                                                                                  | never                                              |
| `integration-test-perf` | Separate startup and marginal time fits for 0, 2 and 10 integration programs or doc tests, with passing counts checked | ≤ 20 ms per additional program or doc test | unresolved slope |
| `mistakes`          | the [mistake corpus](#mistake-corpus): diagnostics per program, the expected code, the fix-it, the text / JSON size                                                                                                | one diagnostic in ≥ 95%; expected code in ≥ 95%; fix-it resolves ≥ 80%; text / JSON ≤ 240 B                                      | fix-it line: no `fix` field              |
| `answer-size`       | bytes of `hd doc --private` on a struct and payload enum, one failing `hd test`, its JSON test object, one JSON diagnostic object                                                                                                              | doc ≤ 1,000 B; failing test ≤ 800 B; test object ≤ 400 B; diagnostic object ≤ 600 B                                                  | doc line: no `hd doc`                    |
| `determinism`       | 8 or 9 fixed inputs, each run 10 times: exit status, stdout and stderr                                                                                                                                             | byte-identical                                                                                                                       | never                                    |
| `pathological`      | the [stress cases](#pathological-cases) at scales 1, 2 and 4                                                                                                                                                       | at 4x: ≤ 2 s and ≤ 200 MB; growth exponent ≤ 1.3                                                                                     | RSS line: no `/usr/bin/time`             |
| `scale`             | the [scale shapes](#scale-shapes): correct programs repeated and nested at k = 0, n and 4n, through `hd check`, `hd fmt --check` and `hd build`, counting work with `HD_WORK`; node-kind coverage                  | each counter's work over k = 0 grows ≤ 5x per 4x of the program's bytes (allocated bytes ≤ 10x); every node kind in a repeated shape | never                                    |
| `recheck-precision` | small package: modules rechecked after a private body edit, then after a public signature edit                                                                                                                     | 1; that module and its direct dependents                                                                                             | no `modules_checked` in the JSON summary |
| `errors-per-run`    | two files of 10 independent mistakes, one with 2 syntax errors among them                                                                                                                                          | all 10 reported, each once                                                                                                           | never                                    |
| `diag-location`     | the mistake corpus: the reporting diagnostic's line against the marked line                                                                                                                                        | ≥ 95%                                                                                                                                | never                                    |
| `fixit-safety`      | the mistake corpus: errors after applying each offered fix-it                                                                                                                                                      | 100% add no new error code                                                                                                           | no `fix` field, or no fix-it offered     |
| `fmt`               | `hd fmt` on a copy of the 10k-line package, then a second `hd fmt`                                                                                                                                                 | ≤ 200 ms; the second run changes nothing                                                                                             | no `hd fmt`                              |
| `check-cost`        | a checked-arithmetic loop in the optimized pipeline with checks on (a test case run by `hd test --release`) and off (an executable run by `hd run --release`), at two sizes; each time is large minus small        | checked ≤ 1.3x unchecked                                                                                                             | `hd help test` names no `--release`      |
| `dev-speed`         | five micro cases as test cases in the test profile, each run 30 times by one test, under `hd test` (dev pipeline) and `hd test --release` (optimized pipeline); each time is the case minus an empty test | dev ≤ 4x optimized, geomean; no case > 10x                                                                                           | `hd help test` names no `--release`      |

Notes on the choices:

- **Diagnostic size** uses UTF-8 bytes per program. The old ceiling of
  60 estimated tokens at four bytes each translates to 240 bytes. The
  note gives p50, p95 and successful first repairs per decimal kB.
- **`answer-size` budgets** are this harness's proposal, from what an
  agent needs to read: a 60-token diagnostic is about 240 bytes of text,
  and a JSON object about 2.5x its text. The owner may change them. A JSON
  object is measured as `JSON.stringify` writes it, compact.
- **`check-cost` and `dev-speed`** replace `release-check-cost` (owner; [docs/compiler/tiering.md](../../docs/compiler/tiering.md)). The
  profile (checked or wrapping) is observable; the pipeline (dev or
  optimized) is not, and `hd test --release` pairs the test profile with
  the optimized pipeline
  ([`cli.profile.test.release`](../../spec/cli/command-line.md#r-cli.profile.test.release)).
  `check-cost` prices the checks with the pipeline fixed; `dev-speed`
  guards how slow dev code may run with the profile fixed. Check-cost reports n/a when either adjusted time is below 50 ms.
  Dev-speed fails when a sample remains below its noise floor. Both report n/a for an
  implementation whose `hd help test` names no `--release`, one with a
  single pipeline
  ([`cli.profile.pipeline.one`](../../spec/cli/command-line.md#r-cli.profile.pipeline.one)).
- **`recheck-precision`** reads `modules_checked`, a number in the summary
  object of `hd check --format json`: the modules the run type-checked
  rather than reused. The CLI specification has no such field yet; the name
  is this harness's convention until it does.
- **Fix-its** are read from a `fix` field of a JSON diagnostic object: one
  fix with a list of edits, each a `span` with 1-based `line` and `column`
  (UTF-16), an optional 0-based `offset`, and a `replacement`. With no
  `fix`, a `fixes` list of exactly one entry counts;
  [`cli.json.diagnostic.fields`](../../spec/cli/command-line.md#r-cli.json.diagnostic.fields)
  names no fix-it field yet.
- **`mistakes`** uses each fixture's tool: `hd check` by default, or
  `hd lint` for `# tool: lint`. Both use `--tests FILE`, so a mistake inside
  a `tests:` block is checked too
  ([`cli.check.tests`](../../spec/cli/command-line.md#r-cli.check.tests)).
  JSON size counts each actual diagnostic line in UTF-8 bytes, excluding
  its newline and the command summary. Sizes are summed per program.
  Every offered alternative on the primary diagnostic is checked from the
  original source. Resolution measures the first choice over all programs.

### Real project timings

Set `HD_METRICS_NUM_HD` to a clean num-hd checkout. CI pins
`ae72a4879709d039a02516654f6c7a50d10a45b2`. The workspace consists of
libraries, so `build-latency` builds its separate `bench` executable.
`test-latency` runs the full workspace. Each command and profile has its
own copy and empty cache. The second run reuses both. The third changes
one body before timing. Copying, settling and editing are outside the
timer. The full test time includes compilation and execution. The test
count must be positive and remain unchanged across phases.

## Pillar 2 Metrics

| Script             | Measures                                                                                                                                                                                                                                         | Target                                                                                                              | n/a when                                                                                   |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| `resources`        | CPU time and peak RSS of `hd check`, `hd test` and `hd build` on the small, 10k and 50k packages, each cold (fresh copy, empty `HD_CACHE`) then warm; one line per run                                                                           | warm check of 10k lines ≤ 0.2 CPU-s and ≤ 50 MB; every other run completes within its timeout                       | no `/usr/bin/time`                                                                         |
| `long-session`     | RSS of one REPL session over 1,000 inputs, sampled with `ps` every 50 inputs, driven in process by `cargo test -p hd_command --features wasmtime long_session_plain -- --ignored` (the session API the REPL uses; the `--hd` command is not run) | growth from input 100 to 1,000 under 100 KiB per input on 16 KiB pages, scaled by the page size (owner) | no cargo                                                                                   |
| `startup`          | wall time, CPU time and peak RSS of `hd --version` (or `hd version`, else `hd help`) and of `hd check empty.hd` just written and settled, CPU averaged over 20 launches                                                                                            | ≤ 20 ms; ≤ 10 MB                                                                                                    | CPU and RSS lines: no `/usr/bin/time`                                                      |
| `concurrency` | Same and distinct edits in copies sharing a primed cache, N = 1, 4, 16 (64 with `--max`). Per-agent p95, completions/s and CPU per completion | p95 ≤ 1.5× solo, scaled above the core count | CPU details require system time statistics |
| `disk`             | files `hd check`, `hd test` and `hd build` add to the small package; the toolchain's size is a second line with no target                                                                                                                        | ≤ 10 MB                                                                                                             | never                                                                                      |
| `parallel-speedup` | cold check of the 50k package (10k when 50k times out) with 1 thread, then with one per hardware thread                                                                                                                                          | ≥ 0.6 × physical cores, up to 8                                                                                     | no documented thread count                                                                 |
| `cache-contention` | 8 checks at once that fetch one dependency into one empty cache; the same for a compilation cache                                                                                                                                                | intact cache, same pack bytes and checked modules as one cold check, no warm rechecks                                                                              | no git or `hd add`; an `hd add` that writes nothing under `HD_CACHE`; no compilation cache |
| `cache-growth`     | compilation cache size after 100 edits and checks, with the documented cap set to 5 MB                                                                                                                                                           | ≤ 5 MB                                                                                                              | no compilation cache, or no documented cap                                                 |
| `io-per-check`     | source files a warm check opens for reading after a one-module edit, by `strace`                                                                                                                                                                 | ≤ 1                                                                                                                 | no unprivileged tracer (always on macOS); no compilation cache                             |
| `fetch-dedup`      | connections to a local remote when 4 worktrees check, one after another, with one shared cache                                                                                                                                                   | as many as the first worktree's                                                                                     | no git or `hd add`; an `hd add` that writes nothing under `HD_CACHE`                       |

Notes on the choices:

- **Timeouts.** `resources` gives each run 30 s at small and 10k lines, and
  150 s at 50k. A command is skipped, as a failing line, at a size above
  one where it timed out. Every command is skipped at a size where
  `hd check` timed out, since test and build type-check too.
- **Weekly scaling** uses three repeats of cold, warm and edited dev builds
  at 1, 2 and 4 workers on two generated 50k packages (chain and independent
  modules) and the pinned num-hd bench. Each triplet has a private cache.
  Compare medians within project and phase. The 81 launches replace the
  daily cold check on the Sunday midnight run on ubuntu-latest.
- **Bounds this harness proposes.** `long-session` allows 100 KiB per kept input
  (scaled by the page size), and `concurrency` scales its bound past the core count to
  1.5x × N / cores. The owner may change both.
- **`startup`** judges CPU time against the 20 ms wall target too. Its wall
  time includes `/usr/bin/time`'s own start, about 1 ms.
- **`long-session`** runs the REPL's session in the `hd_command` test, since bare
  `hd` needs a terminal. Its inputs each show the value 1000000 + i
  (`cli.repl.value`). It takes cargo, the `wasmtime` feature and minutes
  (an input's build time stays nearly flat),
  and prints the per-input build and run time and the journal size with
  each RSS sample. The bound is 100 KiB per kept input (owner), on 16
  KiB pages and scaled by `getconf PAGESIZE`; the Linux figure is
  unmeasured. `long_session_mixed` adds declarations and later reads.
- **Settled files.** hd trusts a file's stamp only once its mtime and
  ctime are 2 s old (`SETTLE`, git's racy-clean rule), and reads a newer
  file on every run. `edit-latency`, `io-per-check` and `cache-contention`
  wait until their generated packages settle (`settle` in `tools/src/metrics_temp.hd`), as
  an agent's tree does a few seconds after a checkout; `startup` reports
  `hd check empty.hd` both just written and settled.
- **Toolchain.** When a script that the `--hd` program runs (a file named in
  the command) lies in a Node package with `node_modules`, that folder is the
  toolchain, and the `disk` toolchain line says so. The toolchain is
  installed once per machine, so it has its own line, with no target, and
  the per-worktree artifacts line leaves it out. A native program is never run from
  `node_modules`, even in a checkout that has one. Otherwise it is the
  program on PATH and the files the command names. A hard-linked file counts once. `HD_CACHE` is shared per
  user ([`cli.cache.shared`](../../spec/cli/command-line.md#r-cli.cache.shared)),
  so the note gives its size but the artifacts line leaves it out.
- **Dependencies without a network.** [`metrics_remote.hd`](../../tools/src/metrics_remote.hd) makes a
  local repository and a temporary `GIT_CONFIG_GLOBAL` whose `insteadOf`
  maps `https://hd-metrics.invalid/` to git's `ext::` transport. That
  transport runs a script that logs each connection and serves the
  repository with `git upload-pack`. `GIT_ALLOW_PROTOCOL=ext` blocks every
  other transport. hd fetches with the system's git
  ([`cli.dep.git`](../../spec/cli/command-line.md#r-cli.dep.git)), so the
  log counts connections. Git's packfile trace provides the number of
  received pack bytes for the one pinned revision. A missing trace is
  inconclusive. The compilation probe sums JSON module counts. Per-directory
  run records can grow even when all compilation work is shared.
- **A compilation cache** is found by checking the small package, which has
  no dependencies, with an empty `HD_CACHE`. Files written there, or
  inside the package, are the cache.
- **Documented controls.** A thread count is `HD_THREADS`, `HD_JOBS` or
  `HD_PARALLELISM` in any help text, else a `--jobs`, `--threads` or `-j`
  flag in `hd help check`. The variable wins because `hd help check` lists
  `--jobs N`, which `hd check` rejects. A cache cap is an `HD_CACHE_…_MAX`, `_CAP` or `_LIMIT`
  variable in a help text, set to a byte count. These names are this
  harness's convention; the CLI specification names none yet.

## Pillar 3 Metrics

| Script                  | Measures                                                                                                                                                                                                               | Target                                                                                                              | n/a when                                           |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------- |
| `runtime` | Two matched programs per UTC day, one kernel and one other workload. Wasmtime AOT vs Go and Rust. Median of three fresh processes after a preflight | Each ≤ 1.5× native | hd command requires a wrapper |
| `allocations` | Guest allocation events per iteration | Zero for loops, at most one for a chain | Guest allocator events unavailable |
| `size-startup-heap`     | release Wasm size of a tiny program and of the micro cases; start to first output; peak RSS of two micro cases beyond a no-work program, against Node                                                                  | tiny ≤ 2 KB; ≤ 5 ms; ≤ 2x Node                                                                                      | size: no `.wasm` written; heap: no `/usr/bin/time` |
| `host-call-overhead`    | a loop of `println`, `read_text!` or `FsRead.list_dir!` minus the same loop without the call                                                                                                                           | ≤ 1 µs; ≤ 10 µs; ≤ 5 µs                                                                                             | never                                              |
| `suspension-overhead`   | a loop of `echo!(i)`, `join!` or `race!` of two ready tasks minus a loop of plain calls                                                                                                                                | ≤ 100 ns per await; ≥ 1M tasks/s                                                                                    | never                                              |
| `serde-throughput`      | `std.encoding.json.encode` and `decode` of a 45 KB list of derived records, at calibrated repeat counts, against Node's `JSON`                                                                                                 | ≥ 0.5x Node's MB/s                                                                                                  | never                                              |
| `text-throughput`       | `StringBuilder` building, `split` and `Regex.find_all` over `word-I` text, at two sizes, against Node                                                                                                                  | ≥ 0.5x Node's MB/s                                                                                                  | never                                              |
| `dead-code`             | release size of the 1k and 10k generated packages with an executable that calls every module; a std-free program with and without unused `use` of 5 std modules                                                        | re-based after spike S7 measures real section sizes (the script still gates ≤ 10 KB per 1,000 lines); no unused std | never                                              |
| `long-run-memory`       | RSS of a simulated JSON service, sampled 30 times over 60 s (10 min with `--long`)                                                                                                                                     | growth after the first quarter ≤ 10 MB                                                                              | never                                              |

Notes on the choices:

- **Programs.** [`metrics_artifact.hd`](../../tools/src/metrics_artifact.hd) writes each program
  (a [fixture](#fixtures) package, or a bench/programs case as `src/main.hd`)
  as a package named `bench` and builds it with `hd build --release`
  (plain `hd build` without `--release`). A `.wasm` file the build wrote
  runs as `hd FILE.wasm`
  ([`cli.wasm.run`](../../spec/cli/command-line.md#r-cli.wasm.run)), an
  executable file runs directly, and with neither the program runs with
  `hd run`. Every result line's note says which.
- **Differences, not totals.** A process run includes start-up and
  instantiation. Each measurement takes the difference of two programs
  that differ only in the work: a size, a repeat count, or the call under
  test. Runs interleave after a warm-up run of each, and the value is the
  median of the paired differences.
- **Node comparisons** are self-timing JavaScript programs. Throughput
  takes one warmed, duration-normalized sample per paired HD run; the
  outer seven pairs supply the median. The separate native runtime probe
  uses the bench catalogue and validates every output against expected.out.
  It needs Go, Rust, Node and Python 3.11 or newer.
- **Heap.** No portable heap counter exists, so `size-startup-heap` and
  `long-run-memory` use RSS, from `/usr/bin/time` or `ps`. A nonpositive baseline-adjusted peak on either side yields n/a.
- **Artifacts** use the compiler's native `.cwasm` output for execution.
  Portable Wasm size and dead-code measurements explicitly build with
  `--format wasm`; native image bytes are never reported as Wasm bytes.
- **Allocations** count guest events only in a checked audit runtime.
  Report unknown until the counters are available. Host heap deltas and
  garbage collections cannot establish guest allocation counts.
- **Bounds this harness proposes.** The architecture gives examples, or no
  number, for these: the Fs (10 µs) and serde-boundary (5 µs) call budgets,
  100 ns per await and 1M tasks/s, 10 KB per 1,000 lines, the 20 ms doc test budget, and 10 MB of long-run growth. The
  owner may change them.
- **Unused std** is judged two ways: unused `use` declarations must not
  change the program's size, and the std-free program's Wasm import and
  export names must hold no std module name as a word (the spec/std/ file
  names, less words a runtime uses for its own helpers, such as `host`).
- **Property regressions.** A failing property saves its stream
  ([`std-testing.prop.regression-replay`](../../spec/std/testing.md#r-std-testing.prop.regression-replay)),
  so `proptest-perf` runs every `hd test` in a fresh copy of its package.
  It passes `--seed 7` when `hd help test` names `--seed`.

## Correctness Gate

| Script                  | Measures                                                                                                                                                                                                                     | Target                 | n/a when                                         |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------- | ------------------------------------------------ |
| `conformance` | Test run for this commit, unlisted pass rate per driver mode and CLI, plus the root `KNOWN_FAILURES.tsv` count | 100% per mode, 0 known | missing or mismatched CI evidence |
| `incremental-soundness` | a seeded script of 16 edits to the small package: after each, `hd check --tests --format json` in the working copy, with its own cache, against a fresh copy with an empty cache; `hd test --format json` too every 4th edit | 100% match             | no compilation cache: a 4-edit sample still runs |

- **Conformance** reads the tiers' summary lines, so the listed known
  failures are excluded from the pass rate. It runs the checkout's dev
  build through cargo; the `--hd` command is not used.
- **Soundness edits** are a private body edit, a public signature edit, a
  type error put into a body or taken out, a broken test expectation or its
  repair, and a new public function. Two runs match when they exit alike and
  report the same diagnostics (code, severity, file, line, column, message)
  and test outcomes, in any order. Without an incremental mode, a mismatch
  still fails: it shows nondeterminism.

## Fixtures

Every hd program a metric runs or generates is a file under
[`fixtures/`](fixtures), one directory per metric, never a string in a
script. [`metrics_files.hd`](../../tools/src/metrics_files.hd) reads them:

- A **program fixture** is a `.hd` file that checks as it stands. A line
  ending in `# param: NAME` holds one integer literal outside its strings,
  which a metric replaces, as a loop count; the literal written there is
  the default. `PROGRAMS` names each package a metric builds: which
  fixture becomes which file, and the capabilities its `hd.toml` grants
  ([`cli.cap.table.required`](../../spec/cli/command-line.md#r-cli.cap.table.required)).
  `program_files` in `tools/src/metrics_programs.hd` gives one's files.
- A **template**, `.hd.tmpl`, is the hd text of a generator: `{{name}}`,
  `{{name ARG...}}` for a function, the line blocks `{{#each name}}`,
  `{{#if name}}` and `{{#unless name}}`, and `{{! comment }}` lines. The
  package generator ([`metrics_generate.hd`](../../tools/src/metrics_generate.hd)), the test packages of
  `unit-test-perf` and `integration-test-perf`, the `dev-speed` test
  wrapper and the [pathological cases](#pathological-cases) are templates.
- The **mistake corpus** ([`fixtures/mistakes/`](fixtures/mistakes)) and the
  `errors-per-run` files carry line markers instead.

[`check-metrics-fixtures`](../../tools/tasks/check-metrics-fixtures.hd) checks all of them
with one `hd`: each program package with its default params and each
generator's output at its smallest size checks clean (`hd check --tests`),
each mistake program reports its expected code and no code beyond its
`# cascade:` list, its `# fixed:` variant checks clean, and each
`errors-per-run` file reports its marked lines. A fixture file no check
uses fails too. `cargo test -p hd_command --test all metrics_fixtures` runs it
through released stage0 with the `hd` it builds as the compiler under test,
so CI fails when a language change breaks a
fixture; then update the fixture to the current hd.

```sh
bash scripts/hd-tools.sh check-metrics-fixtures [--hd "COMMAND"] [--cache DIR] [--verbose]
```

`--cache` names the cache of the checks, which otherwise start with an empty
one and compile std and the compiler's own programs again.

`--verbose` prints what hd reports for each mistake program.

## Mistake Corpus

[`fixtures/mistakes/`](fixtures/mistakes) holds 69 programs, one per
distinct mistake in
[docs/audit/hd-writing-log.md](../../docs/audit/hd-writing-log.md),
deduplicated and restated in current hd. Each holds exactly one mistake.
Its header says what the mistake is, which log rows it comes from, and the
code it gets; its mistake line ends in the conformance line marker
([spec/conformance/README.md](../../spec/conformance/README.md)):

```text
# mistake: Python's `not` for logical negation
# log: 2026-09-29 property-test trial; 2026-10-05 GADT variant results
# expect: syntax-error
# fixed:     !ready

fn negate(ready: bool) -> bool:
    not ready  # diagnostic: syntax-error
```

- `# expect:` is the code the specification gives the mistake, and the one
  `check-metrics-fixtures` requires. Warnings use `# warning: CODE` as the line
  marker.
- `# tool: lint` selects lint for a migrated lint finding or cascade.
  Without it, the fixture uses check. JSON, text and fixed-program checks
  all use the selected tool.
- `# fixed:` is optional: the corrected text of the marked line. `\n`
  starts another line, and `# fixed-lines: N` replaces N lines. No metric
  reads it; it confirms the program holds no other mistake.
- `# cascade: CODE, ...` is optional: codes hd also reports as a
  consequence of the one mistake, such as `not-writable` after a rejected
  `mut` on a type. The fixture check allows them; the `mistakes` metric
  still counts the program as more than one diagnostic.
- Log rows left out: runtime failures, mistakes inside `lib/std` or the std
  loader, compiler bugs that the specification makes valid code, mistakes
  that need a package layout or a host, and mistakes the language has since
  made valid, such as a Rust literal suffix (`1u32`) or `Result.unwrap()`.

## Pathological Cases

[`metrics_pathological.hd`](../../tools/src/metrics_pathological.hd) renders each case from its
template in [`fixtures/pathological/`](fixtures/pathological) at a scale
of 1, 2 or 4; the budget applies at 4. Every program must type-check, so
the nesting cases stay below 160 levels at scale 4: the spec lets an
implementation limit nesting
([`grammar.limit.nesting`](../../spec/lang/02-grammar.md)), and deeper
source is a `nesting-too-deep` error, not a stress case.

| Case                | At scale 4                                                                             |
| ------------------- | -------------------------------------------------------------------------------------- |
| `overlapping-from`  | 1,600 locals bound by `Cents::from(N)`, each choosing between two `From` impls (F-626) |
| `deep-blocks`       | `if` blocks nested 72 deep                                                             |
| `deep-parens`       | an expression nested 144 parentheses deep                                              |
| `method-chain`      | 2,000 chained string method calls                                                      |
| `iterator-chain`    | 4 independent chains of 32 `map` and `filter` stages each, with typed closures         |
| `wide-list-literal` | one list literal of 20,000 integers                                                    |
| `large-enum-match`  | a 1,000-variant enum and an exhaustive match                                           |
| `deep-generic`      | `Wrap[Wrap[...[i32]]]` 64 levels deep                                                  |
| `question-chain`    | one function of 1,000 `?` propagations                                                 |
| `big-file`          | one file of about 20,000 lines                                                         |

The scaling check takes the growth exponent k of `(time - start-up) ~
size^k` from scale 2 to scale 4, where start-up is the median check of a
one-line program. k ≤ 1.3 counts as near-linear. When the work beyond
start-up stays under 100 ms at scale 4, growth is within noise and passes.

To print one program: `bash scripts/hd-tools.sh metrics-source pathological CASE SCALE`.

## Scale Shapes

The `scale` metric scales correct programs generated for it alone (owner: "don't optimize diagnostic for now, optimize correct code").
[`metrics_scale.hd`](../../tools/src/metrics_scale.hd) renders each shape from its template in
[`fixtures/scale/`](fixtures/scale): items, generics, rows, `use` and
modules, statements, expressions, patterns and types repeated k times
(n = 500, fewer where one line holds them all), and nests k levels deep
(n = 16, fewer where 4n would pass a limit). Copies are numbered with
four digits, so a repeated shape's source grows exactly 4x.

Each shape runs at k = 0, n and 4n through `hd check`, `hd fmt --check`
and, where it builds, `hd build`. Each run is serial (`HD_JOBS=1`) from a
copy of one warm std cache, with `HD_WORK=FILE`: `hd` then writes the
totals of its work counters (`crates/hd_base/src/work.rs`) to FILE as
JSON: the allocator's allocations and bytes, the in-run tables' hashes,
and every opt-in `work::count_*` site of the compiler. A counter's work
over k = 0 that grows more than 5x per 4x of the program's bytes is
superlinear (an indentation nest's bytes grow faster than 4x), with one
doubling more for allocated bytes, whose buffers round up. For `hd fmt`,
`stage_copied_bytes` alone is judged against the source and the formatted
files together, since the formatter copies both. Counters
under 1,000 units at 4n (1 MB for allocated bytes) are not judged. A
failing line names the counter and its two counts. The `known` rows in
`tools/src/metrics_scale.hd` list the counters already filed as issues; such a line
passes until it turns linear, then fails until its row is removed, and any
other counter of it still fails. The
counters do not see work that neither allocates nor hashes, such as a
linear scan per lookup.

Beside the shapes, the check runs programs that hd code writes: a row of
[`metrics_scale_checks.hd`](../../tools/src/metrics_scale_checks.hd) (run
by `hd check`, or `hd lint`) or
[`metrics_scale_builds.hd`](../../tools/src/metrics_scale_builds.hd)
(`hd build`, `hd build --release`, `hd test`) names a function from a size
to a program. They hold the shapes that a stage once met with a cost that
grew faster than the program, many of them wrong programs. A row adds to
the judgement above:

- `says`: the diagnostics that the program must have at each size, such as
  one code once, or once for each unit of the size.
- `power`: the power of the size that the cost may grow with, 1 unless the
  row says otherwise. 0 is a cost that stays, compared whole.
- `prints`: what the built program prints at the large size.
- `module_bytes`: the bytes of the module that a build writes, judged as
  one more counter.
- `hashes` first loses 28,672, which a run pays once when the tables that
  std filled grow.

A row whose two sizes are equal is a program at a limit of the language or
of an engine: it runs once, and only what it says and prints is checked.

The coverage table closes the run. Of the parser's closed `SyntaxKind`
set, as `parse_check --tree` dumps each shape, every kind must appear in
a repeated shape, so a new kind with no shape fails; the kinds a nested
shape holds are reported with the misses listed. `Error` (only source
that does not parse) is exempt.

`HD_SCALE_SHAPES=A,B` measures only those shapes and programs. To print one package:
`bash scripts/hd-tools.sh metrics-source scale SHAPE K`. The
self-test builds `hd` with `--features plant-quadratic`, which hashes
every pair of source lines while `HD_WORK` is set; a repeated shape then
fails.

## Layout

| Path | Holds |
| --- | --- |
| `../../tools/tasks/metrics.hd` | runner |
| `../../tools/tasks/` | native metric tasks |
| `../../tools/src/metrics_control.hd` | selection, progress and reports |
| `../../tools/src/metrics_bench.hd` | shared timings, statistics and target judgments |
| `../../tools/src/metrics_files.hd` | fixtures, templates and manifests |
| `../../tools/src/metrics_generate.hd` | seeded package and test generators |
| `../../tools/src/metrics_shapes.hd` | scale and pathological source generators |
| `../../tools/src/metrics_capture.hd` | bounded capture, first output and RSS samples |
| `../../tools/src/metrics_usage.hd` | CPU and peak RSS |
| `../../tools/src/metrics_io.hd` | file tracing and parsing |
| `../../tools/src/metrics_temp.hd` | temporary trees and cleanup |
| `../../tools/src/metrics_capability.hd` | compiler capability probes |
| `fixtures/` | measured programs and templates |
| `programs.json` | program package definitions |
| `pillars.json` | ordered task catalogue |

Helper tests live beside their HD implementations and use scripted effects.

CPU time and peak RSS come from `/usr/bin/time -l` on macOS and `-v` on
Linux, written to a temporary file with `-o`. Each run starts in its own
process group, so a timeout kills `hd` and every process it started.

## Generated Packages

`generatePackage({ seed, lines })` writes modules `src/m000.hd`,
`src/m001.hd`, ... of about 130 lines each from
[`fixtures/package/module.hd.tmpl`](fixtures/package/module.hd.tmpl), plus
`src/lib.hd`, one integration test and `hd.toml`. A module has a struct, an
enum with payloads, a trait and its impl, a `match`, a `?`, loops, a
`tests:` block of two cases, and helper functions drawn from the seven
shapes of [`helpers.hd.tmpl`](fixtures/package/helpers.hd.tmpl). Module K
imports module K-1, and sometimes K-3. The same seed and size give the
same bytes. Each module has two edit sites: the private body line
`let bump = +N` in `tweakK`, and the public signature of `shapeK`, which
gains a defaulted parameter so its callers still type-check.

## Adding A Metric

A new metric is added the same way:

1. Write the measurement in `tools/src/` and register its native route in
   `tools/src/metrics_control.hd`. Reuse the shared metric and process helpers.
2. Put its hd programs under `fixtures/NAME/` and name their packages in
   `programs.json`, or render a template from a generator
   that `check-metrics-fixtures` checks; run `check-metrics-fixtures`.
3. Add its pillar, summary and native task to `pillars.json`, in the order
   of the Goal Metrics tables.
4. Add a row to its pillar's table above, with its n/a condition.

`metrics_usage.Timer` gives CPU time and peak RSS. `metrics_generate.generate_package!` supplies generated packages.

The dispatcher loads only selected measurement modules. `errors-per-run` runs
directly in HD; the standalone `metrics-errors` task remains available. Its tool
cache stays separate from the compiler measurement cache, and `--keep-temp`
retains its fixture directory.

The HD controller owns selection, progress, summary and JSON output. Every
measurement runs in HD, with shared capability probes and private compiler
caches. CPU model metadata comes from `/proc/cpuinfo` on Linux or `sysctl` on
macOS and is omitted when unavailable.
