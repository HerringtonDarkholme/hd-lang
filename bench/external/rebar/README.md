# std.regex on rebar

`std.regex` measured on [rebar](https://github.com/BurntSushi/rebar)'s
curated set and its regex-redux port, against Rust `regex`, PCRE2, Go and
V8 through rebar's own runner programs. Rerun it from the
repository root, after `cargo build --release -p hd_command --features wasmtime`
and `std-assets native` for that build, with Node 26.13.1 or newer as `node`:

```sh
bash bench/external/rebar/run.sh /tmp/rebar
```

It clones rebar at a pinned commit into the given folder, adds the
`hd/wasmtime` and `hd/node` engines, builds every engine, runs
`rebar measure`, keeps the CSV beside the clone (`hd.csv`), and prints the
table: each benchmark's median as a ratio to Rust `regex`, ranked by the
hd/Wasmtime ratio, then each engine's geometric mean and every error.

The report itself runs as the existing hd tools package's task; to read an
already collected CSV without building or measuring engines:

```sh
bash scripts/hd-tools.sh rebar-report /tmp/rebar/hd.csv
```

Each benchmark runs one second per engine after half a second of warmup,
so a whole run takes about seven minutes.

- `src/main.hd` is the engine runner. It reads rebar's KLV definition on
  standard input, compiles the pattern once, runs the model (`count`,
  `count-spans`, `count-captures`, `grep`, `grep-captures`, `compile`,
  `regex-redux`), and prints `nanoseconds,count` samples. It measures the
  `lib/std` beside the compiler that builds it.
- **Batched timing.** hd's clock counts milliseconds, so each sample is
  the mean time of one iteration over a batch of at least 150 ms, as
  `bench/compile/json-decode` times its work. rebar's median is then a median of
  batch means: rebar's per-iteration min, max and spread don't apply to hd.
- hd's regex behaves like Go's: ASCII `\d`, `\w` and `\b`, and
  case-insensitivity as `(?i:...)`. So hd runs every benchmark Go runs,
  against Go's count; that leaves out the multi-pattern benchmarks, as
  rebar's JavaScript runner does. rebar verifies each count; a wrong count
  is reported as an error and never timed.
- PCRE2 is the bundled interpreter: rebar builds no PCRE2 JIT on
  aarch64 macOS, and RE2 needs pkg-config and abseil, so it is left out.
- regex-redux is rebar's single-threaded port on its 100,000-sequence
  input, whose output rebar's runners check.
