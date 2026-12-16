# LangArena Game of Life

Source: [kostya/LangArena](https://github.com/kostya/LangArena), commit
`d16f6f6902c7e3064a16eedd2acac7f4ca04a2fd`, MIT.
Copyright (c) 2026 Konstantin Makarchev. The complete license is in `LICENSE`.
All files under `upstream/` are byte-identical downloads at that commit.

| File | Provenance and adaptation |
| --- | --- |
| `main.js` | Published `CellObj`, `GameOfLifeGrid` and `GameOfLife` classes from `javascript/index.js`, unchanged. Thin fixed configuration, random helper and main wrapper. |
| `main.rs` | Published `rust/src/benchmarks/game_of_life.rs` body, unchanged after its two integration imports are replaced by a minimal harness. Published random helper functions are retained. |
| `main.go` | Published `golang/game_of_life.go` body, unchanged except an added `fmt` import. Thin configuration/base type, random helper and main wrapper. |
| `main.hd` | Authored translation of the published classes. The grid owns individually boxed cells; their eight neighbor links are non-owning coordinate pairs, following the published Rust representation. |

The common candidate input is width 64, height 64, and 3000 generations. Final
calibration targets roughly 300 ms on HD V8. The chosen input is kept identical
in all languages.
Initialization uses the published LCG: state 42, modulus 139968, multiplier 3877,
increment 29573. Each cell is initially alive when the next value divided by the
modulus is below 0.1, in row-major order. No language receives a different grid.
The toroidal wraparound, neighbor visitation order, Conway transition and separate
compute/update passes remain the published algorithm. The result is the wrapping
u32 sum of the row-major FNV-1a live-state hash and live-cell count, plus a newline.

The upstream timing harness advances the same grid during a guest warmup before
its measured iterations. These thin adapters omit that timing/warmup harness and
perform exactly the stated generation count from fresh initialized state. Every
language receives that same wrapper behavior; the upstream published checksum
for its full configuration is not reused for the smaller chosen input.

## Representation and ownership

JavaScript and Go retain the published object-pointer neighbor graph. Rust retains
its published coordinate neighbor vectors and grid-owned value cells. HD preserves
individual cell identity with one box per cell, but stores `(x, y)` neighbor pairs
so ownership remains in the grid. This avoids retaining a cyclic owning graph:
the coordinates describe exactly the same eight edges and lookup order. No bitmap,
flattened stencil, alternate cellular-automaton algorithm or standard graph library
replaces the published cell traversal.

Work is O(width * height * generations): eight neighbor reads and two grid passes
per generation, followed by linear hash/count traversals. Storage is O(width *
height), with eight links per cell. There is no native recursion or retry pass.

## Upstream byte identities

| File | SHA-256 |
| --- | --- |
| `upstream/LICENSE` | `4c9242a276809765a926b587e36c942183454074d62b1b077a743ba552f15f52` |
| `upstream/game_of_life.go` | `f3931ca58ae4d7de7f911fafc1b3919f39f884216a3478399cd056dbe80fe7ba` |
| `upstream/game_of_life.rs` | `3e493e2ba445d76d34f563b1b2dcef31bd342cb7c52b909db9be2fe9ec8c9628` |
| `upstream/helper.go` | `039ff10408a1e806aba1353ada295c44dc3046e0053b9df2f83df47e6beabd70` |
| `upstream/helper.rs` | `d264c471a03abd5cc4e1fcc96bd8ac31a2a1ff223c6d9d26e45f1f7d698eb7c9` |
| `upstream/index.js` | `6f0f74461f9aa75642c15214ddf3f0a7ec3f7ea3068c8bf485c06821b5eb2e98` |
| `upstream/run.js` | `53f7460563b730645a3d9ca488d62cb89dff639fa1c65071ba87e8bee77626e9` |

## Validation

JavaScript, Rust, Go and both HD release engines emit `617278623` plus
a newline for this input. Published JS class bodies are byte-identical;
Rust/Go workload bodies match after removing integration imports and whitespace.
The port exposed compiler issue
[#2904](https://github.com/HerringtonDarkholme/hd-lang/issues/2904): a release
borrow conflict in the direct `Cell.update` receiver. Main fix `fe8637e684`
restores the unchanged update method. A fresh compiler containing that fix and
receiver fix `c7e0f4e637` produces the expected output on both release engines.
The first 50-generation candidate took 57 ms on HD V8; 600 generations took
100 ms. The common final 3,000-generation input takes 282 ms on HD V8 and
253 ms on Wasmtime AOT (five-run medians, startup included, builds separate).
Every configuration passes one discarded preflight and all five timed samples.
Only HD runtime determined calibration; the reference languages use the same input.
No benchmark workaround or compiler change is included in this port.

`main.mbt`: our port of `main.rs`: the same grid, neighbour lists and generation loop.
