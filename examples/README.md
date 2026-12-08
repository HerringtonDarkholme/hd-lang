# Useful examples

Nine small tasks share this folder with the website and playground. Each
programme is about 40–80 lines, including its tests; the invoice example
uses that budget across three modules.

| Example | Task | What to try |
| --- | --- | --- |
| [Reminders](effects-in-signature.hd) | Send due reminders through an injected mailer and clock. | Change the test clock; future reminders stay unsent. |
| [Money](derive.hd) | Format integer cents and parse them back. | Remove zero-padding to let the generated property find a fractional-cent bug. |
| [Customer imports](derive-data.hd) | Decode and validate JSON; derive the SQL projection from the same fields. | Change an email or the `@column` fact. |
| [Stock reservations](contracts.hd) | Reserve available stock and check its conservation contract. | A shortage leaves inventory unchanged; a zero quantity violates the caller contract. |
| [Configuration](errors.hd) | Validate a service port while keeping parse errors and context. | Try a missing, nonnumeric or out-of-range port. |
| [Order workflow](exhaustive.hd) | Apply payments, shipping and cancellation to explicit order states. | Add a state and see which matches need a policy. |
| [Dashboard](concurrency.hd) | Join profile/order calls under one deadline. | The fake-clock tests verify overlapping waits and cancellation. |
| [Word frequencies](wordtop.hd) | Derive CLI options, read a file and return useful exit statuses. | Run the real CLI, or test it with fake files, arguments and console. |
| [Invoice package](package/) | Separate customer invoice calculations from console presentation. | Run or build the package; change its supplied tax rate or line items. |

Run and test a standalone task from the repository root:

```sh
hd examples/contracts.hd
hd test examples/contracts.hd
hd test examples/derive.hd
```

The invoice package has a [manifest](package/hd.toml),
[entry point](package/src/main.hd), [module surface](package/src/models/mod.hd)
and [billing model](package/src/models/user.hd):

```sh
cd examples/package
hd run
hd test
hd build
```

The word-frequency tool reads actual files and command-line arguments:

```sh
hd examples/wordtop.hd -- notes.txt -n 5 -i
hd examples/wordtop.hd -- --help
hd test examples/wordtop.hd
```

All tasks can be checked and tested in the playground. Eight also run
there directly; their data, clock and outbox are deterministic. The CLI
tool's Run action explains that its `FsRead` provider needs a real host.
Its tests install `MemoryFs`, `ScriptedArgs` and `MemoryConsole`, so they
need no disk access. The dashboard's service fixtures exercise its
joining and deadline policy without real network requests.

Compiler/CLI regression inputs and intentional failure probes live in
their test suites, rather than in this public catalogue.
