# mandelbrot

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: escape kernel adapted from the Benchmarks Game [mandelbrot Rust](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/mandelbrot-rust-1.html) (Matt Watson, TeXitoi; 3-Clause BSD): eight pixels of a row run as eight lanes, until all escape or 50 iterations pass. Single-threaded. Adapted to main.hd, whose program is not the published one: points are 2x/size - 1.5 and 2y/size - 1, z starts at 0, a lane escapes when its |z|^2 <= 4 fails before an iteration, and the program counts the points that never escape instead of writing a PBM bitmap. The lanes are a representation difference: main.hd runs one pixel at a time and stops it at its escape. A scalar Rust loop shaped as main.hd measured about 3.5x slower than this kernel.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
