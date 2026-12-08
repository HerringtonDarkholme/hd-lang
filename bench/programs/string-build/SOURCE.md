# string-build

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: authored or ported by us.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.mbt`: authored or ported by us.
- `main.py`: authored or ported by us.
- `main.rs`: ported by us from main.hd: `write!` formats each `part-{i};` straight into the growing `String`, where main.hd interpolates a temporary string and then appends it.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).
