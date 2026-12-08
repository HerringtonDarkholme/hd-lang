# binary-trees

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.rs`: adapted from the Benchmarks Game [binarytrees Rust](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/binarytrees-rust-1.html) (Rust Project Developers, TeXitoi; 3-Clause BSD), single-threaded at main.hd's depths 4 to 17. Each tree is allocated in its own [`typed-arena`](https://crates.io/crates/typed-arena) 2.0.2 arena, as upstream, and freed when the arena drops, where main.hd frees each box. typed-arena is the crate the published program uses; the Benchmarks Game accepts a library arena and rejects a hand-written one. Output lines take main.hd's format.
- `Cargo.toml`, `Cargo.lock`: our build metadata: typed-arena at the exact versions above, and the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
