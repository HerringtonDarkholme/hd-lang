# json

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: ported by us from main.hd: std has no JSON, so the file hand-writes what serde's derives would generate for the record type (`Serialize` into a byte buffer, `Deserialize` from a one-pass reader that borrows unescaped strings), field for field as main.hd's derived codec reads and writes: keys in any order, duplicate and missing fields rejected, unknown keys skipped, integers checked for leading zeros, fractions and overflow.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
