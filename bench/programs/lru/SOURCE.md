# lru

Hanabi, revision `ad18b203dd1769724f4eea94fc3ac1e99f6593e0`, MIT (see LICENSE).

- `main.rs`: unchanged upstream [1.rs](https://github.com/hanabi1224/Programming-Language-Benchmarks/blob/ad18b203dd1769724f4eea94fc3ac1e99f6593e0/bench/algorithm/lru/1.rs).
- `main.go`: unchanged upstream [3.go](https://github.com/hanabi1224/Programming-Language-Benchmarks/blob/ad18b203dd1769724f4eea94fc3ac1e99f6593e0/bench/algorithm/lru/3.go).
- `main.js`: unchanged upstream [2.js](https://github.com/hanabi1224/Programming-Language-Benchmarks/blob/ad18b203dd1769724f4eea94fc3ac1e99f6593e0/bench/algorithm/lru/2.js).
- `main.hd`: our port; same algorithm and output. Cargo files are our build metadata.

The hd entry reads cache capacity and iteration count from argv at run time, as the Rust and Go entries do (defaults 100 and 10000). Capacity is carried by the cache; its linked-list and hash-table algorithms are unchanged. The harness passes the selected catalog arguments.

`main.mbt`: our port of `main.rs`: a hash map into a doubly linked list of mutable nodes.
