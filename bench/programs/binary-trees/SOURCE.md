# binary-trees

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same trees, each node a counted shared box (`Rc<RefCell<Node>>`, as hd's `box` is a counted object), freed when its last count drops. Output lines take main.hd's format.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
