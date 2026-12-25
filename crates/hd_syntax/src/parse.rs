//! A file's parse, which every later stage reads: the tokens, the green
//! tree and what they report. The Rust parser (`crate::parser`) makes it, or a
//! ported stage's columns do ([`crate::columns`]).

use hd_base::NodeIdx;
use hd_base::lines::LineIndex;
use hd_diag::{Code, Diagnostic};

use crate::{CommentKind, GreenTree, SyntaxKind, TokenBuf, lex};

#[derive(Clone, Debug)]
pub struct Parse {
    pub tokens: TokenBuf,
    pub tree: GreenTree,
    pub diagnostics: Vec<Diagnostic>,
    /// The root's children but `use` and error nodes, in order.
    pub items: Vec<NodeIdx>,
    /// The top-level children that hold a parse error, in tree order
    /// ([`broken_items`]). Empty, with no work done, for a clean
    /// parse.
    pub broken: Vec<NodeIdx>,
    /// The broken items whose trees are whole (`cli.lsp.documents`):
    /// their only diagnostics are delimiters the lexer found unclosed,
    /// each closed where its scope ends, and member names missing after a
    /// `.`, which leave the receiver whole. An analysis that reports
    /// nothing may check them.
    pub whole: Vec<NodeIdx>,
    /// The parsed text's line index, built on the first
    /// [`Self::line_column`], so every position located in the file,
    /// from any thread, shares one pass over its bytes.
    lines: std::sync::OnceLock<LineIndex>,
    /// Where a `use` that imports a missing name goes, found on the
    /// first [`Self::use_insertion`].
    use_at: std::sync::OnceLock<UseInsertion>,
    /// Whether the stage that built this stopped at a compiler bug
    /// ([`Self::stopped`]).
    stopped: bool,
}

/// Where a `use` that imports a missing name goes ([`Parse::use_insertion`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseInsertion {
    /// The byte the `use` line is inserted at.
    pub at: u32,
    /// It follows another `use`: the insertion starts a line at the end
    /// of that one. Otherwise it is a line of its own and a blank line.
    pub after_use: bool,
    /// The line ending the file uses there, `"\r\n"` or `"\n"`, so the
    /// added line does not mix endings.
    pub newline: &'static str,
}

impl Parse {
    /// The 1-based line and column, in characters, of byte `at` of
    /// `text`, the text this was parsed from (at most its length).
    #[must_use]
    pub fn line_column(&self, text: &str, at: usize) -> (usize, usize) {
        let lines = self.lines.get_or_init(|| LineIndex::new(text.as_bytes()));
        lines.line_column(at.min(text.len()))
    }

    /// Where a `use` declaration that imports a missing name goes in
    /// `text`, the text this was parsed from, and whether it follows
    /// another `use`. After one, it goes at the end of the line of the
    /// file's last top-level `use`. Otherwise it goes at the start of the
    /// file or after the module's lifecycle line, or after the module
    /// documentation block and the blank line
    /// that follows it (`lex.doc.module.v2`), which a `use` before it would
    /// detach. The line takes the file's line ending: the one of the line
    /// it follows, else the file's first. Found on the first call, by one
    /// pass over the top-level items; every later call shares it.
    #[must_use]
    pub fn use_insertion(&self, text: &str) -> UseInsertion {
        *self.use_at.get_or_init(|| {
            let to_u32 = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
            let after_line = |at: usize| {
                text.get(at..)
                    .and_then(|t| t.find('\n'))
                    .map_or(text.len(), |i| at + i)
            };
            // Whether the line ending at the `\n` at `end` is `\r\n`.
            let crlf_at = |end: usize| end > 0 && text.as_bytes().get(end - 1) == Some(&b'\r');
            let first = text.find('\n');
            let newline = |crlf: bool| if crlf { "\r\n" } else { "\n" };
            let file_newline = newline(first.is_some_and(crlf_at));
            let last_use = self
                .tree
                .root()
                .children()
                .filter(|c| c.kind() == SyntaxKind::UseDecl)
                .last();
            if let Some(u) = last_use {
                let (_, last) = self.tree.span_tokens(u.index());
                let end = after_line(self.tokens.end[last.idx()] as usize);
                // A `\r\n` line ends before its `\r`.
                if end < text.len() && crlf_at(end) {
                    return UseInsertion {
                        at: to_u32(end - 1),
                        after_use: true,
                        newline: "\r\n",
                    };
                }
                let newline = if end < text.len() { "\n" } else { file_newline };
                return UseInsertion {
                    at: to_u32(end),
                    after_use: true,
                    newline,
                };
            }
            // The module's lifecycle line stays the file's first
            // (`grammar.annot.module-line`).
            let mark = self.tokens.module_mark(text);
            let top = UseInsertion {
                at: match mark {
                    0 => 0,
                    n => to_u32((after_line(self.tokens.end[n - 1] as usize) + 1).min(text.len())),
                },
                after_use: false,
                newline: file_newline,
            };
            // The module documentation comes before the first token past it.
            let first_token = self.tokens.start.get(mark).map_or(u32::MAX, |&s| s);
            let before = self.tokens.com_start.partition_point(|&s| s < first_token);
            let Some(doc) = self.tokens.com_kind[..before]
                .iter()
                .rposition(|k| *k == CommentKind::ModuleDoc)
            else {
                return top;
            };
            // Past the end of its last line, and the blank line after it.
            let blank = after_line(self.tokens.com_end[doc] as usize);
            let at = after_line((blank + 1).min(text.len()));
            UseInsertion {
                at: to_u32((at + 1).min(text.len())),
                ..top
            }
        })
    }

    /// A parse of a stage's columns (`frame::Syntax::into_parse`): the
    /// item index is the tree's, as [`parse_lexed`] builds it.
    pub(crate) fn from_parts(
        tokens: TokenBuf,
        tree: GreenTree,
        diagnostics: Vec<Diagnostic>,
        broken: Vec<NodeIdx>,
        whole: Vec<NodeIdx>,
    ) -> Parse {
        let items = build_item_index(&tree);
        Parse {
            tokens,
            tree,
            diagnostics,
            items,
            broken,
            whole,
            lines: std::sync::OnceLock::new(),
            use_at: std::sync::OnceLock::new(),
            stopped: false,
        }
    }

    /// The parse of a file whose syntax stage stopped at a compiler bug,
    /// which its caller reports: no token and no item, and not clean
    /// ([`Self::is_ok`]), so nothing reads the file as written and no
    /// cache entry certifies it.
    #[must_use]
    pub fn stopped() -> Parse {
        Parse {
            stopped: true,
            ..Parse::from_parts(
                lex(b"").tokens,
                GreenTree::empty(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
        }
    }

    /// The parse of a text no parser could take, `why` as its internal error.
    #[cfg(not(feature = "rust-syntax"))]
    pub(crate) fn failed(why: &str) -> Parse {
        Parse {
            diagnostics: vec![internal_error(why)],
            ..Parse::stopped()
        }
    }

    /// Whether the parse is clean: no diagnostic, and its stage did not
    /// stop ([`Self::stopped`]).
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.diagnostics.is_empty() && !self.stopped
    }

    /// Whether top-level child `node` holds a diagnostic of this parse,
    /// so no check reads it (`grammar.recovery.item`).
    #[must_use]
    pub fn is_broken(&self, node: NodeIdx) -> bool {
        !self.broken.is_empty()
            && self
                .broken
                .binary_search_by_key(&node.raw(), |n| n.raw())
                .is_ok()
    }

    #[must_use]
    pub fn diagnostic_codes(&self) -> Vec<Code> {
        self.diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    }
}

/// The parse of `source`: the Rust parser's, or without `rust-syntax` the
/// one [`install_parser`] gave. One that fails gives a parse whose
/// diagnostic is an internal error saying why.
#[must_use]
pub fn parse(source: &[u8]) -> Parse {
    #[cfg(feature = "rust-syntax")]
    {
        crate::parse_lexed(source, lex(source))
    }
    #[cfg(not(feature = "rust-syntax"))]
    {
        let text = match core::str::from_utf8(source) {
            Ok(text) => text,
            Err(why) => return Parse::failed(&format!("the text to parse is not UTF-8: {why}")),
        };
        match PARSER.get().map(|parser| parser(text)) {
            Some(Ok(parse)) => parse,
            Some(Err(why)) => Parse::failed(&why),
            None => Parse::failed("this build has no Rust parser, and no ported one is installed"),
        }
    }
}

/// Why a text has no tokens or no parse, reported at its start.
#[cfg(not(feature = "rust-syntax"))]
pub(crate) fn internal_error(why: &str) -> Diagnostic {
    let start = hd_base::Span {
        file: hd_base::FileId::from_raw(0),
        lo: 0,
        hi: 0,
    };
    Diagnostic::internal_error(start, why)
}

/// Parses a text, or says why it could not.
pub type Parser = fn(&str) -> Result<Parse, String>;

#[cfg(not(feature = "rust-syntax"))]
static PARSER: std::sync::OnceLock<Parser> = std::sync::OnceLock::new();

/// Gives a build without the Rust parser the one [`parse`] calls, for the
/// rest of the process. The first one stays. A build with it has no use for one.
pub fn install_parser(parser: Parser) {
    #[cfg(not(feature = "rust-syntax"))]
    let _ = PARSER.set(parser);
    #[cfg(feature = "rust-syntax")]
    let _ = parser;
}

fn build_item_index(tree: &GreenTree) -> Vec<NodeIdx> {
    tree.root()
        .children()
        .filter(|child| !matches!(child.kind(), SyntaxKind::UseDecl | SyntaxKind::Error))
        .map(crate::green::NodeRef::index)
        .collect()
}
