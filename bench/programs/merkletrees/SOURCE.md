# merkletrees

Hanabi, revision `ad18b203dd1769724f4eea94fc3ac1e99f6593e0`, MIT (see LICENSE).

- `main.rs`: unchanged upstream [1.rs](https://github.com/hanabi1224/Programming-Language-Benchmarks/blob/ad18b203dd1769724f4eea94fc3ac1e99f6593e0/bench/algorithm/merkletrees/1.rs).
- `main.go`: unchanged upstream [1.go](https://github.com/hanabi1224/Programming-Language-Benchmarks/blob/ad18b203dd1769724f4eea94fc3ac1e99f6593e0/bench/algorithm/merkletrees/1.go).
- `main.js`: unchanged upstream [1.js](https://github.com/hanabi1224/Programming-Language-Benchmarks/blob/ad18b203dd1769724f4eea94fc3ac1e99f6593e0/bench/algorithm/merkletrees/1.js).
- `main.hd`: our port of `main.rs`, the same one-struct shape; same algorithm and output. The standard-library Rust source builds directly with rustc.

The hd entry reads maximum depth from argv at run time, as the Rust and Go entries do. It retains the Rust default 10 and minimum depth 6. The harness passes the selected catalog argument 15 to every port; tree and hash algorithms are unchanged.

`main.mbt`: our port of `main.rs`, the same one-struct shape.
