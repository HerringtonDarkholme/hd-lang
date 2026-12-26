//! A typed view of one parsed file (`crates/hd_syntax/DESIGN.md` §4.4 "typed views"): tokens,
//! text and spans of the full parser's green tree.

use hd_base::{FileId, Span, TokenIdx};
use hd_syntax::{NodeRef, Parse, SyntaxKind, TokenKind};

#[derive(Clone, Copy)]
pub struct Src<'a> {
    pub parse: &'a Parse,
    pub text: &'a str,
    pub file: FileId,
}

impl<'a> Src<'a> {
    #[must_use]
    pub fn root(&self) -> NodeRef<'a> {
        self.parse.tree.root()
    }
    /// The top-level children a check reads: every one but those whose
    /// source holds a parse diagnostic (`grammar.recovery.item`).
    pub fn items(&self) -> impl Iterator<Item = NodeRef<'a>> + use<'a> {
        let parse = self.parse;
        parse
            .tree
            .root()
            .children()
            .filter(move |c| !parse.is_broken(c.index()))
    }
    /// The top-level declarations of [`Self::items`], each with its name:
    /// functions, structs, enums, traits and `type`s.
    pub fn declarations(&self) -> impl Iterator<Item = (&'a str, NodeRef<'a>)> + use<'a> {
        let src = *self;
        self.items()
            .filter(|n| {
                matches!(
                    n.kind(),
                    SyntaxKind::FnDecl
                        | SyntaxKind::StructDecl
                        | SyntaxKind::EnumDecl
                        | SyntaxKind::TraitDecl
                        | SyntaxKind::TypeDecl
                )
            })
            .map(move |n| (src.text(n.name_part(&src.parse.tokens)), n))
    }
    #[must_use]
    pub(crate) fn first(&self, n: NodeRef<'_>) -> TokenIdx {
        self.parse.tree.span_tokens(n.index()).0
    }
    #[must_use]
    pub(crate) fn last(&self, n: NodeRef<'_>) -> TokenIdx {
        self.parse.tree.span_tokens(n.index()).1
    }
    #[must_use]
    pub fn tkind(&self, t: TokenIdx) -> Option<TokenKind> {
        (t.get().is_some() && t.idx() < self.parse.tokens.len()).then(|| self.parse.tokens.kind(t))
    }
    #[must_use]
    pub fn text(&self, t: TokenIdx) -> &'a str {
        if self.tkind(t).is_none() {
            return "";
        }
        let text = self.parse.tokens.text(t, self.text);
        if self.parse.tokens.kind(t) == TokenKind::RawIdent {
            // A raw identifier's name is the text between the backticks.
            return text.trim_matches('`');
        }
        text
    }
    /// The tokens of a node, in order.
    pub(crate) fn tokens(&self, n: NodeRef<'_>) -> impl Iterator<Item = TokenIdx> + use<'a> {
        let (lo, hi) = self.parse.tree.span_tokens(n.index());
        let range = if lo.get().is_some() && hi.get().is_some() {
            lo.raw()..hi.raw() + 1
        } else {
            0..0
        };
        range.map(TokenIdx::from_raw)
    }
    /// The first identifier after the node's first keyword of `kw`.
    #[must_use]
    pub fn name_after(&self, n: NodeRef<'_>, kw: TokenKind) -> Option<TokenIdx> {
        let mut seen = false;
        for t in self.tokens(n) {
            match self.tkind(t) {
                Some(k) if k == kw => {
                    seen = true;
                }
                Some(TokenKind::Ident | TokenKind::RawIdent) if seen => return Some(t),
                // ruled out: a match on a token kind; every other token comes before the keyword or is not a name.
                _ => {}
            }
        }
        None
    }
    #[must_use]
    pub fn first_ident(&self, n: NodeRef<'_>) -> Option<TokenIdx> {
        self.tokens(n)
            .find(|t| matches!(self.tkind(*t), Some(TokenKind::Ident | TokenKind::RawIdent)))
    }
    #[must_use]
    pub fn is_pub(&self, n: NodeRef<'_>) -> bool {
        n.direct_token(&self.parse.tokens, TokenKind::KwPub)
            .is_some()
    }
    #[must_use]
    pub fn child(n: NodeRef<'a>, kind: SyntaxKind) -> Option<NodeRef<'a>> {
        n.children().find(|c| c.kind() == kind)
    }
    #[must_use]
    pub fn span(&self, n: NodeRef<'_>) -> Span {
        let (lo, hi) = self.parse.tree.span_tokens(n.index());
        match (self.tkind(lo), self.tkind(hi)) {
            (Some(_), Some(_)) => Span {
                file: self.file,
                lo: self.parse.tokens.span(lo).0,
                hi: self.parse.tokens.span(hi).1,
            },
            _ => Span {
                file: self.file,
                lo: 0,
                hi: 0,
            },
        }
    }
    #[must_use]
    pub fn token_span(&self, t: TokenIdx) -> Span {
        if self.tkind(t).is_none() {
            return Span {
                file: self.file,
                lo: 0,
                hi: 0,
            };
        }
        let (lo, hi) = self.parse.tokens.span(t);
        Span {
            file: self.file,
            lo,
            hi,
        }
    }
}
