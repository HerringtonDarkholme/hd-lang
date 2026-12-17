# AWFY CD

Source: [Are We Fast Yet?](https://github.com/smarr/are-we-fast-yet/tree/715573ac44d59a449eea593ceb3709fcb6b0cbf1/benchmarks/JavaScript), revision `715573ac44d59a449eea593ceb3709fcb6b0cbf1`.
CD is BSD-3-Clause (Purdue University and Apple); SOM/Benchmark support is MIT (Stefan Marr). Full notices are in LICENSE and the source headers.

| File | Status | SHA-256 |
| --- | --- | --- |
| `upstream/cd.js` | unchanged | `a262564b91b040ddeb1b7643bb2d15921ca913b758b2fa7a3d5f4119f2ee88a4` |
| `upstream/som.js` | unchanged | `0bafab9b216476b3ea13735b96ca8302015c35c04ad2119cd48d8a4b4c47212c` |
| `upstream/benchmark.js` | unchanged | `78f9885e38de580aac46dbdb65e78be4ac0974d7e2d2807dca8f77faae43eca7` |
| `upstream/package.json` | unchanged | `df200e45023d4ed495ff84d9dbe7c781946be1c77d90a8116de00b2729d0cea9` |

`main.hd`, `main.rs` and `main.go` are our ports of the published methods, including the custom red-black tree and SOM Vector. `main.js` only selects input, invokes CD and checks/prints its published result. No standard map or alternate collision algorithm replaces the source structures. The red-black tree in `main.rs` and `main.hd` has the same shape, with no `unsafe`: links are indices into the tree's slots, each live node is boxed, and a removed node's slot is freed and reused.

The hd entry reads the aircraft count from argv at run time, as the Rust and Go entries do (default 1000). The harness passes 250 in both tiers; all languages print `10830`. The original 200 frames and collision algorithm are unchanged.

Motion objects and per-voxel group vectors preserve shared identity. Vec2/Vec3, aircraft and collision records use native value objects, as permitted by AWFY's C++ guidance. Rust owns individually boxed tree nodes with non-owning links; hd uses owning boxed-node slots and non-owning indices, reusing removed slots. This changes link representation, not red-black operations or traversal order. There are no parent ownership cycles or recursive node destruction.

For A aircraft, V voxel entries and P candidate pairs, a frame uses O(A + V + P) space and O((A + V) log(A + V) + P) work. P can be quadratic when many motions occupy one voxel; that pair enumeration is the published benchmark workload, not a compiler pass. SOM Vector growth copies backing storage geometrically. Each pinned motion has dx<0.11 and |dy|<0.21; expanded voxel-origin intervals are <3.3 with grid spacing 2, hence at most four passing voxels, five recursive activations and 33 calls per motion. The original eight-neighbor order is retained without a depth cap.

`main.mbt`: our port of `main.rs`: the same SOM Vector, red-black tree and collision methods. Tree nodes are garbage-collected objects, so there is no owner list.
