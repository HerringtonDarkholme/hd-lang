# Benchmarks

| Question | Suite | Command |
| --- | --- | --- |
| Runtime, memory and output across languages? | [programs](programs/cases.toml) | `bash scripts/hd-tools.sh bench` |
| Focused runtime smoke check? | programs tagged `quick` | `bash scripts/hd-tools.sh bench --quick` |
| One workload or category? | programs | `bash scripts/hd-tools.sh bench --only lru --lang rs,go,js` or `bench --tag string` |
| Compile-time scaling? | [generated package](compile/generated), [JSON decoder](compile/json-decode) | `bash scripts/hd-tools.sh generate-bench`; `bash scripts/hd-tools.sh json-decode` |
| Compiler goals and development costs? | [metrics](metrics/README.md) | `pnpm run metrics` |
| External regex-engine comparison? | [rebar](external/rebar/README.md) | See its setup and runner |
| Dynamic RC operations or conservative sites? | ownership cost gates below | `bash scripts/hd-tools.sh count-operations`; `bash scripts/hd-tools.sh conservative-sites` |

The default timing set has twenty-four representative workloads, including the published Kostya, AWFY, PLB2 and LangArena ports. `--quick` selects
eight smoke workloads. Focused microdiagnostics remain available with `--only`
or `--tag micro`, and do not extend default runs. The hd target is three minutes end to end. Input sizes are common across
every language; reference languages may take longer or shorter.

Every runtime workload lives in `programs/<name>/`, with `main.hd`, available
language ports, `expected.out`, and per-file provenance in `SOURCE.md`.
Package helper modules stay beside their root. `cases.toml` records tags,
input descriptions and runtime argument vectors for both tiers. Each hd port
reads the same runtime arguments/files as its peers. `readFiles` lists the
exact file paths its guest may read; the harness applies those scopes to
fresh, warm and checked runs. The quick tier
selects representative smoke workloads and keeps their inputs identical to full, so both
use the same checked stdout. No language gets a smaller workload.

The harness requires Python 3.11+ for standard-library TOML parsing, Node,
and a prebuilt Wasmtime-enabled hd (`--hd PATH`; default `target/release/hd`).
Selected reference languages require their toolchains: `rustc`/Cargo, Go,
or MoonBit (`MOON` overrides `moon`). `--lang hd,rs,go,js,mbt` selects
languages; `--no-refs` runs hd alone. Missing selected tools fail the run.

`--quick` uses V8 and three samples; full defaults to V8 and Wasmtime with five.
Each sample starts a fresh process. A discarded preflight validates stdout
before timing, and every measured execution must match `expected.out` too.
Reports retain medians, spreads, peak RSS, raw stdout/stderr, artifact bytes/formats and build wall time,
Node/V8 versions and `results.json` under `target/bench` (`--work DIR`).
`--runs N`, `--engines node,wasmtime`, `--warm-module`, `--checked DIR`,
and `--backend NAME` retain focused study modes. Warm-module
activation is reported separately from process wall time. MoonBit builds its native backend, alongside native Go and Rust.
MoonBit ports use moonbitlang/core only, except regex-scan, which uses moonbitlang/regexp at the version `bench/programs/moon.mod` pins.
MoonBit builds with `MOON_COLLECT_REF_CYCLE=1`, its cycle collector, since hd always collects cycles.
Rust ports use no `unsafe`, since hd has no way to skip a bounds check or follow an uncounted pointer.
Its executable path comes from MoonBit's JSON artifact protocol. All native
reference build times remain outside process execution samples.

With `HD_WAT=1`, builds emit named WAT beside raw Wasm. V8 builds request
portable `.wasm`; Wasmtime builds produce native `.cwasm` before timing,
so its process samples include loading and deserialization, not compilation. `scripts/ir-audit.py WORKDIR` inspects those modules.

For named native samples on macOS, build with `HD_PROFILE=perfmap hd build --release --engine wasmtime`, then run `HD_PROFILE=perfmap samply record -- hd build/release/NAME.cwasm --engine wasmtime -- ARGS`; the pinned Wasmtime supports perf maps on macOS and Linux, while `HD_PROFILE=jitdump` requires Linux.

The LRU and Merkle reference sources are unchanged Hanabi files pinned in their
`SOURCE.md` records. Kostya programs preserve raw sources beside input/output
adapters; AWFY programs preserve their JS and add attributed native Rust/Go ports.
Their per-program records name licences, revisions, adapters and representation
differences. Cargo manifests retain each published program's release profile.
Other existing ports are repository-authored; timing-only tails live in the harness.
The tuple-ordering probes print checksums instead of elapsed guest time.

## Ownership-Cost Gate

The shared catalogue marks 44 ownership inputs with `audit = true`: the 36
canonical inputs from the migration, plus AWFY Havlak, AWFY CD, PLB2 Sudoku,
LangArena Life and the four Kostya/AWFY ports.
Focused microchecks are not silently added to that gate.

Two measurements catch ownership-cost regressions: dynamic count operations per
benchmark program, and static conservative emitted sites per reason. No
expected number is committed. CI compares each change with its merge base's
measurement:

- **Where the base comes from.** Each Test run on main stores its measurement as
  the `ownership-costs` artifact. A branch or pull request run reads the one of
  `git merge-base HEAD origin/main`. If that commit has none (its run was
  replaced, or the artifact expired), it reads the newest ancestor that has one.
  If none exists, the run only reports. Nothing is built again to measure the base.
- **Decreases pass** and are listed in the job summary.
- **Increases fail** unless a commit since the base measurement has a line
  `Cost-OK: <reason>`. The summary lists each increase per program and per reason,
  with the accepted reason.

Each program and each reason is judged on its own: a cut in one cannot hide a rise
in another. A new benchmark is reported only; a new conservative reason starts
from zero, so any site under it is an increase.

## Dynamic count operations

Every study and runtime benchmark runs once with the optimized guest release
pipeline, the checked runtime, default V8 and seed 0. The table records retains,
releases, sole-owner tests and their sum, `total`. Counts use decimal strings to
preserve u64 precision; aggregate totals and deltas keep arbitrary decimal precision.

Build the native tool in dev mode, then measure:

```sh
CARGO_BUILD_JOBS=2 cargo build -j2 -p hd_driver --example count_ops
bash scripts/hd-tools.sh count-operations
bash scripts/hd-tools.sh count-operations --base OLD/actual.json
```

`--base FILE` compares with an earlier run's `actual.json`; `--cost-ok REASON`
accepts its increases. `--only bench/programs/map-count/main.hd` selects exact paths for a
focused check. `--output DIR` selects scratch modules, `actual.json` and the
Markdown summary; `--compiler FILE` selects a prebuilt `count_ops` example. Each
child program has a 60-second limit and compilation has a ten-minute limit.
Set `HD_TOOLS_TIME_LIMIT` above the launcher's ten-minute default for longer batches.

The hd task owns compilation, cache validation and reporting; the small
`host/count-operations.ts` adapter only instantiates V8 and reads its counters.
Moving that adapter changes the source fingerprint once, so earlier cached
results miss without being enumerated or deleted. The result-key delimiter
format and stored JSON schema stay unchanged.

A local run executes only the modules it has not seen. Each program's counts are
stored under `target/count-ops/results`, named by the digest of the module, the
program path, the Node version and options, the `host/` sources, including the V8 counter adapter, runtime arguments, exact read scopes and
explicit input-file bytes. Each distinct input file is hashed once per invocation.
`--no-cache` executes every program; CI always does. A stored result would hide a
count that changes between runs of identical bytes, and only full runs can catch
that.

Uniqueness counts cover the executed sole-owner decision in list/map changes,
list reservation, list-to-string conversion, string growth and erased-box
extraction. A release's last-owner branch belongs to that release rather than
an additional uniqueness operation. The existing checked retain/release
counters count actual operations on heap objects; null/static no-ops and the
collector's private trial-deletion bookkeeping do not add counts. Unchecked
builds keep their original loads and comparisons.

Those no-ops still cost something. `No-op calls` counts the retains and
releases that reached the runtime and found no count: static data or a frame
slot behind an address only the page table can place. `Skipped by a test` counts
those a test at the call site turned away (`selfhost/src/wasm_opt/count_tests.hd`), which cost the
test, not the call. Both are outside `total`. Their sum is judged per program
beside `total`, so a cut in one can't pay for a rise in the other.

The stage case [operation-counter-loop.hd](../crates/hd_driver/tests/cases/counts/operation-counter-loop.hd)
and its focused driver test execute both loop variants. The extra owner adds
1,000 retains and 1,000 releases and is an increase for the comparator CI uses.

## Conservative emitted sites

CI also compiles only the study and runtime benchmarks and counts static
emitted sites by reason, including std and generated runtime bodies. This
counts the places where a module contains ownership work, independently of
how often a benchmark executes them. The Rust corpus reader's `bench`
selection reads no conformance, stage, example or guide files.

```sh
bash scripts/hd-tools.sh conservative-sites
bash scripts/hd-tools.sh conservative-sites --base OLD/actual.json
cd tools && hd test src/conservative_sites.hd && hd test src/conservative_site_files.hd
```

Only `conservative: ` reasons are judged. Named reasons are deliberate and stay
visible in the report.

The command forces the optimized guest release pipeline and the complete
benchmark set, using native dev builds with two workers. A skipped, panicked,
missing or duplicate benchmark fails the gate. It writes `actual.json`,
`summary.md` and raw corpus TSVs under `target/conservative-sites`; CI puts
the reason table in its summary and uploads those artifacts.

`--base FILE` and `--cost-ok REASON` work as above; `--output DIR` chooses scratch
output. `--input DIR` reuses the corpus TSVs from a completed run, for review
without compiling again. The comparator tests sabotage the same CI command with
one extra conservative site and require it to exit unsuccessfully.

## Deduplication

Five historical copies collapse into canonical workloads: integer-map-count
(also map-count-long), string-add-build (also string-add-output), string-build
(also string-build-check), string-builder (also string-builder-push), and closures
(also closure-pipeline). Trip count, a timing wrapper, or print versus assertion
is not a separate workload. The other focused cases distinguish operations or
representations, and run only when requested. No custom RC/CoW suite is added.
