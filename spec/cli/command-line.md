# Command Line

Status: command-line specification draft.

This chapter is the CLI tier of the specification. It defines how the `hd`
command finds a package and what each command runs:

- package mode, workspace mode, and single files;
- `hd`, `hd FILE`, `hd FILE.wasm`, `hd run`, `hd build`, `hd check`, and `hd test`;
- the executables a manifest declares, and package tasks;
- program arguments, host capabilities, machine output, and exit status;
- `hd doc`, which writes a package's documentation;
- `hd add`, `hd update`, `hd remove`, and `hd fetch`, which manage and fetch
  dependencies;
- `hd install` and `hd uninstall`, which manage installed executables;
- `hd release`, which tags a package version;
- `hd clean`, which removes the build directory or the dependency cache;
- `hd fmt`, and the `--fix` modes of `hd check` and `hd lint`, which rewrite source files;
- the compiled cache and `hd cache gc`;
- resource limits on a program, and threads;
- `hd new`, and the REPL;
- `hd lsp`, the language server.

The language tier defines what a program means: its
[entry module](../lang/10-modules.md#module-initialization) and
[entry point](../lang/10-modules.md#entry-point), and
[single-file programs](../lang/10-modules.md#single-file-programs). This tier
says which program a command starts. Its diagnostic codes are in the
[Diagnostics](../README.md#diagnostics) table with the language tier's.

## Commands

| Command | Effect |
| --- | --- |
| `hd` | opens the [REPL](#repl), or runs [standard input](#r-cli.stdin.program) when it is not a terminal |
| `hd --repl [--engine NAME] FILE` | runs a [REPL session](#session-scripts) whose inputs are the lines of FILE, with no terminal |
| `hd [--release] [--engine NAME] [--target NAME] FILE` | runs FILE as a [single file](#single-files), in the [build profile](#build-profiles) its flag selects, on the [engine](#engines) NAME, for the [build target](#wasm-targets) NAME |
| `hd [--engine NAME] FILE.wasm` | runs a [prebuilt module](#prebuilt-modules) that `hd build` wrote, on Node |
| `hd run [--release] [--engine NAME] [--target NAME]`, `hd run [--release] [--engine NAME] [--target NAME] NAME` | runs an [executable or a task](#running-a-package) of the package, in the [build profile](#build-profiles) its flag selects |
| `hd --durable FILE`, `hd run --durable [NAME]`, `hd resume [ID]`, `hd resume --list`, `hd resume --cancel ID` | start, resume, list or cancel a [durable run](#durable-runs) |
| `hd build [--release] [--engine NAME] [--target NAME]` | builds the [package](#building-and-checking), or one FILE, in that profile |
| `hd check [--fix] [--target NAME]`, `hd test [--release] [--engine NAME] [--target NAME]` | work on the [package](#building-and-checking), or on one FILE; `hd check --fix` [applies safe checker fixes](#check-fixes); `hd test` is [always checked](#r-cli.profile.test) |
| `hd lint [FILE] [--all] [--allow CODE] [--warn CODE] [--deny CODE] [--fix]` | [reports lint findings](#linting); `--fix` applies behavior-preserving lint fixes |
| `hd doc [--private] [--out DIR] [--site-nav FILE] [--open]`, `hd doc NAME`, `hd doc --std` | [writes the package's documentation](#documentation), or prints one item's |
| `hd new [--app \| --lib \| -t TEMPLATE[@QUERY]] [--pages] [--vcs none] [PATH]` | [creates a package](#creating-a-package), or [one from a template](#templates) |
| `hd add [--dev] [--name NAME] TARGET[@QUERY]...`, `hd update [NAME[@QUERY]]`, `hd remove NAME`, `hd fetch` | [change or fetch the package's dependencies](#dependency-commands) |
| `hd release X.Y.Z` | [tags the package version](#releasing-a-package) without building or uploading artifacts |
| `hd install SOURCE`, `hd install --list`, `hd uninstall NAME` | [install, list or remove executable commands](#installing-executables) |
| `hd clean`, `hd clean --cache` | [removes the package's build directory, or the dependency cache](#cleaning) |
| `hd fmt [--check] [FILE...]` | [formats the selected packages' source files](#formatting), or each named FILE |
| `hd lsp [--stdio]` | runs a [language server](#language-server) for an editor over standard input and output |
| `hd cache gc` | [evicts compiled entries](#compiled-cache) down to the size cap |
| `hd --version` | prints the compiler release version and exits |
| `hd help`, `hd --help`, `hd help COMMAND` | prints the command list, or one command's usage and flags |

1. r[cli.command.help] `hd help` and `hd --help` print the command list. It names every command of the table above.
2. r[cli.command.help.command] `hd help COMMAND` and `hd COMMAND --help` print the command's usage line and each flag it takes. So the help of `hd add` names `--dev` and `--name`, and the help of `hd clean` names `--cache`.
3. r[cli.command.positional.operands] A positional word denotes the command's declared NAME, FILE, SOURCE, PATH or TARGET.
4. r[cli.command.positional.package-directory] A directory operand to `hd run` or `hd test` is an error whose message suggests [`-p`](#selecting-members).
5. r[cli.command.version] `hd --version` prints `hd VERSION` followed by a newline and exits with status 0, where VERSION is the compiler release version.
6. r[cli.command.std-version] A command that loads the standard library first checks that its tree was built for this `hd` and each loaded source matches its manifest. A mismatch error names both `hd` versions for the tree, or the module and expected and found digests for a source. It says to reinstall the release, or rebuild `hd_command` and repackage std. `hd` then checks no program and exits with status 101.

```sh
hd help          # the command list
hd help add      # the usage and flags of add, --dev and --name included
hd add --help    # the same text
```

## Package Mode

A command works on a package when it finds that package's `hd.toml`:

| Start directory | Nearest `hd.toml` | Mode |
| --- | --- | --- |
| `shop/src/cart` | `shop/hd.toml` | package mode, package `shop` |
| `ws/libs/ui/src` | `ws/libs/ui/hd.toml`, a member of `ws` | package mode, package `ui`, with the selection and `hd.sum` of `ws` |
| `ws`, whose `hd.toml` lists members and declares no package | `ws/hd.toml` | workspace mode |
| `notes`, with no `hd.toml` above it | none | outside any package |

1. r[cli.mode.package.nearest] A command works in **package mode** exactly when the nearest `hd.toml` in its start directory or a directory above it declares a package. That `hd.toml` names the package.
2. r[cli.mode.start] The start directory is the directory of the FILE that a command names, or the working directory when it names none.
3. r[cli.mode.workspace] A command works in **workspace mode** when that nearest `hd.toml` is a workspace manifest, which lists members and declares no package.
4. r[cli.mode.outside] Otherwise the command works outside any package.
5. r[cli.mode.workspace-file] A command that names a FILE under a workspace root but in no member works outside any package. So FILE is a single-file program that may use only `std`.
6. r[cli.mode.member] In package mode, the command also searches the directories above the package's directory for the nearest workspace manifest. When that manifest lists the package as a member, the package is still the one the command works on.
7. r[cli.mode.member.shared] Version selection and `hd.sum` then come from that workspace, by [Workspaces](../lang/10-modules.md#workspaces), as Cargo's do.
8. r[cli.mode.member.unlisted] When that workspace manifest neither lists the package in `members` nor in `exclude`, the command is an error that names the manifest, as Cargo's is.
9. r[cli.mode.member.unlisted.fix] The error has two fix-its: one adds the package's directory to the manifest's `members`, and the other adds it to the manifest's `exclude`.
10. r[cli.mode.member.excluded] A package whose directory the workspace manifest's `exclude` lists is not a member. A command in it works on it as on a package outside any workspace.

```sh
shop/hd.toml          # declares the package shop
shop/src/lib.hd
shop/src/cart/mod.hd

cd shop/src/cart
hd check              # package mode: checks shop
```

> **Note.** A `src` directory without an `hd.toml` does not make a package.

> **Why.** Developers and agents mostly work inside a member. A command
> there uses the same selected versions as one at the workspace root.

## Single Files

`hd FILE` runs one file, as `python x.py` or `deno run x.ts` does:

```sh
hd notes.hd
```

1. r[cli.file.run] `hd FILE` runs FILE as a [single-file program](../lang/10-modules.md#single-file-programs), whether or not FILE lies in a package.
2. r[cli.file.in-package] When FILE lies in a package, the error for a use of `pkg`, `self`, or `super` in it suggests a task and `hd run NAME`.
3. r[cli.file.entry-hint] When FILE is the entry module of an executable or a task, that error instead names it and the exact `hd run` command. For `src/main.hd` of package `shop`, it names `hd run shop`.
4. r[cli.file.check-test] Outside any package, `hd check FILE` and `hd test FILE` check or test FILE as a single-file program.
5. r[cli.file.check-test.no-file] Outside any package, `hd check` or `hd test` without a FILE is an error whose message suggests passing a FILE or creating a package with `hd new`.

> **Why.** One file or one run uses only `std`. A program that needs
> several files or a dependency is a package.

> **Note.** The `tests:` block of a single file holds unit tests, so
> `hd test FILE` binds them `TestRunner` alone
> ([`cli.test.env.unit`](#r-cli.test.env.unit)). A script is tested
> against the real system by running it.

### Prebuilt Modules

`hd FILE.wasm` runs a portable Wasm module, and `hd FILE.native` runs a native
release artifact, without its source. FILE's extension picks the mode:

```sh
hd build                                  # writes build/debug/greeter.wasm
hd build/debug/greeter.wasm -- a b        # runs it with the arguments a and b
hd build/debug/greeter.wasm --cap Console=false   # refused before it starts: 101
```

1. r[cli.wasm.run] When FILE's name ends in `.wasm`, `hd FILE` instantiates FILE as a module that [`hd build`](#r-cli.build.output.artifact) wrote, and runs it.
2. r[cli.wasm.engine] `hd FILE.wasm` runs the module on Node, also when `HD_ENGINE` or the default engine is [`native`](#r-cli.engine.native).
3. r[cli.wasm.engine.native] `hd FILE.wasm` with `--engine native` is a usage error, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure), and no program runs.
4. r[cli.wasm.mode] Only the extension picks the mode: `hd FILE` for a FILE whose name ends in `.hd` runs a single-file program, by [`cli.file.run`](#r-cli.file.run).
5. r[cli.wasm.host] The module runs under the [default profile](#host-capabilities), in the working directory of the `hd` command.
6. r[cli.wasm.host.imports] `hd` binds each trait of the default profile that the module's import list names.
7. r[cli.wasm.grant.package-context] A prebuilt module with package host capabilities uses the discovered app manifest and command flags for its grants.
8. r[cli.wasm.grant.builtin-only] A prebuilt module without package host capabilities takes grants from command flags alone.
9. r[cli.wasm.total-deny] The [total deny](#total-deny) refusal applies, with the module's needs read from its import list by [`cli.cap.total.needs`](#r-cli.cap.total.needs).
10. r[cli.wasm.args] `hd FILE.wasm` passes the words after `--` to the module as its program arguments, by [`cli.args.pass`](#r-cli.args.pass).
11. r[cli.wasm.status] Once the module starts, `hd FILE.wasm` exits with the program's own status, by [`cli.exit.program`](#r-cli.exit.program).
12. r[cli.wasm.invalid] A FILE that is not a valid Wasm module is an error whose message names FILE. It exits with status 101, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure).
13. r[cli.wasm.not-hd] A valid module that `hd build` did not write is an error, with status 101.
14. r[cli.wasm.not-hd.detect] `hd` knows such a module by a missing entry export, or by an import of a host function that `hd` does not provide.
15. r[cli.wasm.not-hd.message] The error's message names the missing export or the unknown import, and suggests rebuilding the module with `hd build`.
16. r[cli.wasm.build-level] `hd build` records its optimization level in the module, and `hd FILE.wasm` uses that level.
17. r[cli.wasm.legacy-level] A module without a recorded optimization level runs with the dev pipeline.
18. r[cli.wasm.release-flag] `hd FILE.wasm` rejects `--release`, because the module determines its optimization level.
19. r[cli.native.run] When FILE ends in `.native`, `hd FILE` loads and runs the native artifact without translating its Wasm program.
20. r[cli.native.engine] A `.native` artifact runs only on the engine it was built for, [`native`](#r-cli.engine.native). Selecting another engine is an error that names the artifact's engine and suggests `--format wasm` for portable output.
21. r[cli.native.host] Native artifacts use the same host imports, capability checks, arguments and exit-status protocol as prebuilt Wasm modules.
22. r[cli.native.standalone] A native artifact contains its host and source-position metadata and requires no original source checkout to run.
23. r[cli.native.compatibility] An unloadable native artifact, including an engine-version or CPU-target mismatch, fails with a rebuild error suggesting `hd build --release` or portable `--format wasm` output.
24. r[cli.native.release-flag] `hd FILE.native` rejects `--release`, because the native artifact already determines its release behavior.
25. r[cli.native.unchecked] A `.native` artifact that `hd build --release` wrote has no checks for a time limit or a profile's samples. `hd FILE.native` with `--time-limit` or `--profile` is then an error, with status 101, before the program starts. Its message says the image was built without the checks that `--time-limit` and `--profile` need. It suggests `hd run --release` from the package.

> **Why.** Native output pays compilation cost at build or installation time.
> Portable Wasm remains available for Node and for other machines.

> **Why.** Builtin-only modules need no package source or manifest.
> A package provider needs the app's manifest consent and its SDK's provider map.

> **Note.** The runtime ABI is not specified yet
> ([`module.host.abi`](../lang/10-modules.md#r-module.host.abi)), so a
> module records no build profile and no `hd` version that this chapter
> defines. `hd` cannot tell which profile built a module, and the module
> keeps that profile's overflow behavior. A module from an incompatible
> `hd` shows only as a missing entry export or an unknown import.

### Sampling Profiles

The engine [`native`](#r-cli.engine.native) can record guest stacks while a program runs:

```sh
hd run --release --engine native --profile
hd src/main.hd --engine native --profile=cpu.json
```

1. r[cli.sampling.run] `hd run --profile[=FILE]` and `hd FILE --profile[=FILE]` record guest stack samples of a program on `native` in Firefox profiler JSON.
2. r[cli.sampling.output] With no joined path, the output is `profile.json` in the working directory; `--profile=FILE` chooses FILE.
3. r[cli.sampling.function-names] Profiles retain hd function names in dev and release programs. A `.native` that `hd build --release` wrote is not profiled, by [`cli.native.unchecked`](#r-cli.native.unchecked).
4. r[cli.sampling.node] Running on Node with `--profile` is an error that suggests `--engine native`, with status 101.
5. r[cli.sampling.arguments] `--profile` consumes no following word; arguments after `--` remain program arguments.
6. r[cli.sampling.empty-path] `--profile=` is an error with status 101.

> **Why.** Guest samples expose hot language functions without requiring
> callers to reconstruct the module's host imports in an external runner.

## Running A Package

`hd run` runs the programs a package declares: its executables, which it
ships, and its tasks, which it does not.

### Executables

Each `[[executable]]` table of `hd.toml` declares one program the package
ships:

```toml
[[executable]]
name = "invoice"
module = "main"

[[executable]]
name = "migrate"
module = "tools.migrate"
```

1. r[cli.exe.table] Each `[[executable]]` table declares one **executable**: `name` names it, and `module` names its entry module by its module path under the source root.
2. r[cli.exe.several] A package may declare several executables, with unique names.
3. r[cli.exe.missing-module] An executable whose `module` names no module of the package is an error. Error: `missing-entry-point`.
4. r[cli.exe.unselected-main.lint] A public `main` or `main!` in a source-root module named by no executable produces a lint finding. Warning: `unselected-main`.
5. r[cli.exe.unselected-main.function] Such a `main` or `main!` remains an ordinary function.
6. r[cli.exe.private-main.missing] A run/build request requiring an entry fails when its only `main` is private, naming that function. Error: `missing-entry-point`.
7. r[cli.exe.private-main.analysis] Checking, tests and library-module analysis accept an ordinary private `main`.
8. r[cli.exe.default-main] With no `[[executable]]` table in `hd.toml`, `src/main.hd` is the package's **default executable**, as Cargo's `src/main.rs` is.
9. r[cli.exe.main-unlisted] When `hd.toml` has an `[[executable]]` table, a `src/main.hd` that no table names is an error. Its fix-it adds a table for it, with the package's name and `module = "main"`. Error: `unlisted-entry`.
10. r[cli.exe.other-module] An executable's entry module other than `src/main.hd`, such as `src/tools/migrate.hd`, resolves relative uses as an ordinary module does: `self` is its own module.
11. r[cli.exe.entry-program] Every executable's entry module is its own program and never part of the package's library, as `src/main.hd` is by [`module.path.main-file`](../lang/10-modules.md#r-module.path.main-file).
12. r[cli.exe.entry-no-use] A use of an executable's entry module from another module is an error. Error: `unknown-module`.
13. r[cli.exe.default-name] The default executable is named after the package, the `name` of its `[package]` table, as Cargo names `src/main.rs`.
14. r[cli.exe.default-name.clash] A task with the package's name therefore clashes with the default executable, by [`cli.task.name-clash`](#r-cli.task.name-clash).
15. r[cli.exe.reach] A program, an executable's or a task's, checks the bodies of only the modules of the package that its entry reaches through `use`s. A module that only another program reaches is not checked for it, and errors in its bodies do not stop it. Its declarations are still read.

```toml
[package]
name = "shop"

[[executable]]
name = "migrate"
module = "tools.migrate"
# error: src/main.hd is no executable; the fix-it adds name = "shop", module = "main"
```

> **Note.** The entry module's `main`, `main!`, or top-level statements
> decide what the executable does, by
> [Module Initialization](../lang/10-modules.md#module-initialization) and
> [Entry Point](../lang/10-modules.md#entry-point).

> **Why.** The manifest names the module, never the function. An agent
> that renames `main` then sees an error in source, not a stale manifest.
> An entry module is a program, as in Go and Rust. Its top level may
> print, and no dependent sees it.

### Tasks

A **task** is a development program of the package, such as a data seeder
or a release script:

```sh
hd run seed    # runs tasks/seed.hd
```

Each task is its own program, and the subdirectories of `tasks` hold the
modules that tasks share:

| File | Role |
| --- | --- |
| `tasks/build.hd` | task `build`, which uses `use self.shared.zip` |
| `tasks/seed.hd` | task `seed` |
| `tasks/shared/zip.hd` | a shared task module |
| `tasks/shared/mod.hd` | its folder's module, which re-exports it: `pub use self.{zip}` |

1. r[cli.task.file] Each file `tasks/NAME.hd` in the package directory is a task named `NAME`, and it is an entry module.
2. r[cli.task.program] Each task is its own program, compiled separately from the package's other tasks.
2. r[cli.task.no-path] Tasks and shared task modules are not modules of the package. They have no module path, so a library module such as `src/tasks/zip.hd` never clashes with `tasks/zip.hd`.
3. r[cli.task.shared] A module in a subdirectory of `tasks`, such as `tasks/shared/zip.hd`, is a **shared task module**. Every task of the package may use it where its folder's `mod.hd` re-exports it, as [`module.vis.parent`](../lang/10-modules.md#r-module.vis.parent) requires of every module.
4. r[cli.task.beside-directory] A file directly under `tasks` beside a directory of the same name, such as `tasks/shared.hd` beside `tasks/shared/`, is an error. It has no fix-it, and its message names the file's target, `tasks/shared/mod.hd`. Error: `duplicate-module-name`.
5. r[cli.task.relative] In a task or a shared task module, relative lookup works as it does under `src`, with `tasks` in place of the package root.
6. r[cli.task.root-file] A task resolves relative uses as a [root file](../lang/10-modules.md#r-module.relative.root-file) does, so its lookup starts at `tasks`. From `tasks/build.hd`, `self.shared.zip` names `tasks/shared/zip.hd`.
7. r[cli.task.super] A `super` in a task is an error. Error: `unknown-module`.
8. r[cli.task.above-root] In a shared task module, a `super` that moves above `tasks` is an error. Error: `unknown-module`.
9. r[cli.task.program-use] A use of a task from another module is an error. Error: `unknown-module`.
10. r[cli.task.shared-copy] Each task gets its own copy of the shared task modules it uses, so their top-level statements run once per task.
11. r[cli.task.shared-unused.lint] Lint reports an unused declaration in a shared task module only when no task uses that declaration.
12. r[cli.task.uses] A task may use the package's modules through `pkg`.
13. r[cli.task.dev-dependencies] A task may use the package's dependencies and its [dev dependencies](../lang/10-modules.md#r-module.test.dev-dependency).
14. r[cli.task.cyclic-dev-dependency] A task may use a dev dependency that itself depends on the package, as an integration test module may.
15. r[cli.task.not-shipped] A task is never part of the package's library or executables, and a dependent package never builds it.
16. r[cli.task.name-clash] A task and an executable with the same name are an error when `hd` reads the manifest. Error: `duplicate-executable-name`.

> **Why.** Tasks follow the test root's layout
> ([Test Modules](../lang/10-modules.md#test-modules)): a top-level file is
> a program, and a subdirectory holds what programs share. A top-level
> `x.hd` beside `x/` is a program under that layout, but the folder's
> parent under `src`, so it is rejected.

### Choosing What Runs

```sh
hd run            # the package's one executable, such as src/main.hd
hd run shop       # src/main.hd again, by the package's name
hd run migrate    # the executable or task named migrate
```

1. r[cli.run.name] In package mode, `hd run NAME` runs the executable or task named `NAME`, and is an error when there is none.
2. r[cli.run.default.one] `hd run` alone runs the package's executable when it has exactly one, declared or default. It is an error when the package has none, as a library-only package does, or several.
3. r[cli.run.file] `hd run FILE` is an error whose message suggests `hd run` or `hd run NAME`.
4. r[cli.run.package-only] Outside any package, `hd run` and `hd build` are errors whose message suggests creating a package with `hd new`.

### Working Directory

1. r[cli.run.cwd.task] A task runs with its package directory, the directory of its `hd.toml`, as its working directory.
2. r[cli.run.cwd.executable] An executable runs in the working directory of the `hd run` command.

```sh
cd shop/src/cart
hd run          # the executable runs here, in shop/src/cart
hd run gen      # the task gen runs in shop, beside its hd.toml
```

> **Why.** A task acts on its package, as an npm script does. What it
> reads then does not depend on where the command ran. An executable is
> the user's tool, as with `cargo run`.

## Program Arguments

```sh
hd run gen -- --out x    # task gen gets the arguments --out and x
hd notes.hd -- a b       # notes.hd gets the arguments a and b
```

1. r[cli.args.separator] The words after the first `--` of a command line are arguments of the program, and `hd` reads none of them as its own.
2. r[cli.args.pass] `hd FILE` and `hd run` pass those arguments to the program they run, in order, as Cargo's `cargo run --` does.
3. r[cli.args.extra-word] A further positional word before `--`, as in `hd run gen x`, is an error whose message suggests `--`.

> **Note.** A program reads its arguments through the host capability
> trait [`Args`](../std/cli.md#program-arguments)
> ([`module.entry.host-facilities`](../lang/10-modules.md#r-module.entry.host-facilities)).

## Host Capabilities

1. r[cli.host.entry-binding] Consider an executable, task or single file with a `main`. When running it, `hd` binds each host capability trait that the row of `main` or `main!` names.

`hd FILE`, `hd run`, a task, and the [REPL](../cli/command-line.md#repl) use the **default
profile**, which binds these traits:

| Trait | Module | What `hd` binds |
| --- | --- | --- |
| `Console` | `std.console` | `write_sync` writes to standard output, and `write_error_sync` to standard error |
| `ConsoleInput` | `std.console` | reads standard input |
| `Args` | `std.cli` | the FILE or NAME the command ran, and the [program arguments](#program-arguments) |
| `Env` | `std.host` | the environment of the `hd` process |
| `Clock` | `std.time` | the system's wall clock and monotonic clock; `sleep!` waits in real time |
| `Random` | `std.random` | the operating system's random source |
| `FsRead`, `FsWrite` | `std.fs` | the file system, with relative paths from the program's [working directory](#working-directory) |
| `Process` | `std.process` | starts a host program, which the operating system finds by its name, in the program's working directory |
| `Http` | `std.http` | sends each request from the host |
| `HttpServer` | `std.http` | serves HTTP/1.1 from the host, on the address of [Server Address](#server-address) |
| `Net` | `std.net` | the host's DNS resolver, and its TCP and UDP sockets |
| `Sys` | `std.host` | system facts, working directory, and native launcher path |
| `Signals` | `std.host` | operating-system notifications awaited by the program |
| `Workers` | `std.remote` | runs each crossing in a worker, a second instance of the program's module on a thread of its own |

2. r[cli.host.default-profile] `hd FILE`, `hd run`, and a task run their program under the default profile, which binds the host capability traits in the table above.
3. r[cli.host.script-binding] When `hd` runs a script, it binds every trait of the default profile, as the [REPL](#repl) does. The script's top level may use each of them. The script's [capability grant](#capability-grants) still limits the resources they touch.
4. r[cli.host.default-profile.main-row] The row of `main` or `main!` still limits what the program gets. The command `hd` binds only the traits of the default profile that the row names, by [`cli.host.entry-binding`](#r-cli.host.entry-binding).
5. r[cli.host.default-profile.other.with-package-host] A row key outside the built-in profile and package-declared host traits is an error. Error: `nonhost-entry-requirement`.
6. r[cli.host.default-profile.console-write-closed] Under the default profile, `write_sync` and `write_error_sync` return `.Err(ConsoleError.Closed)` when the host cannot write the text. One such case is a pipe whose reader has closed it.
7. r[cli.host.default-profile.input-closed] `read_line!` returns `.Err(ConsoleError.Closed)` when standard input is not attached or a read fails. The end of input is `.Ok(.None)`, and every later call returns `.Ok(.None)` again.
8. r[cli.host.default-profile.granted] Each provider of the default profile touches only the resources that its program's [capability grant](#capability-grants) covers.
9. r[cli.host.process.env] A program that the default profile's `Process` provider starts inherits the whole environment of the `hd` process, whatever the `Env` grant covers.
10. r[cli.host.handles.exit] A **host handle** is a value that a default profile provider opens and keeps in the host, such as a `Net` socket. When the program of `hd FILE`, `hd run`, or a task ends, `hd` closes every host handle it left open, and writes nothing about them.
11. r[cli.host.process.windows-launcher] On the Node engine on Windows, `hd` supplies its own executable as the `processLauncher` for run and test hosts.


```sh
cat src/main.hd
# pub fn main() -> void $ Console:
#     println("hello")
hd run        # the default profile binds Console: prints hello
```

> **Why.** A closed pipe makes `println` panic, by
> [`module.console.println-write-error.single`](../lang/10-modules.md#r-module.console.println-write-error.single),
> as Rust's `println!` does; `hd FILE | head -1` stops the program
> instead of writing into nothing.

> **Why.** A row can't name a path or a host, since those are run-time
> values. So control has two levels. The row says at compile time which
> traits a function may use. The [capability grant](#capability-grants)
> says at run time which resources those traits may touch.

> **Why.** The operating system closes a process's descriptors when it
> exits, and programs rely on that. A note on standard error for each
> handle left open would add noise to every such program. Thus `hd run`
> closes them silently, and `hd test` reports them.

> **Note.** A program that `Process` starts runs with the operating
> system's authority of `hd`, and no grant limits what it does. A
> `Process` grant names the programs that may start, as Deno warns of its
> own subprocesses.

### Capability Grants

A **capability grant** says, for each host capability trait, which
resources a program may touch at run time:

```toml
# hd.toml
[capabilities]
FsRead = ["data/"]
Http = ["api.example.com"]
Process = false
```

```sh
hd run                            # reads under data/, calls api.example.com, starts no program
hd run --cap Http=localhost:8080  # this run calls localhost:8080 instead
```

| Key | Trait | Scope entries |
| --- | --- | --- |
| `FsRead`, `FsWrite` | `std.fs.FsRead`, `std.fs.FsWrite` | paths |
| `Http` | `std.http.Http` | hosts, each with an optional `:port` |
| `HttpServer` | `std.http.HttpServer` | listen addresses: an IP address, with an optional `:port` |
| `Net` | `std.net.Net` | `host:port` addresses, or hosts for every port |
| `Env` | `std.host.Env` | variable names, or a prefix followed by `*` |
| `Process` | `std.process.Process` | program names |
| `Sys` | `std.host.Sys` | method names of `Sys` |
| `Console`, `ConsoleInput`, `Clock`, `Random`, `Args`, `Workers`, `Signals` | `std.console.Console`, `std.console.ConsoleInput`, `std.time.Clock`, `std.random.Random`, `std.cli.Args`, `std.remote.Workers`, `std.host.Signals` | none: only `true` or `false` |

1. r[cli.cap.table] The `[capabilities]` table of `hd.toml` sets the grant of each host capability trait that it names.
2. r[cli.cap.table.keys.with-package-host] Its keys are built-in capability names or quoted package capability paths beginning with `pkg.` or `dep.`.
3. r[cli.cap.value.true] The value `true` grants the trait with no limit on its resources.
4. r[cli.cap.value.false] The value `false` denies the trait totally, by [Total Deny](#total-deny).
5. r[cli.cap.value.list] A list of scope entries grants the trait only the resources that those entries cover, by [Grant Scopes](#grant-scopes).
6. r[cli.cap.value.empty] An empty list covers no resource, so every call of the trait is refused by [Partial Deny](#partial-deny).
7. r[cli.cap.value.unscoped] A list is an error for a trait whose row in the table above has no scope entries.
8. r[cli.cap.flag] `--cap NAME=VALUE` sets the grant of the trait `NAME` for one command.
9. r[cli.cap.flag.value] `VALUE` is `true`, `false`, or a list of scope entries separated by commas.
10. r[cli.cap.flag.commands] `hd FILE`, `hd run`, `hd test`, and `hd` with no FILE take `--cap` any number of times, before the `--` of the program arguments.
11. r[cli.cap.flag.unknown.with-package-host] A `--cap` flag whose `NAME` is neither a built-in capability name nor a package capability path is an error.
12. r[cli.cap.flag.unscoped] A `--cap` flag that gives a list to a trait without scope entries is an error.
13. r[cli.cap.no-prompt] `hd` never asks whether to grant a resource, so a call outside its grant fails at once.
14. r[cli.cap.package.path] A package capability path uses its root source-use spelling, such as `pkg.ui.Ui` or `dep.server_sdk.server.HttpServer`.
15. r[cli.cap.package.boolean] A package capability grant must be `true` or `false`.
16. r[cli.cap.package.nominal] Package capability paths resolve through the selected dependency graph to complete nominal trait identities.
17. r[cli.cap.table.required] A package's `[capabilities]` table must list every host capability in each executable `main` requirement row. Error: `missing-capability`.
18. r[cli.cap.table.required-unused] This check includes declared row capabilities that the program's linked code does not use.
19. r[cli.cap.table.required-builtins] Console, Args, Clock, Random and ConsoleInput have no exemption from this check.
20. r[cli.cap.table.required-package] A package-owned host capability is listed by one of its source capability paths.
21. r[cli.cap.table.required-flags] A command-line grant does not replace a required manifest entry.
22. r[cli.cap.table.required-entry-message] The diagnostic names the missing capability and points at its written entry row or test registration.
23. r[cli.cap.table.required-entry-fix] Its exact fix-it inserts unrestricted grants for missing capabilities into the applicable tables of `hd.toml`.
24. r[cli.cap.table.unused] Listing a capability that no `main` uses is not an error.
25. r[cli.cap.table.script] A standalone script with no `hd.toml` needs no capability table.
26. r[cli.cap.dev.table] `[dev-capabilities]` accepts the same keys and values as `[capabilities]`.
27. r[cli.cap.dev.entries] Tests and tasks use the root package's production and development grants together.
28. r[cli.cap.dev.main] An executable `main` uses only production grants.
29. r[cli.cap.dev.required] Every test or task host capability must appear in either root grant table. Error: `missing-capability`.
30. r[cli.cap.dev.deny] A `false` entry in either table denies the capability for tests and tasks.
31. r[cli.cap.dev.all] Otherwise, `true` in either table grants the capability without resource limits.
32. r[cli.cap.dev.scopes] Otherwise, tests and tasks receive the union of both tables' scope entries before command flags apply.
33. r[cli.cap.dev.dependencies] A dependency's development grants never contribute to the root program's grants.
34. r[cli.cap.dev.shipping] Installation and deployment adapters read production grants alone.
35. r[cli.cap.dev.fix] A missing test or task capability receives an exact fix-it inserting its grant into `[dev-capabilities]`.
36. r[cli.cap.dev.test-internal] Test-runner capabilities supplied by the testing harness require no manifest entry.


For example, a package's `main` row `$ Process` with no `Process` key
fails with `missing-capability`. Its fix-it adds `Process = true` to the
capability table. A present `Process = false` satisfies the listing rule;
[Total Deny](#total-deny) still applies to capabilities the module imports.


> **Why.** `hd.toml` holds what a program always needs, reviewed in a
> diff. A flag changes one run, such as an agent's sandbox or a CI job.
> A prompt would stall an agent, and would make one command behave two
> ways.

#### Grant Precedence

For each trait, the first row of this table that applies gives the
trait's grant:

| Rule | When | The trait's grant |
| --- | --- | --- |
| r[cli.cap.order.deny] Deny wins | the table or any `--cap` flag gives the trait `false` | a total deny |
| r[cli.cap.order.flag] Flags | otherwise, when one or more `--cap` flags name the trait | no limit when a flag gives `true`, else every entry that the flags list |
| r[cli.cap.order.table] Table | otherwise, when the table names the trait | the table's value |
| r[cli.cap.order.default] Default | otherwise | no limit, so a partial table or a flag restricts only the traits it names |

```sh
# hd.toml holds: [capabilities] FsRead = ["data/"] and Process = false
hd run --cap FsRead=out/         # FsRead covers out/ alone: the flag replaces the table's value
hd run --cap Process=true        # Process stays denied: false always wins
hd run --cap Http=example.com    # Http covers example.com; Console and the rest keep no limit
```

Where a program's grant comes from:

| Program | Its grant comes from |
| --- | --- |
| an executable under `hd run`, or `hd FILE` for a FILE in a package | the package's `[capabilities]` table, and the command's `--cap` flags |
| a task under `hd run` | both root grant tables and the command's `--cap` flags |
| `hd FILE` outside any package, `hd FILE.wasm`, and `hd` with no FILE | the command's `--cap` flags alone |
| a program that [`hd_run!`](../std/testing.md#running-executables) starts | its executable or task grant tables, with no flags |
| an integration test case, or a doc test | the [test grant](#r-cli.test.env.grant.combined) |
| a unit test | none, since it gets no host provider |

1. r[cli.cap.source.production] Executables under `hd run`, and `hd FILE` in a package, apply production grants and command flags.
2. r[cli.cap.source.flags-only] `hd FILE` outside any package, and `hd` with no FILE, apply only the command's flags, so the REPL takes its grant from them.
3. r[cli.cap.source.hd-run.entry] A program that `hd_run!` starts gets its executable or task grant tables, as `hd run NAME` would, without flags.
4. r[cli.cap.build] `hd build` writes no grant into its output. Another host that runs the module applies its own policy.

> **Why.** A package's main requirements must appear in its manifest
> before this runtime policy applies. Standalone scripts
> still use the default for traits that neither a table nor a flag names.

#### Grant Scopes

Each scope entry names resources of one trait:

```toml
[capabilities]
FsRead = ["data/", "config.toml"]
FsWrite = ["out/"]
Http = ["api.github.com", "*.example.com", "localhost:8080"]
HttpServer = ["0.0.0.0:8080"]
Net = ["db.internal:5432"]
Env = ["HOME", "APP_*"]
Process = ["git"]
Sys = ["os", "arch"]
```

1. r[cli.cap.scope.path] An `FsRead` or `FsWrite` entry covers the file it names, or every path under the directory it names.
2. r[cli.cap.scope.path.resolved] `hd` resolves `..` and symbolic links in the entry and in the accessed path before it compares them, so no path escapes a granted directory.
3. r[cli.cap.scope.path.access] Once the grant check passes, the access itself resolves the path as the operating system does, on every engine. So reading `data/missing/../a.txt` fails with `NotFound` when `data/missing` does not exist.
4. r[cli.cap.scope.path.relative] A relative path in the table is relative to the package directory, and one in a flag to the command's working directory.
5. r[cli.cap.scope.write-not-read] An `FsWrite` entry grants no read.
6. r[cli.cap.scope.rename] `rename!` needs an `FsWrite` entry that covers each of its two paths.
7. r[cli.cap.scope.host] An `Http` entry covers a request whose URL host matches the entry's host, and whose port equals the entry's port when the entry gives one.
8. r[cli.cap.scope.host.forms] An entry's host is a name, an IPv4 address, or a bracketed IPv6 address. The entry `*.example.com` matches every name that ends in `.example.com`.
9. r[cli.cap.scope.host.case] A name matches an entry's host when the two are equal once ASCII letters are lowercased. The pattern `*.example.com` matches a name whose ending is `.example.com` in that sense. No other character changes case, so the Kelvin sign (U+212A) never matches `k`.
10. r[cli.cap.scope.host.port] An `Http`, `Net` or `HttpServer` entry's port is decimal digits that name a port from 0 to 65535. An entry with other text after the host's colon, as `db:99999` or `db:+80`, covers nothing.
11. r[cli.cap.scope.redirect] `hd` checks each redirect target of an `Http` request as a new request.
12. r[cli.cap.scope.net] A `Net` entry covers the address of a connect, listen, bind, or send by the host match of an `Http` entry. An entry without a port covers every port.
13. r[cli.cap.scope.net.lookup] A `Net` entry covers a DNS lookup of a host that its host matches.
14. r[cli.cap.scope.env] An `Env` entry covers the variable it names. An entry that ends in `*` covers every name that starts with the text before the `*`.
15. r[cli.cap.scope.process] A `Process` entry covers a `run!` call whose `program` argument equals it, as written, before the host looks the program up.
16. r[cli.cap.scope.sys-method-name] A `Sys` entry covers only the `Sys` method whose name matches that entry.

> **Note.** In an integration test, `run!` names an executable or a task
> of the package ([`cli.test.process`](#r-cli.test.process)), so a
> `Process` entry there names one of them.

##### Temporary Directory Scope

```toml
[capabilities]
FsWrite = ["temp"]
```

1. r[cli.cap.scope.path.temp] The exact scope entry `"temp"` for `FsRead` or `FsWrite` denotes the host's operating-system temporary directory.
2. r[cli.cap.scope.path.temp-base] This reserved entry is independent of the package directory and command working directory, including in `--cap` flags.
3. r[cli.cap.scope.path.temp-literal] `"./temp"` remains an ordinary relative path to a directory named `temp`.
4. r[cli.cap.scope.path.temp-other] Other capability traits treat `"temp"` as an ordinary scope entry.

##### Server Address

The `HttpServer` grant says where `serve!` listens, since no `std.http`
call names an address. The environment variable `HD_SERVER_PORT` may name
the port:

```sh
hd run                                    # HttpServer = true: 127.0.0.1:8080
HD_SERVER_PORT=3000 hd run                # 127.0.0.1:3000
hd run --cap HttpServer=0.0.0.0:8080      # every interface, at 8080
HD_SERVER_PORT=3000 hd run --cap HttpServer=0.0.0.0:8080   # NotGranted(0.0.0.0:3000)
```

1. r[cli.cap.scope.server.default] When `HttpServer` has no limit, a server listens on `127.0.0.1`, at the port that `HD_SERVER_PORT` names, or at 8080 when the variable is unset.
2. r[cli.cap.scope.server.entry] Under a list, a server listens on the first entry's address when `HD_SERVER_PORT` is unset. It uses the entry's port or defaults to 8080.
3. r[cli.cap.scope.server.port] Under a list, when `HD_SERVER_PORT` is set, a server listens at that port on the first entry that covers it. Port coverage follows [`cli.cap.scope.net`](#r-cli.cap.scope.net).
4. r[cli.cap.scope.server.refuse] When no entry covers the port, as under an empty list, `start!` returns `.Err(ServerError.NotGranted(address))` and listens nowhere. `address` is the first entry's host, or `127.0.0.1`, at the port.
5. r[cli.cap.scope.server.ip] An entry's host is an IPv4 address or a bracketed IPv6 address. When the chosen entry's host is not, `start!` returns `.Err(ServerError.Listen(address, message))`.
6. r[cli.cap.scope.server.port-text] `HD_SERVER_PORT` is decimal digits that name a port from 0 to 65535, where 0 lets the operating system pick a free port. Other text makes `start!` return `.Err(ServerError.Listen(address, message))`.
7. r[cli.cap.scope.server.entry-port] When `HD_SERVER_PORT` is unset and the first entry's port is malformed ([`cli.cap.scope.host.port`](#r-cli.cap.scope.host.port)), `start!` returns `.Err(ServerError.Listen(address, message))`.
8. r[cli.cap.scope.server.address-text] An `address` in these errors is `HOST:PORT`, with an IPv6 host in brackets, as `[::1]:8080`.

> **Why.** A program names no address, so one deployment setting decides
> it, as `PORT` does on most platforms. The grant keeps that setting
> inside what the package allows: a variable can move the port, never the
> interface. Deploy adapters ignore the grant, since their platform owns
> ingress.

#### Total Deny

A trait whose grant is `false` is **totally denied**. A program that can
reach it never starts:

```sh
# hd.toml holds: [capabilities] Console = false
hd run; echo $?
# hd: the program needs Console, which Console = false in hd.toml denies
# 101
```

1. r[cli.cap.total.needs] A Wasm module's needs are the host capability traits whose methods its import list names.
2. r[cli.cap.total.refuse] When a need of a module is totally denied, `hd` refuses to start it, before its module initialization and before `main`. Error: `denied-capability`.
3. r[cli.cap.total.message] The refusal names the trait, and the setting that denied it: the `hd.toml` key or the `--cap` flag.
4. r[cli.cap.total.status] A refused command exits with status 101, since no program ran, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure).
5. r[cli.cap.total.any-module] The check reads only the module's import list, so it holds alike for a program built from source and for a prebuilt Wasm module.
6. r[cli.cap.total.test] `hd test` refuses an integration test module or a doc test with a totally denied need in the same way, with status 101.
7. r[cli.cap.total.check] `hd check` may report a total deny before any run, but the startup refusal is the rule that decides.

> **Why.** `hd FILE.wasm` runs prebuilt Wasm, whose source `hd` never
> sees. Every host capability call is an import, and dead code is
> removed, so the import list is exactly what the module can reach. A
> refusal at startup comes before any side effect.

#### Partial Deny

A trait whose grant is a list is **partially denied**: a call outside the
list fails, and the program goes on:

```hd complete
use std.fs.{FsRead, read_text}
use std.path.Path

pub fn main!() -> void $ Console + FsRead:
    match read_text!(Path("secrets/key.txt")):   # FsRead = ["data/"] does not cover it
        .Ok(text) => println(text)
        .Err(.NotGranted(_)) => println("not granted")
        .Err(_) => println("unreadable")
```

| Trait | A refused call returns |
| --- | --- |
| `FsRead`, `FsWrite` | `.Err(FsError.NotGranted(path))` |
| `Http` | `.Err(HttpError.NotGranted(host))` |
| `Net` | `.Err(NetError.NotGranted(address))` |
| `HttpServer` | `.Err(ServerError.NotGranted(address))` from `start!`, by [Server Address](#server-address) |
| `Process` | `.Err(ProcessError.NotGranted)` |
| `Sys` | `.Err(HostError.NotGranted(name))` |
| `Env` | `.None` from `get`, by [Environment Grant](#environment-grant) |

1. r[cli.cap.partial.refuse] A call whose resource lies outside its trait's grant returns the value of the table above, and never panics.
2. r[cli.cap.partial.not-os] `NotGranted` reports a refusal by the grant, and `PermissionDenied` stays the operating system's refusal.
3. r[cli.cap.partial.path.resolved] When path resolution changes the target, a filesystem refusal names the resolved path in its message and grant hint.
4. r[cli.cap.partial.path.written] A filesystem refusal keeps the written path when resolution does not change its target.

> **Why.** The resource is known only at run time, and a program that
> probes an optional file must be able to recover. `NotGranted` and
> `PermissionDenied` have different fixes, so an agent must tell them
> apart, as Deno 2 split `NotCapable` from `PermissionDenied`.

#### Environment Grant

`Env.get` returns an optional, so a refused read is `.None`, and `hd`
names the fix on standard error:

```sh
hd --cap Env=HOME notes.hd
# hd: env PATH is set but not granted; run with --cap Env=PATH
```

1. r[cli.cap.env.get] When the `Env` grant is a list, `get(name)` returns `.None` for a name that no entry covers, even when the variable is set.
2. r[cli.cap.env.notice] When such a variable is set on the host, `hd` writes one line to standard error, once per name in a run.
3. r[cli.cap.env.notice.text] The line is `hd: env NAME is set but not granted; run with --cap Env=NAME`, with the variable's name for `NAME`.
4. r[cli.cap.env.names] `names` returns only the set variables that an entry covers.

> **Why.** A silent `.None` would send an agent hunting for a variable
> that is set. The notice names the flag, so one rerun fixes it.

## Building And Checking

```sh
hd check                  # the library and the executables
hd check --tests          # also the test code
hd check --all            # also the tasks
hd test                   # every test of the package
hd test src/billing.hd    # the tests of module billing
```

1. r[cli.package.whole] In package mode, `hd build`, `hd check`, and `hd test` without a FILE work on the whole package.
2. r[cli.package.file] With a FILE in the package, they work on that file's module, linked with the rest of the package.
3. r[cli.package.no-root] In package mode, `hd check FILE` and `hd test FILE` treat a FILE under no root as a single-file program, as `hd FILE` does. The roots are the source root, the test root, and `tasks`.
4. r[cli.check.default] A whole-package `hd check` checks what `hd build` compiles, the library and the executables, and no [test code](../lang/10-modules.md#r-module.test.code), as Cargo's `cargo check` does without `--all-targets`.
5. r[cli.check.tests] `hd check --tests` also checks the package's test code: its `tests:` blocks, test modules, and integration test modules.
6. r[cli.check.tests.doc] `hd check --tests` also checks the package's [doc tests](../lang/10-modules.md#doc-tests), except compile-fail ones, which only `hd test` judges.
7. r[cli.check.all] `hd check --all` checks the library, the executables, the test code, and the package's [tasks](#tasks).
8. r[cli.build.directory] The **build directory** is the directory `build` in the package directory, where `hd` writes its build and cache output.
9. r[cli.build.output.artifact] A whole-package `hd build` writes each executable NAME to `build/PROFILE/NAME` (or `NAME.exe` on Windows) for a standalone native executable, or `build/PROFILE/NAME.EXT` when a format extension applies.
10. r[cli.build.output.file-artifact] `hd build FILE` writes FILE's artifact to `build/PROFILE/files/STEM` (or `STEM.exe` on Windows, or `STEM.EXT` with an extension), where STEM is FILE's name without `.hd`.
11. r[cli.build.library-only.no-artifact] A whole-package `hd build` of a package with no executable checks the package and writes no executable artifact.
12. r[cli.build.library-only.cache] It still writes the package's interface and its entries in the [compiled cache](#compiled-cache), so a dependent's next command reuses them.
13. r[cli.build.artifact.profile-directory] PROFILE is `release` with `--release`, and `debug` otherwise.
14. r[cli.build.artifact.native] A release build for `native` writes a standalone executable with no extension (`.exe` on Windows). It bundles the runtime stub, `.native` image, resolved grants, and lazy panic formatter. Passing `--format native` writes a bare `.native` image in either profile.
15. r[cli.build.standalone.files-collision] A standalone release executable named `files` is refused because it collides with `build/release/files/`. Rename the executable, or pass `--format native` or `--format wasm`.
16. r[cli.build.standalone.path-scopes] Relative filesystem grants baked into a standalone executable resolve against the source package directory at build time, as [`cli.install.path-scopes`](#r-cli.install.path-scopes) does. Copying or moving the executable keeps those resolved scopes.
17. r[cli.build.standalone.host] A standalone executable cannot bundle package-owned JavaScript `@host` providers. `hd build` refuses them and suggests `--format wasm`, `--format native`, or a C provider. C-bound `@host` providers resolve their shared libraries at build time.
18. r[cli.build.artifact.wasm] A dev build, a Node build, a build for a [Wasm target](#wasm-targets), or a build with `--format wasm` writes a portable `.wasm` module.
19. r[cli.build.artifact.target] `--format native` with a Wasm target is a usage error, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure). So is a build for the target `native` with `--format wasm`, or a dev build for it without `--format native`.
20. r[cli.build.artifact.native-pipeline] Native release output is optimized for speed, with inlining, within the command's compiler-thread budget.
21. r[cli.run.native-release] A release `hd run` on `native` reuses the built standalone executable or bare `.native` image when sources, manifest and settings match.
22. r[cli.build.depth-error] `hd build`, `hd run`, `hd test`, and `hd FILE` report the one error that only building a program finds: the [instantiation limit](../lang/04-type-system.md#r-types.generic.instantiation-depth.error)'s `instantiation-too-deep`.
23. r[cli.check.no-depth-error] `hd check` builds no program, so it does not report the instantiation limit. It does report a [generic call cycle](../lang/04-type-system.md#r-types.generic.polymorphic-recursion) that grows. A package that `hd check` accepts may still fail `hd build`.
24. r[cli.build.facts-at-run-time] Checking or building a program evaluates no fact. A fact's panic is the runtime panic `fact-evaluation-failed` of the running program that reads it.

```sh
hd check     # 0: checking compiles no instantiation
hd build     # 101 with instantiation-too-deep, past the instantiation limit
```

> **Why.** The `files` directory keeps a FILE's module apart from the
> executables, so `hd build src/shop.hd` never overwrites the output of
> executable `shop`.

> **Why.** Instantiations need the bodies of other modules and packages. `hd check` checks each module against its
> dependencies' interfaces alone, so its result never waits on them.

### Check Output

```sh
hd check --max-errors 5    # the first five errors, then the summary
hd check --summary         # a count per code and file, in place of each diagnostic
```

1. r[cli.check.max-errors] `hd check --max-errors N` stops printing diagnostics after the Nth error. N is a whole number of at least 1.
2. r[cli.check.max-errors.summary] The summary still counts every error and warning, and the exit status is unchanged.
3. r[cli.check.summary-mode] In text output, `hd check --summary` prints, in place of each diagnostic, one line for each pair of a code and a file, with its count. The summary follows.
4. r[cli.check.output-options] `--max-errors` and `--summary` change only what is printed. They change no diagnostic, count, or exit status.
5. r[cli.check.report.stream] In text output, `hd check` writes its diagnostics and its summary to standard error, and nothing to standard output.
6. r[cli.check.report.compact-summary] A check with no diagnostics prints `check result: ok.`; a default check with diagnostics prints no summary.
7. r[cli.check.report.explicit-totals] With diagnostics, `--summary` and `--max-errors` append `check result: ok|FAILED. errors: E; warnings: W`, counting every diagnostic.
8. r[cli.check.summary-mode.line] A `--summary` line is the severity, the file, the code, and the count, each followed by `: ` except the count, as in `error: src/cart.hd: type-mismatch: 2`. The file is written as in a diagnostic, by [`cli.diagnostic.file`](#r-cli.diagnostic.file).
9. r[cli.check.summary-mode.order] `--summary` lines are in file-path order, then in code order.

```sh
hd check --summary
# error: src/cart.hd: type-mismatch: 2
# error: src/tax.hd: unknown-name: 1
# check result: FAILED. errors: 3; warnings: 0
```

> **Why.** An agent with a hundred errors reads the first few, fixes them,
> and checks again. The counts per code show at a glance whether one
> mistake caused them all.

### Check Fixes

`hd check --fix` applies checker fix-its as `cargo fix` does:

```sh
hd check --fix    # apply safe fixes, recheck, and report what remains
```

1. r[cli.check.fix.whole-package] `hd check --fix` works in package mode, checks every package entry as `hd check --all` does, and applies eligible source and capability-table fix-its. It takes no FILE, workspace selection, `--tests`, `--summary`, `--max-errors`, or JSON output option.
2. r[cli.check.fix.safe] A checker fix-it is **safe** when applying it adds no syntax error and no new diagnostic. `hd check --fix` applies no other checker fix-it.
3. r[cli.check.fix.overlap] When the edits of two safe fix-its overlap, `hd check --fix` applies only the one whose diagnostic comes first in output order.
4. r[cli.check.fix.rounds] After it applies fix-its, `hd check --fix` checks the package again and applies the safe fix-its of the new check. It repeats until a check offers none, or three rounds have run.
5. r[cli.check.fix.report] `hd check --fix` prints each change it made, with its file and the code of its diagnostic, then the diagnostics that remain.
6. r[cli.check.fix.status] `hd check --fix` exits with status 0 when no error remains, and with status 101 otherwise.
7. r[cli.check.fix.manifest.capabilities] `hd check --fix` applies a `missing-capability` fix-it to the package's `hd.toml`.
8. r[cli.check.fix.manifest.other] It reports other manifest fix-its without applying them.
9. r[cli.check.fix.no-command] `fix` is not an hd command. `hd fix` reports an unknown command.

> **Why.** An agent fixes a typo or a missing `use` in one command. A
> fix-it that breaks the file or brings a new diagnostic is left for a
> person to judge.

See also: [Machine Output](#machine-output), whose `fixes` field holds the
same edits.

### Test Runs

```sh
hd test --filter "sums prices"    # only the test cases whose name holds it
hd test --filter doc              # only the doc tests
hd test --filter text.slugify     # only the doc tests of slugify in src/text.hd
hd test --seed 42                 # every property test starts from seed 42
```

1. r[cli.test.file-empty] `hd test FILE` is an error when FILE registers no test case.
2. r[cli.test.package-empty] A whole-package `hd test` that registers no test case passes.
3. r[cli.test.filter] `hd test --filter PATTERN` runs only the test cases whose name contains PATTERN, with a FILE or without one.
4. r[cli.test.filter.none] `hd test FILE --filter PATTERN` is an error when no test case of FILE has a name that contains PATTERN, as when FILE registers none.
5. r[cli.test.builds-executables] `hd test` builds the package's executables before it runs any test case, so an integration test may run them with [`hd_run!`](../std/testing.md#running-executables).
6. r[cli.test.process] For each [integration test module](../lang/10-modules.md#r-module.test.integration), `hd test` binds the host trait [`Process`](../lang/10-modules.md#processes) to a provider. That provider starts the package's executables, each by its name, as [`cli.exe.table`](#r-cli.exe.table) names it.
7. r[cli.test.process.tasks] That provider also starts each [task](#tasks) of the package by its name, as `hd run NAME` does. A name names at most one program, by [`cli.task.name-clash`](#r-cli.task.name-clash).
8. r[cli.test.process.unknown] That provider returns `.Err(ProcessError.NotFound(program))` for a program name that names neither an executable nor a task of the package.
9. r[cli.test.process.cwd] Each executable that provider starts runs with the package directory, the directory of its `hd.toml`, as its working directory.
10. r[cli.test.process.decode] The provider decodes the executable's standard output and standard error as UTF-8, and replaces each byte sequence that is not valid UTF-8 with U+FFFD.
11. r[cli.test.runner] When it runs a test case, `hd test` binds the host traits [`TestRunner` and `TestExecution`](../std/testing.md#runner-capabilities) for the `std.testing` code around the body, by [`std-testing.runner.binding`](../std/testing.md#r-std-testing.runner.binding).
12. r[cli.test.doc.default] `hd test` runs the package's [doc tests](../lang/10-modules.md#doc-tests) with its other test cases. With a FILE, it runs the doc tests of that file's module.
13. r[cli.test.doc.name] A doc test is named `doc <module>.<item>[i]`, by the table below.
14. r[cli.test.doc.filter] `--filter` matches a doc test by that name, so `--filter doc` selects every doc test, and `--filter text.slugify` the doc tests of `slugify` in `src/text.hd`.
15. r[cli.test.doc.source] A diagnostic or failure of a doc test names its block's source file and line, including an included Markdown file.
16. r[cli.test.doc.json] With `--format json`, a doc test's test object holds that name in `name`, and its diagnostics give that file and line in `file` and `line`.
17. r[cli.test.doc.name.root] For a block in `src/lib.hd`, `<module>` is `pkg`, which names the package root module by [`module.path.lib-file`](../lang/10-modules.md#r-module.path.lib-file).
18. r[cli.test.doc.name.member] For a block on a member, `<item>` is `Type.member`, so the first block on `new` of `Slug` in `src/text.hd` is `doc text.Slug.new[0]`.
19. r[cli.test.doc.name.module] A block in a module's [module documentation](../lang/01-lexical-structure.md#r-lex.doc.module.v2) has no `<item>` and no dot. The first such block in `src/text.hd` is `doc text[0]`.
20. r[cli.test.doc.update-prefix] An update run, as `hd test --update` makes, rewrites a failing doc test `snapshot`'s expected text in place, inside its block's `##` lines. It keeps each line's `##` prefix and indentation. The `cli.test.snapshot.update.*` rules apply to it as to a call in code.
21. r[cli.test.snapshot.update] An update run rewrites the `expect` literal of a failing [`snapshot`](../lang/10-modules.md#snapshots) call in place, to the text that the call compared. This matches what [`cli.test.doc.update-prefix`](#r-cli.test.doc.update-prefix) does for a doc test.
22. r[cli.test.snapshot.update.passing] An update run leaves a passing `snapshot` call as it is, and writes no file that holds no rewritten literal.
23. r[cli.test.snapshot.update.form] The new literal is a single-line string literal in the form of [`std-format.debug.source.string`](../std/format.md#r-std-format.debug.source.string), whatever form the old literal had.
24. r[cli.test.snapshot.update.omitted] A failing `snapshot` call with no `expect` argument gets `expect=` and the new literal, after its last argument.
25. r[cli.test.snapshot.update.rows] An update run does not rewrite a `snapshot` call that fails in an `it_each`, `it_prop`, or `it_prop_with` test case. The rows or inputs of one call share its literal. Those test cases fail as they do without `--update`.
26. r[cli.test.snapshot.update.conflict] When failing test cases of one update run want different texts at one `snapshot` call, the call is left as it is. Those test cases fail.
27. r[cli.test.snapshot.update.continue] In an update run, a failing `snapshot` call of an `it` test case records its new text, as [`std-testing.snapshot.update`](../std/testing.md#r-std-testing.snapshot.update) says. The test case goes on. So one update run rewrites every failing `snapshot` call of the test case.
28. r[cli.test.snapshot.update.accepted] A `snapshot` call that an update run rewrites is no failure of its test case. The run's counts and exit status include only its other failures, so a run whose only failures were rewritten snapshots exits 0. The run prints the file and line of each rewritten call.
29. r[cli.test.snapshot.update.non-literal] An update run does not rewrite a failing `snapshot` call whose `expect` argument is not one string literal. It reports the call's file and line, and that its `expect` is not a string literal, and leaves the file as it is.
30. r[cli.test.snapshot.update.unfixable] A failing `snapshot` call that an update run cannot rewrite fails its test case. That is a call the run cannot find in its file, and a call in a file that changed during the run.
31. r[cli.test.every-case] In every output mode, `hd test` runs every selected test case of every file and reports each failure. A failing test case does not stop later ones.
32. r[cli.test.seed] `hd test` derives a property test case's **base seed**, the [`seed`](../std/testing.md#r-std-testing.runner.case.seed) of its first case, from the test case's name. The same name gives the same base seed on every run.
33. r[cli.test.seed.flag] `hd test --seed N` makes N the base seed of every property test case it runs. N is a whole number.
34. r[cli.test.seed.report] The report of a failing property test case names its base seed, so a run with `--seed` and that seed draws the same cases.
35. r[cli.test.shrink-fresh] `hd test --shrink-fresh` runs every shrink attempt of every property test case in a fresh instance, by [`std-testing.prop.shrink-fresh`](../std/testing.md#r-std-testing.prop.shrink-fresh). It is the baseline for shrink quality, as a property whose cases leave state behind may shrink less well without it.
36. r[cli.test.leak] A test case whose run otherwise passes fails when a host handle that the run opened is still open at its end.
37. r[cli.test.leak.message] Its failure message names each kind of handle left open, such as `TcpListener`, with its count.
38. r[cli.test.leak.closed] `hd test` closes those handles once the run ends, so a later test case never sees them.
39. r[cli.test.leak.runs] Each run of a test case counts alone: a row of an `it_each` test case, and each case of a property test case.
40. r[cli.test.leak.abandoned] Abandoning a suspension closes no handle, by [`req.abandon.host`](../lang/11-requirements-and-suspension.md#r-req.abandon.host). A handle that an abandoned cleanup left open is still open at the run's end, and fails the test case by [`cli.test.leak`](#r-cli.test.leak).
41. r[cli.test.cancelled] A test case whose body turns out cancelled, by [`module.testing.cancelled`](../lang/10-modules.md#r-module.testing.cancelled), fails with the message `cancelled`.

| Part | Value |
| --- | --- |
| `<module>` | the path of the module whose comment holds the block, such as `text` for `src/text.hd`, and `pkg` for `src/lib.hd` |
| `<item>` | for a block on a declaration, the name of the documented declaration, such as `slugify`; for a member, the declaration's name, a dot, and the member's name, such as `Slug.new` |
| `[i]` | the block's index among that item's doc tests, from 0, as in the `name[i]` of an `it_each` row |

So the first `hd` block on `slugify` in `src/text.hd` is `doc text.slugify[0]`,
and the JSON line of its result is
`{"kind":"test","name":"doc text.slugify[0]","outcome":"passed","message":""}`.
The first block on `slugify` in `src/lib.hd` would be `doc pkg.slugify[0]`.

> **Why.** Naming a FILE asks for its tests, so none is a mistake, while a
> new package may have none yet. A filter that matches nothing in a named
> FILE is most often a typo, so it does not pass silently.

> **Why.** A handle left open is reported from the host's own table of
> handles, never by a finalizer. Thus the test case that opened it fails,
> next to its cause. A `using` binding or an explicit close fixes it.

#### Text Report

```console
FAIL tests/cart.hd:18: returns a failed exit code
    `report()` returned `ExitCode(3)`
    repro: hd test tests/cart.hd --filter "returns a failed exit code"
PANIC tests/cart.hd:24: sums prices
    panic: assertion-failed: total: actual 9, expected 10
    tests/cart.hd:25 pkg.cart/$test.2
    repro: hd test tests/cart.hd --filter "sums prices"
IGNORED tests/cart.hd:28: calls the live service (needs credentials)
test result: FAILED. 1 passed; 2 failed; 1 ignored
```

1. r[cli.test.report.pass-without-overruns] In text output, a passing test case has no result line unless it reports draw-limit overruns.
2. r[cli.test.report.heading] A failed case starts with `FAIL` or `PANIC`, its registration's file and line, and its name.
3. r[cli.test.report.failure] A `FAIL` block prints the failure message, indented by four spaces.
4. r[cli.test.report.repro] Each failure block ends with `repro: hd test FILE --filter "NAME"`, indented by four spaces and command-line escaped.
5. r[cli.test.report.panic] A `PANIC` block prints `panic: CATEGORY: MESSAGE`, indented by four spaces.
6. r[cli.test.report.frame] Its symbolized frames follow as `FILE:LINE FUNCTION`, indented by four spaces and with the panic site first.
7. r[cli.test.report.ignored] An ignored case prints `IGNORED`, its registration's file and line, its name, and its reason.
8. r[cli.test.report.summary] The final line gives the run's verdict and its passed, failed, and ignored counts, including zero counts.
9. r[cli.test.report.filter] Result blocks and summary counts include only cases selected by `--filter`.
10. r[cli.test.report.order] Result blocks use file-path order, then registration order, then row-index order, regardless of completion order.
11. r[cli.test.report.stream] A ready result block is written once every earlier selected case has finished, without waiting for the whole run.
12. r[cli.test.report.overruns] A property's result line reports the number of cases dropped past their draw limit and the draw and buffer-byte limits.
13. r[cli.test.report.overruns-pass] A passing property that reports draw-limit overruns starts its result line with `PASS`.
14. r[cli.test.report.overruns-text] `(COUNT cases dropped past the draw limits: 256 draws or 16,384 draw-buffer bytes)` follows the case's name, with `case` for one.

See also: [Machine Output](#machine-output), [Exit Status](#exit-status).

### Affected Tests

```sh
hd test               # every test passes, so each test program's fingerprint is recorded
hd test --affected    # after an edit to src/billing.hd: only the programs that reach it
```

1. r[cli.test.program] A **test program** is a program that `hd test` builds to run test cases. It builds one per module with unit tests or doc tests, and one per integration test module.
2. r[cli.test.fingerprint] A test program's **fingerprint** changes whenever a change could change its outcome. Examples include a source file it reads, a dependency, a manifest setting, the `hd` version, or a test option such as `--seed`.
3. r[cli.test.affected] `hd test --affected` runs only the test programs whose fingerprint differs from the one recorded when they last passed, or that have no record.
4. r[cli.test.affected.record] `hd test` records a test program's fingerprint only when every test case of the program ran and passed. A filtered run, or one in which a test case of the program fails, records nothing for it.
5. r[cli.test.affected.failed] When a test case of a test program fails, `hd test` removes the program's record. So `--affected` runs that program until it passes in full.
6. r[cli.test.affected.where] The records live in the [build directory](#r-cli.build.directory), so after `hd clean`, `hd test --affected` runs every test program.

> **Why.** An agent edits one module and wants its feedback in seconds.
> A record is written only for a whole pass, so a test that failed or
> never ran is never skipped.

### Test Environments

The kind of a test case decides what `hd test` gives it, never where its
file lies:

| Test case | Host providers | Capability grant | Working directory | Program arguments | Standard input |
| --- | --- | --- | --- | --- | --- |
| a [unit test](../lang/10-modules.md#r-module.testing.unit-row.anywhere), in `src`, `tasks`, or a single file | `TestRunner` alone | none | not reachable | not reachable | not reachable |
| an integration test case, or a doc test | the default profile, `TestRunner`, and the test runner's `Process` | the test grant | the package directory | none | closed |

1. r[cli.test.env.unit] `hd test` binds `TestRunner` alone for a unit test, in a package or outside one, by [`module.testing.unit-row.places`](../lang/10-modules.md#r-module.testing.unit-row.places).
2. r[cli.test.env.integration] For an integration test case or a doc test, `hd test` binds the traits of the [default profile](#host-capabilities) that the body's row names. It binds them as `hd run` does, except as this list says.
3. r[cli.test.env.cwd] Such a test case runs with the package directory, the directory of its `hd.toml`, as its working directory. A relative path such as `fixtures/orders.csv` then names a file of the package.
4. r[cli.test.env.args] Its `Args` provider holds no program arguments, so `list` returns an empty list.
5. r[cli.test.env.args.program] Its `Args.program` returns the path of the test case's file relative to the package directory, such as `tests/report.hd`.
6. r[cli.test.env.stdin] Its standard input is closed, so every `read_line!` returns `.Ok(.None)`, as at the end of input.
7. r[cli.test.env.temp-dir] `hd test` gives each test case its own fresh, empty temporary directory, which [`temp_dir`](../std/testing.md#temporary-directories) returns. No other test case shares it, in the same run or in another run at the same time.
8. r[cli.test.env.temp-dir.removed] `hd test` removes that directory and everything in it once the test case ends, whether it passed or failed.
9. r[cli.test.env.grant.combined] An integration test case or doc test gets the **test grant**, combining both root grant tables before [Grant Precedence](#grant-precedence) applies command flags.
10. r[cli.test.env.grant.fs-read] When neither the table nor a flag names `FsRead`, it covers the package directory and the test case's temporary directory.
11. r[cli.test.env.grant.fs-write] When neither the table nor a flag names `FsWrite`, it covers the test case's temporary directory.
12. r[cli.test.env.grant.fs-added] When they give `FsRead` or `FsWrite` a list, the entries of the two rules above are added to it.

```sh
hd test                    # tests/report.hd reads fixtures/orders.csv from the package
cd src && hd test          # the same: the working directory is still the package directory
```

```toml
# hd.toml
[dev-capabilities]
Http = ["localhost"]
```

```sh
hd test                    # Http reaches localhost alone; FsRead covers the package and the temporary directory
hd test --cap Http=true    # this run reaches every host
```

> **Note.** A `$.with` provider scope inside an integration test case
> still covers the calls in it, so `$.with(Clock=ManualClock::new(start))`
> replaces the real clock there.

> **Why.** An integration test checks the package on the real system, so
> it gets the providers that `hd run` gives. Fixed arguments, a closed
> standard input, and the package directory make its result independent
> of how and where `hd test` ran. A directory of its own lets two test
> cases write files without meeting, as Go's `t.TempDir` does.

> **Why.** A fixed test grant reads the package and writes only the test
> case's own directory, with no setup per test. A unit test runs on
> fakes alone, so it needs no grant.

### Testing Tasks

1. r[cli.test.tasks] A whole-package `hd test` also runs the test cases of the `tests:` blocks in the package's [tasks](#tasks) and shared task modules. They are unit tests.
2. r[cli.test.tasks.file] `hd test tasks/NAME.hd` runs the test cases of task `NAME`, by [`cli.package.file`](#r-cli.package.file).
3. r[cli.test.tasks.no-tests] A whole-package `hd test` compiles no test build of a task, or of an executable's entry module, that holds no `tests:` block.
4. r[cli.test.tasks.run] An integration test runs a task with [`hd_run!`](../std/testing.md#running-executables), by [`cli.test.process.tasks`](#r-cli.test.process.tasks).

```sh
hd test                    # also the tests: block of tasks/seed.hd
hd test tasks/seed.hd      # only the tests of task seed
```

> **Why.** A test build runs no entry behavior, so a script's top level
> must be requirement-free in it
> ([`module.init.tests.initialization-empty-row`](../lang/10-modules.md#r-module.init.tests.initialization-empty-row)).
> A task without tests then never fails `hd test` for printing at its top
> level.

## Linting

Without `--fix`, `hd lint` is an explicit, read-only request for advice about
accepted code. It keeps advisory findings separate from errors that reject a
program.

```sh
hd lint
hd lint src/main.hd --format json
hd lint --deny unsigned-comparison-always
hd lint --all --allow unused-local-binding
```

1. r[cli.lint.select] `hd lint` selects files, packages, workspace members, tests and tasks by the same selection rules as `hd check`.
2. r[cli.lint.options.fix] `hd lint` accepts `--format`, `--summary`, `--max-errors`, `--jobs`, `--tests`, `--all`, `-p`, and `--fix`. Its `--fix` mode has the whole-package restrictions of [`cli.check.fix.whole-package`](#r-cli.check.fix.whole-package).
3. r[cli.lint.prerequisites] `hd lint` reports ordinary compiler errors before running analyses that need successfully checked code.
4. r[cli.lint.no-fix.read-only] Without `--fix`, `hd lint` runs no program and changes no source, manifest, or lockfile.
5. r[cli.lint.ordinary-errors] `hd check`, `hd build`, `hd test`, REPL evaluation, and the playground report compiler errors only.
6. r[cli.lint.report-command] Only `hd lint` reports the optional findings listed in the diagnostic registry.
7. r[cli.lint.default] Each registered lint runs at its declared default level.
8. r[cli.lint.levels] A lint level is allow, warn, or deny, with the effects in the table below.
9. r[cli.lint.exact-names] `--allow CODE`, `--warn CODE`, and `--deny CODE` take exact registered lint names and may repeat.
10. r[cli.lint.unknown-name] An unknown lint name is an error, including a name in a site suppression.
11. r[cli.lint.cli-conflict] Contradictory CLI levels for one lint are an error regardless of argument order.
12. r[cli.lint.manifest] The selected package’s `[lint]` table accepts `allow`, `warn`, and `deny` lists of exact lint names.
13. r[cli.lint.manifest-invalid] A non-list policy value, non-string list element, or conflicting manifest levels for one lint is an error.
14. r[cli.lint.cli-override] An explicit CLI level overrides the selected package’s manifest level for that exact lint.
15. r[cli.lint.no-inherit] A package inherits no parent-directory or workspace lint policy implicitly.
16. r[cli.lint.standalone] A standalone file uses registered defaults and explicit CLI levels.
17. r[cli.lint.dependency-policy] A dependency cannot impose lint policy on its caller.
18. r[cli.lint.site-allow] A full-line `# lint-allow: CODE` immediately before a statement suppresses that code for calls directly owned by that statement.
19. r[cli.lint.site-allow-reachability] A site suppression that names a registered lint which cannot report a directly owned call is a configuration error. It tells the user to set that code in `[lint]` instead.
20. r[cli.lint.site-scope] A declaration’s site suppression never extends into its nested function or closure body.
21. r[cli.lint.site-precedence] A site suppression overrides manifest and CLI deny for its code.
22. r[cli.lint.errors-unsuppressible] Lint levels and suppressions never suppress compiler errors or make invalid code valid.
23. r[cli.lint.order] Findings are ordered by package-relative path, source span, then stable lint code.
24. r[cli.lint.output] Lint reuses the diagnostic objects and final summary of machine output.
25. r[cli.lint.text-stream] Lint text diagnostics and summaries go to standard error; JSON output goes to standard output.
26. r[cli.lint.totals] Diagnostic truncation changes no total count or exit status.
27. r[cli.lint.status-warning] A successful lint run with only warning-level findings exits with status 0.
28. r[cli.lint.status-error] A lint run with a compiler error, denied finding, invocation error, or configuration error exits with status 101.
29. r[cli.lint.stable-messages] Moving an existing warning into lint preserves its stable diagnostic code, message, source span and fix-it information.
30. r[cli.lint.lost-write] The `lost-write` lint checks changes to `mut` parameter and `mut self` copies. It also checks pattern bindings holding copies of payloads or fields below references ([`ref.match.copy`](../lang/13-values-and-references.md#r-ref.match.copy)). It warns if nobody subsequently reads, returns, stores, passes on or captures the changed copy. Changes include whole reassignment, struct field writes, list or map element stores and `&mut self` calls such as `push`. For parameters the message suggests a mutable reference. For bindings it suggests assigning the whole value through the reference. Warning: `lost-write`.
31. r[cli.lint.lost-write.scope] `lost-write` checks direct statements of the block that sees the copy. Use the function body for a parameter, the arm body for a match binding and the enclosing block for a `let` binding. A later statement or enclosing loop naming the copy suppresses the warning. So does a closure or `defer` in that block capturing it.
32. r[cli.lint.fix.behavior-preserving] `hd lint --fix` applies a lint fix only when the rule proves that the edit preserves program behavior. Passing a check after the edit is necessary but not sufficient.
33. r[cli.lint.fix.redundant-mut] Removing the `mut` token reported by `redundant-let-mut` is behavior-preserving and is applied by `hd lint --fix`.
34. r[cli.lint.fix.report-only] A lint rule whose edit can change behavior may still report its diagnostic and suggestion, but `hd lint --fix` does not apply that edit.
35. r[cli.lint.fix.mechanics] Eligible lint fixes use the overlap, round, report, and final-status rules of [Check Fixes](#check-fixes). The command reruns lint with the same lint policy after every round. Checker errors and their fixes are reported but not applied by lint fixing.
36. r[cli.lint.unbound-disposable] A value whose type implements `Disposable` or `AsyncDisposable` produces `unbound-disposable` when it is discarded as an expression statement or bound by ordinary `:=` or `let`. The lint stays quiet when the value is bound by `using` or `using!`, passed to a call, returned, or stored. Its default level is deny, and package, command, or site policy may allow it. Error by default: `unbound-disposable`.
37. r[cli.lint.unbound-disposable.registered] A `:=` or `let` binding produces no `unbound-disposable` when a `using` or `using!` registration owns its value. A registration owns it when every value the binding takes comes from a registered binding, or when the binding's value reaches the registration's initializer. A value passes on whole through other bindings, `if` and `match` results, block values, `break` values, and `?`. A call's result, a field, and a construction are new values, even when made from a registered value.
38. r[cli.lint.lifetime-order] A lifetime parameter written before a type parameter in a generic parameter list produces `lifetime-order`, as [`types.lifetime.convention`](../lang/04-type-system.md#r-types.lifetime.convention) states. The finding has no fix-it. Warning: `lifetime-order`.
39. r[cli.lint.nested-step] A call by name of a step function ([`annot.step.recognized`](../lang/14-annotations.md#r-annot.step.recognized)) or of `step_do!`, written in a step's own body, produces `nested-step`. A step's own body is a step function's body or the body argument of a `step_do!` call, closures written in it included. A call through a function value is left to the run-time check of [`std-durable.step-do.nested`](../std/durable.md#r-std-durable.step-do.nested). The finding has no fix-it. Warning: `nested-step`.
40. r[cli.lint.unused-expression] A non-final expression statement of non-`void` type with no effect, including arithmetic, a literal, a name or a field read, produces `unused-expression`. Warning: `unused-expression`.
41. r[cli.lint.unused-expression.effects] Calls, including nested calls and overloaded operators, count as having effects for this lint.
42. r[cli.lint.unused-expression.exclusions] Assignments, `!` waits, explicit `_ :=` discards and final suite values produce no `unused-expression`.
43. r[cli.lint.unused-expression.hint] The `unused-expression` message recommends wrapping a continued expression in parentheses.
44. r[cli.lint.deprecated] A name that source writes for a `@deprecated` item ([`annot.lifecycle.targets`](../lang/14-annotations.md#r-annot.lifecycle.targets)) produces `deprecated`. The name may stand in a header or a body: in a type, a trait, a call, a value, or a constructor. Warning: `deprecated`.
45. r[cli.lint.deprecated.members] A `@deprecated` method, field, variant or variant payload field produces `deprecated` where source names it. That is a call, a function reference, a field read or write, a literal's field, a variant, a named payload argument, or a pattern.
46. r[cli.lint.deprecated.message] The `deprecated` message names the item, and a member after its type or trait, as `Tool.label`. It ends with the mark's message when the mark has one.
47. r[cli.lint.deprecated.alias] The name of a `@deprecated` transparent alias produces `deprecated`, and the name of its target type produces none ([`annot.lifecycle.alias`](../lang/14-annotations.md#r-annot.lifecycle.alias)).
48. r[cli.lint.deprecated.own] A name written inside the marked item itself produces no `deprecated`: in its header, in its body, or in a default it declares.
49. r[cli.lint.deprecated.import] A name in a `use` declaration produces no `deprecated`.
50. r[cli.lint.deprecated.experimental] An `@experimental` mark produces no finding.
51. r[cli.lint.deprecated.site-allow] A site suppression of `deprecated` covers the names written directly in its statement, as [`cli.lint.site-allow`](#r-cli.lint.site-allow) covers calls.
52. r[cli.lint.deprecated.module] A qualified name that writes the name of a module marked `@deprecated` ([`annot.lifecycle.module`](../lang/14-annotations.md#r-annot.lifecycle.module)) produces `deprecated` at that name, with the module's message. A `use` line naming the module, and an item imported from it and written bare, produce none.

| Level | Effect |
| --- | --- |
| `allow` | Suppresses that lint finding. |
| `warn` | Reports a warning and does not change an otherwise successful exit status. |
| `deny` | Reports the finding as an error and makes lint fail. |

```toml
[lint]
allow = ["unused-local-binding"]
warn = ["redundant-let-mut"]
deny = ["unsigned-comparison-always"]
```

> **Why.** Choosing advice is a tooling policy. It must not alter program
> validity, execution, or the compiler errors that every command reports.

The standalone coefficient below is accepted by `hd check`, but `hd lint`
reports its discarded value:

```hd complete cli/lint-unused-expression/src/main.hd
fn poly(z: f64) -> f64:
    t := (z * 2.0) * z
    + 5.0  # warning: unused-expression (hd lint)
    t
```

> **Why.** A line beginning with unary `+` starts a new statement. Parentheses
> around the intended continued expression make its grouping explicit.

See also: [Machine Output](#machine-output), [Exit Status](#exit-status),
[Diagnostics](../README.md#diagnostics).

## Build Profiles

A **build profile** decides whether integer overflow panics or wraps:

```sh
hd run                # debug: overflow panics
hd run --release      # release: overflow wraps
hd --release notes.hd # release: overflow wraps
hd test               # always a checked build
hd test --release     # still checked, with optimized code
```

1. r[cli.profile.default] `hd FILE`, `hd run`, `hd build`, `hd test`, and the REPL use the debug profile, which panics on integer overflow by [`types.arith.checked`](../lang/04-type-system.md#r-types.arith.checked).
2. r[cli.profile.release] `--release` on `hd build` and `hd run` selects the release profile, which wraps on integer overflow by [`types.arith.release`](../lang/04-type-system.md#r-types.arith.release).
3. r[cli.profile.release.hd-file] `--release` on `hd FILE.hd` selects the release profile too.
4. r[cli.profile.test] `hd test` always uses a checked build, the test profile, including for the executables it builds by [`cli.test.builds-executables`](#r-cli.test.builds-executables).
5. r[cli.profile.test.release] `hd test --release` keeps the test profile, so integer overflow still panics. The flag selects only the pipeline.
6. r[cli.profile.release.source-commands] `hd FILE.hd`, `hd run`, `hd build`, and `hd test` take `--release`. No other command takes it.
7. r[cli.profile.cfg-selection] For a configured declaration, the debug and test profiles select its `.Debug` body, including under `hd test --release`; the release profile selects its `.Release` body.

> **Why.** Cargo has the same two profiles, and checks overflow in one
> only. Release builds stay fast, since a check costs speed on every
> arithmetic operation. Tests are always checked, so a property test
> finds an overflow that a release build would hide.

### Pipelines

A **pipeline** is the way an implementation generates code for a build.
It is separate from the profile:

```sh
hd test               # the test profile; code that builds fast
hd test --release     # the test profile; optimized code, the same results
```

1. r[cli.profile.pipeline.release] `--release` selects the implementation's optimized pipeline on every command that takes it. Without the flag, a command may use a pipeline that builds faster and runs slower.
2. r[cli.profile.pipeline.unobservable] The pipeline is unobservable. In one profile, two pipelines give the same output, exit status, panic categories, and panic sites.
3. r[cli.profile.pipeline.limits] Only speed, memory use, stack exhaustion depth, the point of heap exhaustion and backtrace frames may differ between pipelines.
4. r[cli.profile.pipeline.one] An implementation may have one pipeline only.

> **Why.** The profile is part of a program's meaning: a release build
> wraps where a checked build panics. The pipeline is not. So
> `hd test --release` can test optimized code without dropping the
> checks, as Zig's `ReleaseSafe` mode does.

### Engines

An **engine** is what runs a program's compiled module. An implementation may
offer several, and a command picks one by name:

```sh
hd run --engine NAME          # NAME is an engine the implementation offers
HD_ENGINE=NAME hd test        # the same choice, from the environment
hd run --engine no-such-name  # a usage error: exits 101 and runs no program
```

1. r[cli.engine.define] An **engine** is the runtime that executes a program's compiled module.
2. r[cli.engine.offered] An implementation offers one or more engines. Which engines exist, and what they are called, is implementation-defined.
3. r[cli.engine.flag.commands] `hd FILE`, `hd FILE.wasm`, `hd FILE.native`, `hd run`, `hd build`, `hd install`, and `hd test` take `--engine NAME`, where NAME names an engine.
4. r[cli.engine.select] A command that takes `--engine` uses the engine that the flag names. Without the flag, it uses the engine that the environment variable `HD_ENGINE` names. Without both, it uses the default engine.
5. r[cli.engine.env-empty] An empty `HD_ENGINE` counts as unset.
6. r[cli.engine.default.shipped] The released `hd` binary defaults to [`native`](#r-cli.engine.native), running programs and tests in process.
7. r[cli.engine.default.development] Developer and test builds of `hd` default to Node.
8. r[cli.engine.build.artifact] `hd build --engine NAME` builds for that engine. Portable `.wasm` output runs on Node alone, and `.native` output on [`native`](#r-cli.engine.native) alone.
9. r[cli.engine.same-behavior] A program's output, exit status, panic categories, and panic sites are the same on every engine, as [`cli.profile.pipeline.unobservable`](#r-cli.profile.pipeline.unobservable) says of pipelines.
10. r[cli.engine.differences] Between engines, only what [`cli.profile.pipeline.limits`](#r-cli.profile.pipeline.limits) lists may differ.
11. r[cli.engine.unknown] A NAME that the implementation does not offer is a usage error, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure). That includes an engine that this build lacks.
12. r[cli.engine.unknown.no-run] A command that rejects its engine name runs no program, and never falls back to another engine.
13. r[cli.engine.native] The engine `native` is hd's own. It runs programs and tests of the build target `native` in process.

> **Note.** Without the flag, a module requiring a package host trait runs
> on Node, by
> [`cli.host.package.cli-choice`](#r-cli.host.package.cli-choice).

> **Why.** Engines differ in speed and in what they cost, not in what a
> program means. So a user, CI, or an agent picks one by name, and a
> program's results do not depend on the choice.

### Wasm Targets

A **build target** selects the address and memory model of a build, by
[`types.usize.targets`](../lang/04-type-system.md#r-types.usize.targets).
Native builds default to 64-bit OS virtual memory (`native`).
Explicit **Wasm targets** (`wasm32` and `wasm64`) select Wasm linear-memory output:

```sh
hd run                  # native: 64-bit usize, direct OS virtual memory
hd run --target wasm32  # wasm32, on Node: 32-bit usize, at most 4 GiB linear memory
hd run --target wasm64  # wasm64, on Node: 64-bit usize, 64-bit linear memory
hd run --target wasm32 --engine native  # a usage error: exits 101 and runs nothing
hd build --target wasm9 # a usage error: exits 101 and builds nothing
```

```toml
[build]
target = "wasm64"   # the package builds for wasm64 unless --target names another
```

1. r[cli.target.flag.commands] `hd FILE`, `hd run`, `hd build`, `hd install`, `hd check`, and `hd test` take `--target NAME`, where NAME is `native`, `wasm32`, or `wasm64`.
2. r[cli.target.manifest] The root package's `[build] target` key names a build target (`"native"`, `"wasm32"`, or `"wasm64"`). A dependency's `[build]` table selects nothing.
3. r[cli.target.select] A command that takes `--target` builds for the target that the flag names. Without the flag, it builds for the root package's `[build] target`. Without both, the `native` engine builds for `native` and Wasm-only engines build for `wasm32`.
4. r[cli.target.unknown] Any other NAME is a usage error, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure), and the command builds and runs nothing.
5. r[cli.target.manifest.invalid] A `[build] target` that is not `"native"`, `"wasm32"`, or `"wasm64"` is an error at its line. Error: `invalid-manifest`.
6. r[cli.target.module] A module that `hd build` wrote keeps its target. `hd FILE.wasm` and `hd FILE.native` run it on its own target and take no `--target`.
7. r[cli.target.runs-on] The engine `native` runs the target `native` alone, and Node runs `wasm32` and `wasm64` alone.
8. r[cli.target.chooses-node] A program whose target `--target` or the manifest names as a Wasm target runs on Node, also when `HD_ENGINE` or the default engine is `native`. This holds for `hd test` and a REPL session too.
9. r[cli.target.engine-named] `--engine native` with such a program is a usage error, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure), and no program runs. So is the target `native` on Node.
10. r[cli.target.differences] Only [`cli.profile.pipeline.limits`](#r-cli.profile.pipeline.limits) and the width of `usize` differ across targets, by [`cli.engine.same-behavior`](#r-cli.engine.same-behavior).

> **Why.** Native builds use direct 64-bit OS pointers without linear-memory
> ceilings or arena overhead. Explicit `--target wasm32` and `--target wasm64`
> keep address width and Wasm output out of source, as Rust and Emscripten do.

> **Why.** Node has the Wasm engine that browsers have, with the host that
> such a module gets. A second one in `hd` would be another program's work, so
> `cargo run` starts a Wasm program by a runner of its own as well.

### Code Generation

Both builds use the same code generator.

```sh
hd build
hd build --release
```

1. r[cli.codegen.single] Every command that builds a program uses the implementation's one code generator.
2. r[cli.codegen.no-option] Commands take no code-generator selection option; such an option is a usage error by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure).

> **Note.** This implementation stores values in direct 64-bit OS virtual
> memory on `native`, or in Wasm linear memory on `wasm32` and `wasm64`.
> It frees counted objects through reference counting and cycle collection.

### Debug Output

A [`dbg`](../lang/10-modules.md#debug-printing) call writes debug lines,
which each command keeps apart from the program's output:

```sh
hd run                 # dbg lines go to standard error
hd test                # a failing test case shows its dbg lines
hd build --release     # error: dbg-in-release
```

1. r[cli.dbg.run] `hd FILE` and `hd run` write each `dbg` line to standard error, never to standard output.
2. r[cli.dbg.test] `hd test` keeps the `dbg` lines of each test case with that test case's output. It shows them with the failure when the test case fails, and drops them when it passes.
3. r[cli.dbg.repl] In the REPL, the `dbg` lines of an input print before the input's value line.
4. r[cli.dbg.release] `hd build --release` and `hd run --release` reject a `dbg` call in the user's own code, by [`module.dbg.release`](../lang/10-modules.md#r-module.dbg.release), and `hd run --release` then runs nothing.
5. r[cli.dbg.release.file] `hd --release FILE` rejects such a call too, and then runs nothing.
6. r[cli.dbg.test-release] `hd test --release` accepts a `dbg` call, since it builds in the test profile by [`module.dbg.release.debug-build`](../lang/10-modules.md#r-module.dbg.release.debug-build).
7. r[cli.dbg.dependency.lint] Lint reports fetched-package `dbg` use once per package, by [`module.dbg.dependency.lint`](../lang/10-modules.md#r-module.dbg.dependency.lint). Warning: `dbg-in-dependency`.

> **Note.** The browser playground shows `dbg` lines in its output panel,
> marked as debug output.

## Installing Executables

`hd install` builds a package's executables and gives each a command on PATH:

```sh
hd install ./tools --root ./my-hd
hd install --list --root ./my-hd
hd uninstall tool --root ./my-hd
```

1. r[cli.install.source] `hd install SOURCE` selects the package named by SOURCE independently of the caller's package.
2. r[cli.install.resolve] SOURCE follows the path, repository and version-query forms of [dependency targets](#targets), without requiring a library.
3. r[cli.install.executables] Installation builds every [executable](#executables) of the selected package.
4. r[cli.install.no-executable] A source without a package manifest or without executables is an error.
5. r[cli.install.artifact] Each installed executable uses the release artifact of its [build target](#wasm-targets), with a launcher through the current `hd` runtime. `--format wasm` installs for Node.
6. r[cli.install.engine] An installed `.native` artifact runs on `native`, and an installed `.wasm` artifact runs on Node, whatever `HD_ENGINE` names.
7. r[cli.install.wasm-c-provider] Installing a `.wasm` artifact whose package host trait has only a C provider is refused, by [`cli.host.c.engine`](#r-cli.host.c.engine). Error: `native-provider-missing`.
8. r[cli.install.no-execution] Installation runs no guest entry, test, package provider or installation hook.
9. r[cli.install.root] The installation root is `--root DIR`, else `HD_INSTALL_ROOT`, else `.hd` in the user's home directory.
10. r[cli.install.layout] Launchers live under `ROOT/bin`, and managed artifacts and installation records under `ROOT/installed`.
11. r[cli.install.path-guidance] Installation prints PATH guidance without editing shell startup files.
12. r[cli.install.launcher-runtime] Each launcher selects `hd` from PATH when invoked.
13. r[cli.install.launcher-arguments] Each launcher forwards every argument unchanged as application data.
14. r[cli.install.launcher-streams] Installed programs inherit the caller's standard input, standard output and standard error.
15. r[cli.install.launcher-status] The installed command returns the program's exit status.
16. r[cli.install.launcher-cwd] The installed program keeps the caller's working directory.
17. r[cli.install.program-name] Its `Args.program` is its installed executable name.
18. r[cli.install.no-checkout] The launcher and loader require no original source checkout at invocation.
19. r[cli.install.names] Installed executable names must be portable flat filenames, distinct without ASCII case, other than `hd` and Windows device names.
20. r[cli.install.list] `hd install --list` lists one row per installed executable, ordered by name.
21. r[cli.install.list-fields] Each row contains name, canonical source identity and revision, separated by tabs.
22. r[cli.install.owner] A local source's identity is its canonical directory; a remote source's identity is its canonical host path.
23. r[cli.install.update] Reinstalling the same source updates its commands after every executable builds and validates successfully.
24. r[cli.install.removed-executables] An update removes formerly installed commands that its source no longer declares.
25. r[cli.install.collision] Installation refuses an unmanaged command or a command owned by a different source.
26. r[cli.install.modified-launcher] Installation and removal refuse a managed launcher whose contents were replaced or modified.
27. r[cli.install.failed-validation] Build, capability-check and collision failures preserve previously installed commands.
28. r[cli.install.manifest-grants] Installed programs use the package's installation-time `[capabilities]` table, with no additional grant policy.
29. r[cli.install.path-scopes] Relative filesystem grants resolve against the source package directory at installation.
30. r[cli.install.show-grants] Installation and update display the package's capability table.
31. r[cli.install.deny] Repeatable `--deny CAP` refuses that installation when the package table grants CAP.
32. r[cli.install.deny-once] `--deny` is not stored and affects no later installation or invocation.
33. r[cli.install.provider-unavailable] Installation of an executable whose package host trait has only a JavaScript provider is refused with a diagnostic naming that trait.
34. r[cli.install.c-provider-copy] Installation copies each required package trait's committed or [verified downloaded C library](#release-assets) into `ROOT/installed`, recording its SHA256. A missing library refuses installation by [`cli.host.c.library-missing`](#r-cli.host.c.library-missing).
35. r[cli.install.record-version] An installed loader validates its installation record format before guest initialization.
36. r[cli.install.abi] It validates an explicit Wasm/runtime ABI revision before guest initialization.
37. r[cli.install.hash] It validates the SHA256 of the artifact and of each copied C library before guest initialization.
38. r[cli.install.incompatible] An incompatible ABI or target, or a hash mismatch, refuses execution and gives an explicit reinstall command.
39. r[cli.install.no-implicit-rebuild] Invocation never fetches or rebuilds an incompatible installed program automatically.
40. r[cli.uninstall.one] `hd uninstall NAME` removes one installed executable's managed launcher and record.
41. r[cli.uninstall.payload] Removal reclaims payloads, C libraries included, that no installed executable still references.
42. r[cli.uninstall.root] `hd uninstall` takes the same root selection as `hd install`.

> **Why.** A versioned record keeps compatibility checks separate from the
> Wasm artifact. A C library is one file per target, so installation copies
> it. JavaScript provider installation waits for a portable provider graph;
> retaining an absolute checkout path would break independent installs.

## Documentation

`hd doc` writes a package's documentation, built from its declarations and
their `##` [documentation comments](../lang/01-lexical-structure.md#documentation-comments):

```sh
hd doc                   # writes the pages into the build directory's doc/
hd doc --std --open      # opens the standard library API from the cache
hd doc --open            # also opens index.html, the entry page
hd doc --private         # also documents the private items
hd doc --out site        # writes the pages into site/
hd doc text.slugify      # prints the Markdown of one item
hd doc std.text.split    # prints a std method and examples
```

A module's page looks like this, in Markdown:

````markdown
# Module `text`
Text helpers for URLs and titles.

## Functions

- [`slugify`](#slugify): Turns a title into a URL slug.

<a id="slugify"></a>
## `slugify`
```hd
pub fn slugify(title: string) -> string
```
Turns a title into a URL slug: each space becomes a hyphen.
See `Slug` for a checked slug.

Example `doc text.slugify[0]`:
```hd
use pkg.text.{slugify}
use std.testing.assert_equal

assert_equal(slugify("Ship It Now"), "Ship-It-Now", reason="each space becomes a hyphen")
```
````

### Scope

1. r[cli.doc.command] `hd doc` writes the HTML and the Markdown of the package's documentation together. No flag selects one format.
2. r[cli.doc.local.package] Package and dependency documentation needs a package in [package mode](#package-mode). Standard library documentation works in any directory.
3. r[cli.doc.local.workspace] In workspace mode, package and dependency documentation needs `-p NAME` to select one member by [Selecting Members](#selecting-members).
4. r[cli.doc.check] `hd doc` checks the selected package as `hd check` does. If the check reports an error, it writes and prints no documentation. A standard library lookup needs only the installed standard library.
5. r[cli.doc.markdown] The text of a documentation comment is Markdown, as CommonMark defines it.
6. r[cli.doc.include] Replace a documentation-comment line containing only `@include("PATH")` with the file's contents. This applies to packages, dependencies and the standard library.
7. r[cli.doc.include.readers] Documentation rendering, named lookup, agent indexes, summaries, links and doc-test collection use the expanded text, for a package, a dependency and the standard library alike.
8. r[cli.doc.include.path] PATH is relative to the package root, or in the standard library to its root, and must remain inside it, including through symbolic links. Error: `doc-include`.
9. r[cli.doc.include.read] A missing or unreadable included file is an error of `hd doc` and `hd test`. Error: `doc-include`.
10. r[cli.doc.include.span] An include error names the source file and span of the originating documentation-comment line.
11. r[cli.doc.include.nested] An included file's own `@include` lines remain text and are not expanded.
12. r[cli.doc.include.metadata] The `doc` string of `Member` or `VariantInfo` keeps each include line as written, by [Documentation Comments](../lang/01-lexical-structure.md#r-lex.doc.field).
13. r[cli.doc.include.update] `hd test --update` rewrites included snapshots at their Markdown lines and indentation, leaving the include directive unchanged.
14. r[cli.doc.include.std] The standard library ships each file its documentation includes, listed in its manifest beside its sources. Building `hd` fails when a standard library include does not resolve. An installed included file that does not match the manifest is an installation error.
15. r[cli.doc.public-modules] A package's public pages cover the library root and the modules visible outside the package under [module visibility](../lang/10-modules.md#r-module.vis.parent). Each parent must publicly re-export the next child on the path. The pages document each `pub` item and its `pub` members as the table below lists. Items are functions, structs, enums, traits, type aliases, and `pub let` bindings.
16. r[cli.doc.private-modules] `--private` also documents the package's hidden modules, private items and private members. It applies to the package only, and to `hd doc NAME` as to the pages.
17. r[cli.doc.main] An application's `src/main.hd` is no library module, so it has a page only with `--private`. That page is the module `main`, as `main.md` and `main.html`.
18. r[cli.doc.reexport.link] A module lists each re-export whose declaration has a page under the item's kind. It gives the public name, a link in HTML and the declaration's [summary](#r-cli.doc.summary). A target without source appears under Re-exports as code with its path.
19. r[cli.doc.reexport.inline] An item re-exported from a module of the package without a page has one full entry under its public name on the re-exporting page. It has the declaration's signature, documentation, members and implementations. Links to the item and its members use that page's anchors. When several public paths reach the same [declaration](../lang/10-modules.md#r-module.pub-use.identity), the first re-export holds the entry. Traverse breadth-first from the root in source order within each module. The others link to it.

For example, `## @include("docs/cart-guide.md")` includes a package's cart guide.
`## @include("../outside.md")` is invalid. Error: `doc-include`.
In the standard library, `## @include("option.md")` in `option.hd` includes `option.md` beside it.

> **Why:** A shared Markdown file can document an API and supply its runnable examples without copying the text into source comments.

| Item | The signature block holds |
| --- | --- |
| function | the declaration through its result type and requirement row, with no body |
| struct | the declaration head and its `pub` fields; the line `# private fields omitted` stands for the private ones |
| enum | the declaration head and its variants with their payloads |
| trait | the declaration head and the signature of each method |
| type alias | the whole declaration |
| `pub let` binding | the declaration through its type, with no value |
| `pub` method of an inherent `impl` | the method's signature, under the type's heading |

```sh
hd doc               # writes build/doc, HTML and Markdown together
hd doc --private     # the private items and members too
```

### Output

1. r[cli.doc.local.dir] Without `--std`, `hd doc` writes into the directory `doc` of the [build directory](#r-cli.build.directory), as `build/doc`. `--out DIR` writes into DIR instead.
2. r[cli.doc.open] `--open` opens the entry page `index.html` of the output with the platform's default program, after the files are written.
3. r[cli.doc.open.failure] Failure to launch the browser for `hd doc --open` is a command failure with non-zero status.
4. r[cli.doc.open.failure.path] The failed command still prints the documentation path and retains the files already written.
5. r[cli.doc.files] The output holds the files of the table below. A module's HTML and Markdown pages sit side by side.
6. r[cli.doc.markdown.agents] The Markdown pages, the two `llms` files and `hd doc NAME` output are written for agents, and the HTML for people. Markdown is dense text that names each item in full, with no anchors, navigation or layout markup. HTML keeps links, anchors, item pages and styling. Both render from the same item data, and neither is made from the other.
7. r[cli.doc.root-page] The root module's pages are named `pkg`, as [`module.path.reserved-pkg`](../lang/10-modules.md#r-module.path.reserved-pkg) reserves the name, so no user module's page takes their file names.
8. r[cli.doc.index-module] A top-level module named `index` has its pages at `index/index.html` and `index/index.md`, so the entry page keeps the names `index.html` and `index.md`.
9. r[cli.doc.relative] HTML links between output files use relative paths. By [`cli.doc.markdown.agents`](#r-cli.doc.markdown.agents), Markdown output, including `hd doc NAME` and the two `llms` files, has no generated HTML, HTML escapes or link destinations. A resolved reference shows the full `hd doc` name in code, such as `std.cmp.Ordering`. An ordinary link keeps its label. Code examples keep their source.
10. r[cli.doc.html.static] A module's HTML page and the [pages of its items](#r-cli.doc.item-page) together hold the content of its Markdown page. Readers need neither scripts nor a server. The HTML pages use the local stylesheet, script and fonts in the output directory.
11. r[cli.doc.item-page] In HTML, each item of a module page has a page of its own, `DIR/KIND.NAME.html`. DIR is the module's path with each `.` a `/`, and `pkg` for the root module. KIND is `struct`, `enum`, `trait`, `type`, `fn`, `constant` for a `pub let`, or `builtin` for the methods std gives a built-in type, as `text/builtin.string.html`. So item `Entry` of module `fs` is `fs/struct.Entry.html`.
12. r[cli.doc.item-page.anchor] A link to an item or to one of its members goes to the item's page, and a member's anchor is on that page. The module page keeps each item's anchor on its row of the index. It sends a visit to `#NAME` or `#NAME.member` on to the item's page.
13. r[cli.doc.site-nav] `--site-nav FILE` starts the top bar of every HTML page with the HTML in FILE, as written. Nothing else changes, so a website that publishes `hd doc --std --site-nav FILE --out DIR` serves the pages `hd doc --std` writes, with its own links.
14. r[cli.doc.site-nav.std] With `--std`, `--site-nav` needs `--out DIR`: the [cached](#r-cli.doc.std.cache) pages have no site links. `hd doc NAME` writes no page and takes no `--site-nav`.
15. r[cli.doc.top-bar] The top bar of every HTML page shows the package's name, a link to its documentation's entry page and its [links](#r-cli.doc.top-bar.links). It also shows its [version](#r-cli.doc.top-bar.version) and a link to its [repository](#r-cli.doc.top-bar.repository). It names no other site. `--site-nav` replaces only the links.
16. r[cli.doc.top-bar.version] The version is the one a dependent would require for the package's commit: its greatest [version tag](../lang/10-modules.md#r-module.version.tag) on HEAD, else HEAD's [pseudo-version](../lang/10-modules.md#r-module.version.pseudo). A package outside a git work tree, or before its first commit, shows none.
17. r[cli.doc.top-bar.repository] The repository link is `https://` and the repository part of [`[package] repository`](#r-cli.manifest.repository). On `github.com`, a package in a subdirectory links to that directory, as `https://github.com/acme/tools/tree/HEAD/lint`. A package without the key shows none.
18. r[cli.doc.top-bar.links] The links are the [`[[doc.link]]`](#r-cli.manifest.doc-link) tables, in file order.
19. r[cli.doc.top-bar.std] The pages of `hd doc --std` show the toolchain's version and link to std's source in the toolchain's repository.

| Files | Hold |
| --- | --- |
| `style.css`, `assets/doc.js`, `fonts/` | local assets for the HTML pages |
| `index.md`, `index.html` | the entry page, with the complete package documentation in HTML, the package name, a link to the root module `pkg` when `src/lib.hd` exists, and the list of the other modules |
| `pkg.md`, `pkg.html` | the root module `pkg`, which is `src/lib.hd`; present only when `src/lib.hd` exists |
| `PATH.md`, `PATH.html` | one pair for each other module under the source root; `PATH` is the module path with each `.` a `/`, so module `shop.cart` is `shop/cart.md`; a top-level module `index` is the exception of [`cli.doc.index-module`](#r-cli.doc.index-module) |
| `DIR/KIND.NAME.html` | one page for each item of a module page, by [`cli.doc.item-page`](#r-cli.doc.item-page), as `shop/cart/fn.total.html` |
| `llms.txt` | the index for agents, by [`cli.doc.llms`](#r-cli.doc.llms) |
| `llms-full.txt` | the whole documentation in one file, by [`cli.doc.llms-full`](#r-cli.doc.llms-full) |

```sh
build/doc/index.html      # the entry page
build/doc/pkg.md          # the root module, beside pkg.html
build/doc/shop/cart.md    # module shop.cart, beside shop/cart.html
build/doc/shop/cart/fn.total.html  # the page of its function total
build/doc/llms.txt        # the index for agents
```

### Pages

1. r[cli.doc.page.exports] A module's Markdown page starts with the heading `` # Module `PATH` ``. PATH is the module's [`hd doc` name](#r-cli.doc.name.form), as `pkg`, `text` or `std.collections`. The module's documentation leads directly into the item sections, in the [outline](#r-cli.doc.outline.modules)'s kind order. Each kind lists declarations in source order, then [inlined items](#r-cli.doc.reexport.inline) in export order. A Modules section lists each publicly re-exported child module with its summary and full name. [Re-export summaries](#r-cli.doc.reexport.link) follow. Empty sections are omitted.
2. r[cli.doc.page.index] A module's HTML page holds the module's documentation, then an index of its items by kind, in the [outline](#r-cli.doc.outline.modules)'s order. Each row is the item's name, linked to [its page](#r-cli.doc.item-page), and its [summary](#r-cli.doc.summary). Re-exports and child modules join the index as [`cli.doc.reexport.link`](#r-cli.doc.reexport.link) and [`cli.doc.page.exports`](#r-cli.doc.page.exports) list them.
3. r[cli.doc.item-page.order] An item's HTML page shows its kind and qualified name, its opening paragraph if present and its linked declaration. The remaining documentation comes next, followed by members and implementations. A page shows each paragraph once.
4. r[cli.doc.summary] An item's **summary** is the first sentence of its documentation, or empty when it has none. The sentence ends at the first `.`, `!` or `?` followed by whitespace or the end of the first paragraph, outside any code span. A backtick run that no later run of the same length closes is plain text, as in CommonMark.
5. r[cli.doc.item.headings] In Markdown each item has a second-level heading with its name in code. Each member has a third-level heading with `Type.member` in code. The signature follows the heading, then documentation and examples. A field, variant, trait method or associated type with no documentation and no lifecycle mark has no section, since the item's declaration shows it ([`cli.doc.markdown.agents`](#r-cli.doc.markdown.agents)). `hd doc NAME` still finds it.
6. r[cli.doc.anchor] In HTML, an item's anchor is its item name, as [`cli.test.doc.name`](#r-cli.test.doc.name) forms `<item>`, such as `slugify` or `Slug.new`.
7. r[cli.doc.signature.format] A signature copies the declaration as written. Markdown uses a fenced `hd` block. HTML links each type name that resolves in the [item's scope](#r-cli.doc.link.scope), by [Links](#r-cli.doc.link.resolved). [Dependency names](#r-cli.doc.link.external) and names without a documented target stay plain.
8. r[cli.doc.impls.blocks] A type lists its inherent methods by source `impl` block in source order. It then lists its trait implementations, written ones before derived ones, including those in other modules of the package. Each HTML block has its own heading and disclosure. Each trait implementation lists the methods of its trait with their signatures, summaries and links to the trait entries. A derived implementation is marked `derived`.
9. r[cli.doc.impls.head] In Markdown, an inherent block's head, as `` `impl[T < Ord] List[T]` ``, comes before its methods only in two cases. The block has documentation, which follows the head, or it bounds a parameter that the declaration leaves unbounded.
10. r[cli.doc.concise] A page holds no function body and no navigation text.
11. r[cli.doc.example] Each [doc test](../lang/10-modules.md#doc-tests) appears in place, as written, in an `hd` block, with no label. Its name, as [`cli.test.doc.name`](#r-cli.test.doc.name) forms it, appears only in `hd test` output.
12. r[cli.doc.example.hidden] In HTML, an example hides its leading `use` declarations, with the blank lines among them, and its [hidden lines](../lang/10-modules.md#r-module.test.doc.hidden). It shows the other lines, without leading and trailing blank lines and without their common indentation. A **Show all code** control reveals the omitted lines in the same block, even without JavaScript. When available, **Copy code** copies the visible source and **Copy with imports** copies the whole example without hidden-line markers. An example with no other line shows whole. Markdown shows every example whole, with no hidden-line marker.
13. r[cli.doc.example.compile-fail] A compile-fail doc test is preceded by `Does not compile (CODE):`, with its error code, and its block keeps the `# error: CODE` line.
14. r[cli.doc.trait.sections] A trait's HTML declaration shows its associated types and has a disclosure for its method signatures. It starts closed when the trait has more than five methods and associated types in total. The full method entries remain visible below the documentation. Required methods precede provided methods (those with a body). Both groups follow source order. Public implementors in the documented package follow. Empty groups are omitted.
15. r[cli.doc.outline.modules] The HTML sidebar has an outline under **On this page**. On a module page it links to each item's page. Groups appear in this order. Structs, Enums, Traits, Type Aliases, Functions, Constants (`pub let`), Built-in Types and Modules. It skips empty groups. On an item page it links to the item's fields or variants, its methods and its trait implementations.
16. r[cli.doc.impl.anchor] On an item page, each implementation block has a distinct anchor based on the symbols it implements or declares. This holds even for identical headings. Moving one block past another preserves both anchors.
17. r[cli.doc.signature.wrap] The HTML presentation can break a signature between parameters and, when the prefix alone is too wide, between generic parameters. This preserves the links and text of the signature.
18. r[cli.doc.lifecycle] A [lifecycle mark](../lang/14-annotations.md#r-annot.lifecycle.targets) shows wherever its target is documented. In HTML, a `deprecated` or `experimental` label follows the marked name in its page title, member entry and index row.
19. r[cli.doc.lifecycle.index] An index row strikes through a deprecated name and keeps its link.
20. r[cli.doc.lifecycle.message] In HTML, a mark's message follows the opening paragraph, which holds the summary. A bare mark shows only its label.
21. r[cli.doc.lifecycle.markdown] In Markdown, a line `**Deprecated:** MESSAGE` or `**Experimental:** MESSAGE` follows the signature, or a module's title, and a bare mark writes `**Deprecated.**` or `**Experimental.**`.
22. r[cli.doc.lifecycle.member] A marked member has an entry of its own, even without documentation.
23. r[cli.doc.annotations] A declaration's interface annotations stand above it as written, one per line, and a member's above the member. This applies in the HTML declaration, on a member's entry, and in the Markdown signature block. Include decorator lines with these exceptions. Omit the build directives `inline`, `cold`, `intrinsic`, `track_caller` and `cfg`. Omit `derive`, shown as its [derived implementations](#r-cli.doc.impls.blocks), a [lifecycle mark](#r-cli.doc.lifecycle), and a fact type's `@annotate`, which has [its own section](#r-cli.doc.annotations.fact). A decorator is named by the last segment of its path.
24. r[cli.doc.annotations.link] In HTML, an annotation's name links to its declaration as a type name of a [signature](#r-cli.doc.signature.format) does, so `@num_suffix` links to `std.ops.num_suffix`. A compiler-known name has no page and stays plain.
25. r[cli.doc.annotations.fact] A [fact type](../lang/14-annotations.md#r-annot.typed-fact.declare)'s `@annotate` line does not stand above its declaration. The fact type's page has a Fact type section after its members, in HTML and in Markdown. It shows that line and says which kinds of target the type's values annotate, and how a target's type is checked.

Here `Cart` comes from a dependency.

```sh
# shop/cart.md, the page of module shop.cart:
# # Module `shop.cart`
#
# ## `total`
#
# ```hd
# pub fn total(cart: Cart) -> i64
# ```
#
# Sums the prices.
```

### Pages For Agents

1. r[cli.doc.llms] `llms.txt` starts with a heading of the package's name. Then it holds a blockquote with the summary of the root module's documentation, and a `## Modules` list.
2. r[cli.doc.llms.modules] The list has one entry per module, root first, with the module's `hd doc` name, a colon and its summary.
3. r[cli.doc.llms-full] `llms-full.txt` holds the Markdown of every module page, the root module first and the others in path order.

```sh
# build/doc/llms.txt:
# # shop
#
# > Tools for the shop's catalog.
#
# ## Modules
# - pkg: Tools for the shop's catalog.
```

### Links

1. r[cli.doc.link.form] A documentation comment links to an item with the Markdown shortcut `` [`NAME`] ``, as in `` [`Slug.new`] ``. A Markdown link with a target is ordinary Markdown and is not checked.
2. r[cli.doc.link.scope] NAME resolves in the module scope of the documented item: its own declarations and the names its `use` declarations bind. A dotted NAME names a member or a path through modules.
3. r[cli.doc.link.resolved] In HTML, a resolved link becomes a link to the target's anchor, on the target's page.
4. r[cli.doc.link.external] In HTML, a NAME that resolves to a `std` item links to that item on the published standard library API pages, which `hd doc --std` generates. The link goes to its [item page](#r-cli.doc.item-page) under its declaring module, or else under the module that shows it as a re-export. A NAME that resolves into a dependency is checked, but shows as plain code.
5. r[cli.doc.link.broken.lint] An unresolved documentation NAME or an undocumented private target produces a lint finding. Warning: `broken-doc-link`.
6. r[cli.doc.link.unresolved-text] Documentation renders an unresolved NAME or an undocumented private target as plain code.

```sh
# in the doc comments of src/text.hd:
# /// Reads what [`slugify`] wrote.         # a link to #slugify on this page
# /// See [`std.encoding.json.parse`].     # a link to the std API pages
# /// See [`sluggify`].                     # warning: broken-doc-link
```

### Standard Library Documentation

```sh
hd doc --std --out std-docs
```

1. r[cli.doc.std] `hd doc --std` checks the installed standard library as the root package and writes its documentation. It runs in any directory and ignores the current package or workspace.
2. r[cli.doc.std.visible] The [output](#output) covers the [public modules](#r-cli.doc.public-modules) of the standard library except the root. Paths omit the `std.` prefix. HTML signatures and documentation link to documented standard library items within this output. Markdown names include `std.`.
3. r[cli.doc.std.cache] By default the first run generates the files under the [cache directory](#r-cli.cache.directory). Later runs with the same hd version and standard library reuse them. `--out DIR` generates the files in DIR instead.
4. r[cli.doc.std.options] [`--open`](#r-cli.doc.open) opens the generated or cached index. With `--std`, a NAME, `-p` or `--private` is an error.
5. r[cli.doc.std.json] In text mode, a successful `hd doc --std` prints one line, `std documentation: PATH`, where PATH is the output's entry page `index.html`, including on a cache hit. PATH uses `/` separators on every host. With `--format json`, a successful `hd doc --std` prints a JSON object before the summary. Its `kind` is `"doc"` and its `path` is the output directory.

### Looking Up One Item

1. r[cli.doc.name] `hd doc NAME` prints one level of documentation to standard output and writes no file, as Markdown by [`cli.doc.markdown.agents`](#r-cli.doc.markdown.agents). Each listing gives full names to use in the next command. A listing row is one line: the full name, the signature on one line, and the [summary](#r-cli.doc.summary), two spaces apart.
2. r[cli.doc.name.form] A full NAME starts with a module path: `pkg` names the package's root module, `dep.KEY` a dependency's, and `text` the module `text`. A root module needs no `.pkg` after `dep.KEY`. A dot separates each part, as in `text.Slug.new`. A unique short name such as `List.sort` selects that item. An ambiguous short name lists the matching full names. Re-exports of the same declaration count once.
3. r[cli.doc.name.module] A module gives its summary, its child modules and its public items. A type gives its declaration and documentation, then its members. A function or member gives its full documentation including examples. With `--all`, a module or type gives its Markdown page or its section of it, as `hd doc` writes it, and `hd doc --std` for a std name. This option requires a NAME.
4. r[cli.doc.name.dependency] `hd doc dep` lists the package's direct dependencies by key, with the selected version or `local` and the root summary. `dep.KEY` gives the dependency's root module. A path below it, such as `dep.json.parse`, finds only public items.
5. r[cli.doc.name.std] `hd doc std` lists each public top-level standard library module with its summary. A path such as `std.collections.List.sort` selects the corresponding module, item or member. A built-in type's method is named under the std module whose `impl` block declares it, as `std.text.string.split`. The short name `string.split` also selects it.
6. r[cli.doc.name.std.output] A standard library item follows the same [listing rules](#r-cli.doc.name.module) as a package item. Its declaration uses a fenced `hd` block with its [annotations](#r-cli.doc.annotations).
7. r[cli.doc.name.missing] A NAME that matches nothing is an error. The diagnostic suggests nearby documented names when available.

```sh
hd doc text.slugify             # the slugify section of text.md, on standard output
hd doc text                     # the public names and summaries in text
hd doc --all text               # the whole page of module text
hd doc std.encoding.json.parse  # parse's full documentation
```

> **Why.** The Markdown pages let an agent fetch one module in one
> request, and `hd doc NAME` answers a lookup without any file. A broken
> link is a lint finding, so a rename does not block a build. Anchors equal
> doc-test names, so one name finds the item, its page section, and its
> examples.

See also: [Doc Tests](../lang/10-modules.md#doc-tests),
[Documentation Comments](../lang/01-lexical-structure.md#documentation-comments),
[Creating A Package](#creating-a-package).

## Diagnostic Files

A diagnostic names its file by one rule, in text output and in
[machine output](#machine-output) alike:

```sh
hd check x/greet.hd
# error: x/greet.hd:2:5: type-mismatch: in result: expected i32, found string
hd check --format json x/greet.hd
# {"kind":"diagnostic","code":"type-mismatch","severity":"error","message":"...","file":"x/greet.hd","line":2,"column":5}
```

1. r[cli.diagnostic.file] In both output formats, a diagnostic in a package names its file by the path relative to the package root, as `src/cart.hd`. The working directory makes no difference. Outside a package, it names the file by the path as written on the command line. At a workspace root, it names the file by the path relative to the workspace root, as `lib/src/lib.hd`, so two members' files stay apart.

> **Why.** An agent reads text and JSON output alike, and a path that
> changed with the format would point the two at different files.

## Text Output

Without `--format json`, a diagnostic's fix-its follow it in text output:

```sh
hd check shape.hd
# error: shape.hd:4:14: trait-used-as-type: `Shape` is a trait, not a type
#     fix: insert `dyn` before the trait name
```

1. r[cli.text.fix-line] In text output, each fix-it of a diagnostic prints on its own line after the diagnostic's line. Each line contains four spaces, `fix: `, and the fix-it's message, as [`cli.json.fix.object.v2`](#r-cli.json.fix.object.v2) gives it.

2. r[cli.text.secondary-label] In text output, a secondary source label follows its diagnostic as an indented `note:` line naming its file and position.

> **Note.** The rest of a text diagnostic's layout is the implementation's.
> [Machine Output](#machine-output) is the stable form, and it also holds
> each fix-it's edits.

## Machine Output

```sh
hd check --format json
# {"kind":"diagnostic","code":"type-mismatch","severity":"error","message":"...","file":"src/cart.hd","line":3,"column":5}
# {"kind":"summary","errors":1,"warnings":0,"status":101}
```

1. r[cli.json.commands] `hd build`, `hd check`, `hd test`, `hd run`, `hd doc`, `hd FILE`, `hd resume`, and the [dependency commands](#dependency-commands) take `--format json`.
2. r[cli.json.lines.build] With it, `hd build`, `hd check`, `hd test`, and the dependency commands write JSON lines to stdout: one JSON object per line, and no other text.
3. r[cli.json.run] With it, `hd run` and `hd FILE` write only `hd`'s own diagnostics and summary as JSON lines, and write them to stderr.
4. r[cli.json.run.program] The program's standard output passes through to stdout untouched.
5. r[cli.json.kind] Each object's `kind` field is `"diagnostic"`, `"test"`, `"run"`, or `"summary"`.
6. r[cli.json.diagnostic] Each diagnostic is one object, with its stable code, its severity, and its file and position.
7. r[cli.json.diagnostic.fields] A diagnostic object has the fields `code`, `severity`, `message`, `file`, `line`, and `column`.
8. r[cli.json.test.result] Each test case's result is one object, with the test case's name and its outcome: passed, failed, or ignored.
9. r[cli.json.test.result.fields-with-overruns] A test object has `name`, `outcome`, and `message`; its outcome is `"passed"`, `"failed"`, or `"ignored"`.
10. r[cli.json.test.message-overruns] Its `message` holds the failure or ignore reason, followed by any overrun summary, or an empty string when neither applies.
11. r[cli.json.test.order] `hd test` lists the test objects in the order of the files' paths, and within one file in declaration order.
12. r[cli.json.summary.command-result] The last object is a summary, with error and warning counts and the command's exit status, on success too.
13. r[cli.json.summary.common-fields] Every summary object has `errors`, `warnings`, and `status`, the command's exit status.
14. r[cli.json.summary.check-counters] The summary of `hd check` and `hd lint` omits `passed`, `failed`, and `ignored`.
15. r[cli.json.summary.test-counters] Other commands' summary objects also have `passed`, `failed`, and `ignored` counts.
16. r[cli.json.summary.modules-checked] The summary object of `hd check` also has the count `modules_checked`: the modules whose bodies this run checked, rather than loaded from the [compiled cache](#compiled-cache).
17. r[cli.json.diagnostic.nonempty-fixes] A diagnostic with fix-its has a nonempty `fixes` list; a diagnostic without fix-its omits `fixes`.
18. r[cli.json.fix.object.v2] A fix-it is an object with fields `message` (what it does), `guess` (a boolean), and `edits` (its edits).
19. r[cli.json.fix.edit] An edit is an object with the fields `file`, `start`, `end`, and `text`. It replaces the bytes of `file` from offset `start` up to offset `end` with `text`.
20. r[cli.json.fix.offsets] `start` and `end` count bytes of the file's UTF-8 text from 0, and the byte at `end` is not replaced. `file` is a path as [`cli.diagnostic.file`](#r-cli.diagnostic.file) gives it.
21. r[cli.json.fix.disjoint] The edits of one fix-it never overlap, so applying them together applies the fix-it.
22. r[cli.json.fix.ranked] When a diagnostic has two or more plausible repairs, `fixes` lists them in order, likeliest first.
23. r[cli.json.fix.guess] `guess` is `true` for an uncertain repair, including the first alternative when several repairs are plausible.
24. r[cli.json.diagnostic.no-position] A diagnostic that no source text causes, such as `denied-capability`, has `null` for `file`, `line`, and `column`.

24. r[cli.json.diagnostic.labels] A diagnostic with secondary source labels has a nonempty `labels` array; a diagnostic without labels omits it.
25. r[cli.json.label.fields] A label has `message`, `file`, `line`, `column`, `end_line`, and `end_column` fields.
26. r[cli.json.label.position] A label's lines and character columns are 1-based, and its end position is exclusive.
27. r[cli.json.label.file] A label's `file` follows [`cli.diagnostic.file`](#r-cli.diagnostic.file).

> **Note.** A diagnostic object's `file` names its file by
> [`cli.diagnostic.file`](#r-cli.diagnostic.file), as text output does.

```sh
hd check --format json
# {"kind":"diagnostic","code":"unknown-name","severity":"error","message":"...","file":"src/cart.hd","line":4,"column":12,
#  "fixes":[{"message":"replace 'totl' with 'total'","guess":true,"edits":[{"file":"src/cart.hd","start":61,"end":65,"text":"total"}]}]}
# {"kind":"summary","errors":1,"warnings":0,"status":101,"modules_checked":1}
```

> **Note.** `modules_checked` counts work, not results. A second run
> with no edit can load every module from the cache, and count 0.

> **Why.** Empty repairs and check-only test counters convey no action.
> Omitting them keeps diagnostic output compact.
>
> A stream lets an agent act on the first error. The summary
> makes a clean run explicit, as Cargo's
> [`build-finished` message](https://doc.rust-lang.org/cargo/reference/external-tools.html#json-messages)
> does, and a missing summary means that `hd` did not finish.

## Exit Status

| Status | Meaning |
| --- | --- |
| 0 | the command succeeded |
| 1 | `hd test`: a test case failed; `hd fmt --check`: a file is not formatted; `hd resume`: the run was [refused](#refused-runs) |
| 101 | `hd` itself failed, and ran no program |
| the program's | `hd FILE`, `hd run`, `hd resume`: the status of the program |
| 130 | `hd FILE`, `hd run`: the program's entry turned out cancelled |
| killed by the signal | `hd FILE`, `hd run`: a SIGINT, SIGTERM or SIGHUP that the program did not wait for |

1. r[cli.exit.success] A command that completes with no error exits with status 0. Warnings do not change its status.
2. r[cli.exit.hd-failure] When `hd` itself fails, it exits with status 101. It fails when it reports an error, rejects its command line or a manifest, or cannot finish for an internal reason.
3. r[cli.exit.program] Once its program is built, `hd FILE` or `hd run` exits with the program's own status, by [Exit Status](../lang/10-modules.md#exit-status) and [`module.entry.panic`](../lang/10-modules.md#r-module.entry.panic).
4. r[cli.exit.test-failure] `hd test` exits with status 1 when a test case fails and `hd` reports no error.
5. r[cli.exit.fmt-check] `hd fmt --check` exits with status 1 when a file is not formatted and `hd` reports no error.
6. r[cli.exit.entry-cancelled] `hd FILE` or `hd run` exits with status 130 when its program's entry turns out cancelled, by [`cli.cancel.cancelled`](#r-cli.cancel.cancelled).
7. r[cli.exit.signal] `hd FILE` or `hd run` ends by a signal that no `Signals` wait handled, by [Interrupting A Run](#interrupting-a-run). It has no exit status then, and a POSIX shell reports 128 plus the signal's number.

```sh
hd lint; echo $?      # 0: warning-level findings do not change it
hd test; echo $?      # 1 when a test case failed
hd run; echo $?       # the program's own status
```

> **Why.** Cargo reserves 101 for its own failures. CI and agents then
> tell "my code did not compile" apart from "my program failed", which
> most often exits with 1.

> **Note.** A command-line usage error, such as an unknown flag, has no
> diagnostic code. Cargo's and Go's usage errors have none either. It
> still exits with status 101.

### Interrupting A Run

```sh
hd run                   # Ctrl-C: hd and the program end at once, by SIGINT
kill -TERM $(pgrep hd)   # the same, by SIGTERM
```

1. r[cli.cancel.kill] On Unix, a SIGINT, SIGTERM or SIGHUP that reaches `hd FILE`, `hd FILE.wasm` or `hd run` ends `hd` by that signal's default action. The exception is when a `Signals` wait of its kind is active. It ends it at once, whether the program computes or waits on the host. The program runs no cleanup, and `hd` writes nothing.
2. r[cli.cancel.kill.children] Each process the program started leads a process group of its own. When `hd` ends by [`cli.cancel.kill`](#r-cli.cancel.kill), it first sends SIGKILL to each such group whose leader is still running.
3. r[cli.cancel.handled] A signal of a kind that the program has an active `Signals` wait for completes that wait instead, by [`std-host.signals.handled`](../std/host.md#r-std-host.signals.handled). The program goes on, and ends as its own code decides.
4. r[cli.cancel.cancelled] A program whose entry turns out cancelled, by [`req.entry.cancelled`](../lang/11-requirements-and-suspension.md#r-req.entry.cancelled), writes `cancelled` to standard error. It exits with status 130, its [cancellation status](../lang/11-requirements-and-suspension.md#r-req.entry.cancelled.status), on every platform.
5. r[cli.cancel.forward] On the Node engine, `hd` passes each such signal it hears on to the process that runs the program. That process hears each one once, from a terminal or from a signal sent to `hd` alone. It takes the signal by the rules above, and when the signal ends it, `hd` then ends by the same signal.
6. r[cli.cancel.test] On the Node engine, `hd test` passes each SIGINT, SIGTERM and SIGHUP it hears on to the process that runs the tests. It passes them as [`cli.cancel.forward`](#r-cli.cancel.forward) does for a program. On every engine, such a signal completes a test's active `Signals` wait of its kind. When no wait of its kind is active, the signal takes its default action and ends `hd test`.
7. r[cli.cancel.windows] On Windows, `hd` passes nothing on, since the console delivers a Ctrl-C to every process attached to it, the Node process included. A Ctrl-Break is not a Ctrl-C there on the Node engine, and the in-process engine takes it as one.

```hd complete
use std.host.{Signal, Signals}

pub fn main!() -> void $ Console + Signals:
    $.use(Signals).wait!(Signal.Interrupt)   # a Ctrl-C completes this wait
    println("closing")
```

```sh
hd run; echo $?   # Ctrl-C while main runs, with no Signals wait
# 130             # the shell's status for a process that SIGINT ended
```

> **Why.** An interrupt ends a program at once, as it ends a C, Go or
> Swift program that installed no handler. A program that needs cleanup
> asks for the signal with `Signals`, as Swift's `DispatchSource` and
> Go's `signal.Notify` do. One rule for code that computes and code that
> waits keeps Ctrl-C predictable and the compiled code free of
> interrupt checks.
>
> `hd` kills its program's children with SIGKILL, not the signal it heard: a child that handles or ignores SIGINT would otherwise outlive `hd`. A terminal's Ctrl-C reaches the whole foreground process group. The Node process would hear it twice if `hd` passed it on as the same signal. It ignores SIGINT and hears the interrupt from `hd` as another signal.

## Rewriting Source

### Formatting

`hd fmt` rewrites source files in the one standard layout, as `gofmt`
does:

```sh
hd fmt                  # formats every .hd file of the package in place
hd fmt src/cart.hd      # formats one file
hd fmt --check          # writes nothing; lists each file that would change
hd fmt src/cart.hd src/item.hd  # formats the named files
hd fmt -p shop          # formats one workspace member
```

1. r[cli.fmt.package] In package mode, `hd fmt` formats every `.hd` file under the package's source root, test root, and `tasks`, and writes each changed file in place.
2. r[cli.fmt.file] `hd fmt FILE...` formats each named FILE, in a package or outside one. FILE arguments cannot be combined with `-p NAME`. Outside any package or workspace, `hd fmt` without a FILE is an error.
3. r[cli.fmt.meaning] Formatting changes only the layout of a file. It keeps the file's meaning and every comment.
4. r[cli.fmt.idempotent] Formatting a formatted file changes nothing.
5. r[cli.fmt.check] `hd fmt --check` writes no file. It prints the path of each file that formatting would change.
6. r[cli.fmt.syntax-error] A file with a syntax error is left untouched, and `hd fmt` reports its syntax diagnostics. It still formats the other files.
7. r[cli.fmt.no-check] `hd fmt` reads no other module and checks no type, so a file with a type error is still formatted.
8. r[cli.fmt.canonical] Output depends only on syntax, comments, and authored sibling blank lines, not authored spacing or wrapping.
9. r[cli.fmt.fixed-style] The standard layout uses 100 columns and four-space indentation, with no style settings.
10. r[cli.fmt.width.fit] A syntactic group stays flat when its canonical line fits 100 columns, counting each Unicode scalar value as one column, and breaks otherwise.
11. r[cli.fmt.width.elements] An overlong struct literal, call, parameter list, or list literal places one element per line, except as `cli.fmt.width.fill` says.
12. r[cli.fmt.width.fill] An overlong list literal of short literals fills its lines instead, as rustfmt does. Each element is a literal or a negated number of at most 10 columns, and no comment stands between the brackets. An element after the first stays on the current line when it and its comma fit 100 columns; otherwise it starts the next line.
13. r[cli.fmt.width.comma-groups] Other comma-delimited groups use the same layout, including tuples, maps, use groups, generic parameters, and type arguments.
14. r[cli.fmt.width.indent] A broken group's elements are indented four spaces beyond the line holding its opening delimiter.
15. r[cli.fmt.width.close] A broken group's closing delimiter starts a separate line at the opening line's indentation.
16. r[cli.fmt.width.signature] An overlong function signature breaks its parameter list before breaking its result type.
17. r[cli.fmt.width.binary-continuation] A broken binary chain uses parentheses only in positions that require them for line continuation.
18. r[cli.fmt.width.binary-delimited] A broken binary chain inside brackets, braces, or a call's positional or named argument places its operands on separate lines without adding parentheses.
19. r[cli.fmt.width.binary-operands] A broken binary chain places one operand per line, with the operator before each later operand.
20. r[cli.fmt.width.protected] Comment and string literal text remains as written, even when it exceeds the width.
21. r[cli.fmt.width.trailing-comma] A comma-delimited group written one element per line ends its last element with a comma, unless that element ends in a suite.
22. r[cli.fmt.width.flat-comma] A trailing comma that is not required by the syntax is absent when its group stays flat.
23. r[cli.fmt.spacing] Formatting normalizes spacing around keywords, assignments, binary operators, commas, colons, and nonempty flat record braces.
24. r[cli.fmt.spacing.equal] Value-level named arguments, named fields in patterns, such as `.Sub(left=l, right=r)`, and provider bindings have no spaces around `=`. Type-level bindings and every other `=` have one space on each side.
25. r[cli.fmt.suite.vertical] Function bodies and statement suites stay on lines below their headers.
26. r[cli.fmt.suite.value] Match arms, closures, and value-position `if` expressions stay inline only when their complete canonical form fits.
27. r[cli.fmt.suite.if-value] A tail `if` with `else` is a value unless its function declares `-> void`; an omitted result type counts as a value.
28. r[cli.fmt.suite.if-statement] An `if` without `else`, or a tail `if` in a `-> void` function, is a statement.
29. r[cli.fmt.suite.final-comma] In a broken comma-delimited group whose final element ends in a suite, no comma follows that element.
30. r[cli.fmt.suite.next-comma] In a broken comma-delimited group, the comma after an element that ends in a multi-line suite starts the next element's line, as `, next`. No comma stands alone on a line.
31. r[cli.fmt.suite.hugged-closure] A call whose only suite-holding argument is a closure with a multi-line body keeps its arguments on the call's line. The body is indented four spaces beyond that line.
32. r[cli.fmt.suite.hugged-close] In such a call, the closing parenthesis starts its own line at the call line's indentation when the closure is last. Otherwise `, `, the remaining arguments and the parenthesis follow the body.
33. r[cli.fmt.comments] Formatting preserves comment bytes and whether each comment is inline or standalone.
34. r[cli.fmt.comments.width] An inline comment does not make its preceding canonical code group break.
35. r[cli.fmt.parentheses] Formatting preserves parentheses except obsolete continuation wrappers in noncallee value and suite-header positions.
36. r[cli.fmt.parentheses.callee] Formatting preserves parentheses around a call target.
37. r[cli.fmt.chain] A broken postfix chain keeps its first complete call as the head, then places each remaining dot segment on a leading-dot line.
38. r[cli.fmt.chain.header] A broken chain in a suite header has one complete continuation wrapper before its colon.
39. r[cli.fmt.pipe] A broken pipe chain keeps its head unparenthesized and places each pipe step on a leading-`|>` line.
40. r[cli.fmt.blank-lines] Formatting keeps at most one authored blank line between sibling statements.
41. r[cli.fmt.line-endings] Generated layout uses LF and exactly one final newline, while an empty file remains empty.
42. r[cli.fmt.width.unbreakable] An unbreakable token or syntax form may exceed 100 columns.

> **Why.** Formatting around a syntax error could rewrite code that the
> parser misread, so the file waits until it parses.

## Resource Limits

### Program Limits

```sh
hd run --time-limit 30s    # panics with time-limit past 30 seconds
hd test --time-limit 5s    # each test case gets five seconds
```

1. r[cli.limit.time] `--time-limit DURATION` limits how long the program runs. A program that runs past it panics, by [`flow.panic.time-limit`](../lang/06-control-flow.md#r-flow.panic.time-limit).
2. r[cli.limit.commands] `hd FILE`, `hd FILE.wasm`, `hd run`, and `hd test` take the flag, before the `--` of the program arguments.
3. r[cli.limit.none] The limit has no default. Without the flag, a program is limited only by its host.
4. r[cli.limit.test] In `hd test`, the limit applies to each test case on its own, in its own program instance.

| Form | Meaning | Examples |
| --- | --- | --- |
| SIZE | a whole number of bytes, or a whole number followed by `K`, `M`, or `G`, for 1024, 1024², or 1024³ bytes | `65536`, `256M`, `2G` |
| DURATION | a whole number followed by `ms`, `s`, `min`, or `h`, the units of [Duration text](../std/time.md#r-std-time.duration.parse.units) | `500ms`, `30s`, `2min` |

5. r[cli.limit.forms] A SIZE or DURATION value has a form of the table above. Any other value is a usage error.

> **Why.** An agent runs code it has not read. A limit turns a runaway
> loop into a panic with a stable category, in place of a hung process.

### Threads

```sh
hd test --jobs 1      # one thread
HD_JOBS=4 hd check    # four threads
```

1. r[cli.jobs] `--jobs N` sets the number of threads that `hd` uses to check, build, format, and run tests. The thread count N must be a positive integer.
2. r[cli.jobs.env] The environment variable `HD_JOBS` sets that number when no flag does.
3. r[cli.jobs.default] Without either, `hd` uses the processor cores that other processes leave free. Use the number of cores less the busy ones at its start, rounded, at least 1 and at most 8. The busy cores are the system's 1-minute load average. On Linux they are the other threads that run or wait for a core at that moment, where those are fewer. Where the system gives no load average, as on Windows, it uses the number of cores, or 8 when there are more.
4. r[cli.jobs.result] The number of threads changes no diagnostic, test outcome, or output order.

> **Why.** Many agents often run `hd` at once on one machine. Sizing each
> run from the free cores, and capping it at 8, keeps them from starving
> each other. The average still counts work that has ended, such as
> the last `hd` command. So a lower count of this moment wins.

## Durable Runs

A **durable run** records each host call of its program, so a run that
stops early can resume where it stopped.

```sh
hd --engine native --durable order.hd   # prints the run's id, then runs
# ... Ctrl-C, a crash or the time limit stops it
hd resume                                 # continues the stopped run
hd resume --list                          # lists the runs
hd resume --cancel 7f3a2c...              # ends a stopped run
```

### Starting A Durable Run

```sh
hd --durable report.hd  # save the run ID printed on standard error
```

1. r[cli.durable.start] `hd --durable FILE` and `hd run --durable [NAME]` start a durable run of the program they run.
2. r[cli.durable.id] Before the program's first host call, `hd` writes the run's id to standard error: 32 lowercase hexadecimal digits.
3. r[cli.durable.id.json] With `--format json`, it writes the id as one JSON line instead: an object with `kind` `"run"` and the field `id`.
4. r[cli.durable.store] The run is kept under `.hd/runs/` of the package at or above the working directory, or of the working directory outside a package.
5. r[cli.durable.pin] The run keeps the module it runs, its engine, the grant, the program's arguments, the working directory and the time limit.
6. r[cli.durable.pin.providers] It also keeps the identity, by [`module.host.package.identity`](../lang/10-modules.md#r-module.host.package.identity), of each package host provider the program binds.
7. r[cli.durable.record] Each host call is recorded before it is made, and its result before the program receives it.
8. r[cli.durable.fs.sync] An `FsWrite` call that writes a file's bytes, or adds, removes or renames a directory entry, syncs those to storage before its result is recorded. A write or `set_len!` through an open file syncs the file the same way. So a recorded write survives power loss. On Windows, a directory's entries are not synced, so power loss may lose a new or renamed name even when the file's bytes are kept.
9. r[cli.durable.fs.temp] A `temp_dir!` call's directory name is drawn and recorded before the directory is made.
10. r[cli.durable.engine] A durable run starts on [`native`](#r-cli.engine.native), and `hd resume` goes on with it on the same engine. `--durable` with another engine, or with `FILE.wasm` or `FILE.native`, is an error with status 101, and no program runs.
11. r[cli.durable.ordinary] A run without `--durable` keeps nothing under `.hd/runs/`.
12. r[cli.durable.clean] `hd clean` and `hd clean --cache` keep `.hd/runs/`.

A durable run whose program, outside a step, starts a thread or a
worker, or listens as a server, cannot be recorded call by call.

13. r[cli.durable.unsupported] Such a call ends the run with a panic, and the run is finished. Panic: `durable-unsupported`.

A **step** of a durable run is a call of
[`std.durable.step_do!`](../std/durable.md#steps).

14. r[cli.durable.step] A step runs in a step instance of its own ([`std-remote.steps.run.named`](../std/remote.md#r-std-remote.steps.run.named)), on a thread of its own, while the rest of the program goes on.
15. r[cli.durable.step.host] The step instance has the run's grant, arguments, working directory, time limit and package host providers. Its standard output and error are the run's, and its standard input is closed.
16. r[cli.durable.step.begin] A step's call is recorded, with the step's name and captures, before its step instance starts.
17. r[cli.durable.step.end] When the step instance replies, the value the step returned, or its panic, is recorded as the step's result, before the program receives it.
18. r[cli.durable.step.calls] The host calls inside a step are recorded as [`cli.durable.record`](#r-cli.durable.record) says, each marked with its step. None is refused by [`cli.durable.unsupported`](#r-cli.durable.unsupported).
19. r[cli.durable.step.abandoned] Once the program drops a step's call, the step instance records nothing more.
20. r[cli.durable.step.stopped] A step that the time limit, a signal or a host failure stops records no result.
21. r[cli.durable.step.panic] A panic in the step instance is the program's panic at the step's call. The step instance writes the report, with the step's frames.
22. r[cli.durable.step.failure] A step instance that cannot start, refuses its frame, or ends without a reply is a host failure.

A test run can run its steps as a durable run does, so a test catches
what changes when a step leaves its caller's instance.

23. r[cli.test.durable] `hd test --durable` runs each step that a test case starts in a step instance of its own, as [`cli.durable.step`](#r-cli.durable.step) runs a durable run's, and records nothing. Without `--durable`, a test case's step runs in place.
24. r[cli.test.durable.providers] The step instance runs the initializers that the test case's own instance runs. Its providers are the ones `hd test` binds for the test case's row.
25. r[cli.test.durable.engine] `hd test --durable` runs on [`native`](#r-cli.engine.native). With another engine, it is an error with status 101, and no test case runs.

### Stopping And Resuming

```sh
hd resume  # resume the most recently started stopped run
```

1. r[cli.durable.stopped] A run that `hd` ends before its program ends stays stopped. A signal, the [time limit](#r-cli.limit.time) or a host failure leaves a run stopped.
2. r[cli.durable.finished] A run whose program exits or panics otherwise is finished, and records its exit status or panic.
3. r[cli.resume] `hd resume ID` resumes the stopped run ID of the working directory's `.hd/runs/`, and `hd resume` the stopped run that started last.
4. r[cli.resume.pinned] A resume runs the kept module with the kept grant, arguments and time limit, in the kept working directory, whatever its own working directory.
5. r[cli.resume.replay] A host call with a recorded result returns that result and does not reach the host. Its effects, such as printed lines, do not repeat.
6. r[cli.resume.live] Past the recorded calls, the program runs as a new run does.
7. r[cli.resume.resend] A call recorded without its result is made again, unless the file check below settles it.
8. r[cli.resume.fs.check] For `append_text!`, `append_bytes!`, `rename!`, `remove_file!`, `remove_dir!`, `remove!`, `remove_dir_all!`, `create_dir!`, `temp_dir!`, `hard_link!` and `symlink!`, record the named paths' prior state. A resume returns the call's original success when the paths show its effect. It repeats the call when they are as recorded, and otherwise fails it with `FsError.Other` naming the path.
9. r[cli.resume.lost] A resource that a recorded call opened, and the program still holds, is closed after a resume: its next use fails as closed.
10. r[cli.resume.providers] A resume selects the package host providers again, as the start selected them. A resume whose selected identities are not the kept ones is refused.
11. r[cli.resume.time-limit.replace] `hd resume --time-limit DURATION` replaces the kept limit for this resume.
12. r[cli.resume.time-limit.live] A resume's limit counts from the end of its replay, so neither the replay nor the time the run was stopped spends it.
13. r[cli.resume.time.sleep] A `sleep!` keeps the deadline it had on the wall clock when it started. A resume waits only for what is left of it, and not at all once the deadline has passed.
14. r[cli.resume.time.monotonic] In a durable run, `monotonic` reads the run's own time. It starts when the run starts, counts the time the run was stopped, and never goes backwards across a resume.
15. r[cli.resume.time.monotonic.base] A resume sets the run's time once, when it starts: the later of the last recorded reading and the wall-clock time since the run started. A later change of the wall clock does not move it.
16. r[cli.resume.cap] `hd resume` with `--cap` is refused, since a run keeps the grant it started with.
17. r[cli.resume.exit] A resume exits with the program's status, by [`cli.exit.program`](#r-cli.exit.program).
18. r[cli.resume.step.replay] A step with a recorded result returns that value, or panics with that panic, at the step's call. Its step instance does not start.
19. r[cli.resume.step.inner] A call recorded inside a step never returns its result to the program.
20. r[cli.resume.step.again] A step recorded without its result runs again from its start, in a new step instance, under the same key ([`std-durable.step-key`](../std/durable.md#r-std-durable.step-key)). The calls inside it are made again, and the records of its earlier runs are kept.

> **Why.** A step's calls are recorded for inspection, but a resume
> cannot return them. A step instance that runs again starts from the
> program's initial globals, so its calls may differ. A call that must
> not repeat sends a key built from `step_key()`, which a provider that
> deduplicates requests checks, as Stripe's idempotency keys are.

### Refused Runs

```sh
# If this ID names a finished run, the command exits with status 1.
hd resume 0123456789abcdef0123456789abcdef
```

A resume that cannot run its run is refused: it writes one diagnostic,
exits with status 1, and the run stays as it was.

1. r[cli.resume.refused] A resume is refused when no run has the id, or the run is running, finished or cancelled.
2. r[cli.resume.refused.running] A refusal of a running run names the process that runs it.
3. r[cli.resume.refused.identity] A resume is refused when this `hd` reads another journal format, serves another host ABI, or offers other engines, than the run needs.
4. r[cli.resume.refused.wasm] A resume is refused when the kept module is a Wasm module, which earlier versions of `hd` could start a durable run of.
5. r[cli.resume.refused.damaged] A resume is refused when the run's kept files are damaged, or the kept module is not the one the run recorded.
6. r[cli.resume.diverged] A program that makes another call than the record has at that point is refused there, with status 1. The record is kept unchanged.
7. r[cli.resume.none] `hd resume` with no ID is refused when no run is stopped.

### Listing And Cancelling Runs

```sh
hd resume --list
# Use the ID of a stopped run from the list.
hd resume --cancel 0123456789abcdef0123456789abcdef
```

1. r[cli.resume.list] `hd resume --list` writes one line per run of the working directory's `.hd/runs/`, oldest first.
2. r[cli.resume.list.fields] A line gives the run's id, its program, its start in UTC, its status and the number of recorded rows.
3. r[cli.resume.list.json] With `--format json`, each line is a JSON object with `kind` `"run"` and the fields `id`, `program`, `started`, `status` and `rows`.
4. r[cli.resume.list.status] `status` is `"running"`, `"stopped"`, `"cancelled"`, `"finished"`, `"incompatible"` or `"corrupt"`.
5. r[cli.resume.list.detail] A running run also has `process`; a finished run `exit` or `panic`, its panic category; an incompatible or corrupt run `reason`.
6. r[cli.resume.cancel] `hd resume --cancel ID` marks the stopped run ID cancelled, durably, without running its program. The program's cleanup does not run.
7. r[cli.resume.cancel.refused] Cancelling a run that is running, finished or cancelled is refused, by [Refused Runs](#refused-runs).

> **Why.** A run keeps its module, grant and directory, as Temporal's
> pinned workflows and Restate's deployments keep theirs. An edit or an
> upgrade then applies to new runs, and a resume never meets code its
> record did not come from.

## Workspace Mode

At a workspace root, commands act on the members, as Cargo's do:

```sh
cd ws
hd test           # the tests of every member
hd run invoice    # the one member executable or task named invoice
```

1. r[cli.workspace.members] In workspace mode, `hd check`, `hd test`, `hd build`, and `hd fmt` act on every member of the workspace.
2. r[cli.workspace.run-name] In workspace mode, `hd run NAME` runs the executable or task named `NAME` when exactly one member has one.
3. r[cli.workspace.run-ambiguous] When several members have one, `hd run NAME` is an error whose message lists those members.
4. r[cli.workspace.run-missing] When no member has one, `hd run NAME` is an error.
5. r[cli.workspace.run-bare] In workspace mode, `hd run` with no NAME is an error whose message lists each member's executables and tasks.
6. r[cli.workspace.repl] In workspace mode, the REPL session may use only `std`.

### Selecting Members

```sh
hd test -p ui -p shared    # the tests of members ui and shared
hd run -p web serve        # serve of member web
cd libs/ui && hd test -p shared    # from inside member ui, the tests of shared
```

1. r[cli.workspace.select.anywhere] `-p NAME` or `--package NAME` selects the member whose package is named `NAME`. This works wherever a command finds a workspace: at its root, or inside a member by [`cli.mode.member`](#r-cli.mode.member). It works on `hd run`, `hd test`, `hd check`, `hd build`, and `hd fmt`.
2. r[cli.workspace.select.repeat] The flag may be repeated, and the command then acts on the selected members only, by the rules above.
3. r[cli.workspace.select.unknown] A `-p NAME` that names no member of the workspace is an error.

> **Why.** CI and agents usually run from the root. A directory argument
> would read as `hd run NAME`, so a flag selects members, as Cargo's `-p`
> does.

## Names

1. r[cli.name.hyphen] A package's name and an executable's name may contain `-`, as Cargo's do.
2. r[cli.name.task] A task's name is its file name, so it is an identifier and contains no `-`.
3. r[cli.name.std] No package is named `std`, the standard library's name.
4. r[cli.name.std.manifest] An `hd.toml` whose `[package]` table names the package `std` is an error at the line of its `name` key, for every command that reads it. Error: `invalid-manifest`.
5. r[cli.name.std.new] `hd new` with a package directory named `std` is an error, and it writes nothing.
6. r[cli.name.dot] A package name must not contain `.`.
7. r[cli.name.dot.manifest] A dotted package name is an error at its `name` line in every command reading that manifest. Error: `invalid-manifest`.
8. r[cli.name.dot.key] A dependency key containing `.` is an error at its manifest line. Error: `invalid-requirement`.
9. r[cli.name.dot.diagnostic] A diagnostic rejecting a dotted package name or dependency key names the character `.`.
10. r[cli.name.dot.new] `hd new` with a package directory name containing `.` is an error, and it writes nothing.

```sh
hd new my-app       # a package's name may contain -
hd run my-tool      # an executable's name too
hd run gen          # a task's name is its file name: tasks/gen.hd
hd new std          # error: no package is named std
```

```toml
[package]
name = "std"        # error: invalid-manifest
```

```toml
[package]
name = "alpha.beta" # error: invalid-manifest

[dependencies]
"money.core" = { path = "money" } # error: invalid-requirement
```

> **Why.** A dot separates modules, so forbidding it in package names
> keeps distinct package identities from becoming module ancestors.

> **Why.** The name `std` is the standard library's identity, so a package
> with that name would stand for std itself. Cargo refuses `cargo new std`
> for the same reason.

> **Note.** Where source needs an identifier for such a name, each `-`
> becomes `_`, as the dependency key `my-app` is `dep.my_app`
> ([`module.dep.key-name`](../lang/10-modules.md#r-module.dep.key-name)).

## Creating A Package

`hd new` is the one command that creates a package:

```sh
hd new --app hello   # hello/hd.toml, src/main.hd, and tests/hello.hd, in a new git repository
hd new --lib util    # util/hd.toml, src/lib.hd, and tests/util.hd
hd new --app         # an application in the working directory
hd new hello         # asks which kind, or fails without a terminal
cd hello
hd run               # runs src/main.hd
hd test              # runs tests/hello.hd, which runs the executable
```

1. r[cli.new.kind] `hd new` creates an application with `--app` and a library with `--lib`.
2. r[cli.new.kind.ask] With neither flag, `hd new` asks which kind to create when standard input is a terminal.
3. r[cli.new.kind.no-terminal] With neither flag and standard input not a terminal, `hd new` is an error whose message names `--app` and `--lib`. It never picks a kind itself.
4. r[cli.new.app] `hd new --app PATH` creates the directory PATH, holding an `hd.toml`, a `src/main.hd` whose program prints `hello, world`, and an integration test `tests/NAME.hd`.
5. r[cli.new.app.test] That test runs the executable with [`hd_run!`](../std/testing.md#running-executables), and checks its output and its exit status.
6. r[cli.new.lib] `hd new --lib PATH` creates the directory PATH, holding an `hd.toml`, a `src/lib.hd` that declares one sample public function, and an integration test `tests/NAME.hd`.
7. r[cli.new.lib.test] That test checks the sample function through the package's public interface, with `use pkg`.
8. r[cli.new.test-name] In both, `NAME` is the package's name with each `-` replaced by `_`, so the file is a valid module path.
9. r[cli.new.here.dir] With no PATH, or with `.`, `hd new` does the same in the working directory.
10. r[cli.new.existing] `hd new` is an error when any file it would write already exists, and it then writes nothing.
11. r[cli.new.no-executable-table] The `hd.toml` that `hd new` writes has no `[[executable]]` table. With `--app`, `src/main.hd` is then the default executable, and `hd run` runs it right after `hd new`.
12. r[cli.new.workspace-member] When the new package's directory lies under a workspace root, `hd new` also adds that directory to the workspace manifest's `members`, as Cargo does.
13. r[cli.new.vcs] Unless the new package's directory is already inside a git repository, `hd new` runs `git init` there and writes a `.gitignore`, as Cargo does.
14. r[cli.new.vcs.ignore] That `.gitignore` lists only the [build directory](#r-cli.build.directory), as `/build/`. `hd.sum` is not listed, so it is committed.
15. r[cli.new.vcs-none] `hd new --vcs none` runs no `git init` and writes no `.gitignore`.
16. r[cli.new.capabilities] The application template lists Console, Args, Clock and Random as `true` in `[capabilities]`.
17. r[cli.new.dev-capabilities] The application template lists Process as `true` in `[dev-capabilities]`.

> **Note.** [Running Executables](../std/testing.md#running-executables)
> shows the test that `hd new --app` writes.

> **Why.** A new package starts with a passing test in `tests/`. Where
> tests go, and how they reach the package, is then visible from the first
> run.
> A package left out of `members` would be skipped by every root command
> without a word.

### GitHub Pages Workflow

1. r[cli.new.pages] `hd new --pages` also writes `.github/workflows/docs.yml` in the new package's directory, for an application and for a library.
2. r[cli.new.pages.workflow] That workflow runs [`hd doc`](#documentation) and deploys the output directory to GitHub Pages.
3. r[cli.new.pages.ask] When `hd new` asks which kind to create, by [`cli.new.kind.ask`](#r-cli.new.kind.ask), it also asks whether to publish the documentation to GitHub Pages. A yes is `--pages`.
4. r[cli.new.pages.default] Without `--pages`, and without that question, `hd new` writes no workflow file.

The workflow file that `--pages` writes looks like this. Its exact text is
not specified:

```yaml
# Written by `hd new --pages` (hd 0.4.0).
name: Docs
on:
  push:
    branches: [main]
  workflow_dispatch:
permissions:
  contents: read
  pages: write
  id-token: write
concurrency:
  group: pages
  cancel-in-progress: false
jobs:
  docs:
    runs-on: ubuntu-latest
    environment:
      name: github-pages
      url: ${{ steps.deploy.outputs.page_url }}
    steps:
      - uses: actions/checkout@v5
      - uses: hd-lang/setup-hd@0.4.0
      - run: hd doc --out _site
      - uses: actions/upload-pages-artifact@v4
        with:
          path: _site
      - id: deploy
        uses: actions/deploy-pages@v4
```

> **Note.** The workflow installs `hd` with a `setup-hd` action, pinned to
> the version of `hd` that wrote the file. That action is not published
> yet, so a workflow written today cannot run until it is. The repository's
> Pages source must also be set to "GitHub Actions". `hd new` cannot set it.

> **Note.** [`cli.new.existing`](#r-cli.new.existing) covers the workflow
> file too: when it exists already, `hd new` writes nothing.

### Templates

`hd new --template` creates a package from the files of a **template**, a
package in a git repository:

```sh
hd new --template github.com/acme/hd-starter my-app   # its newest release
hd new -t github.com/acme/hd-starter@2.4.0 my-app     # the tag v2.4.0
hd new -t acme/templates/web my-app                   # the directory web/, at its newest web/vX.Y.Z tag
hd new -t acme/templates my-app                       # error: no hd.toml at the root; found packages at web/
```

1. r[cli.new.template] `hd new --template TEMPLATE[@QUERY] [PATH]` creates the package in PATH from the files of the template that TEMPLATE names. `-t` is short for `--template`.
2. r[cli.new.template.target] TEMPLATE is a fetched [target](#targets), by [`cli.dep.target.order`](#r-cli.dep.target.order), and QUERY is a [version query](#version-queries). A path target is an error.
3. r[cli.new.template.fetch-record] `hd` fetches a template as it fetches a dependency, by [`cli.dep.repo-url`](#r-cli.dep.repo-url), [`cli.dep.git`](#r-cli.dep.git) and [`cli.dep.tag`](#r-cli.dep.tag). A cached version with its link record needs no network.
4. r[cli.new.template.latest] With no QUERY, the template's version is the one [`cli.dep.query.latest`](#r-cli.dep.query.latest) selects. Only a template with no version tag uses its default branch's head, by [`cli.dep.query.latest.untagged`](#r-cli.dep.query.latest.untagged).
5. r[cli.new.template.tree-files] The new package holds the regular files of the template's tree, by [`cli.sum.tree`](#r-cli.sum.tree), and no `.git` directory.
6. r[cli.new.template.no-manifest] A template whose directory holds no `hd.toml` is an error that names that path, by [`cli.dep.target.no-manifest`](#r-cli.dep.target.no-manifest).
7. r[cli.new.template.package] A template whose `hd.toml` has no `[package]` section is an error.
8. r[cli.new.template.name] The copied `hd.toml` takes the new package's name as its `name` in `[package]`. Every other line and file is copied unchanged.
9. r[cli.new.template.no-code] `hd new` runs no code from a template, as [`cli.dep.no-code`](#r-cli.dep.no-code) says of a dependency.
10. r[cli.new.template.only] `--template` with `--app`, `--lib` or `--pages` is an error. With `--template`, `hd new` asks no question, so [`cli.new.kind.ask`](#r-cli.new.kind.ask) and [`cli.new.kind.no-terminal`](#r-cli.new.kind.no-terminal) do not apply.
11. r[cli.new.template.rules] [`cli.new.here.dir`](#r-cli.new.here.dir), [`cli.new.existing`](#r-cli.new.existing), [`cli.new.workspace-member`](#r-cli.new.workspace-member), [`cli.new.vcs`](#r-cli.new.vcs) and [`cli.new.vcs-none`](#r-cli.new.vcs-none) apply to a template's files.
12. r[cli.new.template.gitignore] A template's own `.gitignore` is copied as any other file, even with `--vcs none`. [`cli.new.vcs`](#r-cli.new.vcs) then writes no `.gitignore` of its own.
13. r[cli.new.template.check-first] `hd new` fetches and checks the template before it writes any file, so a template error writes nothing.
14. r[cli.new.template.links] The new package recreates relative symbolic links resolving to files or directories inside the template's tree, outside nested packages.
15. r[cli.new.template.links.absolute] A template link with an absolute target is an error naming the link and the absolute target.
16. r[cli.new.template.links.escape] A template link resolving outside the template's tree is an error naming the link and the escaping target.
17. r[cli.new.template.links.dangling] A template link whose target does not resolve to a file or directory is an error naming the link and the dangling target.
18. r[cli.new.template.links.nested-package] A template link resolving inside a nested package is an error naming the link and that package.
19. r[cli.new.template.links.windows-copy] On Windows, when creating a symbolic link fails, `hd` copies the target's files in its place.
20. r[cli.new.template.links.cache-upgrade] Before copying a template cached without its link record, `hd new` fetches that version again to recover the links.

> **Why.** cargo-generate, degit and `pnpm create` start a project from a
> repository's files. A template is named and versioned as a dependency
> is, so one host path and tag scheme serves both. Unlike `npm init`, which
> runs the package's code, `hd new` runs nothing: a template is untrusted
> code. Links keep agent-skill layouts usable without changing dependency tree hashes.
> Renaming the package is the one edit, since other placeholders would
> need a template language.

## REPL

```sh
cd shop/src/billing
hd                # use self.util names shop/src/util.hd
echo 'println(1 + 2)' | hd    # prints 3
```

1. r[cli.repl.open.terminal] `hd` with no arguments opens the REPL when standard input is a terminal.
2. r[cli.stdin.program] When standard input is not a terminal, `hd` with no arguments runs all of it as a [single-file program](../lang/10-modules.md#single-file-programs), as `python` does. This holds in every mode.
3. r[cli.repl.package.lib] In package mode, the session acts as code inside `src/lib.hd`, wherever in the package it starts. It sees the private declarations of `src/lib.hd`, and `use self.util` names `src/util.hd`.
4. r[cli.repl.package.dependencies] In package mode, the session may use the package's dependencies and its dev dependencies.
5. r[cli.repl.package.no-lib] In a package without `src/lib.hd`, the session may still use the public declarations of the package's modules through `self`, as `src/main.hd` does. It may also use the package's dependencies, its dev dependencies, and `std`.
6. r[cli.repl.package.no-lib.main] `src/main.hd` itself stays unusable from the session, as it is from every module by [`module.path.main-no-use`](../lang/10-modules.md#r-module.path.main-no-use).
7. r[cli.repl.uses.other] Apart from the declarations of `src/lib.hd`, names reach the session only through its `use` declarations.
8. r[cli.repl.outside] Outside any package, the session may use only `std`.
9. r[cli.repl.input-types] Each input of a session is checked on its own, by [Open Literal Width](../lang/04-type-system.md#open-literal-width). A later input never changes the type of an earlier input's binding.
10. r[cli.repl.host.default-profile] A session runs its inputs under the [default profile](#r-cli.host.default-profile), as `hd FILE` does, so an input may call each host capability trait that the profile binds.
11. r[cli.repl.input.driver] An input's top level is a suspension driver context, as `main!`'s body is, so an input may make bang calls. Its row is inferred under the default profile.
12. r[cli.repl.host.cwd] A session's relative paths resolve from the working directory of the `hd` command.
13. r[cli.repl.host.args] In a session, `Args` gives an empty program name and no program arguments.
14. r[cli.repl.host.once] Each input's host calls happen once, when the input runs. A later input never repeats an earlier input's file writes, reads, clock readings, or random draws.
15. r[cli.repl.value] The REPL shows an expression input's value as [`dbg`](../lang/10-modules.md#debug-values) prints it, then ` : ` and its type, as in `[3, 6] : List[usize]`. So a value of a type without `Display` or `Debug` shows too. An expression input is an input whose only top-level item is an expression statement that binds nothing. The REPL shows no value line when that expression's type is `void` or `never`.
16. r[cli.repl.value.stream] The REPL writes the value line to standard output, after the input's own output and its `dbg` lines.
17. r[cli.repl.panic] When an input panics, the REPL reports the panic, and the session continues with the next input.
18. r[cli.repl.panic.binding] An input that panics adds no binding to the session.
19. r[cli.repl.panic.mutations] Changes that the input made before the panic, to values that earlier inputs bound, remain. So do its host calls, by [`cli.repl.host.once`](#r-cli.repl.host.once).
20. r[cli.repl.panic.declarations] An input that panics adds no declaration to the session either.
21. r[cli.repl.warnings] A warning that arrives while the REPL edits a line, such as one from building what Tab completes, is never written into that line. The REPL holds it and writes it to standard error once the line is read.

```sh
hd> let mut log: List[string] = []
hd> fn record_then_read(entries: &mut List[string]) -> string:
...     entries.push("started")
...     entries[5]
hd> line := record_then_read(&mut log)   # panics with index-out-of-bounds; binds no line
hd> log                                  # the push remains
["started"] : List[string]
```

> **Note.** The panic ends only the input that raised it, by
> [`flow.panic.poison`](../lang/06-control-flow.md#r-flow.panic.poison).
> The values of earlier inputs live on in the session.

```sh
hd> use std.time.{now}
hd> started := now()          # reads the system clock once
hd> use std.path.{Path}
hd> use std.fs.{read_text}
hd> read_text!(Path("notes.txt"))   # reads ./notes.txt
```

> **Note.** An input such as `x := 21` has no signed literal, so `x`
> is a `usize`. A session that shows types then shows `x * 2` as a
> `usize`. `y := -21` is an `i32`, by
> [`types.literal.local.default`](../lang/04-type-system.md#r-types.literal.local.default).

> **Why.** An agent that pipes code into `hd` gets a run, not a prompt
> that waits for a terminal.

> **Why.** A session is where a call is tried before a program makes it,
> so it binds what `hd FILE` binds. Python's REPL likewise reads files and
> the clock, with an empty `sys.argv[0]`.

### Redefinition

```sh
hd> rate := +3
hd> fn price(n: i32) -> i32: n * rate          # reads an earlier input's binding
hd> fn total() -> i32: price(+2)
hd> total()
6 : i32
hd> fn price(n: i32) -> i32: n * rate + 1      # error: duplicate-binding, price is already declared
hd> let count = +1
hd> count = count + 1                          # a `let` binding is assigned, not declared again
```

1. r[cli.repl.declarations.bindings] A declaration in an input may read and use the top-level bindings of earlier inputs.
2. r[cli.repl.redeclare.binding] An input must not declare a function or top-level binding whose name an earlier input of the session declared. Error: `duplicate-binding`.
3. r[cli.repl.redeclare.type] An input must not declare a type, trait, or type alias whose name an earlier input of the session declared. Error: `duplicate-type`.
4. r[cli.repl.redefine.impl] An implementation in an input that overlaps an implementation of an earlier input is an error, as in one module. Error: `overlapping-impl`.

> **Note.** To change a declaration, edit it in a file and start a new
> session, or give the new declaration another name. An input that
> panicked declared nothing, by
> [`cli.repl.panic.binding`](#r-cli.repl.panic.binding), so its names stay
> free.

> **Note.** An implementation of `Debug` added after a value of its type
> was shown does not change how later values of that type show. A type
> not yet shown uses it.

> **Why.** A session is one scope, as a module is, so a name means one
> declaration. Shadowing would leave earlier items and values tied to a
> declaration that can no longer be named. A value of an old `Point` would
> fail against the new `Point`, and the old type would keep its
> implementations.

### Interrupting An Input

In a terminal, press Ctrl-C while this input is running.

```console
hd> while true: pass
```

1. r[cli.repl.cancel] Interrupting an input, as Ctrl-C does, while it waits on the host cancels it by [`req.cancel.steps`](../lang/11-requirements-and-suspension.md#r-req.cancel.steps). It then ends as a panicking input does.
2. r[cli.repl.stop] Interrupting an input while it computes stops it. The same panic rules apply as in [`cli.repl.cancel`](#r-cli.repl.cancel).

> **Note.** "Ends as a panicking input does" means
> [`cli.repl.panic.binding`](#r-cli.repl.panic.binding),
> [`cli.repl.panic.declarations`](#r-cli.repl.panic.declarations), and
> [`cli.repl.panic.mutations`](#r-cli.repl.panic.mutations) apply: the
> input adds nothing, and its earlier changes and host calls remain. On
> `native`, interrupting an input rolls back its partial in-memory
> mutations by replaying prior inputs from the host-call journal.

### Commands

```console
hd> :help
hd> :quit
```

1. r[cli.repl.command] An input that starts with `:` is a REPL command, not hd code.
2. r[cli.repl.command.help] `:help` lists the commands.
3. r[cli.repl.command.quit] `:quit`, `:q` and `:exit` end the session, as end of input at an empty prompt does.
4. r[cli.repl.command.reload] `:reload` reads the package's files again and rebuilds the session by [`cli.repl.rebuild`](#r-cli.repl.rebuild).
5. r[cli.repl.command.doc] `:doc EXPR` prints the hover for the last identifier in EXPR (`cli.lsp.hover`). If there is no identifier or its hover is `null`, it prints `no documentation for EXPR` with EXPR as typed. The command neither runs EXPR nor adds it to the session.

### Rebuilding A Session

Replaying this input during reload does not print the line again.

```console
hd> println("once")
hd> :reload
```

1. r[cli.repl.rebuild] An implementation may rebuild a session by running its inputs again in order. Each host call's result comes from a record of the first run. A rebuild repeats no host call.
2. r[cli.repl.rebuild.prefix] A rebuild keeps the longest prefix of inputs that still check and make the same host calls as before. The first input that does not, and every later input, is dropped, and the REPL reports the first one.
3. r[cli.repl.rebuild.stopped] A rebuild skips an input that was stopped, so that input's changes to earlier values may be lost. The REPL reports each stopped input that a rebuild skipped.
4. r[cli.repl.checkpoint.continue] When the active host-call record exceeds its limit, the REPL checkpoints completed inputs and continues accepting inputs.
5. r[cli.repl.checkpoint.initialized] Later inputs import the checkpoint's initialized bindings and code without executing the checkpointed inputs again.
6. r[cli.repl.checkpoint.effects] Creating or restoring a checkpoint repeats no host call.
7. r[cli.repl.checkpoint.history] The REPL retains the recorded host results needed to rebuild checkpointed inputs by [`cli.repl.rebuild.prefix`](#r-cli.repl.rebuild.prefix).

> **Note.** Native sessions run on 64-bit OS memory with 64-bit `usize`.
> On interruption, a native session drops its OS segments and replays its
> recorded journal. A browser session rebuilds after Stop, and any session
> rebuilds after its package's files change. A stopped input has no record
> mark, so replaying it could differ or never end.

### Session Scripts

```sh
hd --repl --engine native session.in
```

1. r[cli.repl.script] `hd --repl FILE` runs a REPL session without a terminal. It reads the session's inputs from FILE, a UTF-8 text file, and ends the session at the end of FILE or at `:quit`. The session starts in the package around the working directory, as `hd` does on a terminal.
2. r[cli.repl.script.lines] Each line of FILE, without its LF or CRLF line end, is one line typed at the prompt. So a line that continues an input, and the empty line that ends a block, are lines of FILE.
3. r[cli.repl.script.echo] Before the session runs a line it has read, it writes the prompt, one space, and the line to standard output, then LF. The prompt is `hd>` for the first line of an input and `...` for each line that continues it. An empty line shows its prompt alone. Standard output is then the session's transcript.
4. r[cli.repl.script.output] Everything else the session writes goes where a terminal session sends it, by [`cli.repl.value.stream`](#r-cli.repl.value.stream) and [`cli.dbg.repl`](#r-cli.dbg.repl). This follows the echo of the line that started the input.
5. r[cli.repl.script.exit] The command exits 0 when the session ends, whether or not an input panicked or was rejected. A FILE that cannot be read, or a session scope that cannot load, is [`cli.exit.hd-failure`](#r-cli.exit.hd-failure).
6. r[cli.repl.script.engine] `hd --repl` takes `--engine NAME`, as `hd run` does by [`cli.engine.flag.commands`](#r-cli.engine.flag.commands), and [`cli.engine.select`](#r-cli.engine.select) picks the engine. As an exception, with neither `--engine` nor `HD_ENGINE` the session runs on the engine of the terminal REPL. An engine that cannot run a session is refused as [`cli.engine.unknown`](#r-cli.engine.unknown) says.

> **Note.** A script is how a [conformance CLI case](../conformance/README.md#session-cases)
> tests the session rules. A case runs `hd` with a closed standard
> input and so cannot hold a terminal.

> **Why.** An `hd` with piped standard input runs a program by
> [`cli.stdin.program`](#r-cli.stdin.program), so a session needs its own
> way to read inputs from a file. Echoing each line after its prompt makes
> standard output read as a terminal session does.

## Language Server

`hd lsp` is the language server an editor starts: it reads Language Server
Protocol messages on standard input and writes its own on standard output.
It answers hover and go-to-definition from the compiler's own analysis of
the documents being edited, saved or not.

```sh
hd lsp           # an editor starts it and speaks LSP 3.17 over its pipes
hd lsp --stdio   # the same; editor clients pass the transport's name
```

1. r[cli.lsp.command] `hd lsp` runs a language server for the Language Server Protocol, version 3.17, over standard input and output. It takes `--stdio`, which names that transport, and no other option or operand.
2. r[cli.lsp.transport.framing] Each message, in either direction, is a header and then a JSON-RPC 2.0 body in UTF-8. The header is `Name: value` lines, each ended by CR LF, then an empty line. It must hold `Content-Length`, the body's size in bytes.
3. r[cli.lsp.transport.error] A body that is not JSON is answered with error code -32700 and id `null`, and the server ends with status 1.
4. r[cli.lsp.lifecycle.initialize] The first request must be `initialize`. Any other request before it is answered with error code -32002, and a notification before it is ignored. A second `initialize` is answered with -32600.
5. r[cli.lsp.lifecycle.capabilities] The `initialize` result names the `positionEncoding` the session uses, `textDocumentSync` with `openClose` true and `change` 2 (incremental). It sets `hoverProvider`, `definitionProvider`, `referencesProvider` and `documentFormattingProvider` to true. It includes `completionProvider` with the trigger character `.` and `resolveProvider` true. Its `serverInfo` has the name `hd` and the version `hd --version` prints.
6. r[cli.lsp.lifecycle.shutdown] `shutdown` is answered with the result `null`. Every request after it is answered with error code -32600.
7. r[cli.lsp.lifecycle.exit] The `exit` notification ends the server, with status 0 after a `shutdown` and status 1 before one. The end of standard input ends it the same way.
8. r[cli.lsp.unknown] A request for a method the server does not support is answered with error code -32601. A request whose `params` do not fit its method gets -32602. A notification it does not support is ignored.
9. r[cli.lsp.position] A position's line counts LF line ends from 0. Its character counts units of the session's position encoding from the line's start. The server takes UTF-8 when the client's `general.positionEncodings` offers it, else UTF-32 when offered, else UTF-16.
10. r[cli.lsp.documents] `textDocument/didOpen`, `didChange` and `didClose` maintain open documents. Analysis uses open documents instead of disk files, including unsaved edits and new documents. It reads unfinished lines as written. Analysis tolerates an unclosed delimiter and a missing member name after `.` at line end or before a closer. With only these parse errors, checking skips the item (`grammar.recovery.item`). Analysis closes the delimiter at scope end (`grammar.recovery.unclosed`) and reads `p.` as `p`. Hover, definition, references and completion still work inside the item without reporting diagnostics.
11. r[cli.lsp.project] A document's project is what `hd check FILE` checks for it: its package, or the document alone as a single-file program. Hover, definition, references and completion analyze the project as `hd check` does with each of its open documents as FILE when the request comes. An edit alone analyzes nothing.
12. r[cli.lsp.project.error] If the project cannot load, hover, definition, references and completion return error code -32803 with the first load error as the message.
13. r[cli.lsp.hover] `textDocument/hover` at a name answers what the name refers to, as Markdown, as the first table below shows. The `range` is the name's. A position at no name, or at a name that refers to nothing, is answered with `null`.
14. r[cli.lsp.definition] `textDocument/definition` at a name answers one location. For modules, return the file's start. Otherwise return the declared name of the referenced item, member or local, including private and standard library names. A name with no declaration in a file, such as a built-in type, is answered with `null`, as is a position at no name.
15. r[cli.lsp.completion] `textDocument/completion` returns an array sorted by `label` (the offered name). See the second table below. Analysis assumes a name at the cursor, so `f(p.` completes like `f(p.x)` (`cli.lsp.documents`). A field's `detail` gives its type. Offer one item per name, except that a field and method sharing a name both appear. A local shadows a same-named item. The client filters by the typed text.

    Items for declarations, methods and fields carry `data`. Given that item, `completionItem/resolve` returns it with `documentation` containing the declaration's Markdown hover text. It returns the item unchanged after a later completion or without `data`.
16. r[cli.lsp.references] `textDocument/references` at a name answers an array of locations, sorted by file and position. Resolve the name as in `cli.lsp.definition`. Include every location naming that item, member, field or local across open and closed package modules. A local's are in its function. The declaration's name is among them only when the request's `includeDeclaration` is true. The position may be at a use or at the declared name. A position at no name, or at a module's name, is answered with `null`.
17. r[cli.lsp.formatting] `textDocument/formatting` formats the open text as `hd fmt` does, without loading the project (`cli.fmt.no-check`). It answers with one edit replacing the whole document, an empty array if unchanged, or `null` for a document that is not open. A syntax error gives error code -32803 with the first syntax diagnostic's message (`cli.fmt.syntax-error`).

| A name that refers to | Its hover |
| --- | --- |
| an item | its signature as `hd doc` prints it, private or not, in an `hd` code block, then its doc comment if it has one |
| a method, field or variant | its own declaration line (a method's signature, a field's `NAME: TYPE`, a variant's `NAME` or `NAME(FIELDS)`) in an `hd` code block, then its doc comment if it has one |
| a parameter or local binding | `let NAME: TYPE` in an `hd` code block |
| an item or member whose source the run did not read | its name, after its module path for an item and after its module path and enum for a variant (`std.core.Option.Some`), then `: TYPE` when it has a value, in an `hd` code block |
| a module | `use PATH` in an `hd` code block |

| At the position | The items | Their `kind` |
| --- | --- | --- |
| after `.` that follows a module's name | the module's public items | 12, value |
| after any other `.` | the fields of the receiver's type that the module sees, through references, and the methods a call on that receiver resolves to here; an open literal's type is the default a method call settles it to (`types.literal.local.method`) | 5, field; 2, method |
| in a `use` path | the next segment of each module path that the written path begins, the root package's written as `pkg` | 9, module |
| anywhere else | the module's items, the names its `use`s and the prelude bind, and the locals bound before the position in a block or function that holds it | 12, value; 9, module; 6, variable |

> **Note.** The server publishes no diagnostics; `hd check` reports them.
> A session is tested as a
> [CLI case](../conformance/README.md#lsp-session-cases) that frames a file
> of messages.

> **Why.** Analysis starts on request, so a burst of edits triggers no analysis by itself.
> Warm analysis checks only changed modules. Each request sees the text the client displays.

## Dependencies

`hd` fetches the packages that a manifest requires from their repositories,
as Go's `go` command does:

```sh
hd add acme/json@2.1.0   # requires github.com/acme/json as json, fetches it, and records its hash
hd check                 # fetches each selected version that the cache lacks
hd update json           # moves json to the newest 2.x release
hd remove json           # deletes json's requirement and tidies hd.sum
hd fetch                 # fetches everything selected, as CI does before going offline
hd clean --cache         # deletes every fetched version; the next command fetches again
```

Source then uses the dependency through its key, as in
`use dep.json.{parse}`.

### Fetching

```sh
hd check    # error: missing-sum-entry, when json has no hd.sum entry
hd fetch    # fetches json and adds its entry
hd check    # works offline from now on
```

1. r[cli.dep.implicit-fetch] Before they compile, `hd check`, `hd build`, `hd run`, and `hd test` select the package's dependency versions by [Version Selection](../lang/10-modules.md#version-selection). They fetch each version they need that the [cache](#cache) lacks.
2. r[cli.dep.reached] A command needs every version that a requirement reaches, since selection reads its manifest, by [`module.select.reach`](../lang/10-modules.md#r-module.select.reach).
3. r[cli.dep.offline] A command that finds every version it needs in the cache uses no network.
4. r[cli.dep.missing-sum] In those commands, a selected version that has no `hd.sum` entry is an error at its requirement in `hd.toml`. The message names `hd add` and `hd fetch`. Error: `missing-sum-entry`.
5. r[cli.dep.build-records] `hd check`, `hd build`, `hd run`, and `hd test` write only newly downloaded [asset pins](../lang/10-modules.md#r-module.sum.asset-first), never source pins or `hd.toml`.
6. r[cli.dep.verify] A selected version whose tree hash differs from its `hd.sum` entry is an error, by [`module.sum.mismatch`](../lang/10-modules.md#r-module.sum.mismatch). Error: `sum-mismatch`.
7. r[cli.dep.path] A path requirement names the package in its directory, by [`module.path-dep.form`](../lang/10-modules.md#r-module.path-dep.form). It is never fetched, and it has no `hd.sum` entry.
8. r[cli.dep.invalid] A dependency key or requirement that breaks a rule of [Dependency Requirements](../lang/10-modules.md#dependency-requirements), [Host Paths](../lang/10-modules.md#host-paths), or [Versions](../lang/10-modules.md#versions) is an error at its line of `hd.toml`. A requirement that the command is adding has no line yet, so its error has no file or line. Error: `invalid-requirement`.
9. r[cli.dep.no-library] A requirement whose package has no `src/lib.hd` is an error, by [`module.path.no-lib-dependency`](../lang/10-modules.md#r-module.path.no-lib-dependency). Error: `invalid-requirement`.
10. r[cli.dep.missing-sum.manifest] In those commands, a version that a requirement reaches and that has no [manifest line](#r-cli.sum.manifest-line) is an error at its requirement. Selection does not read its manifest. Error: `missing-sum-entry`.
11. r[cli.dep.verify.manifest] A reached version whose manifest hash differs from its manifest line is an error, and selection does not read that manifest. Error: `sum-mismatch`.

> **Why.** `hd.sum` is committed, so the first fetch of a version is the
> one moment its hash is trusted. Only the commands that change
> requirements record a hash; a build only checks one.
> A version that is not selected still decides the selection through its
> manifest, so its manifest is checked too, as Go checks its `/go.mod`
> lines.

### Repositories

1. r[cli.dep.repo-url] `hd` fetches a host path's repository from the URL `https://` followed by its [repository part](../lang/10-modules.md#host-paths). So `github.com/acme/tools/lint` is fetched from `https://github.com/acme/tools`. When the HTTPS fetch fails for any reason, `hd` tries `ssh://git@` followed by the repository part, without prompts. Within one run, a host that answered over SSH is tried over SSH first. `url.<base>.insteadOf` rewrites apply to each URL first. When both URLs fail, one error names both. Error: `fetch-failed`.
2. r[cli.dep.git] `hd` fetches with the system's `git` command, so git's own configuration applies, such as credential helpers, SSH keys, and `url.<base>.insteadOf` rewrites.
3. r[cli.dep.tag] A version's tree is the package's directory in the commit of its tag, by [`module.version.tag`](../lang/10-modules.md#r-module.version.tag) and [`module.version.tag-prefix`](../lang/10-modules.md#r-module.version.tag-prefix).
4. r[cli.dep.no-prompt] Fetching never asks a question. A repository that git cannot reach or read, as a private one without credentials, is an error that names the host path. Error: `fetch-failed`.
5. r[cli.dep.unknown-version] A requirement whose package has no tag for its version is an error, by [`module.version.tag-missing`](../lang/10-modules.md#r-module.version.tag-missing). Error: `unknown-version`.
6. r[cli.dep.no-secret] A message never shows a credential. A user name or password in a URL that git reports is replaced by `***`.
7. r[cli.dep.pseudo] A [pseudo-version](../lang/10-modules.md#r-module.version.pseudo)'s tree is the package's directory in the commit that its `HASH` names. `hd` fetches the repository's branches and tags to find that commit.
8. r[cli.dep.pseudo.unknown] A pseudo-version whose `HASH` names no fetched commit, or whose `TIME` is not that commit's committer time in UTC, is an error, by [`module.version.pseudo-missing`](../lang/10-modules.md#r-module.version.pseudo-missing). Error: `unknown-version`.
9. r[cli.dep.pseudo.base] A pseudo-version's **base tag** is the tag its form names, by the [pseudo-version table](../lang/10-modules.md#r-module.version.pseudo), with the package's tag prefix. The table below lists it.
10. r[cli.dep.pseudo.base.missing] A pseudo-version whose base tag does not exist is an error. Error: `unknown-version`.
11. r[cli.dep.pseudo.base.ancestor] A pseudo-version whose commit does not descend from the commit of its base tag is an error. Error: `unknown-version`.
12. r[cli.dep.pseudo.base.tagged] A pseudo-version whose commit is the base tag's own commit is an error, and its message names the tag's version. Error: `unknown-version`.

| Pseudo-version | Base tag |
| --- | --- |
| `0.0.0-TIME-HASH` | none, so no check applies |
| `X.Y.(Z+1)-0.TIME-HASH` | `vX.Y.Z` |
| `X.Y.Z-PRE.0.TIME-HASH` | `vX.Y.Z-PRE` |

```toml
[dependencies]
lint = "github.com/acme/tools/lint@2.4.1"  # error: unknown-version, with no tag lint/v2.4.1
pdf = "github.com/acme/pdf@0.5.1-0.20260912081500-3f2c9e1a7b6d"  # error: unknown-version, when that commit does not descend from v0.5.0
```

> **Why.** A pseudo-version orders just above its base tag. Without the
> check, a manifest could name a commit as `9.0.1-0.TIME-HASH` and win
> every selection, as Go's
> [pseudo-version check](https://go.dev/ref/mod#pseudo-versions) prevents.
> Any earlier tag on the commit's history may be the base, not only the
> closest, so a tag pushed later never breaks a manifest. `0.0.0-TIME-HASH`
> orders below every release, so it needs no base.

> **Why.** git already knows how to reach a private repository, so `hd`
> stores no credentials, by
> [`module.repo.no-stored-credentials`](../lang/10-modules.md#r-module.repo.no-stored-credentials).
> An `insteadOf` rewrite moves a host to SSH or a mirror without a manifest
> edit.

### Cache

Fetched versions live in one **cache directory** per user:

```sh
hd fetch                     # into ~/.cache/hd/pkg/github.com/acme/json@2.1.0 on Linux
HD_CACHE=/srv/hd hd fetch    # into /srv/hd/pkg/github.com/acme/json@2.1.0
```

| Platform | Cache directory |
| --- | --- |
| Linux and other Unix systems | `$XDG_CACHE_HOME/hd`, or `~/.cache/hd` when `XDG_CACHE_HOME` is unset |
| macOS | `~/Library/Caches/hd` |
| Windows | `%LocalAppData%\hd` |

1. r[cli.cache.directory] The cache directory is the platform's user cache directory followed by `hd`, as the table gives it. When the environment variable `HD_CACHE` is set, it names the cache directory instead.
2. r[cli.cache.entry] A fetched version is stored once, in the directory `pkg/HOST_PATH@VERSION` of the cache directory, such as `~/.cache/hd/pkg/github.com/acme/json@2.1.0`.
3. r[cli.cache.entry.tree] That directory holds the version's tree: its manifest, its source, and its other files.
4. r[cli.cache.shared] Every package of the user shares the cache, so a version is fetched once per machine.
5. r[cli.cache.shared.concurrent] Commands that need one missing version at the same time fetch it once. One fetches it, and the others wait for its entry and use it.
6. r[cli.cache.read-only] `hd` makes an entry read-only once it is written, and never changes it afterwards.
7. r[cli.cache.complete] An entry appears only once it is complete, so an interrupted fetch leaves no partial entry.
8. r[cli.cache.hash] `hd` records an entry's tree hash when it writes the entry. A command that uses a cached entry compares that record with the `hd.sum` entry, by [`cli.dep.verify`](#r-cli.dep.verify).

> **Why.** Go's module cache works the same way. A read-only entry keeps
> an editor's jump to a dependency from changing it in place, and one
> entry per version serves every project.

### hd.sum

`hd.sum` holds a tree line per selected version, and a manifest line per
version whose manifest selection reads. No one edits it by hand:

```
github.com/acme/json@2.0.0/hd.toml h1:x8m2c7S1yR3a4nQpZ0v9LkT6eW5uJbHdFgN1oPq2r3s=
github.com/acme/json@2.1.0 h1:Wk5nB1xKpXz2q8pCw2e1mzXqLhZqS5pDq3K0V2m3s1c=
github.com/acme/json@2.1.0/hd.toml h1:Q3vR8nT2bW7kX1mZ5pL9cJ4sH6dF0gY2aE8uN1oI3qw=
github.com/acme/tools/lint@2.3.0 h1:1y7R7oDpvPj3c9sQm3r3N6cMfJ8pF0Q2b4Lw8d8N3hY=
github.com/acme/tools/lint@2.3.0/hd.toml h1:Zk4mP8sQ1wE6rT3yU9iO2pA5dF7gH0jK1lX4cV6bN8m=
```

Here `lint@2.3.0` requires `json@2.0.0`, and the root requires `json@2.1.0`.
Selection reads the manifest of `json@2.0.0` but selects `2.1.0`.

1. r[cli.sum.line] Each **tree line** of `hd.sum` is a host path, `@`, a version, one space, and the tree hash of that version.
2. r[cli.sum.record-order] The lines are sorted by host path, then by [version order](../lang/10-modules.md#r-module.version.order). A version's tree line precedes its manifest line, then its [asset lines](../lang/10-modules.md#r-module.sum.asset-order). Each line, the last included, ends with a newline.
3. r[cli.sum.tree] A version's tree is every regular file in its package directory at its tag, by [`cli.dep.tag`](#r-cli.dep.tag), or in a pseudo-version's commit, by [`cli.dep.pseudo`](#r-cli.dep.pseudo). A subdirectory that holds its own `hd.toml` is another package, and its files are not part of the tree.
4. r[cli.sum.summary] The tree's summary has one line per file, sorted by path. A line is the file's SHA-256 in lowercase hexadecimal, two spaces, the file's path, and a newline.
5. r[cli.sum.summary.path] That path is relative to the package directory, with `/` between its segments.
6. r[cli.sum.hash] The **tree hash** is `h1:` followed by the Base64 encoding, with padding, of the SHA-256 of the summary.
7. r[cli.sum.keep] No command replaces an entry with a different hash. A tree whose hash differs from its entry is always the error of [`cli.dep.verify`](#r-cli.dep.verify).
8. r[cli.sum.manifest-line] A **manifest line** is a host path, `@`, a version, `/hd.toml`, one space, and the manifest hash of that version. `hd.sum` holds one for each version that selection reads, by [`module.select.reach`](../lang/10-modules.md#r-module.select.reach).
9. r[cli.sum.manifest-hash] A version's **manifest hash** is the tree hash, by [`cli.sum.hash`](#r-cli.sum.hash), of a tree that holds only the version's `hd.toml`.
10. r[cli.sum.record-kinds] Tree, manifest, and [asset lines](../lang/10-modules.md#r-module.sum.asset-line) are entries of `hd.sum`. [`cli.sum.keep`](#r-cli.sum.keep) holds for a manifest line too, whose mismatch is the error of [`cli.dep.verify.manifest`](#r-cli.dep.verify.manifest).

> **Note.** The tree hash has the form of Go's `h1:` hash, whose paths
> start with the module path. In a tree hash they start at the package
> directory, so a package's hash does not depend on the host path it was
> fetched by.

### Dependency Commands

```sh
hd add acme/json                         # hd.toml gains json = "github.com/acme/json@2.3.0", its newest release
hd add acme/json@2.0.0                   # prints the new line, then: lowered json 2.3.0 -> 2.0.0
hd add --dev acme/fixtures@1.0           # fixtures goes to [dev-dependencies], at its newest 1.0 release
hd add --name json_v1 acme/json@1        # a second key, for the newest 1.x release
hd add ../billing acme/pdf               # two targets: a path requirement and a fetched package
hd update json                           # with a tag v2.4.0, json becomes "github.com/acme/json@2.4.0"
hd update json@main                      # json becomes the pseudo-version of main's head commit
hd remove json                           # json's line and its hd.sum entry go
```

| Command | Effect |
| --- | --- |
| `hd add TARGET[@QUERY]...` | adds a requirement for each [target](#targets), or changes its key's, raising or lowering it, then fetches and records hashes |
| `hd add --dev TARGET[@QUERY]...` | does the same in `[dev-dependencies]` |
| `hd add --name NAME TARGET[@QUERY]` | uses the key NAME in place of the [package's name](#dependency-keys) |
| `hd update` | moves every requirement, dev dependencies too, to the newest release on its compatibility line |
| `hd update NAME` | moves only NAME's requirement |
| `hd update NAME@QUERY` | sets NAME's requirement to the version that the [query](#version-queries) selects |
| `hd remove NAME` | deletes NAME's requirement, from either table |
| `hd fetch` | fetches every selected version that the cache lacks, and records missing hashes |

1. r[cli.dep.add.target] `hd add TARGET[@QUERY]...` sets, for each target, the requirement of its [key](#dependency-keys) in `[dependencies]`. It adds the key when the manifest has none.
2. r[cli.dep.add.check] `hd add` checks the `--name` value and each target by [`cli.dep.invalid`](#r-cli.dep.invalid) before it fetches anything.
3. r[cli.dep.add.lower] `hd add` may set a key's requirement to an earlier version of the same host path, as `go get` does. It then prints that it lowered the requirement, as `lowered json 2.1.0 -> 2.0.0`.
4. r[cli.dep.add.lower.selection] A lowered requirement is still a minimum. Selection keeps a later version when another reached manifest, such as another member's, requires one, by [`module.select.largest`](../lang/10-modules.md#r-module.select.largest).
5. r[cli.dep.add.dev] `hd add --dev TARGET[@QUERY]...` sets the requirements in `[dev-dependencies]` instead, as [`cli.dep.add.target`](#r-cli.dep.add.target) does for `[dependencies]`. The other rules of `hd add` hold for it.
6. r[cli.dep.add.other-table] When a target's key is in the other table, `hd add` is an error. It reports `` NAME is in [dependencies]; run `hd remove NAME` first ``, or names `[dev-dependencies]` in the reverse case. It writes nothing, by [`cli.dep.unchanged-on-error`](#r-cli.dep.unchanged-on-error), and fetches nothing when `--name` gives the key.
7. r[cli.dep.add.several] `hd add` with several targets changes the manifest once, for all of them. When one target fails, it writes nothing, by [`cli.dep.unchanged-on-error`](#r-cli.dep.unchanged-on-error).
8. r[cli.dep.add.report] Once it has written the manifest, `hd add` prints one line per target to stdout, in the targets' order. The line is the key's line of `hd.toml`, as `json = "github.com/acme/json@2.3.0"`.
9. r[cli.dep.add.report.pseudo] For a pseudo-version, the line ends with a comment that names the commit and says it has no version tag, as `# commit 3f2c9e1a7b6d has no version tag`.
10. r[cli.dep.add.report.order] The line of [`cli.dep.add.lower`](#r-cli.dep.add.lower) follows its target's line. With `--format json`, `hd add` prints none of these lines, by [`cli.json.lines.build`](#r-cli.json.lines.build).
11. r[cli.dep.select] After it changes the manifest, `hd add`, `hd update`, or `hd remove` selects versions again and fetches each version it needs that the cache lacks.
12. r[cli.dep.tidy-assets] It writes `hd.sum` with selected tree lines, reached manifest lines, and existing asset lines for selected versions, including other targets. A version's existing entry is kept, by [`cli.sum.keep`](#r-cli.sum.keep).
13. r[cli.dep.update] `hd update` moves each dependency requirement of the manifest to the newest release tag on its [compatibility line](../lang/10-modules.md#r-module.version.line). `hd update NAME` moves only NAME's requirement.
14. r[cli.dep.update.release] The newest release is the greatest tagged version without a pre-release suffix. A requirement already at or above it keeps its version.
15. r[cli.dep.update.network] `hd update` lists the tags of each repository it moves, so it uses the network even when the cache holds every version.
16. r[cli.dep.update.dev] `hd update` moves the requirements of `[dev-dependencies]` as it moves those of `[dependencies]`, and `hd update NAME` finds NAME in either table. A NAME that is no key of either table is an error.
17. r[cli.dep.update.query] `hd update NAME@QUERY` sets NAME's requirement to the version that QUERY selects on its host path, by [Version Queries](#version-queries). It may raise or lower the requirement, as `hd add` does by [`cli.dep.add.lower`](#r-cli.dep.add.lower).
18. r[cli.dep.update.query.path] `hd update NAME@QUERY` is an error when NAME holds a path requirement. Error: `invalid-requirement`.
19. r[cli.dep.remove] `hd remove NAME` deletes the key NAME from `[dependencies]` or `[dev-dependencies]`. Removal fails if neither table contains NAME.
20. r[cli.dep.fetch-assets] `hd fetch` fetches every version that selection needs and the cache lacks. It adds missing source and manifest lines, prepares granted native assets, and records their first-download pins without replacing existing entries.
21. r[cli.dep.edit.empty-table] When an edit deletes a dependency table's last key, it deletes that `[dependencies]` or `[dev-dependencies]` header line too.
22. r[cli.dep.unchanged-on-error] When a dependency command reports an error, it writes neither `hd.toml` nor `hd.sum`.
23. r[cli.dep.edit] A dependency command edits `hd.toml` line by line, so its comments and its other lines stay as they are.
24. r[cli.dep.package-only] The dependency commands work on the package of [package mode](#package-mode). Outside any package, each is an error whose message suggests `hd new`.
25. r[cli.dep.no-question] No dependency command asks a question.
26. r[cli.dep.no-code] No dependency command runs code from a dependency. It reads only git's data and the files of the trees it fetches, such as their `hd.toml`.
27. r[cli.dep.workspace-fetch] In [workspace mode](#workspace-mode), `hd fetch` works on the whole workspace. It fetches what the workspace's selection needs, and adds the missing lines to its `hd.sum`, by [`cli.dep.fetch-assets`](#r-cli.dep.fetch-assets).
28. r[cli.dep.workspace-member-only] In workspace mode, `hd add`, `hd update`, and `hd remove` are errors whose message suggests running them in a member's directory.
29. r[cli.dep.dev-selected] Selection reads the package's dev dependencies in every command, by [`module.select.dev-dependencies`](../lang/10-modules.md#r-module.select.dev-dependencies). So `hd build`, `hd check`, and `hd run` fetch them and need their `hd.sum` entries, although only test code and tasks may use them.
30. r[cli.dep.dev-use.remove-first] Code that is not test code and uses a dev dependency is an error, by [`module.test.non-test-use.dev-dependency`](../lang/10-modules.md#r-module.test.non-test-use.dev-dependency). Its message says to run `hd remove NAME` first, then `hd add --name NAME TARGET`, to put the key in `[dependencies]`. Error: `test-only-use`.

> **Note.** A query may move a requirement to another compatibility line,
> as `hd update json@latest` does when json has a newer major release.
> `hd update NAME` without a query stays on the requirement's line.

> **Why.** An agent adds a dependency with one command and gets a
> manifest, a fetched tree, and a hash that agree. CI runs `hd fetch` once,
> at the workspace root too, and every later command works offline. A
> requirement lives in one member's manifest, so a command that edits one
> runs in that member.

> **Why.** The same key in both tables would be a collision. `hd add`
> refuses to choose whether changing tables was intentional; the explicit
> `hd remove` first makes that choice visible.

> **Why.** Lowering a minimum is safe under minimal version selection, so
> `hd add` does it as Go's `go get x@older` does. It says so, since a
> lowered line is easy to miss in a diff.

> **Why.** Several targets either all land or none do, so a failed command
> leaves nothing to clean up. The printed line shows what `hd add` chose
> for a target the user wrote without a version or a key. Adding a package
> runs none of its code, unlike an npm install script or a Cargo build
> script. Thus reviewing a dependency can wait until it is used.

#### Targets

A target names the package that `hd add` requires, in one of four
forms:

| Target | Requirement | Example |
| --- | --- | --- |
| `.`, `..`, a path that starts with `./` or `../`, or an absolute path | a [path requirement](../lang/10-modules.md#r-module.path-dep.form) on that directory | `../billing` is `{ path = "../billing" }` |
| a repository URL, of the table below | the repository's host path | `https://github.com/acme/json.git` is `github.com/acme/json` |
| a host path, whose first segment holds a dot | that [host path](../lang/10-modules.md#host-paths) | `git.example.com/shop/billing.git` |
| `OWNER/REPO[/DIR...]`, whose first segment holds no dot | the host path `github.com/OWNER/REPO[/DIR...]` | `acme/tools/lint` is `github.com/acme/tools/lint` |

| Repository URL | Host path |
| --- | --- |
| `https://HOST/PATH` | `HOST/PATH` |
| `ssh://git@HOST/PATH` | `HOST/PATH` |
| `git@HOST:PATH` | `HOST/PATH` |

1. r[cli.dep.target.order] A target takes the first form of the table above that it matches.
2. r[cli.dep.target.split] A target word splits at its first `@` that is not the `git@` of a repository URL. The text after it is the QUERY.
3. r[cli.dep.target.path] A path target is relative to the working directory. `hd add` writes the path relative to the manifest's directory, with `/` between its segments.
4. r[cli.dep.target.path.no-query] A path target with a QUERY, such as `../billing@1.0.0`, is an error. Error: `invalid-requirement`.
5. r[cli.dep.target.self] A path target that names the package's own directory is an error. Error: `invalid-requirement`.
6. r[cli.dep.target.url] A repository URL names a repository, and its target names the package at the repository's root.
7. r[cli.dep.target.url.git-suffix] On `github.com`, a `.git` at the end of the URL is dropped. On any other host, the last segment gains `.git` when it lacks one, by [`module.repo.git-suffix`](../lang/10-modules.md#r-module.repo.git-suffix).
8. r[cli.dep.target.github] A target whose first segment holds no dot names a `github.com` host path without its host. So `acme/json` is `github.com/acme/json`.
9. r[cli.dep.target.github.only] `github.com` is the only host that a target may leave out, and no setting names another. A target on any other host is written in full.
10. r[cli.dep.target.no-manifest] A fetched target whose directory holds no `hd.toml` in the selected commit is an error. Its message lists each directory below it that holds an `hd.toml`, as `found packages at cli/, core/`. Error: `invalid-requirement`.

```sh
hd add acme/json                                # github.com/acme/json
hd add git@github.com:acme/json.git@2.1.0       # github.com/acme/json, at 2.1.0
hd add https://git.example.com/shop/billing     # git.example.com/shop/billing.git
hd add gitlab.com/acme/json.git                 # any other host is written in full
hd add acme/tools                               # error: invalid-requirement, found packages at cli/, core/
hd add .                                        # error: invalid-requirement, the package itself
```

> **Why.** Most packages live on `github.com`, so the short form saves
> typing and matches what a repository page shows. A second default host,
> or a setting for one, would make the same target name different packages
> on different machines. A pasted URL works because people copy one.

#### Version Queries

A query says which version of a fetched target `hd add` or
`hd update` requires:

| Query | Selects |
| --- | --- |
| none, or `latest` | the newest release; else the newest pre-release; else the pseudo-version of the default branch's head commit |
| `X.Y.Z`, `X.Y.Z-PRE`, or a pseudo-version | that version |
| `X` or `X.Y` | the newest release on that major, or major and minor; else the newest such pre-release |
| a branch name | the pseudo-version of the branch's head commit |
| a commit hash, or a prefix of one | the pseudo-version of that commit |

1. r[cli.dep.query.order] A query takes the first row of the table above that it matches. So `latest` and `2.1` never name a branch.
2. r[cli.dep.query.tags] A query reads only the package's version tags, with its tag prefix, by [`module.version.tag`](../lang/10-modules.md#r-module.version.tag) and [`module.version.tag-prefix`](../lang/10-modules.md#r-module.version.tag-prefix). It ignores every other tag.
3. r[cli.dep.query.latest] No query, or `latest`, selects the newest release: the greatest version without a pre-release suffix.
4. r[cli.dep.query.latest.pre-release] When the package has no release, it selects the greatest pre-release.
5. r[cli.dep.query.latest.untagged] When the package has no version tag, it selects the pseudo-version of the head commit of the repository's default branch.
6. r[cli.dep.query.latest.note] In that case, `hd` prints a note to stderr that suggests tagging a version.
7. r[cli.dep.query.v-prefix] A version or partial version may start with `v`, as `v2.1.0` or `v2`. `hd` drops it, so the manifest holds no `v`, by [`module.dep.requirement-form`](../lang/10-modules.md#r-module.dep.requirement-form).
8. r[cli.dep.query.exact] A version or pseudo-version selects itself. Its tag or commit must exist, by [`cli.dep.unknown-version`](#r-cli.dep.unknown-version) and [`cli.dep.pseudo.unknown`](#r-cli.dep.pseudo.unknown).
9. r[cli.dep.query.partial] A query `X` or `X.Y` selects the greatest release whose major, or major and minor, are those. With no such release, it selects the greatest such pre-release.
10. r[cli.dep.query.revision] Any other query names a branch, or else a commit by its hash or a prefix of it. It selects that commit's [pseudo-version](../lang/10-modules.md#r-module.version.pseudo).
11. r[cli.dep.query.revision.tagged] A commit that carries a version tag selects that tag's version instead, or the greatest one when it carries several.
12. r[cli.dep.query.unknown] A query that selects no version is an error. Error: `unknown-version`.
13. r[cli.dep.query.network] A query other than an exact version lists the repository's tags or branches, so it uses the network. An exact version that the cache holds needs none.
14. r[cli.dep.query.offline] When git cannot reach the repository for such a query, the `fetch-failed` message of [`cli.dep.no-prompt`](#r-cli.dep.no-prompt) also suggests an exact version.

```sh
hd add acme/json              # 2.3.0, with the tags v2.3.0, v2.2.0, and v3.0.0-rc.1
hd add acme/json@v2.2         # 2.2.0, the newest 2.2 release; the v is dropped
hd add acme/beta              # 0.2.0-rc.2, when every tag is a pre-release
hd add acme/pdf               # 0.0.0-20260912081500-3f2c9e1a7b6d, with no version tag, and a note to tag one
hd add acme/json@main         # 2.3.1-0.20261002093000-9a1b2c3d4e5f, a commit on main after v2.3.0
hd add acme/json@9a1b2c3      # the same commit, by a prefix of its hash
hd add acme/tools/lint        # the newest lint/vX.Y.Z tag
hd add acme/json@2.9          # error: unknown-version, with no 2.9 tag
```

> **Why.** These are the queries of Go's `go get`, by its
> [version queries](https://go.dev/ref/mod#version-queries), and `hd`
> follows Go wherever this list is silent. A release is preferred because
> a pre-release may change. A package with no tag still works, since many
> new repositories have none yet, and the note says how to fix it.

#### Dependency Keys

`hd add` takes a target's key from the package's own name unless
`--name` gives one:

```sh
hd add acme/left-pad               # key left_pad, from name = "left-pad" in its hd.toml
hd add --name pad acme/left-pad    # key pad
hd add acme/json acme/json         # error: invalid-requirement, two targets with one key
```

1. r[cli.dep.key.name-flag] `--name NAME` makes NAME the target's key.
2. r[cli.dep.key.name-flag.one] `--name` with more than one target is a usage error.
3. r[cli.dep.key.inferred] Without `--name`, the key is the `name` of the `[package]` table in the target's `hd.toml`, with each `-` replaced by `_`, by [`module.dep.key-name`](../lang/10-modules.md#r-module.dep.key-name).
4. r[cli.dep.key.inferred.invalid] An inferred key that source could not write as `dep.NAME`, as `9tools`, is an error whose message suggests `--name`. Error: `invalid-requirement`.
5. r[cli.dep.key.same] When the key already holds a requirement on the target's host path, or a path requirement on its directory, `hd add` changes that requirement. Its version may rise or fall, also to another compatibility line.
6. r[cli.dep.key.clash] A key that holds a requirement on another host path or directory, or that two targets share, is an error whose message suggests `--name`. Error: `invalid-requirement`.
7. r[cli.dep.key.clash.other-table] When an inferred key is in the other table, the message of [`cli.dep.add.other-table`](#r-cli.dep.add.other-table) also suggests `--name`.

> **Why.** A package's manifest already says what it is called, so the key
> needs no typing, and the `-` rule is the one source uses. A key that
> already names another package is never replaced silently: `--name`
> picks a free key, and `hd remove` makes a replacement explicit.

See also: [Package Manifest](../lang/10-modules.md#package-manifest),
[Integrity](../lang/10-modules.md#integrity),
[Machine Output](#machine-output), [Exit Status](#exit-status).

### Cleaning

`hd clean` removes what `hd` generated, and never source or a manifest:

```sh
hd clean           # removes build/ of the package, as cargo clean does
hd clean --cache   # removes every cached dependency version and compiled entry, as go clean -modcache does
```

| Command | Removes |
| --- | --- |
| `hd clean` | the [build directory](#r-cli.build.directory) of the package, or of each member in workspace mode |
| `hd clean --cache` | the fetched versions of the [cache](#cache), and the [compiled cache](#compiled-cache) |

1. r[cli.clean.build] `hd clean` without `--cache` removes the build directory of the package, and prints `removed build`. It removes nothing else: not `hd.toml`, `hd.sum`, source, or the cache.
2. r[cli.clean.build.none] When the package has no build directory, `hd clean` prints `nothing to clean` and succeeds.
3. r[cli.clean.build.workspace] In [workspace mode](#workspace-mode), `hd clean` removes the build directory of every member, and prints `removed DIR/build` for each, with DIR relative to the workspace root. It takes no `-p`.
4. r[cli.clean.build.package-only] Outside any package, `hd clean` without `--cache` is an error whose message suggests `hd new` and `hd clean --cache`.
5. r[cli.clean.cache] `hd clean --cache` removes the fetched versions from the cache directory of [`cli.cache.directory`](#r-cli.cache.directory), and touches no build directory. It works inside a package, in a workspace, and outside any package, and it reads no manifest.
6. r[cli.clean.cache.writable] The entries are read-only, by [`cli.cache.read-only`](#r-cli.cache.read-only), so `hd clean --cache` makes each directory writable before it removes it.
7. r[cli.clean.cache.owned-entries] `hd clean --cache` removes only the entries `pkg`, `hash`, `links`, `lock`, `obj`, `native`, `tmp`, `doc`, and `selfhost` of the cache directory, and the cache directory itself stays. It never follows a symbolic link out of the cache directory.
8. r[cli.clean.cache.unowned-entry] `hd clean --cache` rejects the file system root, the user's home directory and non-directories as resolved cache paths. It removes nothing in these cases. It is the same error when the directory holds any entry other than those of [`cli.clean.cache.owned-entries`](#r-cli.clean.cache.owned-entries). Such a directory is no `hd` cache. A relative `HD_CACHE` resolves against the working directory.
9. r[cli.clean.cache.compiled] `hd clean --cache` also removes every entry of the [compiled cache](#compiled-cache), whatever its size.
10. r[cli.clean.cache.output] `hd clean --cache` prints `removed HOST_PATH@VERSION` for each version it removes, then `removed N versions from DIR`. A missing or empty cache directory prints `the cache DIR is empty` and succeeds.
11. r[cli.clean.cache.refetch] `hd clean --cache` changes no `hd.toml` or `hd.sum`. The next command that needs a removed version fetches it again, by [`cli.dep.implicit-fetch`](#r-cli.dep.implicit-fetch).
12. r[cli.clean.exit] `hd clean` exits with status 0 when it succeeds, also when it removes nothing, and with status 101 when it reports an error, by [`cli.exit.hd-failure`](#r-cli.exit.hd-failure).
13. r[cli.clean.no-question] `hd clean` takes no operand and asks no question.

```sh
HD_CACHE=/ hd clean --cache            # error: the file system root is no hd cache
HD_CACHE=~/Documents hd clean --cache  # error: it holds entries that are not hd's
```

> **Why.** A command that deletes a user-chosen directory must not be
> able to delete the wrong one. The layout check keeps a mistyped
> `HD_CACHE` from erasing a home directory or a project.

See also: [Cache](#cache), [Build Profiles](#build-profiles).

## Compiled Cache

`hd` keeps what it computes, such as checked modules and compiled code,
in the cache directory, so a later command reuses it:

```sh
hd check                         # fills ~/.cache/hd/obj on Linux
hd check                         # in another worktree of the same commit: reuses those entries
HD_CACHE_MAX_SIZE=2G hd test     # evicts down to 2 GiB when the cache grows past it
hd cache gc                      # evicts now, and prints the size before and after
```

1. r[cli.cache.obj] `hd` stores its **compiled entries** in the directory `obj` of the [cache directory](command-line.md#r-cli.cache.directory). Every package and worktree of the user shares them.
2. r[cli.cache.obj.derived] A compiled entry holds only derived data. Removing one changes no command's result, only how long the command takes.
3. r[cli.cache.obj.cap] The compiled entries have a size cap of 10 GiB. The environment variable `HD_CACHE_MAX_SIZE` sets another cap, as a SIZE of [Program Limits](#program-limits).
4. r[cli.cache.obj.evict] A command exceeding the compiled entry cap evicts entries before exiting. It evicts the least recently used first until the rest fit within 90% of the cap. Entries stored together leave together. Unknown sizes or failure to reach the cap trigger full background eviction without waiting. Full eviction follows the same order and 90% target. It runs at most hourly unless the cap has decreased since the last full eviction.
5. r[cli.cache.obj.evict.scope] Eviction removes only compiled entries, never a fetched version.
6. r[cli.cache.gc] `hd cache gc` runs the full eviction now, after any eviction already running, until the compiled entries are within the cap. It prints their size before and after.
7. r[cli.cache.gc.anywhere] `hd cache gc` works inside a package, in a workspace, and outside any package, and it reads no manifest.

> **Why.** Keys are content hashes, so worktrees on one commit share
> every entry. A cap with least-recently-used eviction keeps a long-lived
> machine from filling its disk, as Go's build cache does.

See also: [Cache](#cache), [Cleaning](#cleaning).

## Package Tooling

A manifest key that no rule gives a meaning is an error on load for every command:

```toml
[package]
name = "shop"
version = "1.0.0"   # error: unknown-manifest-key, since a tag is the version
```

| Table | Keys with a meaning |
| --- | --- |
| `[package]` | `name`, `hd`, `repository` |
| `[build]` | `target` (`"native"`, `"wasm32"`, or `"wasm64"`), by [Wasm Targets](#wasm-targets) |
| `[[doc.link]]` | `name`, `url` |
| `[source]` | `root` |
| `[host]` | package-relative host trait paths mapped to provider files |
| `[[executable]]` | `name`, `module` |
| `[dependencies]`, `[dev-dependencies]` | every key, each a [dependency requirement](../lang/10-modules.md#dependency-requirements) |
| `[workspace]` | `members`, `exclude` |
| `[toolchain]` | `pin` |
| `[lint]` | `allow`, `warn`, `deny`, by [Linting](#linting) |

1. r[cli.manifest.unknown-key.error] Every command rejects a table or key of `hd.toml` that the table above does not list, at its line. Error: `unknown-manifest-key`.
2. r[cli.manifest.known-key] A listed key whose value breaks the rule that gives it a meaning stays an error.
3. r[cli.manifest.invalid] An error in the content of `hd.toml` for which no other rule names a code is an error at its line in `hd.toml`. Error: `invalid-manifest`.
4. r[cli.manifest.invalid.cases] These errors include a bad key or value of [Capability Grants](#capability-grants), an `[[executable]]` table without a string `name` and `module`. They also include a `[source] root` that is no source root. They also include a package that its workspace manifest neither lists nor excludes.
5. r[cli.manifest.invalid.unlisted] For the unlisted package, the diagnostic's file is the workspace manifest. Its line is that of the manifest's `members` key, or of its `[workspace]` header when it has no `members`.
6. r[cli.manifest.invalid.syntax] A TOML syntax error in `hd.toml` is also an `invalid-manifest` error, at the line and column where the syntax error starts.
7. r[cli.manifest.toolchain-keys] `[package] hd` is the minimum toolchain version of [`module.toolchain.minimum`](../lang/10-modules.md#r-module.toolchain.minimum), and `[toolchain] pin` is the exact version of [`module.toolchain.pin`](../lang/10-modules.md#r-module.toolchain.pin). Each is a version string.
8. r[cli.manifest.repository] `[package] repository` is the package's own [host path](../lang/10-modules.md#host-paths), as `github.com/acme/tools/lint`, which the documentation's [top bar](#r-cli.doc.top-bar) links to. A value that is no host path is an `invalid-manifest` error.
9. r[cli.manifest.doc-link] Each `[[doc.link]]` table adds a link to the documentation's [top bar](#r-cli.doc.top-bar), in file order: `name` is its text and `url` its address. A table without a string `name`, or whose `url` does not start with `https://` or `http://`, is an `invalid-manifest` error.
10. r[cli.tooling.package-schema] The complete `hd.toml` schema belongs to package tooling. [Dependencies](#dependencies) defines the `hd.sum` format and the commands that fetch, add, and upgrade dependencies.
11. r[cli.tooling.package-later] Compatibility checks at release and upgrade, vendoring, and local-path patches are package tooling that this chapter does not define.

See also: [Package Manifest](../lang/10-modules.md#package-manifest),
[Workspaces](../lang/10-modules.md#workspaces),
[Test Modules](../lang/10-modules.md#test-modules).


### Package Host Declarations

The SDK maps each owned host trait to its provider file, or to a C
library and a provider file:

```toml
[host]
"server.HttpServer" = "providers/http.mjs"
"ui.Surface" = "providers/ui.mjs"
"db.Sqlite" = { c = "hd_sqlite", js = "providers/sqlite.mjs" }
```

1. r[cli.host.declaration.map-table] `[host]` must be a table mapping trait paths to provider values, each naming a nonempty provider file or library. Error: `invalid-manifest`.
2. r[cli.host.declaration.kinds] A `[host]` value is a provider-file string, or a table with a `c` library name, a `js` provider file, or both. Error: `invalid-manifest`.
3. r[cli.host.declaration.map-key] Each key must be a package-relative trait path of canonical identifier names separated by dots. Error: `invalid-manifest`.
4. r[cli.host.declaration.map-unique] Each trait path must occur at most once in the table. Error: `invalid-manifest`.
5. r[cli.host.declaration.mapped] Each key must name a trait declared with `@host` in its owning package. Error: `invalid-manifest`.
6. r[cli.host.declaration.marker-mapped] Each trait marked `@host` must have an entry in its owning package's `[host]` table. Error: `invalid-manifest`.
7. r[cli.host.declaration.map-locations] A source/map mismatch diagnostic identifies the trait and its source and manifest locations.
8. r[cli.host.declaration.mapping-no-consent] A dependency's host mapping does not grant consent to load its provider.
9. r[cli.host.declaration.map-recheck] Changing the host map must recheck source/map agreement even when the source has not changed.
10. r[cli.host.declaration.provider-relative] A provider-file value must be relative to its declaring package. Error: `invalid-manifest`.

### Package Host Bindings

The app consents to load a provider through its root manifest:

```toml
[capabilities]
"dep.server_sdk.server.HttpServer" = true
```

```sh
hd run --engine node
```

1. r[cli.host.package.entry] A package-declared host trait named by `main` belongs to that program's selected runtime profile.
2. r[cli.host.package.provider-hosts] Package host providers run on JavaScript hosts, and on `native` as [native providers](#native-package-providers) that an embedder registers.
3. r[cli.host.package.native-provider-missing] `native` refuses a required package host trait with no registered native provider before guest initialization, naming the package, version and trait. Error: `native-provider-missing`.
4. r[cli.host.package.no-fallback] A host unable to supply a package capability must not substitute another engine or provider.
5. r[cli.host.package.manifest-consent] Loading a required package provider needs an explicit `true` entry for its source trait path in the app's `[capabilities]` table.
6. r[cli.host.package.no-flag-consent] A `--cap` flag cannot replace missing manifest consent for a package provider.
7. r[cli.host.package.invoker] Only the invoker or its trusted adapter loads provider code.
8. r[cli.host.package.consent-preflight] Every required provider and grant must be checked before any selected provider module loads.
9. r[cli.host.package.contract] Provider identity and required method schemas, including suspension and returned handles, must match before guest initialization.
10. r[cli.host.package.missing] A missing provider causes a startup refusal naming the package, version and trait.
11. r[cli.host.package.duplicate] Registering multiple providers for one nominal capability is an error.
12. r[cli.host.package.generated] JS host glue is generated from checked host trait signatures, including value conversion and suspension plumbing.
13. r[cli.host.package.artifact-companion] A build requiring package host bindings writes generated `NAME.host.mjs` beside its executable artifact.
14. r[cli.host.package.no-companion] A build requiring no package host binding emits no companion glue file.
15. r[cli.host.package.completion-forms] A suspending provider method may return a ready value, a Promise, or a pollable operation.
16. r[cli.host.package.block-on-promise] Suppose a synchronous `block_on` waits on a package provider's Promise. It suspends the guest stack with JavaScript Promise Integration (JSPI) until the Promise settles, then resumes it. A host without JSPI fails that call with a message naming the trait and the method. Panic: `host-contract`. Waits on ready values, pollable operations and timers never need JSPI.
17. r[cli.host.package.abort] Aborting a pending method signals cancellation and discards its undelivered result, including any later completion.
18. r[cli.host.package.handle-release] Releasing the last HD reference to a returned handle drops its host binding without implicitly calling resource methods.

19. r[cli.host.package.plain-provider] A provider module default-exports a plain JavaScript object with an own function property for each required method.
20. r[cli.host.package.generated-wrapper] Generated glue wraps plain provider objects with the checked nominal identity and method schemas.
21. r[cli.host.package.provider-containment] Loading refuses a missing provider file or a file whose canonical path leaves its declaring package.
22. r[cli.host.package.prebuilt-manifest] A prebuilt Wasm run requiring package capabilities discovers its app manifest above the Wasm file.
23. r[cli.host.package.prebuilt-no-manifest] A prebuilt Wasm run without that manifest refuses required package capabilities before loading any provider.
24. r[cli.host.package.value-conversion] Generated bindings apply the JavaScript value conversions of [Package Host Traits](../lang/10-modules.md#package-host-traits).
25. r[cli.host.package.context-pending-notify] The method context's `pending(poll, done, abort, finish, subscribe)` factory creates a pollable operation with optional cancellation, delivery and readiness-subscription hooks.
26. r[cli.host.package.poll-nonblocking] A pollable operation's readiness probe must return a boolean without blocking.
27. r[cli.host.package.poll-result] Its result callback runs once when readiness first succeeds.
28. r[cli.host.package.poll-delivery] Its optional delivery hook runs only when the guest takes a valid finish.
29. r[cli.host.package.poll-abort] Aborting an undelivered pollable operation invokes its cancellation hook at most once.
30. r[cli.host.package.poll-abort-signal] Cancellation signals the pending call before invoking its cancellation hook.
31. r[cli.host.package.poll-close] Closing the instance cancels its outstanding pollable operations.
32. r[cli.host.package.synchronous-completion] A non-suspending provider method cannot return a Promise or a pollable operation. Boundary failure: `host-contract`.
33. r[cli.host.package.poll-callback-failure] A pollable operation's callback failure is a host-contract failure. Boundary failure: `host-contract`.
34. r[cli.host.package.context-http] A JavaScript package-provider context exposes a frozen `http` view of its core runtime's resolved Http policy.
35. r[cli.host.package.context-http-coverage] Its `coversHost(host, port)` method tests only the Http capability's written host and port.
36. r[cli.host.package.context-http-helpers] Its `isAsciiUrl(text)` and `writtenHost(text)` methods use the core runtime's URL-validation behavior.
37. r[cli.host.package.context-http-readonly] A provider cannot replace the context's `http` view.
38. r[cli.host.package.context-http-missing] Accessing `context.http` without runtime HTTP policy services fails. Boundary failure: `host-contract`.
39. r[cli.host.package.context-console] A JavaScript package-provider context exposes a frozen `console` view of its core runtime's resolved Console authority.
40. r[cli.host.package.context-console-allows] Its `allows()` method reports whether Console access is granted.
41. r[cli.host.package.context-console-readonly] A provider cannot replace the context's `console` view.
42. r[cli.host.package.context-console-missing] Accessing `context.console` without runtime Console policy services fails. Boundary failure: `host-contract`.
43. r[cli.host.package.context-interface-identity] A JavaScript package-provider method context exposes a frozen `interfaceIdentity` with its checked nominal `package`, `version` and `trait_path` strings.
44. r[cli.host.package.context-interface-identity-checked] This identity comes from the method's guest interface after provider identity and schema validation.
45. r[cli.host.package.context-interface-identity-handle] A handle method's `interfaceIdentity` names its own declared handle interface.
46. r[cli.host.package.context-interface-identity-readonly] A provider cannot replace or delete the context's `interfaceIdentity`.
47. r[cli.host.package.context-interface-identity-binding] Changing generated descriptor metadata after binding preserves an existing method's identity and bound receiver.

48. r[cli.host.package.poll-subscribe] The optional `subscribe(ready)` hook receives a readiness notification function and may return an unsubscribe function.
49. r[cli.host.package.poll-notify] Calling `ready()` schedules the operation's probe before timeout delivery, preserving earliest-readiness ordering and coalescing repeated notifications.
50. r[cli.host.package.poll-notify-consume] A notified probe runs only in a turn that can deliver its result.
51. r[cli.host.package.poll-notify-again] After a probe returns false, a subscribing provider must notify again when readiness changes.
52. r[cli.host.package.poll-unsubscribe] The unsubscribe function runs once when the operation completes, is cancelled, or its instance closes.
53. r[cli.host.package.poll-notify-late] Notifications after completion, cancellation or instance closure are ignored.
54. r[cli.host.package.poll-legacy-sweep] Probe-only operations remain eligible each completion turn, independently of idle retry deadlines.
55. r[cli.host.package.poll-legacy-cost] Legacy scheduling costs O(p log(p+r+t+1)) per turn, for p probe-only operations, r queued completions and t timers.
56. r[cli.host.package.poll-notify-cost] Notified-operation scheduling costs O(log(r+1)) per change, for r queued completions, independently of unrelated pending notification-backed calls.
57. r[cli.host.package.poll-subscribe-ready] A subscribing provider must notify when already ready at registration, or when readiness becomes true later.

> **Why.** Readiness notifications avoid rescanning every pending operation; probe-only providers retain their existing readiness and race behavior.

> **Why.** Provider JavaScript has its host realm's authority; an HD grant cannot sandbox arbitrary JavaScript imports.
> Root consent makes loading dependency code explicit.

> **Why.** The paired declaration makes host interfaces discoverable without scanning source and keeps the provider's responsibility explicit in both places.

See also: [Package Host Traits](../lang/10-modules.md#package-host-traits).

#### Native Package Providers

A native package provider is Rust code that an application embedding hd's engine registers for a package host trait:

```sh
hd build --engine native --format native
```

1. r[cli.host.package.companion-artifact] A `hd build` that writes a `.native` image requiring package host bindings also writes generated `NAME.host.rs` beside it.
2. r[cli.host.package.native-generated] The Rust companion holds one provider trait per required host interface, its value codecs, and a provider registry. These are generated from the module's checked package host contract.
3. r[cli.host.package.native-deterministic] Building the same module twice writes byte-identical Rust companion text.
4. r[cli.host.package.native-registration] An embedder passes its native providers, by value, in one registry when it instantiates the module.
5. r[cli.host.package.native-library-or-cache] An implementation loads only declared C providers, from their package's committed target library or its [verified release-asset cache](#release-assets).
6. r[cli.host.package.native-cli-binds-c] On `native`, `hd` binds C providers, and refuses a required trait that has neither a C provider nor an embedder's registration, by [`cli.host.package.native-provider-missing`](#r-cli.host.package.native-provider-missing). Its message says that another native provider needs a Rust program that embeds the native host.
7. r[cli.host.package.cli-choice] When neither `--engine` nor a build target is named, the providers of a program's package host traits select its engine. Then `hd run` builds for and runs on [`native`](#r-cli.engine.native) when every required package host trait has a C provider, and on Node otherwise. `HD_ENGINE` and the default engine do not change this choice.
8. r[cli.host.package.native-cli-startup] That choice is made from the module's package host contract before the module loads, and the run never changes engine afterwards, by [`cli.host.package.no-fallback`](#r-cli.host.package.no-fallback).
9. r[cli.host.package.native-cli-named] `hd --engine native` still refuses a module with a required trait that no C provider serves, by [`cli.host.package.native-cli-binds-c`](#r-cli.host.package.native-cli-binds-c).
10. r[cli.host.package.native-cli-no-node] When Node cannot be started, a run that chose it this way fails before the guest starts, with a message naming the Node engine.
11. r[cli.host.package.native-two-keys] A native provider runs only when the app's root manifest consents to its trait and the embedder registered it.
12. r[cli.host.package.native-reachable] Native startup requires a registered provider only for each root interface in the module's contract, not for every consented trait.
13. r[cli.host.package.native-preflight] Native startup checks the contract, the registrations, consent, nominal identity, method schemas, suspension and codecs before it links the package imports or initializes the guest.
14. r[cli.host.package.native-mismatch] A registered provider whose identity or schemas differ from the module's contract causes a startup refusal naming the trait.
15. r[cli.host.package.native-completion-forms] A suspending native provider method returns a ready value or a pending call.
16. r[cli.host.package.native-thread] A native provider stays on its instance's thread; only a pending call's completion sender may cross threads.
17. r[cli.host.package.native-abort] Aborting a pending native call, or closing its instance, invokes the call's abort hook at most once and releases its captured values.
18. r[cli.host.package.native-late-completion] A completion delivered after its call's abort or its instance's close is ignored and wakes no instance.
19. r[cli.host.package.native-handle-release] Releasing the last hd reference to a returned native handle drops its Rust value without calling a provider method.
20. r[cli.host.package.native-handle-check] A handle argument that its instance never issued, already released, or issued for another handle trait calls no provider method. Boundary failure: `host-contract`.
21. r[cli.host.package.native-call-failure] A native codec failure or provider failure during a call is a host-contract failure. Boundary failure: `host-contract`.
22. r[cli.host.package.pending-uncompleted] A package provider that does not complete a suspending call leaves the guest waiting on Node and `native`.
23. r[cli.host.package.native-completion-dropped] Dropping a native pending call's completion sender without completing it does not complete the call.
24. r[cli.host.package.native-source-names] Generated Rust type and parameter names derive from their source names, with Rust identifier escaping and disambiguation when needed.

> **Why.** A native provider is linked into the trusted embedder and keeps the
> process's authority. Registration selects native code and grants the guest
> nothing; root consent still decides what the guest may use.

> **Why.** Only an embedder can register a Rust native provider, and `hd`
> is not one; `hd` binds only C providers. A user who names no engine gets
> the engine that can run the module. A user who names `native` gets the
> refusal, not a silent switch.

> **Why.** Checking registrations against the module's reachable contract,
> not every dependency's declarations, lets a native entry skip a renderer it
> never reaches.

See also: [Package Host Traits](../lang/10-modules.md#package-host-traits), [Engines](#engines).

#### C Providers

A C provider is a library a package ships for its host trait, named by
the `c` key of the trait's `[host]` entry:

```toml
[host]
"db.Sqlite" = { c = "hd_sqlite" }
```

1. r[cli.host.c.name] A `c` library name is a C identifier: an ASCII letter or `_`, then ASCII letters, digits or `_`. Error: `invalid-manifest`.
2. r[cli.host.c.engine] A trait with only a C provider is refused on JavaScript hosts before the guest starts. Error: `native-provider-missing`.
3. r[cli.host.c.file] `c = "NAME"` names the file `libNAME.so`, `libNAME.dylib` or `NAME.dll` in the package's `native/<target-triple>/` folder.
4. r[cli.host.c.library-missing] A required library absent from committed files and verified cached assets refuses the run before initialization, naming the package and target triple. Error: `native-provider-missing`.
5. r[cli.host.c.entry] The library exports one function per trait, named `NAME_TRAIT`, that returns the trait's table.
6. r[cli.host.c.check] A table whose `abi_version` or `contract_hash` differs from the module's contract refuses the run, naming the trait.
7. r[cli.host.c.create] The host calls `create` once for each reachable C-bound trait before the guest starts. It calls `destroy` once when the instance closes, whether or not it trapped.
8. r[cli.host.c.slot] A called method whose slot the library left null refuses the run before the guest starts, naming the package, the trait and the method.
9. r[cli.host.c.abort-slot] A called suspending method whose abort slot the library left null refuses the run before the guest starts.
10. r[cli.host.c.thread] The host calls every slot on the instance's thread. A library may call `hd_complete_*` on any thread.
11. r[cli.host.c.complete] `hd_complete_*` returns true when the host accepts the value, which then decides the call's result. It returns false when the call is already aborting or completed; the library then keeps the value.
12. r[cli.host.c.abort] Cancelling a call before the guest takes its result runs its abort slot once, also after the library completed it. The flag `completed` is true when the host accepted a completion.
13. r[cli.host.c.token] A library completes a token at most once, and uses it only until that completion returns or its abort slot returns.
14. r[cli.host.c.bytes] `hd_complete_bytes` copies the bytes before it returns, and the guest receives them as a new `List[u8]`.
15. r[cli.host.c.complete-types] `hd_complete_i32` completes an integer of 32 bits or fewer, `hd_complete_i64` a 64-bit integer, `hd_complete_f64` a float, and `hd_complete_bytes` a `List[u8]`. Either integer function completes a `usize`. A value past its width fails the call, by [`cli.host.c.complete-kind`](#r-cli.host.c.complete-kind).
16. r[cli.host.c.complete-kind] A `Result` result also takes `hd_complete_error`, and a completion its result does not take fails the call. Boundary failure: `host-contract`.
17. r[cli.host.c.handle] A returned handle's trait table comes from the same library's entry `NAME_TRAIT`, checked as a root trait's is. The host calls its `destroy` once at the handle's last release.
18. r[cli.host.c.test] `hd test` on `native` binds the C providers of a program it runs by name.
19. r[cli.host.c.entry-unique] Two traits of one `[host]` table that would export one entry symbol `NAME_TRAIT` from one library are an error, naming both traits. Error: `invalid-manifest`.
20. r[cli.host.c.handle-library] A handle trait that traits bound to two libraries return is an error, naming the trait and both libraries. Error: `boundary-not-safe`.
21. r[cli.host.c.handle-entry] A handle trait whose entry symbol `NAME_TRAIT` another C-bound trait of its package takes in the same library is an error, naming both traits. Error: `boundary-not-safe`.
22. r[cli.host.c.unseen-conflict] A conflict of the two rules above that no check sees, as between modules checked apart, refuses the run before the guest starts.
23. r[cli.host.c.header] `hd build` in a package declaring a C-bound trait writes `native/include/<package>.h`, and writing it twice gives the same bytes.
24. r[cli.host.c.header-contents] The header declares each C-bound trait's function table in source order, its entry symbol, its contract hash, and the token's completion functions.

> **Why.** A cancel may race the library's completion. The completion's
> result and the abort slot's `completed` tell the library, together,
> exactly one outcome. Either the guest took the value, the host discarded it, or
> the host refused it and the library still holds it.

> **Why.** The library's entry symbol joins its name and the trait's, so
> the name is a C identifier.

> **Why.** The header comes from the checked trait, so a library built
> against it carries the hash the program checks. A changed trait changes
> the hash, and a stale library is refused.

See also: [C Value Table](../lang/10-modules.md#c-value-table), [Native Package Providers](#native-package-providers).

##### Release Assets

For `c = "image"`, a release targeting 64-bit Linux with GNU libc can include this library.

```text filesystem-layout
x86_64-unknown-linux-gnu-libimage.so
SHA256SUMS
```

A tagged GitHub dependency can supply a C provider as a release asset.
The release's `SHA256SUMS` authenticates the first download; the consumer's
`hd.sum` pins its hash for later downloads.

| Target platform | Asset for `c = "NAME"` |
| --- | --- |
| macOS | `<target-triple>-libNAME.dylib` |
| Linux and other Unix targets | `<target-triple>-libNAME.so` |
| Windows | `<target-triple>-NAME.dll` |

1. r[cli.host.c.asset.committed-first] A committed [target library](#r-cli.host.c.file) takes precedence over a release asset.
2. r[cli.host.c.asset.github] Only a fetched dependency whose repository host is `github.com` may download a release asset.
3. r[cli.host.c.asset.tagged] A pseudo-version uses only committed libraries, because it names no release.
4. r[cli.host.c.asset.local] Local packages and path dependencies never download libraries.
5. r[cli.host.c.asset.target] Dependency fetching downloads only libraries for the running target, and only for C-bound traits the root grants.
6. r[cli.host.c.asset.engine] A build of `hd` without `native` never downloads provider libraries.
7. r[cli.host.c.asset.url] The URL is `https://github.com/OWNER/REPO/releases/download/TAG/ASSET`, using the dependency's repository, [prefixed version tag](../lang/10-modules.md#r-module.version.tag-prefix), and asset name above.
8. r[cli.host.c.asset.unpinned-hash-file] Unpinned downloads require release `SHA256SUMS`, whose lines contain SHA256, a space, a space or `*`, and the asset filename.
9. r[cli.host.c.asset.hash-format] Each SHA256 is 64 hexadecimal digits describing the asset's bytes.
10. r[cli.host.c.asset.integrity] The first download records an [asset line](../lang/10-modules.md#r-module.sum.asset-first); later downloads must match it, regardless of changes to `SHA256SUMS`.
11. r[cli.host.c.asset.unpinned-hash-missing] Without an asset pin, a missing `SHA256SUMS` or target-asset line refuses fetching, naming the checksum and asset URLs. Error: `native-provider-missing`.
12. r[cli.host.c.asset.missing] An unavailable asset refuses fetching, naming the URL tried. Error: `native-provider-missing`.
13. r[cli.host.c.asset.mismatch] Downloaded bytes whose SHA256 differs from `SHA256SUMS` or the consumer's asset pin are refused, naming the asset. Error: `sum-mismatch`.
14. r[cli.host.c.asset.cache] Only verified bytes enter the library cache, keyed by their SHA256, separately from the immutable dependency tree.
15. r[cli.host.c.asset.fetch] `hd add`, explicit dependency fetching, and a build's implicit dependency fetching prepare missing granted release assets.
16. r[cli.host.c.asset.offline] A cached library needs no network; library loading and installed-command invocation never download.
17. r[cli.host.c.asset.no-execution] Downloading a library does not load it or execute dependency code.
18. r[cli.host.c.asset.test-hook] In test-enabled builds, `HD_TEST_NATIVE_RELEASE_BASE` redirects release requests to a local fake server; shipped builds ignore it.
19. r[cli.host.c.asset.tag-encoding] TAG is encoded as one URL path segment, so a subdirectory prefix's `/` is `%2F`.
20. r[cli.host.c.asset.pin-authoritative] A consumer asset pin supplies the expected hash without reading the release's `SHA256SUMS`.
21. r[cli.host.c.asset.mismatch-hashes] An asset hash mismatch diagnostic shows the downloaded and expected hashes in `sha256:<hex>` form.

> **Why.** The first release download is trusted, like the first source
> fetch. Afterwards, `hd.sum` prevents a changed release from replacing the
> accepted bytes. Native downloads never alter the source tree.

## Releasing A Package

`hd release X.Y.Z` creates the version tag of the nearest package.

```sh
hd release 1.2.3
# A package in a subdirectory uses that directory as its tag prefix.
```

1. r[cli.release.package] `hd release VERSION` operates on one package in a Git repository, using the nearest package manifest.
2. r[cli.release.version] VERSION is a SemVer version, without the tag's leading `v` or package prefix.
3. r[cli.release.tag] The command creates a local tag at HEAD, named by [`module.version.tag`](../lang/10-modules.md#r-module.version.tag) and [`module.version.tag-prefix`](../lang/10-modules.md#r-module.version.tag-prefix).
4. r[cli.release.no-push] The command neither pushes the tag nor publishes a GitHub release.
5. r[cli.release.no-build] The command does not build packages or native libraries, fetch dependencies, or upload artifacts.
6. r[cli.release.no-native-check] The command does not require or check native libraries or `SHA256SUMS`.
7. r[cli.release.tag-error] A failure to create the tag, including an existing tag, fails the command without replacing that tag.

> **Note.** A package author supplies a GitHub Action which builds target
> libraries on tag push and uploads them with `SHA256SUMS` to that release.

## Synchronous Host Driver

```js
const driver = host.createDriver(instance)
const { status, wakes } = driver.step()
```

Embedding adapters can own the event loop while reusing the core's host
completion table. This driver uses the existing root exports; it adds no
guest entry convention.

1. r[cli.host.driver.create] The JS core host provides `createDriver(instance, init="hd.init", poll="hd.poll")`, returning a synchronous step driver.
2. r[cli.host.driver.exports] Creation requires the named initialization and poll exports and `hd.wake` to be functions. Boundary failure: `host-contract`.
3. r[cli.host.driver.mode] A host selects either asynchronous `run` driving or one synchronous driver. Boundary failure: `host-contract`.
4. r[cli.host.driver.init] Before its first poll, a driver invokes initialization once.
5. r[cli.host.driver.poll] Each successful nonterminal step calls the poll export once with context zero.
6. r[cli.host.driver.wake] After a pending poll, a successful step publishes currently ready host completions through one `hd.wake` call when their count is nonzero.
7. r[cli.host.driver.result] A step returns `{status, wakes}`, with the poll's raw signed status and the published completion count.
8. r[cli.host.driver.no-background] The driver itself creates no Promise or timer.
9. r[cli.host.driver.terminal] After a successful terminal step, further steps return its status with zero wakes until the host closes.
10. r[cli.host.driver.failure] An exception during initialization, polling, completion, wake delivery or output flushing permanently fails that driver.
11. r[cli.host.driver.reentrant] Calling `step()` during a step fails. Boundary failure: `host-contract`.
12. r[cli.host.driver.failed-step] A step on a failed driver fails. Boundary failure: `host-contract`.
13. r[cli.host.driver.closed] Creating or stepping a synchronous driver after closing its host fails. Boundary failure: `host-contract`.
14. r[cli.host.driver.sync-ready] A synchronous host wait in this mode must have a ready completion. Boundary failure: `host-contract`.
15. r[cli.host.driver.status] The poll result must be a signed 32-bit integer. Boundary failure: `host-contract`.

> **Why.** Request-scoped hosts must keep each operation in its owner's
> lifetime. Explicit turns avoid anchoring a retained asynchronous driver
> to the first request's Promise.
