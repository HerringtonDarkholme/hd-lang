# binary-trees

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: adapted from the Benchmarks Game [binarytrees Rust](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/binarytrees-rust-1.html) (Rust Project Developers, TeXitoi; 3-Clause BSD), single-threaded at main.hd's depths 4 to 17. Upstream allocates each tree in a `typed_arena`; std only, each node here is its own `Box` and the tree is freed when it drops, as main.hd frees its boxes. Output lines take main.hd's format.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
