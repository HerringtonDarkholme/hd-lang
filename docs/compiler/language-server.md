# The Language Server And The REPL

Part of the [compiler design](ARCHITECTURE.md). The rules are
[`cli.lsp.*`](../../spec/cli/command-line.md#language-server) and
[`cli.repl.*`](../../spec/cli/command-line.md#r-cli.repl.package.lib).

`hd lsp` answers an editor from the compiler's own analysis: the driver's
check goal over the warm cache, with the open documents' unsaved text laid
over the disk. There is no second parser or checker, as tsserver, gopls and
sourcekit-lsp sit on their compilers (rust-analyzer is the exception).

`hd lsp` serves hover, go-to-definition, completion, find-references and
formatting. The playground's editor serves hover and completion, and the
REPL completion. The server publishes no diagnostics (`hd check` reports
them), and there is no document outline and there are no code actions.

## 1. Who Does What

| Part | Does |
| --- | --- |
| `selfhost/src/ide` | the answers: what a name refers to, where else it is named, what may be written at a place. It runs in the front stage, with the checked modules at hand |
| `selfhost/src/lsp` | the protocol, the documents, what an editor shows, and the REPL's rules. They run in the program `hd` |
| `selfhost/src/driver` | which modules a question is about |
| `selfhost/src/command/lsp.hd` | `hd lsp`: standard input and output, and which project holds a file |
| `selfhost/src/command/repl.hd` | `hd` on a terminal and `hd --repl`: where lines come from, and the session (`session.hd`, `prompt.hd`) |
| `crates/hd_command/src/asked.rs` | the run of the driver that answers a question, and the files that it read |
| `crates/hd_command/src/repl.rs`, `prompt.rs` | the runtime's session, and the terminal's line editor |
| `selfhost/src/unified/repl_desk.hd` | the session's sources and builds where `hd` has the compiler in itself (`src/bin/hd_native.hd`): the runtime then runs only what it is handed |
| `selfhost/src/command/node_session.hd` | the runtime's session on Node, a process of its own |
| `selfhost/src/lsp/web_session.hd` | the same jobs for the playground, whose page speaks no JSON-RPC |

The bytes of an answer pass from the front stage through the driver to the
program `hd` unread (`selfhost/src/ide/wire.hd`).

## 2. A Request

```text
 editor ─► hd lsp ─ bytes ─► the program hd: frames, documents, requests
                              │ the job `analyze`: root, question, file, offset, open texts
                              ▼
            one run of the driver, Goal::CheckTests over an overlay
                              │ the front stage's answer (pkg.ide)
                              ▼
          the program hd: Markdown, locations, items ─ bytes ─► editor
```

- **An edit** changes the document's text, in the session's position
  encoding, and nothing else. A burst of keystrokes before a request costs
  one analysis.
- **The overlay.** An open document's text replaces its file, or adds a file
  (`hd_project::Overlay`), as gopls overlays do. Every other file is a stamp
  hit. The open files are the check's roots.
- **The names of a module.** Its check gives a map of the names that it
  writes and what each refers to (`pkg.ide.names`). The driver keeps the map
  under the module's check key (`uses` entries). Hover, definition and
  references read the maps, so a question about modules that did not change
  checks nothing. A references query is one pass over the root package's
  maps. A module with errors keeps the names that resolved.
- **Completion** is answered by the check of the module that is being
  written, which knows the type before a `.`. That module is checked again,
  and the others are read from the cache. When no name is being written at the
  offset, the text that is analyzed has a name there, so `p.` parses as a
  field access.
- **A line being typed.** A query's run checks the items of the queried
  module whose parse errors left a whole tree (`Parse::whole`), which
  `hd check` skips as broken: a delimiter still open closes where its scope
  ends, and a `.` with no name after it stands alone. The run reports
  nothing, and a module that does not parse is never cached.
- **A completion's documentation** is read when the editor asks for one item
  (`completionItem/resolve`), as rust-analyzer does. An item's `data` is the
  number of its completion and its place in that. The server keeps the last
  completion's run, so the request costs one parse of the declaring file. An
  item of an earlier completion resolves to itself.
- **Formatting** runs the formatter over the open text in the program
  (`pkg.fmt`), and answers one edit of the whole document.

A request takes the interfaces whose keys hold from the store's records, and
reads from memory what the last request read or wrote. A run's cache entries
are published on a thread after the response.

## 3. The REPL

The rules are `selfhost/src/lsp/repl.hd`: when an input is complete, what a
command does, which inputs the session keeps, and what Tab offers. The command
gives them a line, and they say what to read, build or run next. An input is
two jobs of the Rust side, which keeps the sources of the inputs: one builds it
through the driver, and one runs it in the engine's session
([hd_command §7.8](../../crates/hd_command/DESIGN.md#78-the-repl)).

Tab analyzes the line being edited as the next input, `repl#N`, with the
kept inputs before it. `:doc EXPR` does the same with the expression and
shows its last name's hover. Neither takes an input number.

## 4. The Playground

The page's one compiler module answers the editor's jobs too
(`src/bin/page_stage.hd`, `TEXTS` jobs ending in `0x77` routed to
`selfhost/src/lsp/web_session.hd`). Each hover, completion, or resolve runs in
one coordinator hop over `DriverHost`. The wire's goals 8 to 10 carry them
([hd_web](../../crates/hd_web/DESIGN.md)).
