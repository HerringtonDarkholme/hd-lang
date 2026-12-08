# regex-scan

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: ported by us from main.hd with Go's `regexp`, an RE2 engine like hd's: `FindAllStringIndex`, `MatchString`, `FindStringSubmatch` and `ReplaceAllLiteralString` (the replacement has no `$`, so hd also copies it as is).
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.rs`: ported by us from main.hd. Rust's std has no regex, so `regex.rs` ports hd's own engine, `lib/std/regex.hd`: the same parser, Pike VM program and lowering (ASCII masks, lookahead sets, selective memoization marks), the prefilter (required literal, first-byte set, memchr's rare-byte pair), the forward and reverse lazy DFAs over the same byte automaton and cache limit, the bounded backtracker with greedy runs, and the series and replacement logic. Not ported: `(?i)` and `\p{..}` (they need hd's Unicode tables and are rejected), and hd's one-pass search for groups, which falls back to the Pike VM. The packed-pair literal search compares 16 starts per step in plain array code, where hd uses its SIMD type. A differential run over 1,500 random patterns gave the same matches, groups and replacements as hd.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
