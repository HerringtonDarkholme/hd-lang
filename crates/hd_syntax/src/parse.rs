//! A file's parse, which every later stage reads: the tokens, the green
//! tree and what they report. The parser is written in hd
//! (`selfhost/src/syntax/`): its stage's columns make it ([`crate::columns`]).

use hd_base::lines::LineIndex;
use hd_base::{NodeIdx, TokenIdx};
use hd_diag::{Code, Diagnostic};

use crate::{GreenTree, SyntaxKind, TokenBuf, lex};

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
    /// Whether the stage that built this stopped at a compiler bug
    /// ([`Self::stopped`]).
    stopped: bool,
}

impl Parse {
    /// The 1-based line and column, in characters, of byte `at` of
    /// `text`, the text this was parsed from (at most its length).
    #[must_use]
    pub fn line_column(&self, text: &str, at: usize) -> (usize, usize) {
        let lines = self.lines.get_or_init(|| LineIndex::new(text.as_bytes()));
        lines.line_column(at.min(text.len()))
    }

    /// A parse of a stage's columns ([`crate::columns::Syntax::into_parse`]):
    /// the item index is built from the tree.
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
                TokenBuf::of_empty_file(),
                GreenTree::empty(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
        }
    }

    /// The parse of a text no parser could take, `why` as its internal error.
    fn failed(why: &str) -> Parse {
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

/// The parse of `source`, by the parser that [`install_parser`] gave. One
/// that fails gives a parse whose diagnostic is an internal error saying why.
#[must_use]
pub fn parse(source: &[u8]) -> Parse {
    let Ok(text) = core::str::from_utf8(source) else {
        // The lexer's one diagnostic says so.
        let lexed = lex(source);
        let none = vec![TokenIdx::NONE];
        let root = GreenTree::from_columns(vec![SyntaxKind::Root], none.clone(), none, vec![1]);
        return Parse::from_parts(lexed.tokens, root, lexed.diagnostics, vec![], vec![]);
    };
    match PARSER.get().map(|parser| parser(text)) {
        Some(Ok(parse)) => parse,
        Some(Err(why)) => Parse::failed(&why),
        None => Parse::failed("no parser is installed"),
    }
}

/// Why a text has no tokens or no parse, reported at its start.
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

static PARSER: std::sync::OnceLock<Parser> = std::sync::OnceLock::new();

/// Gives [`parse`] the parser it calls, for the rest of the process. The
/// first one stays.
pub fn install_parser(parser: Parser) {
    let _ = PARSER.set(parser);
}

fn build_item_index(tree: &GreenTree) -> Vec<NodeIdx> {
    tree.root()
        .children()
        .filter(|child| !matches!(child.kind(), SyntaxKind::UseDecl | SyntaxKind::Error))
        .map(crate::green::NodeRef::index)
        .collect()
}
