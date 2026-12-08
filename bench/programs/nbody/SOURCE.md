# nbody

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: adapted from the Benchmarks Game [nbody Rust](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/nbody-rust-1.html) (Rust Project Developers, TeXitoi; 3-Clause BSD), single-threaded and std only upstream, at main.hd's 7,000,000 steps. The bodies are upstream's fixed five-body array, where main.hd uses a list. The arithmetic is main.hd's, operation for operation (velocity and mass scaling, `dx * mj * mag`, the energy terms), so every float rounds as hd's does.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
