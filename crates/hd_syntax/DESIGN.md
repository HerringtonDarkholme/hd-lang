# Compiler Design: Front-Half Syntax Stages

Part of the [compiler design](../../docs/compiler/ARCHITECTURE.md).

## 4. Front-Half Stages

### 4.1 Lexer

**Job.** `lex` turns a whole file into significant tokens, comments and
line facts in one pass. It is an hd program
(`selfhost/src/syntax/lexer.hd`), which the installed stage runs (§4.7);
`src/tokens.rs` holds what it gives. Lexing the whole file up front
costs one file's tokens and lets the parser look ahead freely.

```rust
pub struct TokenBuf {
    pub kind: Vec<TokenKind>,       // u8; significant tokens only
    pub start: Vec<u32>,            // byte offsets
    pub end: Vec<u32>,
    pub symbols: Vec<Symbol>,       // per token once a run interns identifiers, else empty
    pub line_first: Vec<u32>,       // bit set: the token is first on its physical line
    pub line_start: Vec<u32>,       // per physical line
    pub line_tok: Vec<TokenIdx>,    // first token of the line, or NONE
    pub line_indent: Vec<u16>,
    pub line_flags: Vec<LineFlags>, // NON_ASCII, HAS_TAB, CONTINUES_STRING
    pub com_start: Vec<u32>,        // comments, a side list
    pub com_end: Vec<u32>,
    pub com_kind: Vec<CommentKind>, // Plain, Doc, ModuleDoc
    pub resync: Vec<u32>,           // column-0 item starts that ended unclosed brackets
}
```

Indentation is a per-line column, and the layout cursor tracks bracket
depth itself, so a token is 9 bytes, and 13 once a compiler run interns
its identifiers (`TokenBuf::intern_symbols`).

- **Lossless without trivia tokens.** Whitespace is the gap between
  tokens. Comments are a side list. Tokens, gaps and the original text
  reproduce the file byte for byte (`TokenBuf::reconstruct`), which the
  corpus and fuzz tests check.
- **Strings.** A string with interpolation lexes as `StrHead`, `StrMid`
  and `StrTail` tokens around the code tokens of each `${...}`. The lexer
  keeps a stack of open strings and interpolations, bounded by the nesting
  limit (`nesting-too-deep`). A line inside a multiline string is flagged
  `CONTINUES_STRING`, so it starts no layout line. Skim reads the same
  tokens, so the two cannot disagree on where a string ends.
- **Identifiers.** ASCII identifiers take the byte path. A non-ASCII
  identifier is checked for XID and NFC
  ([`lex.encoding.scalars`](../../spec/lang/01-lexical-structure.md#r-lex.encoding.scalars)),
  and for mixed confusable scripts. Keywords are one lookup of the text.
- **Errors rarely stop it.** A bare CR, a tab, an unterminated
  single-line string (which ends at its line end) and other bad input
  each produce one diagnostic and, where a token stands, an `Error`
  token; lexing continues. The lexer also matches delimiters and reports
  an unclosed one. Invalid UTF-8 is the exception: the file gets one
  `invalid-token` diagnostic and no tokens, since a file that is not
  text has no later errors worth reporting.
- **No early decoding.** Identifier and literal tokens are spans. Escapes
  and numeric values are decoded later, when a value is needed.
- **Complexity.** O(n) time, 9 bytes per significant token (13 with
  symbols) plus 11 per line. `examples/throughput.rs` times lexing and parsing
  separately, so a regression points at its phase.

### 4.2 Layout

At bracket depth zero, Python's indentation stack decides layout. Inside
brackets, and for same-line suites, only the parser knows that a colon
opens a suite
([`lex.colon.cooperate`](../../spec/lang/01-lexical-structure.md#r-lex.colon.cooperate)).
So the parser drives a layout cursor (`selfhost/src/syntax/layout.hd`).

```text
Layout = Newline | Indent | Dedent
peek() -> a token, a layout mark or the end   # computes pending layout lazily
bump()
open_suite(closure) -> SameLine | Indented | Missing   # right after a suite's `:`
open_arm() -> the same                  # after a match arm's `=>`
close_inline()                          # a same-line suite's body is finished
```

The cursor keeps a stack of blocks (body column, bracket depth, header
column, closure flag, opened inside brackets) and the bracket depths of
open same-line suites.

1. At a line-first token outside brackets, `peek` runs the algorithm of
   [Indentation Levels](../../spec/lang/01-lexical-structure.md#indentation-levels)
   from `line_first` and `line_indent`, including leading-dot and
   leading-`|>` continuation lines. Inside brackets a new line produces
   no layout.
2. `open_suite` returns `SAME_LINE` when the next token is on the same
   line, `INDENTED` when the next line is deeper than the header, and
   `MISSING` otherwise. It records the references that the nested rules
   need ([Suites Inside Delimiters](../../spec/lang/01-lexical-structure.md#suites-inside-delimiters)).
3. A same-line suite ends where the parser's inline statement ends. The
   parser calls `close_inline` there, since it is the one that knows
   where the statement ended. An `else:` on the
   next line still attaches after a same-line body.
4. A closer at a nested suite's depth ends the suite (`lex.nested.closer`).
5. Layout tokens steer the parser and stay out of the green tree. They
   are zero-width positions between real tokens, so `TokenIdx` indexes
   real tokens only.
6. **Recovery.** `invalid-dedent`: report, go on at the enclosing level.
   An indentation no suite opened: the cursor emits an `Indent` and the
   parser reports `unexpected-indentation`, then reads the lines as part
   of the current suite. A closure end-rule violation: `syntax-error`,
   then the closure's suite closes at that line.

### 4.3 Skim Mode And The Header Pass

The skim (`selfhost/src/syntax/skim.hd`) scans the logical lines of a
file's tokens for body ranges and use lines without building a tree, and
`selfhost/src/syntax/file_skim.hd` makes from them what the driver keeps of the
file, its `FileSkim` (`src/skim.rs`): source, api-text, template-text,
code-line and documentation hashes; code-line starts; the path and names of
each `use` line; and what says that a later pass has something to read in it.
The syntax stage skims the tokens it parses, and gives the skim as one of its
columns (§4.7), in the form that the driver's record and std's manifest hold.
The full parse reports syntax errors when the module is checked.
`selfhost/tests/skim.hd` checks the scanner against full parsing on std, dogfood
and example files.

A build script runs no stage, and `hd_driver`'s needs std's manifest, which
holds the skim of each file, and the browser's bundle.
`scripts/build-stages.sh` writes both with the last release's build of
`selfhost/src/bin/std_files.hd`.

### 4.4 Parser And Green Tree

**Parser.** The parser is an hd program (`selfhost/src/syntax/parser.hd`):
hand-written recursive descent. `parse` runs it (§4.7).
It emits an event for each node's start and end into one vector and
builds the flat tree from it in one pass. Tokens are taken in order, so
an event holds only how many came before it, and no token has an event
of its own. `precede` wraps a finished node through its start's distance
to the new one; a start that is never completed (`abandon`) makes no node.

- **Recovery sets.** A `Newline` or `Dedent` ends a statement. A token at
  column 0 always starts a new top-level item, so one broken item never
  swallows the next (`errors-per-run`). `Parse::broken` lists the
  top-level children whose parse raised an error, wherever it stands (a
  name missing before the next item's keyword is reported at that
  keyword), and those another diagnostic falls in, each owning the source
  up to the next child; no check reads them (`grammar.recovery.item`), and the
  list is empty, at no cost, for a clean parse. Inside brackets, the closing
  delimiter and `,` are the recovery set. Junk is wrapped in an `ERROR`
  node. The parser reports only the first error in a statement, and none
  where the lexer already reported.
  Inside brackets, the column-0 tokens that start an item are `fn name`,
  `struct`, `enum`, `trait`, `impl`, `type`, `pub` and `tests`; no
  bracketed construct holds one, since a nested suite is indented deeper
  than its statement. The lexer's delimiter matching reports the openers
  still open there as `unclosed-delimiter` and records the token in
  `TokenBuf::resync`; the layout cursor drops the bracket depth to zero
  at it, and the parser suppresses errors only from each unclosed opener
  through the token that ended its scope (`grammar.recovery.unclosed`).
  Other column-0 lines (closers, operands, `@`, `use`) still continue
  the brackets.
  An item whose only errors leave its tree whole is listed in
  `Parse::whole` for an analysis that reports nothing (`cli.lsp.documents`):
  delimiters left open, and a `.` with no member name at the end of a
  logical line or before a closer. That dot stands alone in the tree and
  the receiver stays whole; whether a line break ends the logical line
  is the layout cursor's answer on a copy of it.
- **Progress and depth.** Each repetition consumes at least one token,
  into an `ERROR` node if the grammar made no progress. Brackets, blocks,
  closures and interpolations share one depth counter. At 160 the parser
  reports `nesting-too-deep` once and skips the balanced remainder. An
  `else if` chain is one `IfExpr` whose `ElseIfClause` branches are
  siblings, parsed by a loop, so a branch adds no depth
  (`flow.if.else-if`); the checker and the Wasm emitter also walk the
  chain with a loop, so its length costs no stack depth.
- **Operators.** Precedence climbing. A left-associative chain loops
  instead of recursing, so its length costs no stack depth; recursion is
  bounded by the number of precedence levels. Comparisons report
  `comparison-chaining`, and ranges do not chain.
- **Chain limit.** The tree a chain builds is still one level per link,
  and every later walk recurses over it. So `binary` and `postfix` count
  the links on the deepest path below the node they return, brackets
  included (`grammar.limit.chain`): each takes `Parser::links` before
  its first operand and reads its operands' counts from it, a few
  integer operations per operand and none per other node. A call of a
  member or a path is one link with its name, so a link is at most two
  levels. Past 10,000 (`MAX_CHAIN_LINKS`) the parser reports
  `nesting-too-deep` once, at the first link past it, and skips the rest
  of the chain into an `ERROR` node. Below it, check, fmt and build fit
  `hd_sched::pool::WORKER_STACK`, which `hd` gives its command thread
  too. The browser build (`chain_limit` in `selfhost/src/driver.hd`) limits a chain to
  500 links: its frames live on the engine's fixed stack, about 1 MiB
  in V8. A type's `?`
  suffix builds the same left-deep tree in a loop, so `ty` counts its
  marks against the same limit and skips the rest of a longer suffix.
  A prefix operator (`*`, `-`, `+`, `!`, `~`, `&`, `&mut`) and a
  `**` are one link each: `unary` reads a run of them, and the
  right-associative `**` tail, in one loop over an explicit stack of
  frames that a recursive descent would hold, completes the nodes
  bottom-up as their operands finish, and checks the limit top-down as
  each frame is pushed, so the first operator past it in source order is
  the one reported. O(links) time, no native stack per link.
- **Grammar checks.** A path-only alias such as `use a.b as c` parses.
  An associated type is only `type Name` in a trait or `type Name = Type`
  in an impl; `type Item < Eq = i32` is a `syntax-error`.

**Green tree** (`src/green.rs`).

```rust
pub struct GreenTree {
    kind: Vec<SyntaxKind>,        // u16
    first_token: Vec<TokenIdx>,
    last_token: Vec<TokenIdx>,    // inclusive
    subtree_len: Vec<u32>,        // preorder: node i's subtree is i .. i + subtree_len[i]
}
pub struct NodeRef<'t> { tree: &'t GreenTree, index: NodeIdx }
```

- Preorder with subtree sizes: a child walk is a loop, and skipping a
  subtree is one addition. `parent_links` builds parent links on demand;
  `parent` keeps them, built on its first question.
- **Typed views.** Two: `Decl` (any named declaration) and `ImplDecl`
  (`header_types`). The resolver, checker and lints read children by
  kind (`NodeRef::part`, `Src::child`).
- **No red tree and no incremental reparse.** A whole file reparses
  quickly.
- About 14 bytes per node.
- **`dyn` types.** `dyn` followed by a trait path, its arguments and
  bindings is a `DynType` node, as in `dyn Supplier[Item = i32]`. A bare
  trait name in type position parses as a named type: only resolution
  knows the name is a trait, so resolution reports it, with a fix-it
  that inserts `dyn`.
- **No GADT forms.** A variant has no result-type annotation.

### 4.5 Header Extraction And The API Text Hash

Each skim carries an **api text hash**, a cache key input: the hash
of the token kinds and texts, and the layout tokens, of everything that
can change its unit's interface:

- every `use` and `pub use` line, except test-only ones;
- every declaration header, private ones included, without bodies;
- every field and variant of every `struct` and `enum`, private ones
  included, since derived bounds read member types
  ([`annot.bound.params`](../../spec/lang/14-annotations.md#r-annot.bound.params));
- decorators, `@derive`, `@error` and their message strings;
- template bodies, and the default and fact token ranges;
- a function body that declares a local `struct`, `enum`, `trait`, `impl`
  or `type`, since those lift to module items and a local impl is in the
  unit interface.

Left out: other function bodies, `tests:` blocks, top-level statements,
comments, doc comments and whitespace.

**Layout is hashed.** `api_hash` (`selfhost/src/syntax/skim.hd`) walks the raw
`TokenBuf` and logical lines.

- **What it cuts.** It cuts function bodies, `tests:` blocks and
  top-level statements. A top-level statement is a column-0 logical line
  that starts no declaration, `use`, decorator or `tests:`.
- **Local items.** A body or statement that declares a local item stays.
- **Layout markers.** It adds a line marker, plus indent or dedent
  markers from an indentation stack, at each logical line's first token.
  So a line break inside brackets changes nothing.
- **Body detection.** It also reads logical lines, so a header split
  inside its brackets still has its body cut.

Private items a template names are no exception. A private function that
a template body names has a written result type, and its omitted `$`
clause means the empty row
([crates/hd_iface/DESIGN.md §4.10.1](../hd_iface/DESIGN.md#4101-header-validation-stages)).
So its header text is its whole interface, and an edit to its body
changes no api text hash. Default and fact token ranges stay in the hash
because they are header text; the interface keeps only whether a default
exists and a fact's type, so the deep hash cuts off an edit inside them.

The unit interface key uses these hashes instead of source hashes
(`Keys.read` in `selfhost/src/graph/keys.hd`). So a body edit never
rebuilds its unit's interface. A private header edit rebuilds it, but
the rebuilt blob's deep hash changes only if the public part changed.
This two-level cutoff avoids Swift's over-invalidation, where adding a
private function recompiles every user
([swift #92617](https://github.com/swiftlang/swift/issues/92617)).

### 4.6 Item Index

`parse` builds `Parse::items` (`src/parse.rs`), the header nodes
of top-level items, in source order. The list carries no names, kinds,
parents, interface records or synthetic impls. The stages after it keep their own
item tables (`selfhost/src/resolve/lower.hd`) and reads `Parse::items`
for a binary search.

### 4.7 The Stage Frame

The front stage (#3384, `hd_driver::selfhost`) runs outside this
crate, as an hd program under Wasmtime or Node, one instance per run
([crates/hd_iface/DESIGN.md §4.13](../hd_iface/DESIGN.md#413-the-stage-frame)), and
hands back the columns this crate builds. `src/columns.rs` holds the
column tags and the code that takes them. The stage reads its source and gives each column through its
`@host` trait, whose lists are lent to the compiler's native provider for
the call (`module.host.package.native-references`, the provider is
[`hd_stages_wasmtime`](../hd_stages_wasmtime/src/lib.rs)). The trait is
`selfhost/src/host.hd`'s `Compiler`, and the stage is the `selfhost`
package's executable `syntax-stage`:

```text
source_len() -> usize; source(into: &mut List[u8])
bytes(tag, &List[u8]); halves(tag, &List[u16]); words(tag, &List[u32])
```

A tool that parses without a driver run (`hd fmt`, `hd lsp`) uses the
`syntax-stage` executable, a fresh instance per file. It gives the same
tags through the same methods, but reads its file by `source`; the front
stage reads a file's text as the answer to a request.

The tags are `columns::Tag`, numbered from 1: the token columns of
`TokenBuf` (`TokKind` u8, `TokStart`, `TokEnd`, `LineFirst`,
`LineStart`, `LineTok` u32, `LineIndent` u16, `LineFlags` u8,
`ComStart`, `ComEnd` u32, `ComKind` u8, `Resync` u32) and
`LexDiagnostics`; then the tree columns of `GreenTree` (`NodeKind` u16,
`NodeFirst`, `NodeLast`, `NodeLen` u32), `ParseDiagnostics`, `Broken`
and `Whole`; then `Skim` u8, the file's skim as `FileSkim::read` takes it
(§4.3). A diagnostic list is bytes: a count, then per record the
code's name (so a stage never depends on `Code`'s numbering), severity,
span, message and fixes, each string a little-endian `u32` length and
UTF-8 bytes (`columns::encode_diagnostics`).

A stage gives every column, and they make the whole `Parse`
(`Parse::items` is rebuilt from the tree); or none, which declines the
file, an internal error since there is no other parser.
`Columns::put` copies each column once, from the lent slice into its
Rust type, and checks each element as it copies: every kind in range,
every offset inside the source. `Columns::finish` then checks what one
column says of another: every token and node index inside its table,
every subtree inside the tree, every column of a table the same length.
Columns that fail are a stage bug, reported as an internal error. Cost:
O(column bytes), one copy per column (`work::count_column_copies`).
`TokenBuf::symbols` does not cross: the driver interns them.

A text that no file's parse covers, as a signature, is lexed by the `lex`
stage (`selfhost/src/bin/lex_stage.hd`), one instance per process that takes
each text as a job (`hd_stages::Texts`). It gives the token columns alone
(`Columns::finish_tokens`). The same stage reads the include lines and
the doc tests of source files (`hd_stages::examples`), one job for all of
a command's files.
