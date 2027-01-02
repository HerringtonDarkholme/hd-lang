---
name: compiler-tests
description: "Test the hd compiler with stage fixtures and benchmarks - write a focused .hd case, pick the view that shows one topic (tokens, tree, tir, own, wat, low, counts, layout), bless and review generated baselines, record bad emitted code with an expected note, and measure performance (perf jobs: attribute, then a ceiling experiment, then build), run the gates for a compiler change (conformance in three modes, stage tests), and report perf and size in the standard table (every bench program against JS, the default V8 tier, sizes, compile time). Use when adding or changing a compiler test, checking what a stage emits for some code, gating a compiler change, or measuring a perf change."
---

# Test The hd Compiler

Two tools: **stage fixtures** show what one compiler stage produces for a
small piece of hd, and **bench/programs** measures speed. Runtime behaviour
(what a program prints, exit codes, panics) is tested in
`spec/conformance/` (see its README); a fixture never replaces it.
Design record:
[docs/compiler/testing-the-compiler.md](../../../docs/compiler/testing-the-compiler.md) §8.4.

## Principles

1. **A case is easy to add.** Write a small `.hd` file and bless. No Rust,
   no registration.
2. **Output reads by eye.** Names, not indices; no hashes; nothing
   unrelated to the topic.
3. **A case is about one topic** (struct layout, a field write, count
   changes on a return). Put context in the file only as far as the
   subject needs it.
4. **Written code and generated output never share a file.** People edit
   cases; only blessing writes baselines.

## Layout

| Path | Holds |
| --- | --- |
| `crates/hd_driver/tests/cases/<topic>/<name>.hd` | a case: plain hd, hand-written |
| `crates/hd_driver/tests/baselines/<topic>/<name>.<view>` | its generated output, one file per view |

Cases of the tokens and tree views are under `tests/syntax/`, most of the wat
view under `tests/wasm/`, each with its own `cases/` and `baselines/`, and the
rest under `tests/`. The runner is `selfhost/src/cases`, which makes every
view; `crates/hd_testkit/src/stages.rs` starts it and answers what a build is.
Cases are discovered
recursively; no generated output belongs in a source case. A baseline
starts with a generated/do-not-edit banner.

## Writing A Case

```hd
# @dump: wat counts
# expected: one f64.store at offset 8; no retain or release
struct Body:
    x: f64
    vx: f64

fn place(bodies: &mut List[Body], i: usize, x: f64) -> void:
    bodies[i].x = x
    #^^^^^^^^^^^^^^
```

- **Header comments** at the top:
  - `# @dump: VIEW...` names the views to generate;
  - `# @build: native release` picks the engine target and profile
    (defaults `v8`, `dev`); `|` lists several builds
    (`# @build: dev | checked | release | release checked`), and each
    view then shows every build's output under a `== @build: ...`
    header. A dev-profile test compiler always verifies the ownership
    passes' output, as `F_VERIFY_OWN` asks;
  - add `std` to `@build` to compile the case as a std test module that
    may import internal runtime code;
  - `# @helpers: enc std/hash/hash_integer` prints the named runtime
    helper or exact ordinary function item path whole in `wat` and `low`; callees
    remain imports unless separately selected; `# @helper:` takes one
    item path with spaces, as a method's
    (`std/collections.list/impl[T < Eq] List[T].contains`);
  - `# @calls: PATH` prints only the calls of a function in `wat` (and its
    `memory.copy` and `memory.fill`), each indirect one with its slot, and the
    blocks around them: for a case about what a function calls and under which test.
    With no subject mark, the view shows those functions alone.
    Prefer it to `@helper`, whose whole body changes with every emitter step;
  - `# @file: other.hd` starts an additional virtual module; following
    lines belong to it until the next `@file`. The first module defaults
    to `main.hd`; dumps and subject markers select that module only.
    The harness checks multi-module cases as virtual packages.
  - `# @repl: N` makes the case REPL input `N`; each `# @input: K` after
    its code starts earlier input `K` (1 up). The `tir` and `wat` views
    inspect input `N` after the earlier inputs are built.
  - `# @fuel: N` gives each item of the package `N` steps of fuel, so a
    small case reaches `item-too-complex` (`tir`, `diagnostics`, `spans`,
    `fixed`, `stdout`, `tests`).
  - `# @main: src/main.hd` puts the case's own text in that file, and
    `# @entry: tool` names an executable entry module, for a package
    layout case (`diagnostics`, `spans`, `fixed`, `stdout`, `tests`).
  - `# @filter: TEXT` keeps only the test cases whose names contain
    `TEXT`, as `hd test --filter` does (`tests` only).
  - For `diagnostics`, `spans`, `fixed`, `stdout` and `tests`, `@build:
    release` builds as `--release` does, `checked` links the checked
    runtime, and `tests` makes `diagnostics`, `spans` and `fixed` check
    the `tests:` blocks (`hd check --tests`).
  - A `dev` view shows each function's own code. The link's copies of small
    functions (`selfhost/src/link/tiny.hd`) are in a `release` view and in a
    program (`# @build: program`); `checked program` has none.
- **The subject**: a caret line `#^^^` under the code it marks, or a
  `# subject` line before a statement (it covers the lines indented deeper
  after it). Each mark counts, and `# subject: wat` is one for that view
  alone (`# subject: wat counts` for two, `#^^^ wat` with carets). A view that no mark is for dumps
  the whole file, each source line followed by the output it produced.
  Mark the subject of every `wat` view: a helper that only sets the case up
  (a `pause!`, a `main`) is not what it is about.
- **The file must pass `hd check` and `hd fmt --check`** (use the hd-lang
  and hd-cli skills). No `main` is needed: fixture builds emit every
  function the case defines.
- **`# expected:`** states what good output would be when today's output is
  bad. A blessed baseline records current behaviour, not correct
  behaviour; the note keeps the difference visible.

## Views

| View | Shows |
| --- | --- |
| `tokens` | each token's kind and text |
| `tree` | the largest syntax nodes inside the subject |
| `tir` | the subject's TIR instructions, locals by name, type and flags (`[param read]`), fields by name |
| `own` | the subject's TIR after the ownership passes: read modes (`Read copy [$1]`), `Drop` statements, and the body's exit set |
| `wat` | the Wasm instructions that came from the subject: calls by name (`rt:retain_known`, `identity[i32]`, `println`), locals by source name or field path (`bodies`, `b.vx`), temporaries `t0`, `t1`... |
| `low` | the low-level IR that native machine code is made from, of the same functions, for `native` builds alone: `%2 = load.i32 heap[$p0] + 8`, `branch %3, b1, b2`, calls, static data and table slots by name (`call rt:retain_known(%2)`, `&"hi"`, `slot(half)`). `$p0` is a parameter, `$v0` a variable, `b1` a block |
| `counts` | only the retains, releases and frees inside the subject, with what they count and why (`last use`, `conservative: copy read`) |
| `layout` | a type's fields, offsets, sizes, counted parts and cycle-capable bit |
| `diagnostics` | every diagnostic of the case's check, `severity: file:line:column: code: message`, each followed by its fix-its: `fix (exact)` or `fix (suggestion)` and the title, then each edit as `edit file:line:column lo..hi: "text"` |
| `spans` | each diagnostic's code, primary span (`file:line:column lo..hi`) and the source text that span covers |
| `fixed` | for each fix-it alternative `k`, the case with the `k`th fix-it of every diagnostic applied (one left out if it overlaps one taken before it, as `hd check --fix` does), as the lines the edits wrote, then the diagnostics of checking it again |
| `stdout` | the program built from `main` and run on the shared Node host: its exit status, standard output and standard error, or its build's diagnostics |
| `tests` | the `tests:` blocks built as `hd test` builds them: diagnostics, the test plan, and each runnable case's result record from the shared Node host |

Pick the narrowest view for the topic: `counts` for reference counting,
`layout` for representation, `wat` or `low` only when the instructions
themselves are the point. A case about native code dumps `low`, as native
never runs the Wasm that `wat` shows; one about Wasm builds for `v8`. Never
snapshot a whole module.

## Running And Blessing

- Run: `HD_STAGE_ONLY=<folder/ or case.hd>,... cargo test -p hd_driver
  --features native --test stages`. This is the fast command: it runs only
  those cases, on the std that the last such run compiled
  ([crates/README.md](../../../crates/README.md) says when std is compiled
  again). Without `HD_STAGE_ONLY` it runs every case, from nothing. A
  mismatch prints a line diff (`-` baseline, `+` actual); a missing baseline
  gives a blessing hint.
- Bless: the same command with `HD_BLESS=1` overwrites the
  baselines and deletes those whose case or dump is gone (a plain run
  fails on them), leaving source cases untouched. A case that lists
  several builds shows them all in each baseline, one header per build. **Read the baseline
  diff before committing**: it is the review of what the compiler now emits. A blessed regression is a bug
  you just recorded as correct.
- To explore a snippet through every stage, temporarily add a case under
  `crates/hd_driver/tests/cases/` with `# @dump: tokens tree tir wat counts`,
  bless it with that crate's command, and remove the scratch case and its
  baselines afterward.

## Recording Bad Emitted Code

When a view shows code a hand-written version would not have (a
whole-value copy, a retain and release that cancel, a re-derived base, a
dead branch), add a case for it under a topic such as `counts/` or
`element-access/`, with a `# expected:` note, and link the issue that will
fix it. The fix then shows up as a reviewed baseline diff. Do not fix it by
special-casing the pattern in the emitter; fix the cause.

## Auditing The Output

`scripts/ir-audit.py` reads the stage baselines and reports what the output wastes: loads and pure values dropped, repeated loads and bounds checks, retain and release pairs, empty structure, and counts with no named reason. `--list NAME` prints every site. `scripts/ir-audit-verify.py` tests the audit from outside. A finding is a lead: the verdict on a change is V8 default-tier time and module size. An audit site isn't a measured cost.

## Gates For A Compiler Change

Tiered checks only, for the paths the change touches. **Never run the
full suite locally**: CI runs it after the merge, and the orchestrator
fixes forward. Grep each whole log for `FAILED|panicked`; the count must
be 0. Use `nice` and `-j 2`, with the dev profile.

- `cargo fmt --check`, and `cargo clippy -p <touched crate> --all-targets
  -- -D warnings`.
- The touched crates' tests (for `hd_driver`, name `--lib` and `--test`
  targets).
- Focused driver conformance, naming only the cases the change touches (a
  few dozen, not hundreds), in dev mode and then in checked mode; both are
  required (#1065, Checks Before A Push):
  `HD_CONFORMANCE_ONLY=<names> cargo test -p hd_driver --features native
  --test conformance
  specification_conformance_passes_except_known_failures -- --exact`, then
  the same with `HD_CONFORMANCE_CHECKED=1`. Add a third run with
  `HD_CONFORMANCE_PIPELINE=optimized` when the change touches inlining or
  the release pipeline. Unfocused conformance runs on CI only.
- `hd test --affected` in `selfhost/` after an edit there, in place of `hd test`:
  it checks the package, then links and runs only the test programs that the
  edit reaches, and records those that pass. After a merge, or with an `hd` that
  has not tested this checkout, the first run runs all of them. `hd test FILE`
  is the quickest look at one module, and does not stand in for it. After an
  edit of a file outside `selfhost/` that its tests read (`lib/std`,
  `spec/conformance`, `crates`), run plain `hd test`: `--affected` sees the
  package's own files only.
- `bash scripts/hd-tools.sh check-spec` only when spec files change; `cargo test -p
  hd_driver --test stages` only when stage baselines can change.
- Diagnostic, fix-it, or diagnostic JSON changes also run both affected
  snapshot targets before push: `cargo test -j 2 -p hd_driver --test stages`
  and `HD_CONFORMANCE_ONLY=<parts of the cases' names> bash scripts/hd-tools.sh
  cli-conformance --hd target/debug/hd`, after `cargo build -p hd_command
  --features native,testing`. Review every diff;
  keep `RUST_TEST_THREADS=2`, `HD_TEST_JOBS=2`, and a scratch `HD_CACHE`.
- Bench byte-identity only when codegen could change.
- No workspace-wide `cargo test`, no `--all-features`, no unfocused
  conformance, no native release builds, and no `hd_command`/web/UI runs
  unless the change touches those paths.
- A bless is a review. Read every changed line against the case's source and
  its `expected:` note, explain it from the code that caused it, and check the
  new output is right; "the code changed" is not a reason. Check every removed
  drop or bounds check and every added call, and fix a note that no longer holds.
- Bless a baseline only for an intended change, and list each blessed
  file in the report.

## Perf Work: Attribute, Ceiling, Build

Every perf job runs these three steps in order. A step that shows the
job can't pay ends it: close the issue with the numbers, as a measured
miss. Don't build first and measure after.

1. **Attribute.** Count where the cost actually is before changing
   anything: a call counter keyed by call site or type, a profile, or
   TurboFan node counts per function. Check the ticket's guess against it,
   because tickets are often wrong. #909 guessed trait values, and the
   cost was one `List[string]` field. #920 guessed the inlined callees, and
   the cause was caller size. Post the breakdown in the report.
Size every measurement as a benchmark: about 300 ms of work per run
(matklad's rule of thumb), and report throughput (items per run) or run
time, never per-call nanoseconds. Fixed costs swamp shorter runs.

2. **Ceiling.** Build the cheapest hack that removes the attributed cost
   entirely. It may be unsafe, behind an environment variable, or only
   valid for the bench. Measure it in the default V8 tier, interleaved.
   That is the most the real change can win. If it's under about 3% on the
   target program, stop.
   Examples: #704's count-only hack showed −14% on binary_trees; #901's add-or-remove-every-lookup run bounded it at 4–9%;
   #876's shadow-stack run showed returns into a slot only grew code.
3. **Build.** Only now write the real change, with fixtures and the
   gates, one cause per commit. Then report it with the table below.

The 3% bar decides whether a change is worth *building*. It doesn't block
*merging*. A change that is already built, small, sound, and slows no
program (a pure win, even if under 3%) merges. Example: moving the
collector-due check to the slow path, -1.8%.
Don't merge a change that adds real complexity for a sub-3% gain: #893 was
92 bytes of hello for about 200 lines.

Known measured misses not to retry without new evidence: inlining count
fast paths on V8 (#644, #910), removing inline targets to shrink TurboFan
graphs (#884, #920), a flag bit or fat views for strings (#901), returns
into a caller slot (#876), removing local shuffles for TurboFan time
(#926: `local.get/set/tee` build no TurboFan nodes, so they cost bytes
only).

## Perf And Size Report

Every perf change reports the same table, so results compare across jobs.

- **Every program, hd only, base and head:** every program root in `bench/programs`. Use
  `bash scripts/hd-tools.sh bench --no-refs --engines node`,
  or interleaved runs of the two compilers' modules. Give each program's
  ms before and after, the geometric mean of head/base, and the machine
  load.
- **The default V8 tier is the source of truth.** Report one time column.
  Use `--no-liftoff` or `--liftoff-only` only while pinpointing a perf
  cliff (a slowdown that appears in one tier), never as report columns.
- **Interleaved base/head runs** for each program whose Wasm changed.
  Pick the run count by purpose: about 5 (`--runs 5`) to fast-check
  whether an idea moves anything; 15 for this table, baselines and
  iterating; 31 only when a result is under about 3% or the two sides'
  spreads overlap. Machine load and tier-up timing cost more accuracy
  than a smaller run count does, so record the load. Programs whose Wasm is
  byte-identical (check md5) need no timing.
- **Sizes:**
  - hello.wasm in dev and release; unexplained growth blocks the commit;
  - each program's Wasm bytes;
  - the web compiler's gzip size (`bash scripts/hd-tools.sh build-web-compiler`;
    the cap is 4 MB; `website/test/web-compiler-smoke.ts` records the owner decision).
- **Compile time:** json release compile, cold cache, interleaved. The
  compiler must not get slower.
- **Reference languages** (Rust, Go and MoonBit native, with MoonBit's
  cycle collector on; hand-written JS) are not part of a per-commit report.
  The orchestrator runs them once after a round of merges (owner rule):
  `bash scripts/hd-tools.sh bench --engines native --lang hd,rs,go,mbt --work DIR`.
- **Goal:** every program within 1.5x Rust on `native`. Against MoonBit,
  each program wins its runtime or its build time.
- Report integer milliseconds. Release builds wrap integer overflow, as
  Rust does.
