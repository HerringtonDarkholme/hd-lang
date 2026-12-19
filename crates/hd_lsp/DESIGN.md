# hd_lsp: The Language Server

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md). Issue
#3265; the rules are [`cli.lsp.*`](../../spec/cli/command-line.md) (stage 1
adds them).

`hd lsp` answers an editor from the compiler's own analysis: the driver's
check goal over the warm cache, with the open documents' unsaved text laid
over the disk. There is no second parser or checker, as tsserver, gopls and
sourcekit-lsp sit on their compilers (rust-analyzer is the exception). The
same core runs in three places: `hd lsp` over stdio, the playground's
worker inside the compiler Wasm the page already loads, and the REPL, in
process.

## 1. Module Map

| Path | Holds | Stage |
| --- | --- | --- |
| `hd_lsp/src/lib.rs` | re-exports, `types` (= `ls_types`) | 0 |
| `hd_lsp/src/analysis.rs` | the analysis API: `Projects`, `Project`, `Location`, `Session`, `Snapshot`, `check`, findings | 1 |
| `hd_lsp/src/overlay.rs` | `Overlay`: open texts over a `SourceSet` (done, tested) | 0 |
| `hd_lsp/src/text.rs` | position encodings, line/column to protocol positions, `apply_change` (done, tested) | 0 |
| `hd_lsp/src/server.rs` | `Server`: documents, sessions, dirty projects, one typed method per message | 1 |
| `hd_lsp/src/capabilities.rs` | the `initialize` result and position encoding choice | 1, then each stage |
| `hd_lsp/src/dispatch.rs` | JSON-RPC text to `Server` calls, for transports without tower-lsp-server | 5 |
| `hd_lsp/src/handlers/diagnostics.rs` | findings to `publishDiagnostics` | 1 |
| `hd_lsp/src/handlers/hover.rs` | hover: `Output::reference_at` then `hd_doc::item_entry` | 2 |
| `hd_lsp/src/handlers/definition.rs` | definition: `Output::reference_at`'s declaration | 2 |
| `hd_lsp/src/handlers/symbols.rs` | document symbols from `hd_syntax::parse` | 2 |
| `hd_lsp/src/handlers/completion.rs` | completion: `Output::members_at`, `Output::names_at`, module paths, keywords | 3 |
| `hd_lsp/src/handlers/formatting.rs` | formatting through `hd_fmt::format` | 4 |
| `hd_lsp/src/handlers/code_action.rs` | quick fixes from the findings' fix-its | 4 |
| `hd_command/src/lsp_cmd.rs` | `hd lsp`: the tower-lsp-server transport and `DiskProjects` | 1 |
| `hd_command/src/repl/lsp.rs` | `ReplAnalysis`: the REPL's completion and hover | 3 |
| `hd_web/src/lsp.rs` | `Worker`: the playground's transport and `WebProjects` | 5 |
| `hd_driver/src/ide.rs` | driver queries: `Output::reference_at`, `names_at`, `members_at` | 2, 3 |
| `hd_doc/src/entry.rs` | `hd_doc::item_entry`: one item's signature and doc | 2 |

Stage 0 is this skeleton. Bodies that a later part fills are `todo!()`.

## 2. Data Flow

```text
 editor ─► transport ─► Server::did_change ─► document text (text::apply_change)
                                  │ marks the project dirty
            no edit waiting, or a request arrives
                                  ▼
            Server::analyze ─► Projects::load(root) ─► Project { host, packages, problems }
                                  │
            analysis::check ─► Overlay(open texts over host.sources)
                                  │  hd_driver::build_packages(Goal::CheckTests,
                                  │    check_roots = open files, reuse = Session's Reuse,
                                  │    check_output = DiagnosticsAndPositions)
                                  ▼
            Output ─► diagnostics::from_output ─► findings ─► publishDiagnostics
                 └──► Snapshot (kept in the Session)
                                  ▼
            request ─► handler(snapshot, file, position) ─► response
```

- **Edit.** `didOpen`, `didChange` and `didClose` change the document's
  text and mark its project dirty. A change's range is in the session's
  position encoding (`text::Lines::offset`).
- **Overlay.** An open document's text replaces its file, or adds a file,
  with a content stamp, as `DiskSources::set_text` lists a text that
  `hd check --fix` tries (gopls overlays). The base set's identity and its
  last-run record are kept, so every other file is a stamp hit.
- **Driver analysis.** One `build_packages` run with `Goal::CheckTests`
  over every file of the project and the open files as check roots: what
  `hd check --all FILE...` checks. Its `Output` is kept as the session's
  `Snapshot`, so every request reads the run the client last saw.
- **Handler.** A pure function over the snapshot (or, for symbols and
  formatting, the document's text) and the request's position.
- **Response.** Protocol types from `ls_types`, which a transport
  serializes.

## 3. Threading And Caching

- **The core is single-threaded and does no I/O.** `Server` takes `&mut
  self`; a transport holds it under one lock. The driver's own executor
  (a pool natively, serial in the browser) is the only parallelism, and it
  comes from the host's `Project::host.executor`.
- **`hd lsp`.** tower-lsp-server reads and writes the pipes on a
  current-thread tokio runtime, with its concurrency level 1 so messages
  reach the core in the order they came. A notification updates the core
  at once and wakes the analysis task. That task takes the dirty
  projects' jobs (`Server::start`), runs them under `spawn_blocking` off
  the lock (`Job::run`), puts them back (`Server::finish`) and sends the
  notifications through the `Client`. A request waits until no job is out
  and nothing is dirty, then answers from the snapshot.
- **Coalescing.** At most one job per project is out. Every edit that
  arrives while it runs is covered by the next run, so a burst of edits
  costs at most two analyses, as rust-analyzer's main loop takes every
  queued message before it analyzes.
- **Caches.** Three layers, each already the compiler's:
  1. the disk store (`hd check`'s), behind a `DeferredStore` per run,
     published on a thread after the notifications are sent;
  2. the project's `Reuse`, kept in its `Session` across runs, so an edit
     decodes no unit interface whose key holds;
  3. the last `Output`, kept as the `Snapshot` until the next run.
  A project whose last document closes drops its session.
- **Playground.** `hd_web`'s `Worker` keeps the core, a `MemorySources`
  of the page's files and the session's `MemoryStore`; the page calls
  `message` per message and `idle` when its queue is empty.
- **REPL.** `ReplAnalysis` keeps one `Session`; each keystroke that asks
  for completion checks the line as one more open document.

## 4. What Each Handler Reads

| Handler | From the driver | From elsewhere |
| --- | --- | --- |
| diagnostics | `diagnostics::from_output`, `Output::texts`, `Output::uses` (reached files) | `text::Lines` |
| hover | `Output::reference_at` (new, `ide.rs`) | `hd_doc::item_entry` (new, `entry.rs`) on the declaring module's text |
| definition | `Output::reference_at`'s `declaration` | `Snapshot::path` |
| symbols | none | `hd_syntax::parse` of the document |
| completion | `Output::members_at`, `Output::names_at` (new) | module paths from `Output::modules`, the keyword table |
| formatting | none | `hd_fmt::format` |
| code action | none | the snapshot's findings' fix-its (`diagnostics::Fix`) |

The new interfaces in existing crates, all `todo!()` here:

- `hd_driver::ide` (`crates/hd_driver/src/ide.rs`): `Reference`,
  `Member`, `MemberKind`, and `Output::reference_at`, `Output::names_at`,
  `Output::members_at`. They read the check entries a run keeps with
  `CheckOutput::DiagnosticsAndPositions`.
- `hd_doc::item_entry` and `ItemEntry` (`crates/hd_doc/src/entry.rs`).

No driver overlay hook is needed: an overlay is a `SourceSet`.

## 5. Crates

- `ls-types =0.0.6`, the protocol types tower-lsp-server 0.23.0
  re-exports as `tower_lsp_server::ls_types`, is the core's only new
  dependency, with `serde_json` for `dispatch`. Both build for
  `wasm32-unknown-unknown` (`cargo check -p hd_lsp --target
  wasm32-unknown-unknown`). This is the language server's exception to
  "no serde in the compiler" (`docs/compiler/design-overview.md` §2.2
  rule 4): the compiler crates still use none.
- Parts 2 and 5 add `hd_doc` and `hd_fmt` to the core; both must keep
  the Wasm check passing.
- `tower-lsp-server =0.23.0`, the latest release (0.24.0-rc.1 is a
  pre-release), only in `hd_command`, on unix and windows. It needs tokio
  1 with an `io-std` runtime for stdio; `hd_command` already has tokio
  1.53.2 for its process helper, and adds the `io-std` feature. Its
  `runtime-tokio` feature brings `tokio-util`'s codec. tower-lsp-server
  and tokio stay out of `hd_lsp` and `hd_web`.

## 6. Work Split

Each part is one branch with its own done check. Parts 2 to 6 depend only
on part 1's `analysis::check` and `Snapshot`, and can run in parallel
after it lands; their unit tests call `analysis::check` on an in-memory
project directly.

| Part | Files | Interface | Done check |
| --- | --- | --- | --- |
| 1. Diagnostics (stage 1) | `analysis.rs`, `server.rs` (lifecycle, documents, `analyze`), `capabilities.rs`, `handlers/diagnostics.rs`, `lsp_cmd.rs`; `cli.lsp.*` core rules, the CLI runner's `lsp-session:` line | `analysis::check`, `Snapshot`, `Server::{initialize, did_*, analyze}` | scripted sessions pass (`cli/lsp-*`); a warm diagnostics update after an edit in the 50k package ≤ 50 ms; `hd --version` and `hd check` startup unchanged |
| 2. Hover and definition | `handlers/hover.rs`, `handlers/definition.rs`, `hd_driver/src/ide.rs` (`reference_at`), `hd_doc/src/entry.rs` | `Output::reference_at`, `hd_doc::item_entry` | sessions hover a local, an item, a method and a std item, and jump to each declaration |
| 3. Document symbols | `handlers/symbols.rs` | `document_symbols(text, encoding)` | a session lists every item kind with members as children; a file that does not parse still lists what parsed |
| 4. Completion and the REPL | `handlers/completion.rs`, `ide.rs` (`names_at`, `members_at`), `repl/lsp.rs`; deletes `repl/complete.rs` | `Output::{names_at, members_at}`, `ReplAnalysis` | members after `.`, names in scope, module paths after `use`, std items; the REPL's completion tests pass through it |
| 5. Formatting and code actions | `handlers/formatting.rs`, `handlers/code_action.rs` | `format`, `code_actions` | a session formats a document as `hd fmt` does and applies an exact fix-it as `hd check --fix` does |
| 6. Playground worker | `dispatch.rs`, `hd_web/src/lsp.rs`, the worker's export | `dispatch::{handle, idle}`, `Worker` | the web compiler's gzip size stays under its cap; a browser test publishes a diagnostic |

The server's request methods (`server.rs`) and the transport's forwarding
methods (`lsp_cmd.rs`) are one short body per handler; each part fills
its own.
