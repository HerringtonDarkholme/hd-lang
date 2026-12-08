# fannkuch-redux

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: adapted from the Benchmarks Game [fannkuchredux Rust #2](https://benchmarksgame-team.pages.debian.net/benchmarksgame/program/fannkuchredux-rust-2.html) (Rust Project Developers, TeXitoi; 3-Clause BSD) at main.hd's n = 10. One `work` call walks all n! permutations, so the thread split and its permutation-index setup are gone; the rotate, count and flip loops are upstream's. Permutations are fixed 16-slot `i32` arrays, as upstream, where main.hd uses lists.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
