# json

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.rs`: ported by us from main.hd with [`serde`](https://crates.io/crates/serde) 1.0.229's derives and [`serde_json`](https://crates.io/crates/serde_json) 1.0.157, as main.hd derives `Serialize` and `Deserialize` for std's JSON codec: `to_string` and `from_str` into owned `String`s, as main.hd decodes into owned strings. serde with serde_json is Rust's standard serialization framework and JSON codec. It skips unknown keys and rejects duplicate and missing fields, as hd's derived codec does.
- `Cargo.toml`, `Cargo.lock`: our build metadata: serde, serde_json at the exact versions above, and the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
