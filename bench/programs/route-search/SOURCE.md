# route-search

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: ported by us from main.hd: `container/heap` as a max-heap of `(-cost, node)` entries ordered as hd's tuples, which swaps where hd's heap moves a hole; a slice as the FIFO queue, popped at the front and appended at the back, Go's usual queue; and a `map[int]struct{}` for the visited set.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same grid, Dijkstra and breadth-first search, on std's `BinaryHeap` of `(-cost, node)`, a max-heap that sifts through a hole as hd's `Heap` does, std's `VecDeque`, and [`hashbrown`](https://crates.io/crates/hashbrown) 0.17.2's `HashSet` with its default hasher, foldhash, the hash hd's `Set` uses. hashbrown is the SwissTable that std's `HashSet` is built on, and the crate Rust programs take for a fast hasher by default. `neighbors` returns a new `Vec` each call, as main.hd returns a new list.
- `Cargo.toml`, `Cargo.lock`: our build metadata: hashbrown at the exact versions above, and the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).

`main.mbt`: our port of `main.rs` on MoonBit core's max-heap `PriorityQueue`, `Deque` and `HashSet`.
