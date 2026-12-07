# Examples

The website and playground use this folder. The playground menu keeps its
Hello, world entry from the [console conformance fixture](../spec/conformance/lang/modules/prelude/println-console-stdout.hd).

Run a standalone example with `hd examples/core.hd`. For the package example
used by the CLI guide, run `hd run` or `hd build` from `examples/fib`.
The playground loads the model package as a virtual project.

| Entry | Shows |
| --- | --- |
| [core.hd](core.hd) | Core control flow, documented by the repository README. |
| [hello/hello.hd](hello/hello.hd) | Small standalone CLI input, documented in the compiler guide. |
| [fib/](fib/) | Package used by the compiler guide for `hd run` and `hd build`. |
| [effects-in-signature.hd](effects-in-signature.hd) | Fake mail and clock providers in a test. |
| [missing-provider.hd](missing-provider.hd) | Expected missing-provider diagnostic; add the provider to fix it. |
| [least-authority.hd](least-authority.hd) | Limit the effects reachable from main. |
| [derive.hd](derive.hd) | A generated property test for parsing and printing money. |
| [derive-data.hd](derive-data.hd) | JSON, validation and a schema derived from one type. |
| [capabilities.hd](capabilities.hd) | Fake file and clock capabilities. |
| [contracts.hd](contracts.hd) | Preconditions and postconditions. |
| [errors.hd](errors.hd) | Error propagation, context and reports. |
| [exhaustive.hd](exhaustive.hd) | Exhaustive matching. |
| [concurrency.hd](concurrency.hd) | Two operations with `join!`. |
| [tests.hd](tests.hd) | Unit tests, table cases and snapshots. |
| [closures.hd](closures.hd) | Closures that capture local values. |
| [numbers.hd](numbers.hd) | Fixed-width integers and checked overflow. |
| [suffixes.hd](suffixes.hd) | Typed literal suffixes. |
| [std.hd](std.hd) | Parse imperfect input without panicking. |
| [top-level.hd](top-level.hd) | A script without `main`. |
| [inventory.hd](inventory.hd) | An absent item represented by `None`. |
| [exit-code.hd](exit-code.hd) | Error propagation from main sets the exit status. |
| [panic.hd](panic.hd) | An intentional division-by-zero panic. |
| [package/](package/) | Multi-file playground project with model modules. |

The CLI package contains [its manifest](fib/hd.toml), [main](fib/main.hd),
[the geo module](fib/geo/mod.hd), and [shape definitions](fib/geo/shapes.hd).
The playground package contains [main](package/src/main.hd),
[the models module](package/src/models/mod.hd), and [User](package/src/models/user.hd).

Some examples deliberately fail a check, a contract or a test. The playground
runner tests assert those diagnostics and outcomes. Compiler and CLI regression
fixtures live under their crates' test folders.
