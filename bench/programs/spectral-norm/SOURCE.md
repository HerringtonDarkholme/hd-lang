# spectral-norm

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: adapted from the Benchmarks Game [spectralnorm Rust](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/spectralnorm-rust-1.html) (Rust Project Developers, TeXitoi; 3-Clause BSD) at main.hd's n = 2800. Single-threaded with no `unsafe`: `mult` runs over the whole output instead of four thread chunks. Each row sums its terms in order, as main.hd and Go do, instead of in upstream's two interleaved lanes, which reassociate the float sum.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
