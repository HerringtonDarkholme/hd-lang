# structure-walk

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: ported by us from main.hd: facts as `[]any` with a generic `find[F]`, and a walker interface with one method per field type (`memberString`, `memberU8`), since Go has no generic methods.
- `main.hd`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same field facts and rules, as `&'static dyn Any` facts that the rule lookup downcasts, a `Walker` trait with a generic `member` per field type, and a blanket `Validate` for every `Structure`. Both ports borrow the signup throughout validation and read each field and its facts by reference. The Rust walker borrows a stack-allocated validation context. The hd walker holds a pointer to a boxed context.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).

`main.mbt`: our port of `main.rs`. MoonBit has no `Any`, so each fact is an enum and `find` scans for the first fact of a kind.
