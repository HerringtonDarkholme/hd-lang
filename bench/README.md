# Compiler benchmark inputs

These programs exercise the current compiler subset with inputs larger and
more varied than `examples/`. Run a checked-in case from the repository root:

```sh
cargo run --release -p hd_command -- bench/tokenizer/main.hd
```

Compare its stdout with the adjacent `expected.out`. The hand-written cases
are:

- `tokenizer`: an integer-encoded tokenizer state machine;
- `math`: iterative integer kernels;
- `records`: records crossing a generic helper;
- `traits`: dispatch through generic trait bounds.

Generate the fifth case, an exact 10,000-line package spread across four
nested folders, then run it:

```sh
bash scripts/hd-tools.sh generate-bench
(cd bench/generated/out/package && cargo run --release --manifest-path ../../../../Cargo.toml -p hd_command -- run)
```

Generated sources live under `generated/out/` and are intentionally ignored.
The generator accepts another output directory as its first argument.

Two Node tools drive the Rust `hd` as a child process:

- [`metrics/`](metrics/README.md): the goal-metric scripts
  (`pnpm run metrics`), judged against the targets in
  [docs/compiler/goals.md](../docs/compiler/goals.md);
- [`micro/`](micro/README.md): runtime microbenchmarks of the same programs
  in hd, Python and Node.
- [`study/`](../tools/src/bench_study.hd): the runtime suite on the RC backend, below.

## Runtime Suite On The RC Backend

`study/` holds eleven benchmark programs, each with a JavaScript, Go and
Python version that print the same output, and `dyn_iter.hd` with Go and
Python iterator references.
The runner also times `runtime/progs`, `micro`, `tokenizer`, `math` and an empty program:

```sh
cargo build --release -p hd_command --features wasmtime
bash scripts/hd-tools.sh bench-study                      # every case, median of 5
bash scripts/hd-tools.sh bench-study --quick              # hd on V8 only, 3 runs, about a minute
bash scripts/hd-tools.sh bench-study --only nbody,json    # some cases
bash scripts/hd-tools.sh bench-study --python-only        # Python only, once each
```

With `HD_WAT=1` set, each `hd build` also writes hd's text of the module,
every function by its hd name, beside the `.wasm`
(`build/release/NAME.wat`); `scripts/ir-audit.py WORKDIR` then audits the
programs whose time and size the run reports. It skips the stored
artifact, so it rebuilds each program.

Each study program's input is tuned so hd on V8 runs about 300 ms
(<https://matklad.github.io/2026/10/05/benchmark-milliseconds.html>):
long enough that start-up and noise are small, short enough to run
often. The input is a constant at the top of each source, identical in
the hd, JavaScript, Go and Python versions. Times are integer
milliseconds, the median of 5 fresh-process runs after one discarded
preflight process. The discarded process does not warm the measured Wasm
modules: each measured process has fresh V8 tier state. `--quick` measures hd on V8 only, 3 runs, no references.
`--backend B` passes `--backend B` to `hd build`.

Each hd program is built with `hd build --release --engine E` and run on
Node through `host/run.ts` and on wasmtime as `hd FILE.wasm --engine
wasmtime`, which includes Cranelift's compile. Every process output, including the discarded preflight, is checked
against the expected stdout and must exit successfully. Times are process wall time, so start-up is
in them: see the empty program's row. `host/run.ts` is TypeScript, and
Node strips its types with a Wasm module of its own: about 50 ms of every
fresh process at the default tier and 350 ms with `--no-liftoff`, which
compiles that module with TurboFan. Both runners give the hd runs a Node
compile cache (`NODE_COMPILE_CACHE`) that the discarded run fills, so the
hd times leave the stripping out (#1694). Set it yourself for a manual
`node --no-liftoff host/run.ts` timing, and run once before timing. Python references use plain CPython
(`python3`), with no NumPy; a missing interpreter prints a skip note.
`--python-only` checks the study's fixed expected stdout and measures each
Python program once, without a warm-up or any hd, Node or Go execution.
`--no-refs` also uses fixed expected stdout for the study cases, so hd-only
measurements do not launch a reference to obtain its output.

`--checked PATH` builds each program at a reduced input in checked mode
(crates/hd_wasm/DESIGN.md §23.24) and prints the retains, releases,
allocations and heap pages it ran. The CLI has no flag for checked mode,
so PATH is an `hd` built with two local edits: `Program::packages` in
`crates/hd_command/src/disk.rs` sets `checked` when `HD_BENCH_CHECKED` is set,
and `retained()` and `released()` in `lib/std/rt/checked/mod.hd` put
`allocated()` and `pages()` in the high 32 bits of their results.

### Fresh Processes And Warm Modules

An optional Node measurement compiles each Wasm module once, runs three
unmeasured activations, then measures fresh hosts and instances of that
same module in one process:

```sh
bash scripts/hd-tools.sh bench-study --quick --only mandelbrot --warm-module
node --test bench/study/run.test.ts
```

The extra table labels fresh-process wall time and warm-module activation
time separately, with sample counts and the Node/V8 versions. `warmModule` adds the optional measurement to each `results.json` row. Warm-module time
includes host creation, instantiation, `hd.init`/`hd.poll` and host cleanup;
it excludes Wasm compilation and Node process startup. Module code and its
V8 tier state are shared; mutable Wasm globals, memory and host state belong
to each new instance. Warm-up and measured activations must all produce
exactly the expected stdout and exit successfully.

Harness tests verify reuse of one compiled module with distinct instances
and reset mutable globals, and refuse output or status failures beyond the
discarded preflight.
