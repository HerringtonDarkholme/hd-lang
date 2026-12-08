# route-search

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: ported by us from main.hd: `container/heap` as a max-heap of `(-cost, node)` entries ordered as hd's tuples, which swaps where hd's heap moves a hole; a ring-buffer deque that doubles; and a `map[int]struct{}` for the visited set.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same grid, Dijkstra and breadth-first search, on std's `BinaryHeap` of `(-cost, node)`, a max-heap that sifts through a hole as hd's `Heap` does, `VecDeque`, and `HashSet` with a std-only port of foldhash 0.2 (fast, fixed seed), hd's `Set` hash. `neighbors` returns a new `Vec` each call, as main.hd returns a new list.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
