# map-count

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same word text and counts in [`hashbrown`](https://crates.io/crates/hashbrown) 0.17.2's `HashMap` with its default hasher, foldhash, the hash hd's `Map` uses. hashbrown is the SwissTable that std's `HashMap` is built on; the crate is the one Rust programs take for a fast hasher by default, and the one `lru` uses. Keys are `&str` slices of the text, where hd copies each key; the entry API looks each word up once, where main.hd does a get and a set; the table is unordered, where hd's `Map` keeps insertion order.
- `Cargo.toml`, `Cargo.lock`: our build metadata: hashbrown at the exact versions above, and the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
