# map-count

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same word text and counts in std's `HashMap` with a std-only port of foldhash 0.2 (fast, fixed seed), the hash hd's `Map` uses. Keys are `&str` slices of the text, where hd copies each key; the entry API looks each word up once, where main.hd does a get and a set; the table is unordered, where hd's `Map` keeps insertion order. The string hash ends with a 0xff byte, as std's `str` hashing does.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
