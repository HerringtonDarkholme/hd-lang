# mandelbrot

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: the scalar form of the Benchmarks Game [mandelbrot Rust](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/mandelbrot-rust-1.html) (Matt Watson, TeXitoi; 3-Clause BSD): its escape iteration runs one point at a time, as main.hd does, instead of upstream's eight lanes, so the comparison is the same algorithm unvectorized. Single-threaded. Adapted to main.hd, whose program is not the published one: points are 2x/size - 1.5 and 2y/size - 1, z starts at 0, a point escapes when its |z|^2 <= 4 fails before an iteration, and the program counts the points that never escape instead of writing a PBM bitmap.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
