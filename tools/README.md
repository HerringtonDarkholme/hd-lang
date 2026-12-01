# Repository tools

The existing `tools/` directory is one hd package. Named tasks live in
`tasks/`; shared document, inventory and reporting code lives in `src/`.
The tasks require released hd v0.0.7. The lane gate uses its process stdio and path APIs.

From the repository root:

```sh
bash scripts/hd-tools.sh lane-gate --plan origin/main...HEAD none
bash scripts/hd-tools.sh check-spec
bash scripts/hd-tools.sh diagnostic-codes --check
bash scripts/hd-tools.sh spec phase-audit --json
bash scripts/hd-tools.sh spec counts --by kind
bash scripts/hd-tools.sh spec refs data.embed.width
bash scripts/hd-tools.sh spec coverage --compiler
bash scripts/hd-tools.sh check-host-sources
bash scripts/hd-tools.sh check-typescript-sources
bash scripts/hd-tools.sh check-cost
bash scripts/hd-tools.sh count-audit target/count-audit/cases.jsonl
bash scripts/hd-tools.sh check-bench-packages --hd /absolute/path/to/compiler
bash scripts/hd-tools.sh check-budget check:types -- pnpm run -s check:types
bash scripts/hd-tools.sh check-sloppy
bash scripts/hd-tools.sh check-sloppy --update
bash scripts/hd-tools.sh check-rule-citations
bash scripts/hd-tools.sh check-removed-forms
bash scripts/hd-tools.sh ledger --hd /absolute/path/to/instrumented/hd
```

The launcher selects `HD` when set, then `target/release/hd`,
`target/debug/hd`, and `hd` on PATH. It uses Wasmtime and optimized guest
code, with two jobs and a ten-minute command limit. It neither installs
nor builds a compiler. `HD_CACHE` selects a cache; the default is
`target/tools-cache`. `HD_TOOLS_TIME_LIMIT` changes the command limit.

CI installs `HerringtonDarkholme/setup-hd@v1` once, pinned to v0.0.7,
and sets `HD=hd` so the tasks use stage0 independently of main's build
artifacts.

Inside `tools/`, use `hd check --all`, `hd lint --all`, `hd test --engine
wasmtime`, and `hd fmt --check`. Tests live in the modules' `tests:` blocks. CI runs them on pinned stage0 in
release mode, matching the task launcher.

These tasks replace the corresponding TypeScript entry points; shared document
handling is `src/doc_files.hd`.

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

`std-assets native BUILD_JSON DESTINATION` packages the complete std source
and matching build manifest. `artifacts BUILD_JSON` prints the two generated
sidecars for CI transfer. `browser BUILD_JSON [ASSETS]` writes the whole
bundle under its SHA-256 name and updates `hd-std.json`; `output BUILD_JSON`
prints the selected driver build directory. All operations reject duplicate
or absent Cargo driver outputs. The browser keeps its read-only bundle
reader in `website/src/std-assets.ts`.
