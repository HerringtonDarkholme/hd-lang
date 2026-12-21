# hd_lsp: The Language Server

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md). Issue
#3265; the rules are [`cli.lsp.*`](../../spec/cli/command-line.md#language-server).

`hd lsp` answers an editor from the compiler's own analysis: the driver's
check goal over the warm cache, with the open documents' unsaved text laid
over the disk. There is no second parser or checker, as tsserver, gopls and
sourcekit-lsp sit on their compilers (rust-analyzer is the exception). The
same core runs in three places: `hd lsp` over stdio, the playground's
worker inside the compiler Wasm the page already loads, and the REPL, in
process.

What it serves, in order (owner): hover and go-to-definition,
then completion, in `hd lsp`, the REPL and the playground worker; then
find-references; then formatting. Diagnostics come last and stay optional: `hd check` reports
them, and the server publishes none. There is no document outline and
there are no code actions.

## 1. Module Map

| Path | Holds | Part |
| --- | --- | --- |
| `hd_lsp/src/lib.rs` | re-exports, `types` (= `ls_types`) | done |
| `hd_lsp/src/analysis.rs` | the analysis API: `Projects`, `Project`, `Location`, `Session`, `resolve`, `Found`, `complete`, `references` | done |
| `hd_lsp/src/overlay.rs` | `Overlay`: open texts over a `SourceSet` | done |
| `hd_lsp/src/text.rs` | position encodings, protocol positions to and from offsets, `apply_change` | done |
| `hd_lsp/src/server.rs` | `Server`: documents, sessions, one typed method per message | done, grows per part |
| `hd_lsp/src/capabilities.rs` | the `initialize` result and position encoding choice | done, grows per part |
| `hd_lsp/src/handlers/hover.rs` | hover: the reference, then `hd_doc::entry_at` at its declaration | done |
| `hd_lsp/src/handlers/definition.rs` | definition: the reference's declaration | done |
| `hd_lsp/src/handlers/completion.rs` | completion: candidates to items with their `ItemKey`s; resolve: a key's declaration through `hover::entry_markdown` | done |
| `hd_lsp/src/handlers/references.rs` | references: the uses to locations, `includeDeclaration` applied | done |
| `hd_lsp/src/handlers/formatting.rs` | formatting through `hd_fmt::format` | done |
| `hd_lsp/src/handlers/diagnostics.rs` | `publishDiagnostics`, optional | 5 |
| `hd_command/src/lsp_cmd.rs` | `hd lsp`: the tower-lsp-server transport and `DiskProjects` | done |
| `hd_command/src/repl/lsp.rs` | `ReplAnalysis`: the REPL's Tab completion | done |
| `hd_web/src/lsp.rs` | `Worker`: the playground editor's hover and completion over `WebProjects`, asked through the wire's goals 8 to 10 | done |
| `website/playground/src/lsp-host.ts` | the compiler worker's hover and completion requests, for the editor | done |
| `hd_driver/src/ide.rs` | the driver's query: `Query`, `Ask`, `Reference`, `Run::reference`, `Candidate`, `Run::completion`, `Run::uses` | done |
| `hd_doc/src/entry.rs` | `hd_doc::entry_at`: the signature and doc of the declaration at an offset | done |

## 2. Data Flow

```text
 editor ─► transport ─► Server::did_open / did_change / did_close ─► document texts
                         (nothing is analyzed on an edit)

 editor ─► transport ─► Server::hover / goto_definition / completion (file, position)
                                  │ position → byte offset (text::Lines)
            Projects::load(root) ─► Project { host, packages, problems, path_of }
                                  │
            analysis::resolve ─► Overlay(open texts over host.sources)
                                  │  hd_driver::build_packages(Goal::CheckTests,
                                  │    check_roots = open files, reuse = Session's Reuse,
                                  │    query = (file, offset))
                                  ▼
            Output::reference ─► Found { reference, declaring file's text }
                                  ▼
            handlers::hover / handlers::definition ─► response
```

- **Edit.** `didOpen`, `didChange` and `didClose` change the document's
  text, in the session's position encoding (`text::apply_change`).
- **Overlay.** An open document's text replaces its file, or adds a file,
  with a content stamp, as `DiskSources::set_text` lists a text that
  `hd check --fix` tries (gopls overlays). The base set's identity and its
  last-run record are kept, so every other file is a stamp hit.
- **Formatting.** Format the open text directly through `hd_fmt`. A
  changed buffer gets one whole-document edit ending at the old text's
  end in the negotiated encoding. The client applies the edit. A syntax
  error returns `RequestFailed` and leaves the buffer intact.
- **References.** The first `Ask::Uses` collects each root module's
  resolved names while checking it. The checker includes unmarked
  targets and bodies with type errors. Lowering supplies headers and
  imports. A module's `Uses` entry stores declaration paths in the
  compiler's stable path table and spans relative to code lines. The
  module's check key invalidates the entry on semantic edits. Blank
  lines shift the spans without a recheck. Parse failures bypass the
  cache. Ordinary checks and lint never request this index.
  Like rust-analyzer's `FindUsages`, a match requires the same
  declaration. hd reads the stored rows across the package, so a
  new name needs no text search or second check. A local binding
  uses only the queried module's checked bodies. A module name
  answers `null`. The result sorts and deduplicates matching spans.
- **Driver analysis, on request.** One `build_packages` run with
  `Goal::CheckTests` and the open files as check roots: what
  `hd check FILE...` checks. Its query names the request's file and
  offset. The run answers it while it holds its interners
  (`hd_driver::ide`): the queried module reads its whole `check` entry,
  decodes its bodies, and takes the innermost instruction over the name
  (a local's read or binding, a call's callee, a global read, an item
  reference, a field's place); a name no body reads (a type, a `use`
  path, a declaration's name) resolves in the module's scope. The answer
  carries the declaration's file and span, a value's type as diagnostics
  print it, and an item's `hd doc` name. A module with check errors
  stores no bodies in its entry, so a query checks again each module
  whose bodies it reads when that module's entry has errors. For a
  references query only the queried module can need local bodies. The
  run's copy keeps every checked body, poison and all
  (`rechecks_queried`).
  The stored entry stays as it is. Every name that resolved still
  answers, as in rust-analyzer, whose analysis never stops at an error.
- **Completion.** The same run, with `Query::completion` set. When no
  name is being written at the offset, `analysis::complete` inserts a
  placeholder name there, so `p.` parses as a field access and `foo(`
  as a call, as tsserver and rust-analyzer complete on a recovered tree.
  The run checks the queried module again (its cached entry holds no
  types of expressions) with a probe on the receiver: the checker
  records the receiver's visible fields and methods when it types that
  node, and keeps binding facts even when the body has errors. A method
  name is kept only when the method lookup, tried and rolled back as the
  "did you mean" hint tries it, resolves it on that receiver. The
  receiver's type is what a method call there sees: a waiting goal may
  fix it, and an open literal takes its default
  (`Checker::settle_literal_receiver`, shared with `resolve_method`). The
  answer depends on where the offset is: after `.` on a module name,
  that module's public items; after `.` on a value, the probe's members;
  in a `use` path, the module paths of the packages and std; elsewhere,
  the module's scope and the bindings whose block holds the offset.
- **A line being typed.** Every query run checks the queried module's
  items whose parse errors left a whole tree (`Parse::whole`), which
  `hd check` skips as broken: a delimiter still open (`f(p.` with no
  `)`) closes where its scope ends, at the end of the input or the next
  item, and a `.` with no member name at the end of a logical line or
  before a closer stands alone, so `p.` reads as `p`. rust-analyzer's
  parser likewise keeps the receiver of a field access with a missing
  name. The run reports nothing, and a module that does not parse is
  never cached. Cost: none for a module that parses; the parser copies
  its layout cursor once per `.` whose next token starts a line.
- **Completion docs, resolved lazily.** Each item an item, method or
  field offers carries an `ItemKey`, its declaration as rust-analyzer's
  resolve data names its item. The key holds the completion list's
  number, an output file, the declaration's anchor (declaration, member,
  token, count), and whether the item is a field of it. The driver reads
  the anchor from the unit's interface, or from the queried module's one
  lowering for a private item, so a candidate's key parses nothing: a
  hash lookup per candidate. A probed method's declaration is the
  method its lookup resolves to, an inherent one or its trait's. The
  `Server` keeps the last list's number and its run's texts (an `Arc`
  per file). `completionItem/resolve` finds the declaration in that text
  (`ide::declaration_offset`, one parse) and renders the hover's entry
  for it (`hd_doc::entry_at`, one parse; `hover::entry_markdown`), with
  no analysis. A key from an earlier list resolves nothing. The core
  holds the key typed. `hd lsp` writes it as the item's JSON `data`, and
  the wire as seven numbers, so no JSON library enters the compiler
  wasm.
- **Handler.** A pure function over what the run found and the texts.
- **Response.** Protocol types from `ls_types`, which a transport
  serializes.

## 3. Threading And Caching

- **The core is single-threaded and does no I/O.** `Server` takes `&mut
  self`; a transport holds it under one lock. The driver's own executor
  (a pool natively, serial in the browser) is the only parallelism, and it
  comes from the host's `Project::host.executor`.
- **`hd lsp`.** tower-lsp-server reads and writes the pipes on a
  current-thread tokio runtime, with its concurrency level 1 so messages
  reach the core in the order they came. A request that analyzes runs
  under `spawn_blocking`.
- **On demand.** An edit costs only its text splice. A request runs one
  warm analysis: an unchanged project's modules are all cache hits, and
  an edited module is checked again with what its interface change
  reaches. A burst of keystrokes before a request costs one analysis.
- **Caches.** Each already the compiler's:
  1. the disk store (`hd check`'s), behind a `DeferredStore` per run,
     published on a thread after the response;
  2. the project's `Reuse`, kept in its `Session` while it has an open
     document, so a run decodes no unit interface whose key holds.
  A project whose last document closes drops its session.
- **Playground.** `hd_web`'s `Session` keeps a `Worker`: a `Server`
  and the page's files under `/`, analyzed with the session's std and
  `MemoryStore`, so a hover after Run reads Run's checked modules. The
  editor's tooltip asks the compiler worker, which sends the files and
  the position as one wire request (goal 8); the hovered file is the one
  open document, with the request's text. The `Server` is called with
  typed params, not JSON-RPC text: the protocol's JSON would add 113 KB
  to the compiler's 4 MB gzip cap. A hover waits behind a compile
  instead of stopping one. Completion is goal 9, over the same `Worker`,
  and resolve goal 10: an item's label and the seven numbers of its key,
  which CodeMirror's `info` asks for when the item is selected.
- **REPL.** `ReplAnalysis` keeps one `Session`, the package's sources,
  the kept inputs' texts and a copy of the REPL's `hd_driver::Session`
  without its linking ABI. Tab analyzes the line being edited as the
  next input, `repl#N`, with the inputs as open documents: a `repl#N`
  file runs `Goal::ReplInput`, which a query stops after its checks, so
  only the line is checked. Its scope adds every name an earlier input
  brought into the session and `src/lib.hd`'s, which the input's build
  sees only once its text names them. For `:doc EXPR`, the session
  thread already holds the sources. It overlays just the expression,
  shares the input compiler's cached interfaces and prints the final
  name's hover Markdown. No input number is consumed.

## 4. Crates

- `ls-types =0.0.6`, the protocol types tower-lsp-server 0.23.0
  re-exports as `tower_lsp_server::ls_types`, is the core's protocol
  dependency. It builds for `wasm32-unknown-unknown` (`cargo check -p
  hd_lsp --target wasm32-unknown-unknown`). Its types derive serde's
  traits, which only `hd lsp` (tower-lsp-server) calls: the core and the
  playground pass them as Rust values, so the compiler Wasm links no
  serde code (`docs/compiler/design-overview.md` §2.2 rule 4).
- `hd_doc` gives hover its entries; formatting uses `hd_fmt`. Each must keep
  the Wasm check passing.
- `tower-lsp-server =0.23.0`, the latest release (0.24.0-rc.1 is a
  pre-release), only in `hd_command`, on unix and windows. It needs tokio
  1 with an `io-std` runtime for stdio; `hd_command` already has tokio
  1.53.2 for its process helper, and adds the `io-std` feature. Its
  `runtime-tokio` feature brings `tokio-util`'s codec. tower-lsp-server
  and tokio stay out of `hd_lsp` and `hd_web`.

## 5. Parts

Done: lifecycle, document sync, `analysis::resolve`, the driver's
reference query, hover, definition, completion and references in
`hd lsp`, the REPL's Tab completion (part 2), the playground's hover
and completion (part 3), with
`cli.lsp.*` and its sessions (`spec/conformance/cli/lsp-*`). Each part
below is one branch with its own done check; a part that needs a new
driver answer adds a query kind to `hd_driver::ide` beside `Reference`.

| Part | Files | Interface | Done check |
| --- | --- | --- | --- |
| 1. Hover gaps | `hd_driver/src/ide.rs` | `Run::reference` | a field through more than one projection, a variant, and a method's doc resolve; sessions pin each |
| 4. Formatting | `handlers/formatting.rs` | `format` | a session formats a document as `hd fmt` does |
| 5. Diagnostics (optional) | `handlers/diagnostics.rs` | `publishDiagnostics` after a request's run | a session publishes what `hd check FILE` prints for the open files |

Every part keeps a warm request after an edit in the 50k-line package at
or under 50 ms, and `hd --version` and `hd check` startup unchanged.
