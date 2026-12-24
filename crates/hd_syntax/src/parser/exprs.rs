//! Expressions (02-grammar.md: Expressions, Control-Flow Expressions,
//! Comprehensions, Requirements And Provider Contexts). Binary operators
//! climb by binding power; each level keeps its own node kind.

use hd_diag::Code;

use super::{Ctx, Done, Parser, u32_of};
use crate::layout::SuiteKind;
use crate::{Layout, SyntaxKind, TokenKind};

/// Binding power and node of an infix operator.
pub(super) fn infix(kind: TokenKind) -> Option<(u8, SyntaxKind)> {
    Some(match kind {
        TokenKind::OrOr => (1, SyntaxKind::LogicalOrExpr),
        TokenKind::AndAnd => (2, SyntaxKind::LogicalAndExpr),
        TokenKind::EqEq
        | TokenKind::NotEq
        | TokenKind::Lt
        | TokenKind::LtEq
        | TokenKind::Gt
        | TokenKind::GtEq
        | TokenKind::KwIs => (3, SyntaxKind::ComparisonExpr),
        TokenKind::PipeGt => (4, SyntaxKind::PipeExpr),
        TokenKind::Pipe => (5, SyntaxKind::BitwiseOrExpr),
        TokenKind::Caret => (6, SyntaxKind::BitwiseXorExpr),
        TokenKind::Amp => (7, SyntaxKind::BitwiseAndExpr),
        TokenKind::Shl | TokenKind::Shr => (8, SyntaxKind::ShiftExpr),
        TokenKind::Plus | TokenKind::Minus => (9, SyntaxKind::AdditiveExpr),
        TokenKind::Star | TokenKind::Slash | TokenKind::Percent => {
            (10, SyntaxKind::MultiplicativeExpr)
        }
        _ => return None,
    })
}

/// Postfix-expression kinds: the callee of a trailing block call.
fn is_postfix(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::NameExpr
            | SyntaxKind::VariantExpr
            | SyntaxKind::FieldExpr
            | SyntaxKind::CallExpr
            | SyntaxKind::PathExpr
            | SyntaxKind::TypeArgsExpr
            | SyntaxKind::IndexExpr
    )
}

impl Parser<'_> {
    pub(crate) fn can_begin_expr(&mut self) -> bool {
        self.current().is_some_and(|kind| {
            matches!(
                kind,
                TokenKind::Ident
                    | TokenKind::RawIdent
                    | TokenKind::Placeholder
                    | TokenKind::Number
                    | TokenKind::String
                    | TokenKind::StrHead
                    | TokenKind::Char
                    | TokenKind::LParen
                    | TokenKind::LBracket
                    | TokenKind::LBrace
                    | TokenKind::Dot
                    | TokenKind::Plus
                    | TokenKind::Minus
                    | TokenKind::Bang
                    | TokenKind::Tilde
                    | TokenKind::Amp
                    | TokenKind::Star
                    | TokenKind::Dollar
                    | TokenKind::DotDot
                    | TokenKind::DotDotEq
                    | TokenKind::KwSelfType
                    | TokenKind::KwSelfValue
                    | TokenKind::KwTrue
                    | TokenKind::KwFalse
                    | TokenKind::KwPass
                    | TokenKind::KwIf
                    | TokenKind::KwFor
                    | TokenKind::KwWhile
                    | TokenKind::KwMatch
                    | TokenKind::KwFn
            )
        })
    }

    /// The token may begin a range's end bound (`grammar.expr.range.open-end`).
    fn can_begin_operand(&mut self) -> bool {
        self.can_begin_expr()
            && !matches!(
                self.current(),
                Some(
                    TokenKind::KwIf
                        | TokenKind::KwFor
                        | TokenKind::KwWhile
                        | TokenKind::KwMatch
                        | TokenKind::KwFn
                        | TokenKind::DotDot
                        | TokenKind::DotDotEq
                )
            )
    }

    pub(crate) fn prefixed_string(&mut self, n: usize) -> bool {
        self.nth_text(n)
            .as_bytes()
            .first()
            .is_some_and(|byte| *byte != b'"')
    }

    pub(crate) fn expr(&mut self, ctx: Ctx) -> Done {
        if !self.enter() {
            let marker = self.start();
            self.skip_balanced();
            return self.complete(marker, SyntaxKind::Error);
        }
        let done = self.expr_inner(ctx);
        self.leave();
        done
    }

    /// `name := expr`, the name being the current token.
    fn binding_expr(&mut self, ctx: Ctx) -> Done {
        let marker = self.start();
        self.token_node(SyntaxKind::BindingPattern);
        self.bump(); // :=
        let inner = if ctx == Ctx::Rhs { Ctx::Closed } else { ctx };
        self.expr(inner);
        self.complete(marker, SyntaxKind::BindingExpr)
    }

    fn expr_inner(&mut self, ctx: Ctx) -> Done {
        if matches!(self.current(), Some(TokenKind::Ident | TokenKind::RawIdent))
            && self.nth(1) == Some(TokenKind::ColonEq)
        {
            return self.binding_expr(ctx);
        }
        if let Some(kind) = self.current()
            && kind.is_keyword()
            && self.nth(1) == Some(TokenKind::ColonEq)
        {
            // grammar.tests.keyword: a reserved word never names a binding.
            self.expected_name("a binding name");
            self.bound_keywords.push(kind);
            return self.binding_expr(ctx);
        }
        if self.suite_start() {
            let bad = match ctx {
                Ctx::Closed => true,
                Ctx::Inline => matches!(self.current(), Some(TokenKind::KwIf | TokenKind::KwMatch)),
                _ => false,
            };
            if bad {
                // grammar.closed.*, grammar.inline.no-if
                let message = if ctx == Ctx::Closed {
                    "an expression followed by another token outside brackets cannot end in a suite"
                        .to_owned()
                } else {
                    format!(
                        "a same-line suite cannot contain '{}'; put the body on an indented line",
                        self.nth_text(0)
                    )
                };
                self.error(Code::SyntaxError, &message);
            }
            let done = self.suite_expr(ctx);
            if ctx == Ctx::Continued && self.suite_inline {
                // grammar.continued.no-same-line-suite
                self.error(Code::SyntaxError, "a same-line suite cannot end an expression that is followed by another token inside brackets");
            }
            return done;
        }
        let done = self.range_expr();
        if matches!(ctx, Ctx::Stmt | Ctx::Rhs) && self.at(TokenKind::Colon) {
            return self.trailing_block(done, ctx);
        }
        done
    }

    /// `postfix_expression ":" indented_suite_body`.
    fn trailing_block(&mut self, callee: Done, ctx: Ctx) -> Done {
        if !is_postfix(callee.kind()) {
            // grammar.call.trailing-block.accepted
            self.expected("a line ending");
            return callee;
        }
        if !self.nth_line_first(1) && self.nth(1).is_some() {
            // grammar.call.trailing-block.next-line, grammar.stmt.typed-binding.let
            if ctx == Ctx::Stmt && callee.kind() == SyntaxKind::NameExpr {
                let error = self.errors.len();
                self.error(
                    Code::MissingLet,
                    "a binding with a type annotation must begin with 'let'; write `let x: T = ...`, or `x := ...` without the type",
                );
                let at = self.pos();
                let line = self.toks.line_of(self.toks.start[at]);
                let end = self
                    .toks
                    .line_start
                    .get(line + 1)
                    .copied()
                    .unwrap_or(u32::MAX);
                let initialized = (at + 1..self.toks.len())
                    .take_while(|&i| self.toks.start[i] < end)
                    .any(|i| self.toks.kind[i] == TokenKind::Eq);
                if initialized {
                    let (lo, _) = self.token_span(at.saturating_sub(1));
                    self.fix_error(
                        error,
                        "insert `let` before the binding",
                        &[(lo, lo, "let ")],
                    );
                }
            } else {
                let found = self.toks.describe(self.pos() + 1, self.src);
                let message = format!("expected a line ending after ':', found {found}");
                self.error(Code::SyntaxError, &message);
            }
            self.recover_line();
            return callee;
        }
        let marker = self.precede(callee);
        self.bump(); // :
        self.suite(false, Ctx::Inline);
        self.complete(marker, SyntaxKind::TrailingCallExpr)
    }

    fn suite_start(&mut self) -> bool {
        match self.current() {
            Some(TokenKind::KwIf | TokenKind::KwFor | TokenKind::KwWhile | TokenKind::KwMatch) => {
                true
            }
            Some(TokenKind::KwFn) => match self.nth(1) {
                Some(TokenKind::LParen) => true,
                Some(TokenKind::Bang) => self.nth(2) == Some(TokenKind::LParen),
                _ => false,
            },
            Some(TokenKind::Dollar) => {
                self.nth(1) == Some(TokenKind::Dot) && self.nth_text(2) == "with"
            }
            _ => false,
        }
    }

    fn suite_expr(&mut self, ctx: Ctx) -> Done {
        match self.current() {
            Some(TokenKind::KwIf) => self.if_expr(ctx),
            Some(TokenKind::KwFor) => self.for_expr(ctx),
            Some(TokenKind::KwWhile) => self.while_expr(ctx),
            Some(TokenKind::KwMatch) => self.match_expr(ctx),
            Some(TokenKind::KwFn) => self.closure(),
            _ => self.context_expr(),
        }
    }

    /// `else` continues the construct: directly, or on the next line after
    /// a same-line suite (whose `SUITE_END` replaces the `NEWLINE`).
    fn at_else(&mut self) -> bool {
        if self.at(TokenKind::KwElse) {
            return true;
        }
        if self.suite_closed
            && self.suite_inline
            && self.at_layout(Layout::Newline)
            && self.cur.pending() == [Layout::Newline]
            && self.toks.kind.get(self.pos()) == Some(&TokenKind::KwElse)
        {
            self.cur.bump();
            return true;
        }
        false
    }

    /// Recover only the invalid `elif condition:` continuation of an if.
    /// Calls and bindings named `elif` remain ordinary expressions.
    fn at_elif(&mut self) -> bool {
        let at = self.pos();
        if self.toks.kind.get(at) != Some(&TokenKind::Ident)
            || self.nth_text(0) != "elif"
            || !matches!(
                self.toks.kind.get(at + 1),
                Some(
                    TokenKind::Ident
                        | TokenKind::RawIdent
                        | TokenKind::Number
                        | TokenKind::KwTrue
                        | TokenKind::KwFalse
                )
            )
            || self.nth_line_first(1)
        {
            return false;
        }
        let line = self.toks.line_of(self.toks.start[at]);
        let end = self
            .toks
            .line_start
            .get(line + 1)
            .copied()
            .unwrap_or(u32::MAX);
        let mut depth = 0_u32;
        let mut colon = false;
        for index in at + 1..self.toks.len() {
            if self.toks.start[index] >= end {
                break;
            }
            match self.toks.kind[index] {
                TokenKind::Colon if depth == 0 => {
                    colon = true;
                    break;
                }
                kind if kind.opens() => depth += 1,
                kind if kind.closes() => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        if !colon {
            return false;
        }
        if self.at_word("elif") {
            return true;
        }
        if self.suite_closed
            && self.suite_inline
            && self.at_layout(Layout::Newline)
            && self.cur.pending() == [Layout::Newline]
        {
            self.cur.bump();
            return true;
        }
        false
    }

    /// `flow.if.else-if`: the chain is one `IfExpr` whose branches are
    /// siblings, so a branch adds no nesting level
    /// (`grammar.limit.nesting`) and the parser loops rather than recurses.
    fn if_expr(&mut self, ctx: Ctx) -> Done {
        let marker = self.start();
        let keyword = self.pos();
        self.bump(); // if
        self.expr(ctx.header());
        if self.header_colon(keyword) {
            self.header_close = self.closed_on_later_line(keyword);
            self.suite(false, Ctx::Inline);
            loop {
                let elif = self.at_elif();
                if !elif && !self.at_else() {
                    break;
                }
                let clause = self.start();
                if elif {
                    let error = self.errors.len();
                    let (lo, hi) = self.token_span(self.pos());
                    self.error(Code::SyntaxError, "write 'else if' instead of 'elif'");
                    self.fix_error(
                        error,
                        "replace `elif` with `else if`",
                        &[(lo, hi, "else if")],
                    );
                    self.bump();
                } else {
                    self.bump(); // else
                }
                if !elif && !self.eat(TokenKind::KwIf) {
                    if self.expect_token(TokenKind::Colon, "':'") {
                        self.suite(false, Ctx::Inline);
                    }
                    self.complete(clause, SyntaxKind::ElseClause);
                    break;
                }
                self.expr(ctx.header());
                let closed = self.expect_token(TokenKind::Colon, "':'");
                if closed {
                    self.suite(false, Ctx::Inline);
                }
                self.complete(clause, SyntaxKind::ElseIfClause);
                if !closed {
                    break;
                }
            }
        }
        self.complete(marker, SyntaxKind::IfExpr)
    }

    /// The `:` that ends the `if` or `match` header starting at token
    /// `keyword`. A header that goes on past a line ending to a `:` on a
    /// later, deeper line gets the hint and the fix-it that wrap it in
    /// parentheses, with `):` on its own line at the header's indentation
    /// (#2750), as Python's implicit line joining needs brackets too.
    /// Cost: one pass over the continuation's tokens, on that error only.
    fn header_colon(&mut self, keyword: usize) -> bool {
        if self.eat(TokenKind::Colon) {
            return true;
        }
        let at = self.pos();
        let continued = self.at_layout(Layout::Newline);
        let Some(colon) = continued.then(|| self.continued_colon(keyword)).flatten() else {
            return self.expect_token(TokenKind::Colon, "':'");
        };
        let indent = self.line_indent(self.toks.start[keyword]).to_owned();
        let message = format!(
            "expected ':', found {}; to continue a header on the next line, wrap it in parentheses and put `):` at the header's indentation",
            self.found(at)
        );
        let open = self.toks.start[keyword + 1];
        let close = format!("\n{indent}):");
        let (lo, hi) = (self.toks.start[colon], self.toks.end[colon]);
        self.error_fixed(
            (Code::SyntaxError, at, &message),
            "wrap the header in parentheses",
            &[(open, open, "("), (lo, hi, &close)],
        );
        false
    }

    /// The `:` that ends a header continued past its first line: the first
    /// `:` outside brackets that ends a line, when every line before it
    /// is indented deeper than the keyword's.
    fn continued_colon(&self, keyword: usize) -> Option<usize> {
        let floor = self.line_indent(self.toks.start[keyword]).len();
        let mut depth = 0usize;
        for i in self.pos()..self.toks.len() {
            let (lo, kind) = (self.toks.start[i], self.toks.kind[i]);
            let gap = &self.src[self.toks.end[i - 1] as usize..lo as usize];
            if depth == 0 && gap.contains('\n') && self.line_indent(lo).len() <= floor {
                return None;
            }
            // Only brackets and a top-level `:` matter; every other token is
            // part of the header's condition.
            if matches!(
                kind,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace
            ) {
                depth += 1;
            } else if matches!(
                kind,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace
            ) {
                depth = depth.checked_sub(1)?;
            } else if depth == 0 && matches!(kind, TokenKind::Colon) {
                let next = self
                    .toks
                    .start
                    .get(i + 1)
                    .map_or(self.src.len(), |&n| n as usize);
                let rest = &self.src[self.toks.end[i] as usize..next];
                return (rest.contains('\n') || next == self.src.len()).then_some(i);
            }
        }
        None
    }

    /// For a header whose `:`, just consumed, follows a `)` on a later
    /// line than token `keyword`'s: that `)`'s offset and the header's
    /// indentation.
    fn closed_on_later_line(&self, keyword: usize) -> Option<(u32, String)> {
        let paren = self.pos().checked_sub(2)?;
        let (first, last) = (self.toks.start[keyword], self.toks.start[paren]);
        let later = self.src[first as usize..last as usize].contains('\n');
        (self.toks.kind[paren] == TokenKind::RParen && later)
            .then(|| (last, self.line_indent(first).to_owned()))
    }

    /// The indentation of the line that holds byte `at`.
    pub(crate) fn line_indent(&self, at: u32) -> &str {
        let start = self.src[..at as usize].rfind('\n').map_or(0, |n| n + 1);
        let line = &self.src[start..];
        &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
    }

    /// `message` for a header's missing suite; after a multi-line header
    /// (`close`, [`Self::closed_on_later_line`]), with where its `):` goes
    /// and the fix-it that moves it there (#2750).
    pub(crate) fn missing_suite(&mut self, message: &str, close: Option<(u32, String)>) {
        let Some((paren, indent)) = close else {
            self.error(Code::SyntaxError, message);
            return;
        };
        let message =
            format!("{message}; a multi-line header's `):` goes at the header's indentation");
        let at = self.pos();
        let edit = format!("\n{indent}");
        self.error_fixed(
            (Code::SyntaxError, at, &message),
            "put `):` at the header's indentation",
            &[(paren, paren, &edit)],
        );
    }

    fn loop_else(&mut self) {
        if self.at_else() {
            let clause = self.start();
            self.bump();
            if self.expect_token(TokenKind::Colon, "':'") {
                self.suite(false, Ctx::Inline);
            }
            self.complete(clause, SyntaxKind::ElseClause);
        }
    }

    fn for_expr(&mut self, ctx: Ctx) -> Done {
        let marker = self.start();
        self.bump(); // for
        self.pattern(false);
        if self.expect_token(TokenKind::KwIn, "'in'") {
            self.expr(ctx.header());
            if self.expect_token(TokenKind::Colon, "':'") {
                self.suite(false, Ctx::Inline);
                self.loop_else();
            }
        }
        self.complete(marker, SyntaxKind::ForExpr)
    }

    fn while_expr(&mut self, ctx: Ctx) -> Done {
        let marker = self.start();
        self.bump(); // while
        self.expr(ctx.header());
        if self.expect_token(TokenKind::Colon, "':'") {
            self.suite(false, Ctx::Inline);
            self.loop_else();
        }
        self.complete(marker, SyntaxKind::WhileExpr)
    }

    fn match_expr(&mut self, ctx: Ctx) -> Done {
        let marker = self.start();
        let keyword = self.pos();
        self.bump(); // match
        self.expr(ctx.header());
        if self.header_colon(keyword) {
            let close = self.closed_on_later_line(keyword);
            match self.cur.open_suite(false) {
                SuiteKind::Indented => {
                    self.eat_layout(Layout::Newline);
                    self.eat_layout(Layout::Indent);
                    self.match_arms();
                    self.eat_layout(Layout::Dedent);
                }
                SuiteKind::SameLine => {
                    // A match takes an indented arm list.
                    self.cur.close_inline();
                    self.expected("a line ending after the match header");
                    self.recover_line();
                }
                SuiteKind::Missing => self.missing_suite(
                    "expected indented match arms, found a line that is not indented deeper",
                    close,
                ),
            }
        }
        self.suite_closed = true;
        self.suite_inline = false;
        self.complete(marker, SyntaxKind::MatchExpr)
    }

    fn match_arms(&mut self) {
        let errored = self.stmt_errored;
        self.suite_items(false, Self::match_arm);
        self.stmt_errored = errored;
    }

    fn match_arm(&mut self) {
        let marker = self.start();
        self.pattern(false);
        if self.at(TokenKind::KwIf) {
            let guard = self.start();
            self.bump();
            self.expr(Ctx::Closed);
            self.complete(guard, SyntaxKind::MatchGuard);
        }
        if self.at(TokenKind::Pipe) {
            self.error(
                Code::SyntaxError,
                "match patterns do not use '|'; write a separate arm for each pattern",
            );
        }
        if self.expect_token(TokenKind::FatArrow, "'=>'") {
            let body = self.start();
            match self.cur.open_arm() {
                SuiteKind::Indented => {
                    self.indented_body();
                    self.suite_closed = true;
                    self.suite_inline = false;
                }
                SuiteKind::SameLine => self.simple_statement(Ctx::Stmt),
                SuiteKind::Missing => self.error(
                    Code::SyntaxError,
                    "expected an indented match arm body, found a line that is not indented deeper",
                ),
            }
            self.complete(body, SyntaxKind::Block);
        } else {
            self.recover_line();
        }
        self.complete(marker, SyntaxKind::MatchArm);
    }

    /// `fn [!] (params) [-> result] [$ row] : suite`.
    fn closure(&mut self) -> Done {
        let marker = self.start();
        self.bump(); // fn
        if self.at(TokenKind::Bang) {
            self.bump();
        }
        self.param_list(super::items::Params::Closure);
        if self.eat(TokenKind::Arrow) {
            self.ty_result_plain();
        }
        if self.at(TokenKind::Dollar) {
            self.requirement_clause();
        }
        if self.expect_token(TokenKind::Colon, "':'") {
            self.suite(true, Ctx::Inline);
        }
        self.complete(marker, SyntaxKind::ClosureExpr)
    }

    /// `$.use(...)`, `$.context(...)`, `$.with(...): suite`, `$.Context[...]`.
    fn context_expr(&mut self) -> Done {
        let marker = self.start();
        self.bump(); // $
        if !self.expect_token(TokenKind::Dot, "'.'") {
            return self.complete(marker, SyntaxKind::ContextExpr);
        }
        let word = self.nth_text(0);
        if !self.at(TokenKind::Ident) {
            self.expected("a provider-context operation after '$.'");
            return self.complete(marker, SyntaxKind::ContextExpr);
        }
        let operation = self.pos();
        self.bump();
        match word {
            "use" => {
                // At least one key (`context_use`).
                if self.expect_token(TokenKind::LParen, "'('") {
                    loop {
                        self.ty_bound_trait(true);
                        if !self.eat(TokenKind::Comma) || self.at(TokenKind::RParen) {
                            break;
                        }
                    }
                    self.expect_token(TokenKind::RParen, "')'");
                }
            }
            "context" | "with" => {
                if self.at(TokenKind::LParen) {
                    self.context_entries();
                } else {
                    self.expected("'(' after the context operation");
                }
                if word == "with" && self.expect_token(TokenKind::Colon, "':'") {
                    self.suite(false, Ctx::Inline);
                }
            }
            "Context" => {
                if self.expect_token(TokenKind::LBracket, "'['") {
                    self.ty_argument();
                    self.expect_token(TokenKind::RBracket, "']'");
                }
            }
            _ => self.error_at(Code::SyntaxError, operation, &format!("unknown provider-context operation '$.{word}'; expected 'use', 'context', 'with', or 'Context'")),
        }
        self.complete(marker, SyntaxKind::ContextExpr)
    }

    fn context_entries(&mut self) {
        let list = self.start();
        self.bump(); // (
        while !self.at(TokenKind::RParen) && self.current().is_some() {
            let entry = self.start();
            if self.key_entry_ahead() {
                self.ty_bound_trait(true);
                if self.expect_token(TokenKind::Eq, "'='") {
                    self.expr(Ctx::Expr);
                }
            } else {
                if self.at(TokenKind::Ellipsis) {
                    // grammar.primary.prefix-elsewhere
                    self.error(
                        Code::SyntaxError,
                        "a spread is written after its value: write 'value...'",
                    );
                    self.bump();
                }
                let value = self.expr(Ctx::Continued);
                if self.at(TokenKind::Ellipsis) {
                    let spread = self.precede(value);
                    self.bump();
                    self.complete(spread, SyntaxKind::SpreadExpr);
                } else {
                    self.error(
                        Code::SyntaxError,
                        "a provider entry is 'Key = value' or a spread 'value...'",
                    );
                }
            }
            self.complete(entry, SyntaxKind::ContextEntry);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect_token(TokenKind::RParen, "')'");
        self.complete(list, SyntaxKind::ArgumentList);
    }

    /// `[mut] Name.Name [args] =` ahead: a provider entry with a key.
    fn key_entry_ahead(&mut self) -> bool {
        let mut index = self.pos();
        let kinds = &self.toks.kind;
        if kinds.get(index) == Some(&TokenKind::KwMut) {
            index += 1;
        }
        if !matches!(
            kinds.get(index),
            Some(TokenKind::Ident | TokenKind::RawIdent)
        ) {
            return false;
        }
        index += 1;
        while kinds.get(index) == Some(&TokenKind::Dot)
            && matches!(
                kinds.get(index + 1),
                Some(TokenKind::Ident | TokenKind::RawIdent)
            )
        {
            index += 2;
        }
        if kinds.get(index) == Some(&TokenKind::LBracket) {
            let mut depth = 0_u32;
            while let Some(kind) = kinds.get(index) {
                if kind.opens() {
                    depth += 1;
                } else if kind.closes() {
                    depth -= 1;
                    if depth == 0 {
                        index += 1;
                        break;
                    }
                }
                index += 1;
            }
        }
        kinds.get(index) == Some(&TokenKind::Eq)
    }

    // ----------------------------------------------------------- operators

    /// `grammar.expr.range.inclusive-needs-end`, reported at the `..=`:
    /// what follows it may already be the next line.
    fn missing_range_end(&mut self, operator: usize) {
        self.error_at(
            Code::SyntaxError,
            operator,
            "an inclusive range needs an end bound: write 'a..=b'",
        );
    }

    fn range_expr(&mut self) -> Done {
        if matches!(
            self.current(),
            Some(TokenKind::DotDot | TokenKind::DotDotEq)
        ) {
            let marker = self.start();
            let operator = self.pos();
            let inclusive = self.at(TokenKind::DotDotEq);
            self.bump();
            if self.can_begin_operand() {
                self.binary(0);
            } else if inclusive {
                self.missing_range_end(operator);
            }
            return self.complete(marker, SyntaxKind::RangeExpr);
        }
        let lhs = self.binary(0);
        if matches!(
            self.current(),
            Some(TokenKind::DotDot | TokenKind::DotDotEq)
        ) {
            let marker = self.precede(lhs);
            let operator = self.pos();
            let inclusive = self.at(TokenKind::DotDotEq);
            self.bump();
            if self.can_begin_operand() {
                self.binary(0);
            } else if inclusive {
                self.missing_range_end(operator);
            }
            let done = self.complete(marker, SyntaxKind::RangeExpr);
            if matches!(
                self.current(),
                Some(TokenKind::DotDot | TokenKind::DotDotEq)
            ) {
                // grammar.expr.range.non-assoc
                self.error(
                    Code::SyntaxError,
                    "ranges do not chain: parenthesize a range used as a bound",
                );
            }
            return done;
        }
        lhs
    }

    fn binary(&mut self, min: u8) -> Done {
        let outer = core::mem::take(&mut self.links);
        let first = self.pos();
        let mut lhs = self.unary();
        self.foreign_cast(first, lhs.kind());
        let mut links = self.links;
        while let Some((power, kind)) = self.current().and_then(infix) {
            if power < min {
                break;
            }
            let operator = self.pos();
            let marker = self.precede(lhs);
            self.bump();
            self.binary(power + 1);
            lhs = self.complete(marker, kind);
            links = links.max(self.links) + 1;
            if let Some(error) = self.chain_too_long(lhs, links, operator) {
                self.links = outer.max(links);
                return error;
            }
            if kind == SyntaxKind::ComparisonExpr
                && self
                    .current()
                    .and_then(infix)
                    .is_some_and(|(_, next)| next == SyntaxKind::ComparisonExpr)
            {
                // grammar.expr.no-comparison-chain
                let at = self.pos();
                self.error_at(Code::ComparisonChaining, at, "comparisons do not chain");
            }
        }
        self.links = outer.max(links);
        lhs
    }

    /// Diagnose after the whole unary operand. Only a clearly bounded
    /// postfix or grouped operand receives an edit; other forms keep the
    /// hint. No operand copy or speculative type parse.
    fn foreign_cast(&mut self, first: usize, operand: SyntaxKind) {
        if !self.at_word("as") || self.nth_line_first(0) {
            return;
        }
        let error = self.errors.len();
        self.error(
            Code::SyntaxError,
            "write a numeric cast as `T(value)`; for a collection, annotate the binding",
        );
        // Prefix operators and a following operation leave the intended
        // conversion boundary uncertain. Keep the hint, without an edit.
        let bounded = self.nth(2).is_none()
            || self.nth_line_first(2)
            || matches!(
                self.nth(2),
                Some(
                    TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace | TokenKind::Comma
                )
            );
        if (is_postfix(operand)
            || matches!(operand, SyntaxKind::LiteralExpr | SyntaxKind::ParenExpr))
            && bounded
            && !self.nth_line_first(1)
            && matches!(
                self.nth_text(1),
                "i8" | "u8"
                    | "i16"
                    | "u16"
                    | "i32"
                    | "u32"
                    | "i64"
                    | "u64"
                    | "usize"
                    | "f32"
                    | "f64"
            )
        {
            let target = self.nth_text(1);
            let (lo, _) = self.token_span(first);
            let end = self.toks.end[self.pos() - 1];
            let (_, type_end) = self.token_span(self.pos() + 1);
            self.fix_error(
                error,
                "write the numeric conversion as a call",
                &[(lo, lo, &format!("{target}(")), (end, type_end, ")")],
            );
        }
    }

    /// A prefix expression and its `**` tail, without recursion. The
    /// grammar it reads:
    ///
    /// - `unary := '*' deref [ '**' unary ] | prefix unary | postfix [ '**' unary ]`
    /// - `deref := '*' deref | prefix unary | postfix` (`ref.prec.deref`:
    ///   `*` binds like a postfix operator, tighter than `**`)
    ///
    /// where `prefix` is `+`, `-`, `!`, `~` or `&` with an optional `mut`.
    /// Each prefix operator and each `**` is one link of
    /// `grammar.limit.chain`: a chain of them loops here, and the frames a
    /// recursive descent would hold are entries of `frames`, so a chain
    /// costs O(links) time and no native stack. The links of the finished
    /// expression compose bottom-up into `self.links`, as `binary` and
    /// `postfix` do; the limit is checked top-down when a frame is pushed,
    /// so the error names the first operator past it in source order.
    fn unary(&mut self) -> Done {
        enum Frame {
            /// A prefix operator's node, completed around its operand.
            Prefix(super::Marker, SyntaxKind),
            /// A `*`'s node, completed around its operand.
            Deref(super::Marker),
            /// A `**` may follow the operand finished below this frame.
            PowerTail,
            /// A `**`'s node, with the links of its left operand.
            Power(super::Marker, u32),
        }
        let outer = core::mem::take(&mut self.links);
        let mut frames: Vec<Frame> = Vec::new();
        // The operator frames on `frames`: links above the next operand.
        let mut above = 0_u32;
        'operand: loop {
            // A `unary`: a run of prefix operators and `*`s, then the
            // operand they apply to.
            let mut tail = true;
            let mut done = loop {
                let deref = self.at(TokenKind::Star);
                if deref && self.nth(1) == Some(TokenKind::KwMut) {
                    let error = self.errors.len();
                    self.error(
                        Code::SyntaxError,
                        "construct a writable reference with `&mut value`; `*mut T` is a type",
                    );
                    let (lo, hi) = self.token_span(self.pos());
                    self.fix_error(error, "construct the writable reference", &[(lo, hi, "&")]);
                }
                let prefix = matches!(
                    self.current(),
                    Some(
                        TokenKind::Plus
                            | TokenKind::Minus
                            | TokenKind::Bang
                            | TokenKind::Tilde
                            | TokenKind::Amp
                    )
                );
                if !deref && !prefix {
                    if tail {
                        frames.push(Frame::PowerTail);
                    }
                    break self.chain_operand(above);
                }
                if let Some(error) = self.prefix_too_long(above) {
                    break error;
                }
                let marker = self.start();
                if deref {
                    // The first `*` of a run takes the `**` after the
                    // whole run; the `*`s inside it, and their operand,
                    // take none.
                    if tail {
                        frames.push(Frame::PowerTail);
                        tail = false;
                    }
                    self.bump();
                    frames.push(Frame::Deref(marker));
                } else {
                    let kind = if self.at(TokenKind::Amp) {
                        // ref.expr.make
                        self.bump();
                        self.eat(TokenKind::KwMut);
                        SyntaxKind::RefExpr
                    } else {
                        self.bump();
                        SyntaxKind::UnaryExpr
                    };
                    frames.push(Frame::Prefix(marker, kind));
                    // A prefix operator's operand is a whole `unary`.
                    tail = true;
                }
                above += 1;
            };
            // Unwind: complete each frame around the operand, bottom-up.
            let mut links = self.links;
            while let Some(frame) = frames.pop() {
                match frame {
                    Frame::Prefix(marker, kind) => {
                        above -= 1;
                        done = self.complete(marker, kind);
                        links += 1;
                    }
                    Frame::Deref(marker) => {
                        above -= 1;
                        done = self.complete(marker, SyntaxKind::DerefExpr);
                        links += 1;
                    }
                    Frame::Power(marker, left) => {
                        above -= 1;
                        done = self.complete(marker, SyntaxKind::PowerExpr);
                        links = links.max(left) + 1;
                    }
                    Frame::PowerTail => {
                        if !self.at(TokenKind::StarStar) {
                            continue;
                        }
                        // The left operand sits below this `**` too.
                        if let Some(error) = self.power_too_long(done, above + 1 + links) {
                            done = error;
                            links = 0;
                            continue;
                        }
                        let marker = self.precede(done);
                        self.bump();
                        frames.push(Frame::Power(marker, links));
                        above += 1;
                        self.links = 0;
                        continue 'operand;
                    }
                }
            }
            self.links = outer.max(links);
            return done;
        }
    }

    /// The operand of a prefix chain, `above` links below its top: a
    /// postfix expression, whose own links (`self.links` on return) add
    /// to those above it (`grammar.limit.chain`).
    fn chain_operand(&mut self, above: u32) -> Done {
        let at = self.pos();
        self.links = 0;
        let done = self.postfix();
        if above + self.links > super::MAX_CHAIN_LINKS {
            self.chain_past_limit(at);
        }
        done
    }

    /// A prefix operator or `*` at the current token, under `above`
    /// links, past `grammar.limit.chain`: reports it and skips the rest
    /// of the expression into an error node, the operand of the frames
    /// above it.
    fn prefix_too_long(&mut self, above: u32) -> Option<Done> {
        if above < super::MAX_CHAIN_LINKS {
            return None;
        }
        let at = self.pos();
        self.chain_past_limit(at);
        let marker = self.start();
        self.skip_balanced();
        self.links = 0;
        Some(self.complete(marker, SyntaxKind::Error))
    }

    /// A `**` at the current token whose left operand `done` would lie
    /// `links` links deep under it: past `grammar.limit.chain`, reports the
    /// `**` and skips it and the rest into an error node around `done`.
    fn power_too_long(&mut self, done: Done, links: u32) -> Option<Done> {
        if links <= super::MAX_CHAIN_LINKS {
            return None;
        }
        let at = self.pos();
        self.chain_past_limit(at);
        let marker = self.precede(done);
        self.skip_balanced();
        Some(self.complete(marker, SyntaxKind::Error))
    }

    fn postfix(&mut self) -> Done {
        let first = self.pos();
        let start = self.toks.start.get(first).copied().unwrap_or(0) as usize;
        let mut callee_end = start;
        let mut callee_bang = start;
        let mut type_arguments_start = start;
        let outer = core::mem::take(&mut self.links);
        let mut lhs = self.primary();
        let mut links = self.links;
        while let Some(kind) = self.current() {
            let same_line = !self.nth_line_first(0);
            let link = self.pos();
            let callee = lhs.kind();
            match kind {
                TokenKind::Dot => {
                    match self.nth(1) {
                        // cli.lsp.documents: a member name missing at
                        // the end of a logical line or before a closer, as a
                        // line being typed leaves it (`p.`). The error is
                        // reported, the dot stands alone, and the receiver
                        // stays the whole expression.
                        next if next.is_none_or(|k| {
                            matches!(
                                k,
                                TokenKind::RParen
                                    | TokenKind::RBracket
                                    | TokenKind::RBrace
                                    | TokenKind::Comma
                            )
                        }) || (self.nth_line_first(1) && self.cur.line_ends_after()) =>
                        {
                            let at = self.pos() + 1;
                            let errored = self.item_errored;
                            self.expected_name_at("a member name after '.'", at);
                            self.item_errored = errored;
                            self.item_whole = true;
                            self.bump();
                        }
                        Some(TokenKind::Ident | TokenKind::RawIdent) => {
                            let marker = self.precede(lhs);
                            self.bump();
                            self.bump();
                            lhs = self.complete(marker, SyntaxKind::FieldExpr);
                        }
                        Some(TokenKind::String | TokenKind::StrHead) if self.prefixed_string(1) => {
                            // grammar.primary.prefix-after-dot
                            let at = self.pos() + 1;
                            self.error_at(Code::QualifiedStringPrefix, at, "a string prefix is a bare name in scope: write 'tag\"...\"' without the qualifier");
                            let marker = self.precede(lhs);
                            self.bump();
                            self.primary();
                            lhs = self.complete(marker, SyntaxKind::FieldExpr);
                        }
                        _ => {
                            // grammar.expr.no-numeric-member, lex.raw.*
                            let at = self.pos() + 1;
                            let error = self.errors.len();
                            self.expected_name_at("a member name after '.'", at);
                            if self.nth(1) == Some(TokenKind::Number)
                                && self.nth_text(1).bytes().all(|byte| byte.is_ascii_digit())
                            {
                                let (lo, _) = self.token_span(at);
                                self.fix_error(
                                    error,
                                    "prefix the tuple index with `_`",
                                    &[(lo, lo, "_")],
                                );
                            }
                            let marker = self.precede(lhs);
                            self.bump();
                            if self
                                .current()
                                .is_some_and(|k| k == TokenKind::Number || k.is_keyword())
                            {
                                self.bump();
                            }
                            lhs = self.complete(marker, SyntaxKind::FieldExpr);
                        }
                    }
                }
                TokenKind::LParen if same_line => {
                    callee_end = self.toks.start[self.pos()] as usize;
                    callee_bang = if lhs.kind() == SyntaxKind::TypeArgsExpr {
                        type_arguments_start
                    } else {
                        callee_end
                    };
                    let marker = self.precede(lhs);
                    self.arguments();
                    lhs = self.complete(marker, SyntaxKind::CallExpr);
                }
                TokenKind::LBracket if same_line => {
                    let marker = self.precede(lhs);
                    self.bump();
                    self.expr(Ctx::Expr);
                    self.expect_token(TokenKind::RBracket, "']'");
                    lhs = self.complete(marker, SyntaxKind::IndexExpr);
                }
                TokenKind::Question if same_line => {
                    let marker = self.precede(lhs);
                    self.bump();
                    lhs = self.complete(marker, SyntaxKind::TryExpr);
                }
                TokenKind::Bang
                    if same_line
                        && self.nth_glued(0)
                        && self.nth_glued(1)
                        && matches!(
                            self.nth(1),
                            Some(TokenKind::LParen | TokenKind::ColonColon)
                        ) =>
                {
                    if lhs.kind() == SyntaxKind::TypeArgsExpr {
                        // grammar.primary.method-reference.no-bang
                        self.error(Code::SyntaxError, "a bang call puts '!' before the type arguments: write 'name!::[T](...)'");
                    }
                    let marker = self.precede(lhs);
                    self.bump();
                    lhs = self.complete(marker, SyntaxKind::SuspendExpr);
                }
                TokenKind::Bang
                    if same_line && self.nth_glued(0) && lhs.kind() == SyntaxKind::CallExpr =>
                {
                    let prefix = self.src[start..callee_bang].trim_end();
                    let suffix = self.src[callee_bang..callee_end].trim_end();
                    let already_bang = prefix.ends_with('!');
                    let message = if already_bang {
                        "a bang call already puts '!' before the arguments; delete the trailing '!'"
                            .to_owned()
                    } else {
                        format!(
                            "a bang call puts '!' before the arguments: write '{prefix}!{suffix}(...)'"
                        )
                    };
                    let error = self.errors.len();
                    self.error(Code::SyntaxError, &message);
                    let (lo, hi) = self.token_span(self.pos());
                    if already_bang {
                        self.fix_error(error, "delete the trailing `!`", &[(lo, hi, "")]);
                    } else {
                        let before = u32_of(callee_bang);
                        self.fix_error(
                            error,
                            "move `!` before the call arguments",
                            &[(before, before, "!"), (lo, hi, "")],
                        );
                    }
                    break;
                }
                TokenKind::ColonColon if same_line => {
                    let qualifier = matches!(
                        lhs.kind(),
                        SyntaxKind::NameExpr
                            | SyntaxKind::FieldExpr
                            | SyntaxKind::PathExpr
                            | SyntaxKind::TypeArgsExpr
                            | SyntaxKind::SuspendExpr
                    );
                    if !qualifier {
                        // grammar.expr.type-arguments.unmarked
                        self.error(
                            Code::SyntaxError,
                            "'::' follows a name or a path, not another expression",
                        );
                    }
                    let marker = self.precede(lhs);
                    let qualifier_start = self.toks.start[self.pos()] as usize;
                    self.bump();
                    if self.at(TokenKind::LBracket) {
                        type_arguments_start = qualifier_start;
                        self.function_type_arguments();
                        lhs = self.complete(marker, SyntaxKind::TypeArgsExpr);
                    } else {
                        self.expect_name("an associated function name");
                        lhs = self.complete(marker, SyntaxKind::PathExpr);
                    }
                }
                TokenKind::LBrace if same_line => {
                    if !matches!(
                        lhs.kind(),
                        SyntaxKind::NameExpr | SyntaxKind::FieldExpr | SyntaxKind::TypeArgsExpr
                    ) {
                        if lhs.kind() == SyntaxKind::IndexExpr {
                            // grammar.expr.type-arguments.unmarked
                            self.error(Code::SyntaxError, "type arguments in an expression follow '::', as in 'Box::[i32] { ... }'");
                        } else {
                            break;
                        }
                    }
                    let marker = self.precede(lhs);
                    self.data_body();
                    lhs = self.complete(marker, SyntaxKind::DataExpr);
                }
                _ => break,
            }
            // A call of a member, a path, a type-argument list or a `!`
            // is one link with its name, so a link is at most two levels.
            let continues = lhs.kind() == SyntaxKind::CallExpr
                && matches!(
                    callee,
                    SyntaxKind::FieldExpr
                        | SyntaxKind::PathExpr
                        | SyntaxKind::SuspendExpr
                        | SyntaxKind::TypeArgsExpr
                );
            links = links.max(self.links) + u32::from(!continues);
            if let Some(error) = self.chain_too_long(lhs, links, link) {
                self.links = outer.max(links);
                return error;
            }
        }
        self.links = outer.max(links);
        lhs
    }

    /// `::[ type | _, ... ]`.
    fn function_type_arguments(&mut self) {
        let marker = self.start();
        self.bump(); // [
        while !self.at(TokenKind::RBracket) && self.current().is_some() {
            if self.at(TokenKind::Placeholder) {
                self.token_node(SyntaxKind::InferType);
            } else if matches!(self.current(), Some(TokenKind::Ident | TokenKind::RawIdent))
                && self.nth(1) == Some(TokenKind::Eq)
            {
                // grammar.generic.binding.trait-type-only
                self.error(
                    Code::SyntaxError,
                    "a type-argument list in an expression takes no 'Name = type' binding",
                );
                let binding = self.start();
                self.bump();
                self.bump();
                self.ty();
                self.complete(binding, SyntaxKind::AssociatedTypeBinding);
            } else {
                let before = self.infer_types;
                self.infer_types = true;
                self.ty_argument();
                self.infer_types = before;
            }
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect_token(TokenKind::RBracket, "']'");
        self.complete(marker, SyntaxKind::TypeArgumentList);
    }

    /// `( positional, ..., name = value, ... )`.
    pub(crate) fn arguments(&mut self) {
        let marker = self.start();
        self.bump(); // (
        let mut named = false;
        while !self.at(TokenKind::RParen) && self.current().is_some() {
            if matches!(self.current(), Some(TokenKind::Ident | TokenKind::RawIdent))
                && self.nth(1) == Some(TokenKind::Eq)
            {
                named = true;
                let argument = self.start();
                self.bump();
                self.bump();
                self.expr(Ctx::Expr);
                self.complete(argument, SyntaxKind::NamedArgument);
            } else {
                if named {
                    // grammar.call.positional-first
                    let at = self.pos();
                    self.error_at(
                        Code::ArgumentOrder,
                        at,
                        "positional arguments must precede named arguments",
                    );
                }
                let argument = self.start();
                self.element(Ctx::Expr);
                self.complete(argument, SyntaxKind::Argument);
            }
            if !self.list_sep(TokenKind::RParen, true, true) {
                break;
            }
        }
        self.expect_token(TokenKind::RParen, "')'");
        self.complete(marker, SyntaxKind::ArgumentList);
    }

    /// An element that may end in a suffix spread `...`.
    fn element(&mut self, ctx: Ctx) -> Done {
        if self.at(TokenKind::Ellipsis) {
            let (lo, hi) = self.token_span(self.pos());
            let error = self.errors.len();
            self.error(
                Code::SyntaxError,
                "a spread is written after its value: write 'value...'",
            );
            let reported = self.errors.len() == error + 1;
            self.bump();
            let operand = self.pos();
            let value = self.expr(ctx);
            // A single name needs no guessed boundary across an incomplete expression.
            if reported
                && self.errors.len() == error + 1
                && value.kind() == SyntaxKind::NameExpr
                && self.pos() == operand + 1
                && matches!(
                    self.current(),
                    Some(TokenKind::Comma | TokenKind::RParen | TokenKind::RBracket)
                )
            {
                let (_, end) = self.token_span(self.pos() - 1);
                self.fix_error(
                    error,
                    "move the spread after its value",
                    &[(lo, hi, ""), (end, end, "...")],
                );
            }
            return value;
        }
        let value = self.expr(ctx);
        if self.at(TokenKind::Ellipsis) {
            let spread = self.precede(value);
            self.bump();
            return self.complete(spread, SyntaxKind::SpreadExpr);
        }
        value
    }

    /// A list element was not followed by `,` or the closer.
    /// The end of a list element: a `,`, or else, unless at `close`, the
    /// missing-separator error (`colon`: a trailing block gets its own),
    /// a skip to the list end and, with `retry`, a `,` found there. False
    /// stops the list loop.
    pub(crate) fn list_sep(&mut self, close: TokenKind, retry: bool, colon: bool) -> bool {
        if self.eat(TokenKind::Comma) {
            return true;
        }
        // grammar.recovery.unclosed: the list closes where an unclosed
        // delimiter's scope ends.
        if !self.at(close) && !self.at_unclosed_end() {
            let closer = match close {
                TokenKind::RParen => ')',
                TokenKind::RBracket => ']',
                _ => '}',
            };
            if colon {
                self.list_error(closer);
            } else {
                self.expected(&format!("',' or '{closer}'"));
            }
            self.skip_to_list_end(close);
            return retry && self.eat(TokenKind::Comma);
        }
        false
    }

    fn list_error(&mut self, closer: char) {
        if self.at(TokenKind::Colon) {
            // grammar.call.trailing-block.not-header: inside brackets.
            let at = self.pos();
            self.error_at(
                Code::TrailingBlockPosition,
                at,
                "a trailing callback block is not valid inside brackets",
            );
        } else {
            self.expected(&format!("',' or '{closer}'"));
        }
    }

    // ------------------------------------------------------------ primary

    fn primary(&mut self) -> Done {
        if self
            .current()
            .is_some_and(|kind| self.bound_keywords.contains(&kind))
        {
            return self.token_node(SyntaxKind::NameExpr);
        }
        match self.current() {
            Some(
                TokenKind::Number
                | TokenKind::Char
                | TokenKind::KwTrue
                | TokenKind::KwFalse
                | TokenKind::KwPass,
            ) => self.token_node(SyntaxKind::LiteralExpr),
            Some(TokenKind::String) => self.token_node(SyntaxKind::StringExpr),
            Some(TokenKind::StrHead) => self.interpolated_string(),
            Some(
                TokenKind::Ident
                | TokenKind::RawIdent
                | TokenKind::KwSelfValue
                | TokenKind::KwSelfType,
            ) => self.token_node(SyntaxKind::NameExpr),
            Some(TokenKind::Placeholder) => self.token_node(SyntaxKind::PlaceholderExpr),
            Some(TokenKind::Dot) => {
                let marker = self.start();
                if self.nth(1) == Some(TokenKind::Number) && self.nth_glued(1) {
                    // lex.float.no-bare-point
                    let at = self.pos();
                    let lo = self.token_span(at).0;
                    let message = "a number needs a digit before '.': write '0.5'";
                    self.error_fixed(
                        (Code::InvalidToken, at, message),
                        "write `0` before the `.`",
                        &[(lo, lo, "0")],
                    );
                    self.bump();
                    self.bump();
                    return self.complete(marker, SyntaxKind::Error);
                }
                self.bump();
                self.expect_name("an enum variant name after '.'");
                self.complete(marker, SyntaxKind::VariantExpr)
            }
            Some(TokenKind::LParen) => self.paren(),
            Some(TokenKind::LBracket) => self.list(),
            Some(TokenKind::LBrace) => self.map(),
            Some(TokenKind::Dollar) => self.context_expr(),
            Some(
                TokenKind::KwIf
                | TokenKind::KwFor
                | TokenKind::KwWhile
                | TokenKind::KwMatch
                | TokenKind::KwFn,
            ) => {
                // A suite expression as an operand needs parentheses.
                let message = format!(
                    "a '{}' expression used as an operand needs parentheses",
                    self.nth_text(0)
                );
                self.error(Code::SyntaxError, &message);
                if self.suite_start() {
                    self.suite_expr(Ctx::Closed)
                } else {
                    let marker = self.start();
                    self.bump();
                    self.complete(marker, SyntaxKind::Error)
                }
            }
            _ => {
                let marker = self.start();
                if self.at_layout(Layout::Newline) {
                    self.error(
                        Code::SyntaxError,
                        "a continued expression needs parentheses around the whole expression",
                    );
                } else if let Some(line) = self.continued_line() {
                    let message = format!(
                        "a line cannot begin with '{}': to continue the expression of line {line}, put parentheses around the whole expression",
                        self.nth_text(0)
                    );
                    self.error(Code::SyntaxError, &message);
                } else if self.at(TokenKind::Pipe) || self.at(TokenKind::OrOr) {
                    self.foreign_closure();
                } else {
                    self.expected("an expression");
                }
                if self.current().is_some_and(|kind| {
                    !kind.closes()
                        && !matches!(
                            kind,
                            TokenKind::Comma
                                | TokenKind::Colon
                                | TokenKind::StrMid
                                | TokenKind::FatArrow
                        )
                }) {
                    self.bump();
                }
                self.complete(marker, SyntaxKind::Error)
            }
        }
    }

    /// The 1-based line a binary operator at the start of this line
    /// would continue: the current token begins its line, is an operator
    /// no expression starts with, and the token before it ends an
    /// operand. A layout newline ended that line's statement, so the
    /// operator begins a new one (`lex.process.join` joins only bracketed
    /// and leading-dot lines).
    fn continued_line(&self) -> Option<usize> {
        let at = self.pos();
        if at == 0 || !self.nth_line_first(0) {
            return None;
        }
        let binary_only = matches!(
            self.toks.kind.get(at),
            Some(
                TokenKind::OrOr
                    | TokenKind::AndAnd
                    | TokenKind::PipeGt
                    | TokenKind::Pipe
                    | TokenKind::EqEq
                    | TokenKind::NotEq
                    | TokenKind::Lt
                    | TokenKind::LtEq
                    | TokenKind::Gt
                    | TokenKind::GtEq
                    | TokenKind::Slash
                    | TokenKind::Percent
                    | TokenKind::StarStar
                    | TokenKind::Caret
                    | TokenKind::Shl
                    | TokenKind::Shr
            )
        );
        let ends_operand = matches!(
            self.toks.kind[at - 1],
            TokenKind::Ident
                | TokenKind::RawIdent
                | TokenKind::Number
                | TokenKind::String
                | TokenKind::StrTail
                | TokenKind::Char
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::RBrace
                | TokenKind::Question
                | TokenKind::KwTrue
                | TokenKind::KwFalse
                | TokenKind::KwSelfValue
                | TokenKind::KwSelfType
        );
        (binary_only && ends_operand).then(|| self.toks.line_of(self.toks.start[at - 1]) + 1)
    }

    /// Bare closure parameter lists have the same spelling in hd. Scan
    /// only that prefix, once for a newly emitted diagnostic; do not scan
    /// the body or repeat work for suppressed errors.
    fn foreign_closure(&mut self) {
        let error = self.errors.len();
        self.error(
            Code::SyntaxError,
            "write a closure as `fn(x): expression` or `fn(): expression`",
        );
        if self.errors.len() == error {
            return;
        }
        let first = self.pos();
        let (lo, hi) = self.token_span(first);
        if self.at(TokenKind::OrOr) {
            self.fix_error(error, "write the closure with `fn`", &[(lo, hi, "fn():")]);
            return;
        }
        let mut at = first + 1;
        loop {
            if self.nth_line_first(at - first) {
                return;
            }
            if self.toks.kind.get(at) == Some(&TokenKind::Pipe) {
                let (end, after) = self.token_span(at);
                self.fix_error(
                    error,
                    "write the closure with `fn`",
                    &[(lo, hi, "fn("), (end, after, "):")],
                );
                return;
            }
            if !matches!(
                self.toks.kind.get(at),
                Some(TokenKind::Ident | TokenKind::RawIdent)
            ) {
                return;
            }
            at += 1;
            if self.toks.kind.get(at) == Some(&TokenKind::Comma) {
                at += 1;
            } else if self.toks.kind.get(at) != Some(&TokenKind::Pipe) {
                return;
            }
        }
    }

    fn interpolated_string(&mut self) -> Done {
        let marker = self.start();
        self.bump(); // head
        loop {
            let part = self.start();
            if self.at(TokenKind::KwIf)
                && let Some(end) = self.inline_if_spec()
            {
                self.inline_if_needs_parentheses(end);
            } else if !self.at(TokenKind::StrMid) && !self.at(TokenKind::StrTail) {
                self.expr(Ctx::Expr);
            }
            if self.at(TokenKind::FormatSpec) {
                self.format_spec();
            }
            if !matches!(self.current(), Some(TokenKind::StrMid | TokenKind::StrTail)) {
                self.expected("the end of an interpolation expression");
                self.skip_balanced();
            }
            self.complete(part, SyntaxKind::Interpolation);
            if self.eat(TokenKind::StrMid) {
                continue;
            }
            self.eat(TokenKind::StrTail);
            break;
        }
        self.complete(marker, SyntaxKind::StringExpr)
    }

    /// The spec token after an interpolated value, checked against its
    /// grammar (`lex.interp.spec`); an error spans from the first byte the
    /// grammar rejects to the spec's end.
    fn format_spec(&mut self) {
        let at = self.pos();
        let (lo, hi) = self.token_span(at);
        let text = self.nth_text(0);
        // A spec the lexer left unterminated was reported there.
        if let Err((offset, message)) = crate::format_spec::parse(&text[1..])
            && !self.lexed_covers(lo)
        {
            let lo = lo + 1 + u32_of(offset);
            self.item_errored = true;
            self.push_error(super::diag(
                Code::InvalidFormatSpec,
                lo.min(hi),
                hi,
                message,
            ));
        }
        self.bump();
    }

    /// The index of the token ending an interpolation that starts with
    /// `if` and holds a spec at its own level: the `if`'s `:` started the
    /// spec (`lex.interp.spec.inline-if`). One scan to the end of the
    /// interpolation, counting nested interpolated strings.
    fn inline_if_spec(&mut self) -> Option<usize> {
        let mut depth = 0_u32;
        let mut spec = false;
        for at in self.pos().. {
            // Only string boundaries and specs move the scan; as the
            // declaration scan in `names.rs` does, other tokens pass.
            let kind = *self.toks.kind.get(at)?;
            if kind == TokenKind::StrHead {
                depth += 1;
            } else if depth == 0 && matches!(kind, TokenKind::StrMid | TokenKind::StrTail) {
                return spec.then_some(at);
            } else if kind == TokenKind::StrTail {
                depth -= 1;
            } else if depth == 0 && kind == TokenKind::FormatSpec {
                spec = true;
            }
        }
        None
    }

    /// Skips an inline `if` whose `:` started a spec, with the fix-it that
    /// wraps it in parentheses.
    fn inline_if_needs_parentheses(&mut self, end: usize) {
        let at = self.pos();
        let (lo, _) = self.token_span(at);
        let (close, _) = self.token_span(end);
        self.error_fixed(
            (
                Code::InvalidFormatSpec,
                at,
                "an inline 'if' inside '${...}' needs parentheses: its ':' starts a format spec",
            ),
            "wrap the 'if' in parentheses",
            &[(lo, lo, "("), (close, close, ")")],
        );
        let marker = self.start();
        while self.pos() < end && self.current().is_some() {
            self.bump();
        }
        self.complete(marker, SyntaxKind::Error);
    }

    /// `()`, `(e)`, `(e, ...)`, with a spread last.
    fn paren(&mut self) -> Done {
        let marker = self.start();
        self.bump(); // (
        if self.eat(TokenKind::RParen) {
            return self.complete(marker, SyntaxKind::TupleExpr);
        }
        let mut count = 0;
        let mut comma = false;
        let mut spread_seen = false;
        while !self.at(TokenKind::RParen) && self.current().is_some() {
            if spread_seen {
                // grammar.primary.tuple-spread
                self.error(
                    Code::SyntaxError,
                    "a spread must be the last element of a tuple",
                );
            }
            let element = self.element(Ctx::Expr);
            spread_seen |= element.kind() == SyntaxKind::SpreadExpr;
            count += 1;
            if !self.eat(TokenKind::Comma) {
                if !self.at(TokenKind::RParen) {
                    self.list_error(')');
                    self.skip_to_list_end(TokenKind::RParen);
                    if self.eat(TokenKind::Comma) {
                        comma = true;
                        continue;
                    }
                }
                break;
            }
            comma = true;
        }
        if spread_seen && !comma {
            let at = self.pos();
            let lo = self.token_span(at).0;
            let message = "a lone spread in a tuple keeps its trailing comma: write '(xs...,)'";
            let edits: &[(u32, u32, &str)] = if self.at(TokenKind::RParen) {
                &[(lo, lo, ",")]
            } else {
                &[]
            };
            self.error_fixed(
                (Code::SyntaxError, at, message),
                "add the trailing comma",
                edits,
            );
        }
        self.expect_token(TokenKind::RParen, "')'");
        let kind = if count == 1 && !comma {
            SyntaxKind::ParenExpr
        } else {
            SyntaxKind::TupleExpr
        };
        self.complete(marker, kind)
    }

    fn list(&mut self) -> Done {
        let marker = self.start();
        self.bump(); // [
        if self.at(TokenKind::Colon) && self.nth(1) == Some(TokenKind::RBracket) {
            let error = self.errors.len();
            self.error(Code::SyntaxError, "write an empty map as `{}`");
            let (lo, _) = self.token_span(self.pos() - 1);
            let (_, hi) = self.token_span(self.pos() + 1);
            self.fix_error(error, "use the empty map literal", &[(lo, hi, "{}")]);
        }
        if self.at(TokenKind::KwFor) && self.comprehension_ahead() {
            self.comprehension_clauses();
            if self.expect_token(TokenKind::FatArrow, "'=>'") {
                self.expr(Ctx::Expr);
            }
            self.expect_token(TokenKind::RBracket, "']'");
            return self.complete(marker, SyntaxKind::ComprehensionExpr);
        }
        while !self.at(TokenKind::RBracket) && self.current().is_some() {
            self.element(Ctx::Expr);
            if !self.list_sep(TokenKind::RBracket, true, true) {
                break;
            }
        }
        self.expect_token(TokenKind::RBracket, "']'");
        self.complete(marker, SyntaxKind::ListExpr)
    }

    fn map(&mut self) -> Done {
        let marker = self.start();
        self.bump(); // {
        if self.at(TokenKind::Colon) && self.nth(1) == Some(TokenKind::RBrace) {
            let error = self.errors.len();
            let (lo, hi) = self.token_span(self.pos());
            self.expected("an expression");
            self.fix_error(
                error,
                "remove the colon from the empty map",
                &[(lo, hi, "")],
            );
        }
        if self.at(TokenKind::KwFor) {
            self.comprehension_clauses();
            if self.expect_token(TokenKind::FatArrow, "'=>'") {
                let entry = self.start();
                self.expr(Ctx::Continued);
                if self.expect_token(TokenKind::Colon, "':'") {
                    self.expr(Ctx::Expr);
                }
                self.complete(entry, SyntaxKind::MapEntry);
            }
            self.expect_token(TokenKind::RBrace, "'}'");
            return self.complete(marker, SyntaxKind::ComprehensionExpr);
        }
        while !self.at(TokenKind::RBrace) && self.current().is_some() {
            let entry = self.start();
            self.expr(Ctx::Continued);
            if self.expect_token(TokenKind::Colon, "':'") {
                self.expr(Ctx::Expr);
            }
            self.complete(entry, SyntaxKind::MapEntry);
            if !self.list_sep(TokenKind::RBrace, true, false) {
                break;
            }
        }
        self.expect_token(TokenKind::RBrace, "'}'");
        self.complete(marker, SyntaxKind::MapExpr)
    }

    /// After `[for`: a `=>` before any `:` at this depth makes a
    /// comprehension; a `:` makes a `for` loop element.
    fn comprehension_ahead(&mut self) -> bool {
        let mut depth = 0_u32;
        for &kind in &self.toks.kind[self.pos()..] {
            match kind {
                TokenKind::FatArrow if depth == 0 => return true,
                TokenKind::Colon if depth == 0 => return false,
                kind if kind.opens() => depth += 1,
                kind if kind.closes() => {
                    if depth == 0 {
                        return true;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        true
    }

    fn comprehension_clauses(&mut self) {
        loop {
            if self.at(TokenKind::KwFor) {
                let clause = self.start();
                self.bump();
                self.pattern(false);
                if self.expect_token(TokenKind::KwIn, "'in'") {
                    self.expr(Ctx::Continued);
                }
                self.complete(clause, SyntaxKind::ComprehensionFor);
            } else if self.at(TokenKind::KwIf) {
                let clause = self.start();
                self.bump();
                self.expr(Ctx::Continued);
                self.complete(clause, SyntaxKind::ComprehensionIf);
            } else {
                break;
            }
        }
    }

    /// `{ ...base, field: value, shorthand }` after a type name.
    fn data_body(&mut self) {
        self.bump(); // {
        let mut first = true;
        while !self.at(TokenKind::RBrace) && self.current().is_some() {
            if self.at(TokenKind::Ellipsis) {
                if !first {
                    // grammar: the copy-update spread comes first.
                    self.error(
                        Code::SyntaxError,
                        "the copy-update spread '...base' comes first in a struct expression",
                    );
                }
                let spread = self.start();
                self.bump();
                self.expr(Ctx::Expr);
                self.complete(spread, SyntaxKind::SpreadExpr);
            } else {
                let field = self.start();
                self.expect_name("a struct field name");
                if self.eat(TokenKind::Colon) {
                    self.expr(Ctx::Expr);
                }
                self.complete(field, SyntaxKind::DataFieldInit);
            }
            first = false;
            if !self.list_sep(TokenKind::RBrace, true, false) {
                break;
            }
        }
        self.expect_token(TokenKind::RBrace, "'}'");
    }
}
