# regex-scan

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: ported by us from main.hd with Go's `regexp`, an RE2 engine like hd's: `FindAllStringIndex`, `MatchString`, `FindStringSubmatch` and `ReplaceAllLiteralString` (the replacement has no `$`, so hd also copies it as is).
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.rs`: ported by us from main.hd with the [`regex`](https://crates.io/crates/regex) crate 1.13.2 at its default features: `find_iter`, `is_match`, `captures` and `replace_all` (the replacement has no `$`, so it is copied as is, as hd copies it). `regex` is the Rust project's own regex engine (rust-lang/regex), the one Rust programs reach for; like hd's std.regex it runs finite automata with literal prefilters and guarantees linear time.
- `Cargo.toml`, `Cargo.lock`: our build metadata: regex at the exact versions above, and the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).

`main.mbt`: our port of `main.rs` on moonbitlang/regexp 0.3.7, MoonBit's official regex engine, pinned in `bench/programs/moon.mod`. It has no `find_iter` or `replace_all`, so both loop over `execute`, as the package's README shows.
