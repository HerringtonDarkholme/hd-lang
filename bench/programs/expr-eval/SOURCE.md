# expr-eval

Repository-authored workload and ports, inherited from hd-lang revision `864e7de045`.
Licence: repository MIT licence.

- `main.go`: ported by us from main.hd: the same parser over a `[]rune` and evaluator, with nodes behind an `expr` interface (`*number`, `*binary`) and sentinel `error` values for main.hd's error enum.
- `main.hd`: authored or ported by us.
- `main.js`: authored or ported by us.
- `main.rs`: ported by us from main.hd: the same recursive-descent parser over a `Vec<char>` and the same tree evaluator, with `Box<Expr>` nodes and `&'static str` errors where main.hd's error enum carries its message.
- `Cargo.toml`, `Cargo.lock`: our build metadata, the release profile of the Kostya ports (LTO, one codegen unit, abort on panic).

`main.mbt`: our port of `main.rs`: the same parser and evaluator, with `raise` in place of `Result` and `?`.
