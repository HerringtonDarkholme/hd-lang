# Breaking Changes

Changes to hd that can make existing hd code, an `hd.toml`, an `hd`
command line or a program's output stop working or change meaning.
APIs of the Rust crates under `crates/` do not count.

The newest version is first, and `Unreleased` is what main has since the
last release. Each entry says what breaks, shows before and after where
code changes, and how to migrate.

## What Counts

- **Language:** syntax, typing, ownership or evaluation rules, and new
  limits.
- **Standard library:** a removed or renamed item, a changed signature,
  or a changed behaviour or message that callers can observe.
- **Command line and packages:** flags, exit statuses, output formats,
  `hd.toml` keys, and package or cache layouts a user keeps.

A bug fix counts only when correct code could rely on the old
behaviour. A spec rule that moves or gets a new ID without a behaviour
change does not count.

## Adding An Entry

A commit that makes a breaking change adds its entry under `Unreleased`
in the same commit. A commit that retires a spec rule without breaking
anything says so with a `Breaking: none (<reason>)` trailer.

## Unreleased

- On `native`, each `Workers.run!` has a worker of its own, and as many run at once as
  the machine has cores (`std-remote.workers.host`, #3384). Before, one worker ran all of a
  program's sends one after another, so a top-level binding that one send changed was so
  for the next. Send what the next one needs along, and return what it changed. A small
  send takes longer, 0.14 ms and not 0.03 ms.
- A `usize` hashes as eight bytes on `wasm64` and `native`, and not as its low
  four (`trait.hash.typed-bytes`, `std-hash.bytes.integer`, #3384). Before, two
  values that differ only past 32 bits had one `Fnv1a` digest, and a `Hasher` that
  writes only `write` got half of each. A stored digest of a `usize` changes on
  those targets; on `wasm32` none does. Hash a `u32` or a `u64` where a digest is
  kept or must be the same on every target.
- `serve!` on the `native` engine is hd's own code now on Linux and macOS, not the
  host's (#3384). It
  answers 400, as Node's already did, to a request with no `Host`, with both
  `Content-Length` and `Transfer-Encoding`, with `chunked` twice, or whose lines end
  with a line feed alone, and 501 to a transfer coding it does not know; the client has
  to send what [RFC 9112](https://www.rfc-editor.org/rfc/rfc9112.html) asks. A body
  with a broken chunk gets 400, not 500. A header byte above 127 is the character of
  its number, as on Node. An answer to `HEAD` says the `Content-Length`.
- `std.http` requests of a program on the `native` engine are hd's own code now on
  Linux and macOS, not the host's (#3384). An answer whose head ends its lines with a line feed alone is
  `HttpError.Connect`, as it already was on Node; the server has to send CR LF
  ([RFC 9112 §2.2](https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2) lets a
  client refuse it). The texts in `HttpError.Connect` and `HttpError.Tls` of a broken
  answer or a certificate differ: match the variant, not its text. An answer may have
  more than 128 headers, and a request with an empty body no longer says
  `transfer-encoding: chunked`.
- `std.fs.copy!` to a FIFO on the `native` engine on Linux is an error at once
  (`FsError.Other`, `Invalid argument`), as to a device (#3384). Before, it waited until
  another process read the FIFO, and then gave that error. To write into a FIFO, open it:
  `write_bytes!(Path("pipe"), read_bytes!(file)?)`.
- `Request.send!` no longer sends the `Authorization` and `Cookie` headers to another
  hostname that a redirect names (`std-http.send.redirect.cross-host`, #3384), as
  `Client.send!` already did not. A redirect that makes a request a `Get` also removes
  `Content-Type`, `Content-Length` and `Transfer-Encoding`. To send them there, follow
  the redirect yourself: `request.send!(0)`, then a request to its `Location`.
- Native builds on the `native` engine now default to the `native` target
  (direct 64-bit OS virtual memory and 64-bit `usize`) instead of `wasm32`
  (`types.usize.width`, `types.usize.targets`, `cli.target.select`, #3384).
  This lifts the 4 GiB linear-memory heap ceiling and changes `usize` range,
  overflow, casts, and literal limits on native from `u32` to `u64`. Code that
  relies on 32-bit `usize` or targets Wasm linear memory must run on Node, with
  `--target wasm32` (or set `[build] target = "wasm32"` in `hd.toml`), or use
  explicit `u32` where 32-bit width is required.
- Native C host providers (`hd build`, `native/include/<pkg>.h`) now receive
  direct 64-bit OS pointers and use 64-bit `size_t` / `uint64_t` for `usize`
  on the default `native` target (#3384). To migrate, regenerate the C header
  with `hd build`, update any provider code assuming 32-bit `usize`, and
  recompile native provider libraries.
- Native REPL sessions now run on 64-bit OS memory with 64-bit `usize`, and
  roll back interrupted inputs (Ctrl-C) by replaying prior inputs from the
  host-call journal on fresh OS segments (`cli.repl.rebuild`, #3384). Sessions
  that previously observed 32-bit `usize` values or retained partial in-memory
  mutations from an interrupted input now see 64-bit `usize` and clean
  pre-input state.
- Pre-existing `.hd/runs/<id>/` durable runs recorded under the Wasm
  linear-memory ABI, as well as pre-existing `.native` images and executables
  installed by `hd install`, are incompatible with the 64-bit OS-memory ABI
  (#3384). To migrate, cancel or discard old durable runs, rebuild `.native`
  and standalone artifacts with `hd build`, and reinstall installed commands
  with `hd install`.
- A Wasm program runs on Node alone, and the `native` engine runs programs for the
  target `native` alone (`cli.wasm.engine`, `cli.target.runs-on`, #3384). `hd FILE.wasm`,
  and `hd run`, `hd test` and the REPL with `--target wasm32`, `--target wasm64` or such
  a `[build] target` start Node 26 or newer, also where `native` is the default or
  `HD_ENGINE` names it.
  - `--engine native` with one of them is an error with status 101. Leave it out, or
    build the program for the target `native`.
  - `--profile`, `--durable` and a C provider of a host trait need the target `native`.
    Profile a release build by `hd run --release --profile`, not from its `.wasm`. A
    durable run that an earlier `hd` started of a Wasm program cannot be resumed: cancel
    it, and start it again.
  - `hd build --format native` with a Wasm target, and a `.wasm` of the target `native`,
    are errors. `NAME.host.rs` is written beside a `.native` file alone, and a
    `usize` in it is a `u64`: pass `--format native`.
  - `hd install --format wasm` and a package with a Wasm target install a command that
    runs on Node. Where only a C library provides a host trait, that is an error.
- `--engine wasmtime` and `HD_ENGINE=wasmtime` are errors, as v0.0.17 said
  (`cli.engine.native.rules`, #3384). To migrate, write `native`, or leave the
  flag out.
- `hd FILE.cwasm` is no longer a way to run a native image (#3384). To migrate,
  build again with `hd build --release`, which writes `NAME.native`. A program
  that hd 0.0.16 installed as a native image says to install it again.
- `hd build --release` on the `native` engine now writes a standalone native
  executable (`build/release/NAME`, with `.exe` on Windows) instead of
  `build/release/NAME.native` (`cli.build.artifact.native`, #3384). Debug
  `hd build` continues to write `build/debug/NAME.wasm`. The standalone
  executable bundles the small `hd-runtime` stub, the compiled `.native` image,
  the package's resolved capability grants, and a lazy panic line-table
  formatter, and runs directly without `hd` installed. Pass `--format native`
  to write a bare `.native` image (for `hd FILE.native` or Rust embedders) or
  `--format wasm` to write a portable `.wasm` module.
- A `std.time.Date` that crosses the host boundary is now its ISO 8601 text,
  such as `"2026-10-03"`, as a `Timestamp` is text
  (`std-time.serde.date-text`, #3384). Before, it was an object with `year`,
  `month` and `day`, and no format could write it. To migrate, a host passes and
  reads the text. A program that wants the object declares a struct of its own.

## v0.0.17 — 2026-12-31

- `hd build --release --engine native` and `hd install --engine native` now
  write `NAME.native` in place of `NAME.cwasm` (`cli.build.artifact.native`,
  #3384); `hd run --release` reads `NAME.native`, and `hd FILE.native` runs it.
  For one release, `hd FILE.cwasm` still runs a `.cwasm` artifact made by this
  engine with a note on standard error that `.cwasm` was renamed to `.native`.
  Update scripts and invocations from `NAME.cwasm` to `NAME.native` and rebuild
  with `hd build --release`.
- The `hd` binary no longer embeds its compiler stage Wasm modules; it loads
  its compiler stages from `lib/stages` beside the executable (or from
  `$HD_HOME/stages/` for `cargo install`), verified against
  `hd-stages.manifest`, just as it already loads `lib/std` (#3384). Shipped
  releases and native `cargo install` installs hold only `hd-stages.manifest`
  and the prebuilt `.native` stage images (no `.wasm` stage files); checkouts
  keep `.wasm` stages under `target/stages/`. A copied `hd` binary needs
  `lib/stages` beside it, or `HD_STAGES` pointing at a matching stages
  directory.
- On Node, a call that acts on a link itself (`remove!`, `rename!`,
  `hard_link!`, `lstat!`, `read_link!`, `symlink!`) needs a scoped `FsRead` or
  `FsWrite` grant that covers the link, not only the place it leads to, as on
  the engine in `hd`'s process (#3384). To migrate, add the link's directory to the grant.
- On Node, `read_text!` keeps a byte order mark at the start of a file, as
  `std-fs.read.text` says and as the engine in `hd`'s process does (#3384). Code that does not
  want it removes a leading `"\u{feff}"`.
- hd's own engine runs a program in the process of `hd`, in the place of
  Wasmtime (#3384). It makes code for x86-64 Linux and Windows, and for arm64
  Linux and macOS, which are the systems hd is released for. On any other,
  `cargo install hd-lang` stops with an error. On x86-64 the processor needs
  SSE4.2, POPCNT, LZCNT and BMI1, which Intel's have since 2013 and AMD's
  since 2012; on an older one `hd` stops with `the processor is too old`.
  Building hd needs a C compiler.
- That engine is called `native`, and is what a released hd runs a program on
  without `--engine` (#3384). `--engine wasmtime` and `HD_ENGINE=wasmtime` still
  name it in this release, and the next one refuses them. To migrate, write
  `native`, or leave the flag out. What `hd` prints names the engine `native`.
- A `.cwasm` image that an earlier hd made does not run (#3384); hd says so.
  To migrate, build it again with `hd build --release`, and install an
  installed program again.
- The companion `NAME.host.rs` that `hd build --engine native` writes names the
  crate of hd's host `hd_host`, which was `hd_run_wasmtime`, and its engine and
  instance `NativeEngine` and `NativeInstance`, which were `WasmtimeEngine` and
  `WasmtimeInstance` (#3384). To migrate, depend on `hd_host`, build the program
  again and copy the new companion, and use the new names.

## v0.0.16 — 2026-12-27

- A call that takes a boxed collection as `&mut` now counts what it stores
  there as held by the box, as `*b = &c` and a push into a `let mut` list did
  (`ref.dep.scope`, `ref.excl.shared`, #3403). The checker used to lose it, so
  a program could read a reference after its variable's block had ended. Such
  code is an error now, and so is a box made before the variable it takes a
  reference to:

  ```hd
  # before
  many := box([&a])
  c := "y"
  many.push(&c)
  # after
  c := "y"
  many := box([&a])
  many.push(&c)
  ```

  Declare the variable before the box, in the box's block or one around it.

## v0.0.15 — 2026-12-26

- `cargo install --locked --git
  https://github.com/HerringtonDarkholme/hd-lang hd-lang` no longer works.
  The parser is now written in hd, so building it takes the last released
  `hd`, which a git install has no step to fetch: the build stops and names
  the commands below. A plain `cargo build` in a new checkout stops too.
  - To install, use `install.sh` or `install.ps1` (README), or `cargo install
    --locked hd-lang`: the crates.io package holds the compiled parser and
    needs no earlier `hd`.
  - To build a checkout on arm64 macOS, arm64 or x86_64 Linux or x86_64
    Windows, first run `bash scripts/build-stages.sh`. It downloads the
    release that `selfhost/STAGE0` pins and checks its SHA-256. With no
    network, set `HD_STAGE0_ARCHIVE` to that release's archive.
  - Other machines, Intel macOS among them, have no release. To build a
    checkout there, build `hd` from the pinned tag, which needs none, and run
    the script with `HD_STAGE0` set to its path and `HD_STAGE0_LOCAL=1`.

- A test body that ends in a value is now a `type-mismatch`, as the
  specification says: a body's result is `void`, or `Result[void, *dyn
  Error]` when it uses `?`. The compiler used to drop the value. Drop it
  yourself:

  ```hd
  # before
  it("sums prices"):
      total([1, 2, 3])
  # after
  it("sums prices"):
      _ := total([1, 2, 3])
  ```
- `hd` now refuses programs that the specification refuses and that
  v0.0.14 accepted by mistake. The checker is written in hd now, and these
  are the rules that the old one missed:
  - A bare `return` in a function with a result (`type-mismatch`). Return a
    value, or declare the result `void`.
  - A top-level name bound twice, as in `a := 1` and later `a := 2`
    (`duplicate-binding`), and a `use` of a name that a top-level statement
    binds too (`duplicate-module-name`). Rename one of them.
  - A method call on a type parameter when two of its bounds supply the
    method (`ambiguous-method`). Name the trait: `A::get(&value)`.
  - An associated function called as a method on a type parameter, as in
    `value.made()` (`unknown-method`). Write `T::made()`.
  - A pattern of another type that has a variant or a field of the same
    name (`type-mismatch`). Name the type of the matched value.
  - A receiver `self` in a function outside a trait or an implementation, or
    after another parameter (`syntax-error`).
  - A number as the result of a function that returns `never`
    (`type-mismatch`).
  - `Fn` as a type without its inputs (`partial-generic-arguments`). Write
    the function type, as `fn(i32) -> i32`.
  - `clone()`, `@derive(Eq)` or `@derive(Default)` of a type whose member
    implements the trait only for `'static` references, when the reference is
    not static (`local-reference-escapes`, `derive-field-missing-trait`,
    `member-not-derivable`). Write the implementation by hand, or loosen the
    member's.
  - A `@cfg(.Debug)` and `@cfg(.Release)` pair that writes no requirement
    row and whose bodies need different ones (`invalid-cfg-declaration`).
    Write the row on both.
  - An implementation's method that takes a function with another
    requirement row, or another suspension, than the trait's method takes,
    where the type names an associated type (`trait-method-signature`).
    Write the trait's row.
  - A `using` binding whose type is known only from a later line and whose
    `dispose` needs a key that the function's row does not have
    (`missing-requirement`). Add the key to the row.

## v0.0.14 — 2026-12-24

- The Rust companion `NAME.host.rs` that `hd build --engine wasmtime`
  writes now passes a call's borrowed references to each generated
  `dispatch_*` function, as `borrowed: &mut Borrowed<'_>` before
  `handles`. A copy of an older companion kept in an embedder's crate
  stops compiling against `hd_run_wasmtime`. Rerun `hd build --engine
  wasmtime` and copy the new companion; its provider traits are
  unchanged. A hand-written dispatch adds the parameter:

  ```rust
  // before
  fn dispatch(p: &mut dyn Any, m: usize, args: &[u8], h: &mut Handles) -> Dispatched
  // after
  fn dispatch(p: &mut dyn Any, m: usize, args: &[u8], _b: &mut Borrowed<'_>, h: &mut Handles) -> Dispatched
  ```

- A derived `Serialize.regular()` can now return `true` for a record with
  distinct renamed fields. Code that used a `false` result to detect field
  annotations should inspect the field facts instead. Encoded keys stay
  the same.

- Derived `Serialize` and `Deserialize` now reject two fields with the
  same statically known wire name in one record or named variant.
  A field named `id` and a second field marked `@rename("id")` used to
  compile and could fail during encoding. Give the second field a distinct
  name such as `@rename("externalId")`. The check includes names produced
  by `@rename_all` and runs separately for each trait.

- `hd doc --std` in text mode now prints `std documentation: PATH`, where
  PATH is the entry page `index.html`, not the bare output directory.
  A script that read the directory from standard output should use
  `--format json`, whose `path` field is still the directory.

- `hd check --tests` and `hd test` now report the header errors of the
  declarations inside a `tests:` block, as they do outside one. A block
  that declared any of these used to pass and now fails:
  - an implementation the package may not write (`orphan-impl`,
    `sealed-trait-implementation`), or whose type parameter nothing
    constrains (`unconstrained-impl-parameter`);
  - a repeated member, field, variant or type parameter
    (`duplicate-trait-member`, `duplicate-inherent-member`,
    `duplicate-field`, `duplicate-variant`, `duplicate-binding`);
  - a cycle of supertraits (`supertrait-cycle`), or a type parameter used
    against its variance (`invalid-variance`);
  - an undeclared lifetime (`unknown-lifetime`) or a `&'static mut` type
    (`static-reference-mut`);
  - a decorator on a declaration it does not take
    (`decorator-not-annotator`).

  Fix the declaration as the message says; the same code outside a
  `tests:` block was always an error. `hd check` without `--tests` is
  unchanged.

## v0.0.13 — 2026-12-23

- `hd doc NAME` now lists one level at a time: a module's items, or a
  type's members, one line each. Use `hd doc --all NAME` for the whole
  module page or type section. Name a dependency's root module
  `dep.KEY`, not `dep.KEY.pkg`. A short name that matches several items
  lists their full names, so pass a full one. Std names work outside a
  package, and a std item prints its full documentation.
- `hd doc` Markdown drops a field, variant or trait method that has no
  documentation, since the declaration shows it; `hd doc NAME` still
  finds it. A bare inherent `impl` head is dropped too. A module page's
  heading names the module in full, as `std.collections`. Methods of
  built-in types are named in full, as `std.text.string.split`.

- `hd doc` Markdown, named lookups and the `llms` files now show full
  names such as `std.cmp.Ordering` in place of links. Read signatures
  from fenced `hd` blocks and use the HTML pages for clickable links.
  `hd doc --std` prints the output directory even on a cache hit.

- Panic traces now include file and line information for frames in modules
  that define a function separately for `@cfg(.Debug)` and `@cfg(.Release)`.
  This also restores other frames in the same module, such as
  `std.contract.EnsureGuard.dispose`. Update snapshots that match panic
  output to include the restored frames and their source locations.

- `to_json`, `encode` and `encode_pretty` now report a tagged enum's
  write errors at the call that causes them, as the variant streams. Only
  a call sequence that has two errors can see a different first error:
  - An internally tagged newtype whose payload is not an object fails
    with `InvalidTaggedPayload` at the payload's first call. An error
    inside that payload no longer comes first.
  - A payload key equal to the internal tag, or an adjacent content key
    equal to the tag, is `DuplicateKey` at that key.
  - In an external variant written as an internally tagged newtype's
    payload, an error before its first member has the variant's name in
    its path.

  No change is needed unless a test compares such a first error.

- An argument that may read an uninitialized binding no longer rules out
  a method candidate. Where a call previously reported a type mismatch
  for that reason, it now reports `possibly-uninitialized-binding` at the
  read. Initialize the binding on every path to the argument.

- REPL `:help` lists the new `:doc EXPR` command. Update scripted
  transcripts that compare the help text to include the new line.

- `DoubleEndedIterator` and `ExactSizeIterator` now come from the prelude.
  Rename a local declaration that uses either name, or import it under an
  alias. Existing imports of the same std traits still work. Use
  `cursor.rev()` to call the trait method on a double-ended cursor.

- The tools package now runs isolated metrics with one task. Replace
  `hd run metrics-allocations -- ROOT ...` with
  `hd run metrics-native -- allocations ROOT ...` and likewise for each
  isolated group. The metrics controller command and result JSON are unchanged.

- `Complex` and the imaginary suffix `i` moved into `std.num` (#3324).
  Replace `use std.num.complex.{Complex, i}` with `use std.num.{Complex, i}`.
  The `std.num.complex` submodule has been removed.

- `hd doc` now reveals omitted example lines in the original code block.
  Scripts that read `.allcode pre code` should read `.example > pre code`
  for the full text. **Copy code** copies the visible lines. Use **Copy
  with imports** to copy a collapsed example in full.

- `@deprecated` and `@experimental` are compiler decorators (#3321).
  A `@deprecated` or `@experimental` line that called your own function
  of that name now marks its target instead
  ([Lifecycle Marks](spec/lang/14-annotations.md#lifecycle-marks)).
  Such a line is bare or takes one string literal, and an implementation
  or a function parameter takes none. Rename your function, and its
  decorator lines with it. A file whose first line is one of them now
  marks its module, not the declaration after it.

- `hd doc` writes a new static HTML layout (#3319). Publish the complete
  output directory, including `style.css`, `assets/doc.js` and `fonts/`.
  Scripts that select the old `.method` headings should use
  `article[data-name] .signature`. Item URLs and fragments such as
  `#List.push` still work.

- `hd FILE` and `hd run` report a program that can never resume as
  `panic: suspension-deadlock: ...`, the category `req.entry.deadlock`
  names, on both engines (#3295). Before, they printed
  `panic: deadlock: ...`. Match `suspension-deadlock` in anything that
  reads a run's standard error; `hd test` already reported that name.

- An `Http`, `Net` or `HttpServer` entry whose port is not decimal digits
  from 0 to 65535 now covers nothing (#3270). Before, `db:99999` covered
  every port of `db`, and `db:+80` covered port 80. Write the port as
  digits, as `db:80`, or leave it out, as `db`, to allow every port. With
  `HD_SERVER_PORT` unset, a first `HttpServer` entry such as
  `0.0.0.0:99999` now makes `start!` return `ServerError.Listen`.

- A call that borrows from an argument can no longer supply a static
  reference just because that argument is global (#3209). For example,
  if `holder.get()` returns `&usize` through a boxed field, replace
  `let n: &'static usize = holder.get()` with `n := holder.get()` inside
  the function that reads it. To keep the number, copy it with
  `n := *holder.get()`. A getter returning `&'static usize` still works.

- A top-level binding can no longer keep a local reference by omitting
  its type (#3208). For example, after `p := box(1)`, a top-level
  `r := &*p` now reports `local-reference-escapes`. Keep `p` at the
  top level and move `r := &*p` and its uses inside a function, or
  store a copy of the value with `n := *p` when a snapshot suffices.
  Static references such as `r := &1` still work.

- `hd doc` and `hd doc --std` follow public module re-exports (#3205).
  For example, link to `collections.html#List` in place of
  `collections/list.html#List`. Use `--private` for a package's hidden
  modules. Re-exported items from them appear in full on public pages. The new
  cache directory leaves older output untouched. In HTML, trait method
  signatures now appear in a disclosure under the declaration. Use its
  Required and Provided groups or read the complete Markdown signature.

- `hd doc` module pages open with declarations. The HTML sidebar groups
  items by kind, and re-export summaries follow the declarations (#3189,
  #3203). Inherent methods precede written and derived trait implementations.
  Find a method by its existing anchor on the new signature heading
  (`<h3 id="Type.method"><code>…</code></h3>` in Markdown). For other
  signatures, accept both linked `<pre><code>` blocks and fenced `hd` blocks.

- Assigning through an alias of a Map with an exclusively borrowed
  element can now report “was read” instead of “was written” (#3188).
  The inlined probe encounters the conflict at its first read. Check
  the stable `borrow-conflict` category when matching the panic.

- `hd fmt` follows source symlinks, including links outside the package
  (#3175). It used to replace a file link with a formatted copy. Make a
  local copy first if the shared source must stay unchanged. Scripts
  reading `hd fmt --check` should expect the resolved target path for
  linked sources. Repair or remove dangling `.hd` links before formatting.

## v0.0.12 — 2026-12-16

- `Deserializer.begin_data` now takes one borrowed `&VariantInfo`, not a
  `List[VariantInfo]` (#3163); a format that keeps metadata clones it itself.
  Change implementations to `begin_data(&mut self, facts: Facts, v: &VariantInfo)`
  and pass `&choice.info` at calls. `begin_variant` still takes many choices.

- A single unfiltered list comprehension now calls `Iterator.size_hint`
  before creating its builder (#3003). A custom `FromListLiteral`
  builder can receive a nonzero initial capacity where it previously
  received zero. Treat capacity as a reservation and count actual pushes
  separately. For a custom `ExactSizeIterator` with remaining length
  `n`, implement `size_hint` to return `(n, .Some(n))` and keep any
  explicit `len` in agreement.

- Std may duplicate a value of a `Copy` type by copying it where it
  would call `clone` (`ref.clone.copy.std`, #3069), as Rust's `Clone`
  contract allows. `List.filled` and `List.fill` now copy a `Copy`
  element with nothing to count in bulk, so a written `Clone` on such a
  type no longer runs there. Make a written `Clone` on a `Copy` type
  return a copy of the value.

- Structs, enums, and newtypes now implement `Clone` automatically when
  their members do. A written implementation takes precedence. A type
  with `Drop` needs a written implementation to clone. Resource owners
  can declare both `impl !Copy` and `impl !Clone`. Remove `Clone` from
  derive lists to clear the deprecation warning. (#3087)
- `StringBuilder.push` now evaluates an interpolated string before the
  ordinary method call. A custom `Display.write` that observes its output
  builder may now receive a temporary builder in place of the destination.
  Append the text without relying on the builder's identity.

- Zero-byte collection rooms now use non-null, type-aligned dangling
  addresses (#3113). Borrowed iteration and optional references preserve
  zero-sized elements in every pipeline. The internal `std.rt.room`
  function now takes the element alignment as its third argument.
- A function, method, local function or closure declares at most 32
  value parameters, a receiver and a vararg among them, and a function
  type has at most 32 inputs (`fn.limit.parameters`, #3074). The 33rd
  reports `too-many-parameters`. Group related parameters in a struct or
  a tuple, or pass a `List`.
- Literal builders preserve nested `impl Trait` hidden occurrences across returns, so later plain items no longer lift into an earlier optional hidden value (#3084).
- A selected user literal builder reports its underlying failed bound rather than falling back to List/Map (#3070).
- Independent construction failures retain separate source origins; dependent aliases share a known cause and unknown joins retain their own use diagnostics (#3070).

- Borrowed numeric index literals retain their numeric type class. A
  numeric key such as `values[&1]` on `Map[string, V]` is rejected instead
  of being inferred as a string; supply a string key. The same check
  applies to user-defined `Index` implementations. (#3121)

- The pointer-argument exclusivity check now also covers a call's implicit
  `&mut self` borrow of the pointer's own pointee, such as
  `holder.keep_ptr(holder)` (#3129). Ordinary counted-value arguments and
  opaque pointer parameters retain their existing behavior.

- `TypeId` and `runtime_type` print prelude types through their resolved
  public bindings, including re-exports. `List[string]` and
  `Map[string, i32]` now print without internal collection-module prefixes
  (#3111). Compiler textual views use these same shorter names. Update
  expected log/output strings that used those prefixes.

- A `self` or `mut self` method can no longer be called through a trait
  value: `&dyn T`, `*mut dyn T` or `$.use(T)` (`trait.dyn.ref.by-value-self`,
  #3127). Such a call reports `move-out-of-place`. Before, it copied the
  object, which was unsound for a type that holds a `List` or a `Map`.
  Declare the method `&self`, or call it on the concrete value or through
  a generic bound. The std host traits moved their read methods to
  `&self`: `Args` (`program`, `list`), `Sys` (`os`, `arch`, `hostname`,
  `cpu_count`, `current_dir`, `current_exe`, `absolute`), `Signals`
  (`wait!`) and `Clock` (`now`, `monotonic`). A provider of your own
  for one of them changes its methods the same way:

  ```text
  impl Clock for FixedClock:
      fn now(self) -> Timestamp: self.at      # before
      fn now(&self) -> Timestamp: self.at     # after
  ```

  A trait with no `&mut self` or `*mut self` method still takes a value
  provider, as `$.with(Clock=FixedClock { ... })`, now moved into the
  provider object. A trait whose only writing method was `mut self` is
  no longer a mutable requirement trait (`req.mut.trait-changing`), so
  `$.use` gives `&dyn T`.

- Retry predicates now take `&E` (`FnMut(&E) -> bool`) instead of an owned error. Annotate predicate parameters with `&` and read Copy error values with `*error` when needed. Retry policies accept non-Copy success/error payloads without cloning them. (#3081)

- A `for` over a reference value to a list, such as a `&List[T]` or
  `&mut List[T]` parameter, binds a reference to each element, as `for x
  in &xs` does (`flow.for.collection.reference`, #3093). Before, it bound
  a copy of each element. Arithmetic reads through the reference as
  before, but a site that needs the element's type, such as a `push` or
  an argument, now reads it with `*`. A `&mut List[T]` loop may now
  change its item, which changes the caller's element.

  ```hd
  # before
  for value in values:
      out.push(value)
  # after
  for value in values:
      out.push(*value)
  ```

- The obsolete `?Copy` bound syntax is removed; relaxed bounds now fail normal syntax checking, and `deprecated-relaxed-copy` and `invalid-relaxed-bound` are retired. Leave a generic parameter or trait unbounded, or name `Copy` explicitly when its values must copy. (#3086)
- CLI conformance `expect.txt` `run:` lines now use POSIX shell word splitting. Use quotes or backslash escapes to keep spaces in one argument and preserve literal quote/backslash characters. (#3080)
- `List.unique()` now accepts `Clone` elements instead of requiring `Copy`, borrows keys while deduplicating, and clones only the retained first occurrences. A Copy element with a written Clone implementation observes it in the result. (#3083)

- Parsed CLI result observers now borrow `&self`; returned positional and option lists remain independent clones. (#3076, #3105)

- Map and Set operations accept non-Copy keys. Map lookups take `&K` and `get` returns a value reference; borrowed map/set iteration lends keys. Use `.copied()` for a copied lookup result and `map[&key]` for indexed reads. (#3071)
- `Float` now declares its math methods and `from_f64`/`to_f64`. A trait
  extending `Float` must remove declarations of those same members, and its
  implementations must remove the redundant methods; inherited members
  cannot be redeclared. Generic code can call the methods through `Float`.

- Collection helpers that duplicate elements now use `Clone` rather than requiring `Copy`. A `Copy` element with a written `Clone` implementation observes that implementation in these helpers. (#3083)

- `TcpListener.local_address` and `UdpSocket.local_address` now borrow
  their receiver as `&self` (#3076). Implementers change
  `fn local_address(self)` to `fn local_address(&self)`; callers keep
  `handle.local_address()`. Reading an address keeps the socket handle.

- `Heap.peek()` now returns `(&T)?`, and Heap operations accept non-Copy
  elements with `T < Ord` (#3071). Use `.peek().copied()` to retain the
  old result for Copy elements, or borrow the returned element.
  `to_sorted_list()` requires `T < Clone & Ord` because it keeps the heap
  and returns an independent list.

- Property test inputs now require `Clone`: `it_prop` takes
  `T < Arbitrary & Clone & Debug`, and `it_prop_with` takes
  `T < Clone & Debug` (#3080). Derive or implement `Clone` for a
  property input that moves. The runner lends the input to its debug
  renderer and passes a fresh clone to each property invocation, so
  properties may consume lists and other unique values.

- A type parameter, an `impl Trait` parameter and a trait's `Self` are
  no longer `Copy` by default (`ref.copy.generic.explicit`,
  `ref.copy.trait.explicit`). A generic body that copies such a value
  (uses it twice, or reads it out of a reference) now reports
  `use-of-moved-value` or `move-out-of-place`. Add `Copy` to the bound,
  or take `&T` when the body only reads the value; `hd check --fix`
  adds the bound when no `.clone()` fix applies. A trait whose `Self`
  must copy names `Copy` as a supertrait.

  ```text
  fn twice[T](x: T) -> (T, T): (x, x)           # before
  fn twice[T < Copy](x: T) -> (T, T): (x, x)    # after

  trait Shape:                                  # before
  trait Shape < Copy:                           # after
  ```

  Several std functions and implementations now state the `Copy` bound they used
  to get by default, so their item paths read `impl[T < Copy] List[T]`
  instead of `impl[T] List[T]`.

- `Error.source` lends its cause: it is `fn source(&self) -> (&dyn Error)?`,
  not `(*dyn Error)?` (`trait.error.reference-source`). `chain`,
  `root_cause` and `find` take `&self`, and `chain` returns
  `List[&dyn Error]`, each borrowed from the error. A handwritten `source`
  returns `.Some(&self.cause)`. An error that kept its cause behind
  `*dyn Error` cannot lend it, since a reference through a counted
  pointer is local (`trait.error.reference-source.counted`): store the
  cause generically, or return `.None`.

  ```hd
  # before
  struct Wrap:
      inner: *dyn Error
  impl Error for Wrap:
      fn source(&self) -> (*dyn Error)?:
          .Some(self.inner)
  # after
  struct Wrap[E]:
      inner: E
  impl[E < Error] Error for Wrap[E]:
      fn source(&self) -> (&dyn Error)?:
          .Some(&self.inner)
  ```

- `List[T]` and `Map[K, V]` are no longer `Copy`, and copy-on-write is
  gone (`types.coll.move`). Binding, assigning, passing, returning or
  storing a list or a map moves it, and a later use of the source reports
  `use-of-moved-value`; its fix-it writes `.clone()`. A struct, tuple or
  enum that holds a list or a map, and `Set`, `Deque` and `Heap`, move
  too. `for x in xs` consumes `xs`, so a loop no longer walks a snapshot:
  loop over `&xs` to keep the list, or over `xs.clone()` to change it in
  the body. A cursor from `into_iter()` owns its list. List elements and
  map values need not be `Copy`. `Map[K, V]` and `Set[T]` are well-formed
  for any `Eq` and `Hash` key, but their key operations still need a
  `Copy` key on this release (`ref.copy.keys`).

  ```hd
  # before
  copy := names
  copy.push("new")       # names unchanged
  for name in names:
      names.push(name)   # walked a snapshot
  # after
  let mut copy = names.clone()
  copy.push("new")
  for name in names.clone():
      names.push(name)
  ```

  To share one list between two holders, box it (`*mut List[T]`), and
  lend it to a call with `&List[T]` or `&mut List[T]`.

- `std.meta.Facts.items` is a shared `*List[*dyn Inspectable]`, so a
  `Facts` copies. Build one with
  `Facts { items: box::[List[*dyn Inspectable]]([...]) }` and assign
  `facts.items = box(...)` the same way; `facts.items.len()`,
  `facts.items[i]` and `for item in facts.items.iter()` read as before.

- `std.meta.Source.variant` borrows its directory: its parameter is
  `choices: &List[Variant[S]]`, not `choices: List[Variant[S]]`
  (`annot.build.variant-directory`). A custom `Source` changes the
  signature; `choices[i]` reads as before, and a loop over `choices`
  yields `&Variant[S]`, so return `*choice`.

- `UniqList[T]` and `UniqMap[K, V]` are now `List[T]` and `Map[K, V]`:
  one type each, under the prelude names. Drop `use std.collections.UniqList`
  and rename the type. `from_list` and `into_list` are gone, since the
  value is already a `List`, and `to_list()` is `.clone()`. `ListView`
  and `List.view` are gone too: `chunks` and `windows` return spans, and
  `items.span().slice(start..end)` borrows a run.

  ```hd
  # before
  use std.collections.UniqList
  let mut items = UniqList::[i32].from_list([+1, 2])
  window := values.view(1, 3)
  # after
  let mut items: List[i32] = [+1, 2]
  window := values.span().slice(1..3)
  ```

- List and map indexing goes through `Index` and `IndexMut` as for any
  type, so an element reference borrows its whole collection
  (`ref.elem.access.index`). While `&mut xs[i]` is live, any other use of
  `xs` is an error; while `&xs[i]` is live, a store to any element is. A
  change through `xs[i]` takes its `&mut` before its arguments run, and
  `for x in &xs` holds `xs` for the body. Each reports
  `conflicting-access`. Read first, then change:

  ```hd
  # before
  rows[0].push(i32(rows.len()))
  for x in &xs:
      xs[0] = *x
  # after
  n := i32(rows.len())
  rows[0].push(n)
  for x in xs.clone():
      xs[0] = x
  ```

  `xs[i] += xs[j]` stays valid: the right side runs before `index_mut`.

- A parameter default reads an earlier parameter as a shared borrow, so a
  default that moves a list or another non-`Copy` parameter, as
  `copy: List[i32] = xs`, reports `move-out-of-place`
  (`fn.default.earlier-borrows`). Write `xs.clone()`.

- `Hasher.write` borrows its bytes: `fn write(&mut self, bytes:
  &List[u8])`, as Rust's `Hasher::write` takes `&[u8]`
  (`trait.hash.write-borrows`). A custom hasher changes its signature and
  reads `*byte` in its loop, and a caller passes `&bytes`. The digest
  `update` methods of `Sha256`, `Sha512`, `Sha1` and `Md5`, and
  `Base64.encode`, borrow their input the same way, so the caller keeps
  its list:

  ```hd
  # before
  hasher.write(bytes)
  digest.update(bytes)
  text := Base64.Standard.encode(bytes)
  # after
  hasher.write(&bytes)
  digest.update(&bytes)
  text := Base64.Standard.encode(&bytes)
  ```

- `Iterable`'s consuming method is renamed from `iter(self)` to
  `into_iter(self)`, as Rust's `IntoIterator` names it, so `iter` can mean
  a borrowing cursor on every type. A `for` loop calls `into_iter`, so
  loops do not change. Code that calls the consuming method by name, or
  implements `Iterable`, renames it, and `Result.iter(self)` is now
  `Result.into_iter(self)`:

  ```hd
  # before
  impl Iterable[i32] for Countdown:
      type IntoIter = CountdownIter
      fn iter(self) -> CountdownIter: ...
  total := values.iter().sum::[i32]()
  # after
  impl Iterable[i32] for Countdown:
      type IntoIter = CountdownIter
      fn into_iter(self) -> CountdownIter: ...
  total := values.into_iter().sum::[i32]()
  ```

  A call left as `values.iter()` on a list, map, range, set, deque or
  option reports `unknown-method` until the type has a borrowing `iter`.

- The validation rule `one_of` requires a `'static` element type because the
  stored membership predicate retains its list of choices.

- `Command.run!`, `output_bytes!`, `spawn!` and `status!` borrow the command
  mutably and pass a clone to `Process`. Use a mutable binding for a named
  command that you run directly.

- `FsRead` implementations now use `&self` for all eight observing methods.
  `Env` implementations also borrow their receiver for `get`, `names` and `vars`.

- `List.iter()` and `List.enumerate()` now yield references to the original
  elements instead of owning a snapshot. `Deque.iter()` also borrows.
  Mutation must wait until the cursor's last use. A callback that previously
  took `T` now takes `&T`; copy a Copy payload explicitly (`*item`) when
  collecting owned values. Use consuming iteration when the cursor must own
  the collection.
- A handwritten `Deserialize.deserialize` implementation now takes
  `input: &mut R` with `R < Deserializer`. Readers supply a Copy checkpoint type `Mark`,
  `mark` and `reset` for untagged retries. Override `release` when a successful
  attempt must discard saved state.


- `hd lint` now warns with `unused-expression` on non-final, effect-free
  expression statements. Existing lint output can gain warnings, and
  `--deny unused-expression` makes them errors. Use `_ := expression` to
  discard a value explicitly, or `--allow unused-expression` to suppress
  the warning.

- `Clone` is a new prelude name (`ref.clone.trait`). A module that declares
  its own `Clone`, or binds the name another way, now reports
  `prelude-name-shadow`; rename it. `Arc.clone` and `Weak.clone` are now
  their `Clone` implementations, with the same behaviour.
- JSON's `encode_pretty` and `Json.pretty` take an additional `indent: usize`
  parameter, defaulting to two. Direct calls keep their output. Function
  values now require the extra argument: call an `encode_pretty` function
  value as `writer(value, 2)`, or wrap `fn(value: T): encode_pretty(value)`
  to keep a one-argument callback. Update method function values similarly.
- Unsigned integers (`u8`, `u16`, `u32`, `u64`, and `usize`) now have an
  inherent `widening_mul` method returning `(low, high)`. It wins over an
  in-scope trait method of the same name under `names.method-lookup.inherent`.
  Code that previously selected such a trait method must call that trait
  method explicitly or rename the extension method.

- `for` and comprehensions now advance through `Iterator.next`, as the
  iteration protocol specifies, even when the cursor has an inherent `next`
  method. Such loops can yield different values from older builds. Call the
  inherent method explicitly when that traversal is intended; explicit
  `cursor.next()` calls keep ordinary method lookup.

- Package and dependency documentation-comment lines of the form `## @include("PATH")` now read
  Markdown relative to the package root for documentation and doc tests.
  A missing, unreadable or outside-package path reports `doc-include`
  instead of rendering that line literally. Remove the directive or use
  an ordinary Markdown code span when the literal text is intended.

- Documentation text now keeps trailing spaces, including Markdown hard
  breaks, as `lex.doc.text` requires. Reflected documentation strings can
  therefore include spaces that older builds removed.
- Property tests now fail after 20 draw-limit overruns before 10 valid
  generated cases. Any overrun also appears on the property's result line
  and in its JSON `message`, including for passing tests. Each case still
  has limits of 256 draws or 16,384 draw-buffer bytes; draw a seed and expand
  it for larger inputs.
- Derived `Arbitrary` generation stops recursive members and their containers
  at half the existing draw limit. A recursive member takes its simplest value;
  a container in that context stops at its next continuation. Generated inputs
  for an existing seed can change, and saved recursive inputs can replay differently.

- Optimized checked builds preserve null-release observations during module
  initialization in std as well as user code. Reported no-op count totals
  can increase; update tools or tests that compare those totals exactly.

- A call now rejects overlapping top-level arguments when one is borrowed
  as `&mut`, with `conflicting-access`, just as it rejects local arguments.
  For example, `copy_to(&G, &mut G)` no longer compiles. Copy a value into
  a local before the call, or pass disjoint fields; two `&` arguments may
  still refer to the same place.

- Durable runs are new: `hd --durable FILE`, `hd run --durable [NAME]`
  and `hd resume [ID]`, with `--list` and `--cancel ID`. Two outputs
  change for existing consumers:
  - A `--format json` stream may now hold objects of `kind` `"run"`
    (the id of a durable run, and each `hd resume --list` row). A tool
    that rejects an unknown `kind` must accept it.
  - A durable run keeps its files under `.hd/runs/` of the package,
    which `hd clean` keeps. `hd new` does not list `.hd/` in the
    `.gitignore` it writes; add `/.hd/` to keep the runs out of git.
  - A resume that diverges from its record is now refused as the other
    refusals are: one diagnostic, `error: durable run ID: diverged at
    row N: ...`, or one JSON diagnostic with `--format json`, and status
    1. Before, it wrote the bare `diverged at row N: ...` line to the
    program's standard error, outside the diagnostics. Match the
    `durable run ID:` prefix, or read the JSON diagnostic's `message`.

- Eight benchmark hd entries now read runtime arguments instead of fixed
  source inputs. Pass their `cases.toml` quick/full arguments when running
  them directly; brainfuck requires its program file path. Numeric entries
  use their native peers' defaults, which can differ from the catalog
  workload. The benchmark harness supplies the catalog arguments.

- At a workspace root, `hd fmt` now formats every member's sources, tests,
  and tasks. Use `hd fmt -p NAME` to select members, or name files explicitly
  to limit formatting. Inside a member, bare `hd fmt` still formats that package.

- `List.sort` and `sort_by` reuse uniquely owned element storage and may
  preserve spare capacity that the old conversion path discarded. Call
  `shrink_to_fit()` when reducing capacity is intended; value snapshots
  and stable ordering are unchanged. The std implementation helper
  `std.collections.sort.drift_sort` now accepts `Ptr[T]` instead of
  `&Buffer[T]`; the obsolete `std.collections.uniq_list.finish_sorted_list`
  helper is removed.

- The benchmark harness no longer runs Python references or emits their timing
  and RSS fields. `--lang py` and `--python-only` are rejected; select
  `hd`, `rs`, `go`, `js`, or `mbt` with `--lang` instead.

- Public examples and the playground menu now contain nine real tasks.
  The old counter, hello, Fibonacci and isolated feature/panic demos are
  removed. Use `hd examples/contracts.hd` for a standalone walkthrough
  and run `hd run` from `examples/package` for the invoice package.
  The new `examples/wordtop.hd` CLI needs a real file host; its tests use
  fake files, arguments and console in the playground.

- Releases no longer ship an Intel macOS (`x86_64-apple-darwin`) build,
  and `install.sh` on an Intel Mac stops with an error. Build from
  source with `cargo install --locked --git
  https://github.com/HerringtonDarkholme/hd-lang hd-lang`. Apple
  silicon, including an x86_64 shell under Rosetta, is unchanged.

## v0.0.11 — 2026-12-07

- `Duration` serializes as full-precision ISO 8601 text (#2892):
  `Duration::from_micros(1500)` now encodes as `"PT0.0015S"` rather
  than the integer `1`. Update consumers to accept ISO `PT` text.
  Decoding still accepts integer milliseconds and Go-style text;
  `Display` and `Parse` keep their existing Go-style form.

- Time values preserve nanoseconds (#2878). `Duration` now holds at most
  `9223372036854775807ns` (about 292 years); larger old millisecond counts
  fail during construction or decoding. Use `from_micros`/`from_nanos`
  for finer units. Floating conversions round to nanoseconds, parsing
  accepts exact nanoseconds, and submillisecond display uses `µs`/`ns`.
  `Timestamp`, `Instant`, and both hosts keep normalized seconds and
  nanoseconds. Calendar/RFC conversions retain fractions; RFC display
  uses three, six, or nine fraction digits; Instant debug text retains
  fractional milliseconds. Millisecond accessors floor
  toward negative infinity and panic with `integer-overflow` outside
  `i64`; calendar conversion likewise panics for a year outside `i32`.
  Cookie Max-Age saturation follows Duration’s smaller maximum.
  Raw Clock replies and time-value hash encodings change. Timestamp and
  Instant serialization retain millisecond precision; an out-of-range
  Instant serialization returns a write error, so
  `Instant::regular()` now returns false.

- Impossible list reservation requests now panic with `heap-exhausted`
  instead of wrapping the requested element count and returning success.
  Unique-list growth also reports capacity overflow as `heap-exhausted`
  in every profile (#2880).

- Handwritten `Serialize.serialize` implementations take `out: &mut W`
  with `W < Serializer`; writer adapters may now borrow an existing
  output. Write through `out` instead of copying `*out` (#2836).

- `std.encoding.ValueKind` adds `Bytes`; exhaustive matches must handle it.
  Ordinary `List[u8]` keeps its array representation. (#2836)
- JSON `to_json`, `encode` and `encode_pretty` return `Result` with
  `JsonWriteError` (#2858). Propagate with `?`, or handle the error before
  using the value: `decode(encode(value)?)` replaces `decode(encode(value))`.
  Duplicate keys, including internal-tag and rest collisions, are errors.
  Handwritten serializers must write one complete value with matching
  container ends and a fresh key before every object value. Previously
  accepted malformed walks, including multiple roots with last-value wins,
  stale keys and unfinished containers, now return `InvalidCall`.
  Custom `Serializer.inline_output` overrides return `(output, inherit)`;
  the default is `(self, false)`. Formats tracking flatten error paths use
  balanced `enter_inline` and `leave_inline` hooks on their own path stack.
  HTTP `set_json` remains fluent and stores write errors in the body;
  sending or reading it returns `BodyError.JsonWrite`.

- Remote object references expire at exactly ten minutes after their last call,
  as specified, rather than surviving until the next millisecond (#2853).

- `hd new -t` now recreates safe relative template links and rejects absolute,
  escaping, dangling, or nested-package targets instead of ignoring them.
  Cached templates fetched before link records need one refetch. Replace
  rejected links with targets inside the template package. Use the updated
  `hd` to clean this cache; older versions reject its new `links` record. (#2851)

- Native release `sum-mismatch` diagnostics now show both the downloaded and
  expected hashes as `sha256:<hex>`. A pinned library fetch no longer reads
  `SHA256SUMS`; it verifies the library directly against `hd.sum`. (#2849)

### A Ctrl-C ends `hd run` at once

- **Breaks:** an unhandled SIGINT, SIGTERM or SIGHUP now ends `hd FILE`,
  `hd FILE.wasm` and `hd run` by that signal at once, whether the program
  computes or waits, and kills the processes it started
  ([Interrupting A Run](spec/cli/command-line.md#interrupting-a-run)).
  The entry is no longer cancelled, so `using` disposes and `defer`
  suites do not run, and `hd` writes neither `cancelled` nor `stopped`.
  The status is the signal's, which a shell reports as 130 for SIGINT.
  `--cleanup-limit` and the second-Ctrl-C abandon are gone; the flag is
  now an error.
- **Migrate:** a program that must clean up waits for the signal itself,
  then returns from `main`:

  ```hd
  use std.host.{Signal, Signals}

  pub fn main!() -> void $ Console + Signals:
      $.use(Signals).wait!(Signal.Interrupt)
      println("closing")
  ```

  Drop `--cleanup-limit` from command lines. (#2881)

### Duration literals are ordinary suffixed literals

- **Breaks:** `500ms`, `30s` and `1h` need their suffix functions in
  scope, like any user suffix. The compiler no longer knows the units,
  and the minute unit is now `minutes`, so `90min` is an error. A literal
  past the `i64` millisecond range panics at run time with
  `integer-overflow` instead of failing to compile, and a fraction such
  as `1.5s` no longer suggests `1500ms`.
- **Migrate:** add `use std.time.{ms, s, minutes, h}` (the ones the
  module uses), and write `90minutes` for `90min`. The `unknown-name`
  error for a missing unit offers the `use` as a fix.

## v0.0.10 — 2026-12-06

- Dependency fetching on Wasmtime now prepares granted C providers from GitHub
  releases when their committed target library is absent. A missing target
  `SHA256SUMS` entry or asset fails fetching with `native-provider-missing`; mismatched
  bytes fail with `sum-mismatch`. The first download adds an asset pin to
  the consumer's `hd.sum`; later downloads must match it. Previously a missing library was refused only
  when the program ran. Committed libraries keep precedence. (#2830)

## v0.0.9 — 2026-12-05

### `@must_use` is a compiler decorator

- **Breaks:** a `@must_use` line that called your own function named
  `must_use` now means the compiler's `@must_use`
  ([Must-Use Declarations](spec/lang/14-annotations.md#must-use-declarations)).
  It attaches no fact, precedes only a module-level function, a struct or
  an enum, and makes a discarded value or result an error.
- **Migrate:** rename your function, and its decorator lines with it.

### `BodyError` has two new variants

- **Breaks:** a `match` on `BodyError` that lists every variant, with
  no `_` arm, no longer compiles: it misses `TooLarge` and `Streamed`.
- **After:** `TooLarge(limit)` is a request body longer than the
  server's `body` limit; `Streamed` is a pipe body not yet closed. Both
  leave the body unread, so `reader()` still reads it.
- **Migrate:** add arms for the two variants, or a `_` arm.

### A const string is limited to 64 KiB (50042540f2)

- **Breaks:** a constant whose string value is longer than 65,536 bytes
  now fails to compile with `const-evaluation-failed`, "the value is
  longer than 65536 bytes". This includes a value built by `+` from
  other constants.
- **Migrate:** keep long text out of constants, for example by reading
  it from a file at run time.

### `TimeError.OutOfRange` has a new message (0e1d582ce8)

- **Breaks:** code or tests that compare the error's text.
- **Before:** "timestamp is outside the i64 millisecond range"
- **After:** "the value is outside the supported range"
- **Migrate:** match on the `TimeError.OutOfRange` variant, not on its
  text.

### Module path case folding follows Rust std (d54e05c5b4)

- **Breaks:** only module names that differ by Unicode case in ways
  where the full case-folding table and
  `to_lowercase().to_uppercase().to_lowercase()` disagree. Two such
  names may now collide where they did not, or the reverse.
- **Migrate:** rename one of two module paths that `hd check` reports
  as a case collision.

## v0.0.8 — 2026-12-03

This file started after v0.0.8. Only that release's clearest breaking
change is listed here; CHANGELOG.md lists every spec rule it retired.

### `split`, `lines` and `split_whitespace` return iterators (#2539)

- **Breaks:** code that indexes, measures or mutates the result as a
  list: `.len()`, `[i]`, `.get(i)`, `.pop()`, `.iter()`, or a
  `List[string]` annotation.
- **Before:** `parts := line.split(",")` gave a `List[string]`.
- **After:** it gives an iterator (`Split`, `Lines`, `SplitWhitespace`).
- **Migrate:** collect where a list is needed:

  ```hd
  parts := line.split(",").collect::[List[string]]()
  ```

  A `for` loop over the result, `.enumerate()`, `.map(...)`, `.count()`
  and `.take(n)` work unchanged without the `.iter()`.
