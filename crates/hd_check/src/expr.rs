//! Expressions (`crates/hd_check/DESIGN.md` (type checking) §2.2): literals, strings and
//! interpolation, names, operators, fields, indexing, collection and data
//! literals, `if`, loops, closures, `?`, ranges and providers.

use hd_types::AdtId;
use std::fmt::Write as _;

use hd_base::{DefId, HashMap, NotImplemented, Stage, StageResult, TokenIdx};
use hd_diag::{Code, FixSafety};
use hd_intern::PathKind;
use hd_resolve::{Item, ItemData, Src, show_ty_rows_in};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{BlockMark, Coercion, IntrinsicOp, LoopMark, NONE, PrimOp, Ref, Tag, local_flags};
use hd_types::solver::{Answer, TraitRef};
use hd_types::{Prim, Ty, TyData, VarKind, holds};

use crate::body::{Ck, ExpectPosition, OpenSub};

/// A counted loop's `else` suite with the loop's result type, and the
/// comprehension result it reserves room in before the loop, if any,
/// with whether its element may fill it (`Comprehension::fills`).
type LoopEnds = (
    Option<(hd_base::NodeIdx, Ty)>,
    Option<((hd_base::LocalId, Ty), bool)>,
);

/// What the base of a `**` is (`expr.power.*`).
#[derive(Clone, Copy)]
enum PowerBase {
    Int,
    Float,
    /// Not a number: an error.
    Other,
    /// Already an error, or a divergent value.
    Poison,
}

/// What a built-in index reads ([`Ck::index_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Indexed {
    /// A list's element: a place of the list's buffer, `[%xs [%i]]`.
    List,
    /// A map's value: a place of its entry, `[%m [%e]]` at the number
    /// `MapEntry` finds.
    Map,
    /// A string's byte: `StrIndex`.
    Str,
}

pub(crate) use hd_resolve::literal::{
    Piece, decode_piece, literal_text, normalize_line_endings, strip_piece,
};

/// An interpolation being lowered: evaluated pieces for a value, or an
/// existing streaming builder, and the text read since the last value.
#[derive(Default)]
pub(crate) struct Interpolation {
    builder: Option<InterpolationBuilder>,
    /// A pushed literal whose values may run code: the index of the last
    /// such `${...}` value and the receiver. Its values before that one
    /// are gathered, and the receiver takes them once it is evaluated
    /// (`expr.interp.builder.push`).
    gather: Option<(usize, InterpolationBuilder)>,
    /// The gathered pieces and held values before the latest `pieces`,
    /// in source order.
    held: Vec<Held>,
    text: String,
    reserved: bool,
    pub(crate) pieces: Vec<(InterpolationPiece, Ref)>,
}

/// Evaluated pieces of a value interpolation. Only primitive writes can be
/// deferred: user Display calls run once, at their source position, and their
/// text is retained for the final allocation.
#[derive(Clone, Copy)]
pub(crate) enum InterpolationPiece {
    Text(Ref),
    Signed(Ref, Ref),
    Unsigned(Ref, Ref),
    /// An integer of a literal class open at the interpolation, widened
    /// to `i64` until the class settles: the value, the class, the width.
    OpenInteger(Ref, Ty, Ref),
    Char(Ref),
    /// A spec'd write (`expr.interp.spec.lowering`).
    Spec(SpecWrite),
}

/// What a pushed literal gathers before its receiver takes any text
/// (`expr.interp.builder.push`).
#[derive(Clone, Copy)]
enum Held {
    /// A piece measured as a value interpolation measures it.
    Piece(InterpolationPiece),
    /// A value whose `Display` is std's primitive or `string` one: its
    /// snapshot and type. Writing it has no effect but the text, so it is
    /// written once the receiver takes the text.
    Write(Ref, Ty),
}

/// A spec'd piece's write: a `value_*` call into the sized result, or a
/// `push_*` call onto a builder (`expr.interp.builder.push`).
#[derive(Clone, Copy)]
pub(crate) enum SpecWrite {
    /// A spec'd integer (`expr.interp.spec.lowering`): the widened value,
    /// the `radix` and `flags` constants, its measured length, and the
    /// literal class still open, whose unsigned settling swaps the write.
    Int {
        value: Ref,
        signed: bool,
        radix: Ref,
        flags: Ref,
        len: Ref,
        open: Option<Ty>,
    },
    /// A spec'd float's text, written with its sign, zeros and commas.
    Float { text: Ref, flags: Ref, len: Ref },
    /// `count` copies of the fill character constant.
    Fill(Ref, Ref),
}

#[derive(Clone, Copy)]
pub(crate) enum InterpolationBuilder {
    Local(hd_base::LocalId),
    Existing(Ref),
}

/// Whether `e` is a name or a field path of one, which reads a place and
/// calls nothing.
fn is_place_path(e: NodeRef<'_>) -> bool {
    match e.kind() {
        SyntaxKind::NameExpr => true,
        SyntaxKind::FieldExpr => e.children().next().is_some_and(is_place_path),
        SyntaxKind::ParenExpr => e.children().next().is_some_and(is_place_path),
        _ => false,
    }
}

/// The index of the last `${...}` value of the string literal `n` that
/// may run code: any but a name or a field path of one.
fn last_code_value(n: NodeRef<'_>) -> Option<usize> {
    n.children()
        .enumerate()
        .filter(|(_, ip)| !ip.children().next().is_some_and(is_place_path))
        .map(|(i, _)| i)
        .last()
}

/// Whether an explicit field of a copy-update may run code when it is
/// evaluated: anything but shorthand, a plain name or a scalar literal.
fn may_run_code(field: NodeRef<'_>) -> bool {
    field.kind() != SyntaxKind::SpreadExpr
        && field
            .children()
            .next()
            .is_some_and(|e| !matches!(e.kind(), SyntaxKind::NameExpr | SyntaxKind::LiteralExpr))
}

/// A bare step: identifiers joined by `.`, or a path (`expr.pipe.bare.form`).
fn is_bare_path(n: NodeRef<'_>) -> bool {
    match n.kind() {
        SyntaxKind::NameExpr | SyntaxKind::PathExpr => true,
        SyntaxKind::FieldExpr => n.children().next().is_some_and(is_bare_path),
        _ => false,
    }
}

/// The `_` nodes a pipe step holds, split into its own and those inside a
/// closure nested in it. A nested pipe's step belongs to that pipe, so
/// only its left side is searched (`expr.pipe.slot.nested`).
fn step_slots<'t>(
    n: NodeRef<'t>,
    in_closure: bool,
    own: &mut Vec<NodeRef<'t>>,
    closed: &mut Vec<NodeRef<'t>>,
) {
    match n.kind() {
        SyntaxKind::PlaceholderExpr => {
            if in_closure {
                closed.push(n);
            } else {
                own.push(n);
            }
        }
        SyntaxKind::PipeExpr => {
            if let Some(lhs) = n.children().next() {
                step_slots(lhs, in_closure, own, closed);
            }
        }
        SyntaxKind::ClosureExpr => {
            for c in n.children() {
                step_slots(c, true, own, closed);
            }
        }
        _ => {
            for c in n.children() {
                step_slots(c, in_closure, own, closed);
            }
        }
    }
}

/// The receiver of the method call `n` when that receiver is itself a
/// call: `a.f()` for `a.f().g()`. A bang, type arguments or a trailing
/// block on `n` ends the chain.
fn chain_receiver(n: NodeRef<'_>) -> Option<NodeRef<'_>> {
    if n.kind() != SyntaxKind::CallExpr {
        return None;
    }
    let callee = n.children().next()?;
    if callee.kind() != SyntaxKind::FieldExpr {
        return None;
    }
    let base = callee.children().next()?;
    (base.kind() == SyntaxKind::CallExpr).then_some(base)
}

/// The approved builder owns one byte buffer, initialized through its constructor.
pub fn interpolation_buffer_field(item: Option<&Item>) -> StageResult<Ty> {
    if let Some(ItemData::Struct(fields, _)) = item.map(|item| &item.data)
        && let [field] = fields.as_slice()
    {
        return Ok(field.ty);
    }
    Err(invalid_interpolation_metadata(
        "StringBuilder with one owning byte-buffer field",
    ))
}

#[cold]
fn invalid_interpolation_metadata(needed: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::Body,
        format!("interpolation requires resolved std metadata for `{needed}`"),
    )
}

/// The candidates a right operand of an operator may be checked against
/// ([`Ck::operator_param`]).
pub(crate) enum OperandParam {
    /// No candidate is known: the operand is checked against the left type.
    Open,
    /// One implementation or clause, whose `Rhs` the operand is checked against.
    One(Ty),
    /// Several implementations, indexed by their `Rhs` head.
    Impls(std::sync::Arc<hd_types::solver::Instantiations>),
    /// The `Rhs` of several clauses on a parameter.
    Clauses(Vec<Ty>),
}

impl OperandParam {
    /// The one candidate's `Rhs`, the operand's expected type.
    pub(crate) fn one(&self) -> Option<Ty> {
        match self {
            OperandParam::One(t) => Some(*t),
            OperandParam::Open | OperandParam::Impls(_) | OperandParam::Clauses(_) => None,
        }
    }
}

impl Ck<'_, '_> {
    pub(crate) fn expr(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let span = self.cx.src.span(n);
        // An expectation containing an already-poisoned type absorbs the
        // expression: its unsolved types are not a second error. A block
        // is left out, so its unrelated statements still report.
        if let Some(w) = want
            && self.infer.may_hold(self.pool(), w, holds::POISON)
            && self.pool().has_poison(self.infer.resolve(self.pool(), w))
            && !matches!(n.kind(), SyntaxKind::Block)
        {
            self.absorbed.push(span);
        }
        let (r, t) = self.expr_node(n, want).map_err(|e| e.at(span))?;
        // A projection whose base inference has since fixed (a generic
        // call's `S::Item`) is used by its normal form.
        Ok((r, self.norm_ty(t)))
    }

    fn expr_node(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        self.charge()?;
        if let Some((at, v)) = self.pipe_arg
            && at == n.index()
        {
            return Ok(v);
        }
        if let Some((at, v)) = self.place_root
            && at == n.index()
        {
            self.place_root = None;
            return Ok(v);
        }
        if let Some((at, v)) = self.chain_recv
            && at == n.index()
        {
            self.chain_recv = None;
            return Ok(v);
        }
        if let Some((at, v)) = self.assigned_part
            && at == n.index()
        {
            return Ok(v);
        }
        let kids = n.kids();
        // ruled out: parser::primary/postfix fix expression kinds and child
        // shapes; suites and bang/spread wrappers use their parent checkers.
        Ok(match (n.kind(), kids.as_slice()) {
            (SyntaxKind::LiteralExpr, _) => self.literal(n, want)?,
            (SyntaxKind::StringExpr, _) => {
                let first = self.cx.src.text(self.cx.src.first(n));
                match first.find('"') {
                    Some(0) | None => (self.string_expr(n)?, Ty::STRING),
                    Some(at) => {
                        let prefix = first[..at].to_owned();
                        self.prefixed_string(n, &prefix, want)?
                    }
                }
            }
            (SyntaxKind::UnaryExpr, &[e]) => {
                let v = self.unary(n, e, want)?;
                // `!c` swaps the paths of `c`.
                let negation = self.cx.src.tkind(self.cx.src.first(n)) == Some(TokenKind::Bang);
                if negation
                    && let Some(f) = self.cond_flow.as_mut()
                    && f.node == e.index()
                {
                    f.node = n.index();
                    std::mem::swap(&mut f.on_true, &mut f.on_false);
                }
                v
            }
            (SyntaxKind::RefExpr, _) => self.ref_expr(n, want)?,
            (SyntaxKind::DerefExpr, _) => self.deref_expr(n)?,
            (SyntaxKind::ParenExpr, &[e]) => {
                let v = self.expr(e, want)?;
                if let Some(f) = self.cond_flow.as_mut()
                    && f.node == e.index()
                {
                    f.node = n.index();
                }
                v
            }
            (SyntaxKind::TupleExpr, _) => self.tuple_expr(n, &kids, want)?,
            // A binding's name, after `bound_name` checked its binding.
            (SyntaxKind::NameExpr | SyntaxKind::BindingPattern, _) => self.name_expr(n, want)?,
            (SyntaxKind::VariantExpr, _) => {
                self.variant_value(n, &crate::call::Args::empty(), want, None)?
            }
            (kind, &[l, r]) if Self::left_binary(kind) => self.binary(n, l, r)?,
            (SyntaxKind::PowerExpr, &[l, r]) => self.power(n, l, r)?,
            (SyntaxKind::FieldExpr, &[base, ..]) => self.field_expr(n, base, want)?,
            (SyntaxKind::IndexExpr, &[base, key]) => self.index_expr(n, base, key)?,
            (SyntaxKind::CallExpr, &[callee, al]) => {
                self.chain_receivers(n)?;
                self.call(n, callee, al, want)?
            }
            (SyntaxKind::DataExpr, &[name, ref fields @ ..]) => {
                self.data_expr(n, name, fields, want)?
            }
            (SyntaxKind::ListExpr, _) => self.list_expr(n, &kids, want)?,
            (SyntaxKind::MapExpr, _) => self.map_expr(n, &kids, want)?,
            (SyntaxKind::IfExpr, _) => self.if_expr(n, want)?,
            (SyntaxKind::WhileExpr, _) => self.while_expr(n, want)?,
            (SyntaxKind::ForExpr, _) => self.for_expr(n, want)?,
            (SyntaxKind::MatchExpr, _) => self.match_expr(n, want)?,
            (SyntaxKind::ClosureExpr, _) => self.closure(n, want)?,
            (SyntaxKind::TrailingCallExpr, &[head, block]) => {
                self.trailing_call(n, head, block, want)?
            }
            (SyntaxKind::PipeExpr, &[lhs, step]) => self.pipe(lhs, step, want)?,
            (SyntaxKind::PlaceholderExpr, _) => self.placeholder_value(n),
            (SyntaxKind::ComprehensionExpr, &[ref clauses @ .., element]) => {
                self.comprehension(n, clauses, element, want)?
            }
            (SyntaxKind::TryExpr, &[e]) => self.try_expr(n, e, want)?,
            (SyntaxKind::RangeExpr, _) => self.range_expr(n, &kids, want)?,
            (SyntaxKind::ContextExpr, _) => self.context_expr(n, want)?,
            (SyntaxKind::BindingExpr, [pat, rhs]) => {
                // `grammar.stmt.chain`: a chain `a := b := e` is `a := (b := e)`;
                // `let_pattern` checks the inner binding through this same arm.
                // `names.bind.no-redeclare`, `names.scope.duplicate`.
                let name = (pat.kind() == SyntaxKind::BindingPattern).then(|| self.sym_of(*pat));
                if let Some(name) = name
                    && self.scopes.top().contains_key(&name)
                {
                    let msg = format!(
                        "`{}` is already bound in this scope",
                        self.cx.names.text(name)
                    );
                    self.err(Code::DuplicateBinding, *pat, &msg);
                }
                self.let_pattern(*pat, None, *rhs, None, n)?;
                if let Some((l, depth)) = name.and_then(|name| self.find_local(name)) {
                    self.bound.push((l, depth));
                }
                // `expr.bind.one-name`: the binding is not reassignable,
                // and the expression's value is the initializer's.
                match name.and_then(|name| self.find_local(name)) {
                    Some((l, _)) => {
                        self.add_flags(l, local_flags::SHORT);
                        if want == Some(Ty::VOID) {
                            (Ref(NONE), Ty::VOID)
                        } else {
                            let t = self.b.local_ty(l);
                            (self.b.get(l, t, n.index()), t)
                        }
                    }
                    None => (Ref(NONE), Ty::VOID),
                }
            }
            (SyntaxKind::TypeArgsExpr, &[inner, tl]) => {
                self.explicit_item_value(n, inner, tl, want)?
            }
            (SyntaxKind::PathExpr, _) => self.path_value(n, want, &[])?,
            _ => self.poison_value(n),
        })
    }

    /// Checks the receiver calls of the method chain `n` ends, innermost
    /// first, so a chain of any length checks in a loop instead of one
    /// nested `member_call` per link. A link's receiver call is checked
    /// with no expectation either way; each result waits in `chain_recv`
    /// for the next link's receiver check.
    fn chain_receivers(&mut self, n: NodeRef<'_>) -> StageResult<()> {
        let mut spine = Vec::new();
        let mut cur = n;
        while let Some(base) = chain_receiver(cur) {
            if self.chain_recv.is_some_and(|(at, _)| at == base.index()) {
                break;
            }
            spine.push(base);
            cur = base;
        }
        for link in spine.into_iter().rev() {
            let v = self.expr(link, None)?;
            self.chain_recv = Some((link.index(), v));
        }
        Ok(())
    }

    fn literal(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let first = self.cx.src.first(n);
        let mut strip = false;
        let mut primitive = None;
        if self.cx.src.tkind(first) == Some(TokenKind::Number) {
            let text = self.cx.src.text(first).to_owned();
            let suffix = crate::literals::split_suffix(&text).1;
            if !suffix.is_empty() {
                if let Some(p) = crate::literals::primitive_suffix(suffix)
                    && (p.is_integer() || p.is_float())
                {
                    primitive = Some(Ty::prim(p));
                    strip = true;
                } else if self.lit_arg == Some(n.index()) {
                    self.lit_arg = None;
                    strip = true;
                } else {
                    return self.literal_fn_call(
                        n,
                        suffix,
                        hd_resolve::iface::LITERAL_SUFFIX,
                        want,
                    );
                }
            }
        }
        let (r, mut t) = self.literal_at(first, strip, n);
        self.row_argument_vars(DefId::NONE, &[t], n);
        if let Some(fixed) = primitive {
            self.expect_ty(t, fixed, n, "literal", ExpectPosition::General);
            t = fixed;
        }
        if self.b.const_of(r).is_some() {
            self.lit_nodes.push((r, n.index(), false));
        }
        Ok((r, t))
    }

    /// A parser-selected literal; `strip` drops an expression's suffix.
    pub(crate) fn literal_at(&mut self, t: TokenIdx, strip: bool, n: NodeRef<'_>) -> (Ref, Ty) {
        let pool = self.pool();
        match self.cx.src.tkind(t) {
            Some(TokenKind::KwTrue) => (self.b.const_value(Ty::BOOL, 1), Ty::BOOL),
            Some(TokenKind::KwFalse) => (self.b.const_value(Ty::BOOL, 0), Ty::BOOL),
            Some(TokenKind::KwPass) => (Ref(NONE), Ty::VOID),
            Some(TokenKind::Char) => {
                let raw = self.cx.src.text(t);
                let inner = raw.strip_prefix('\'').unwrap_or(raw);
                let inner = inner.strip_suffix('\'').unwrap_or(inner);
                let mut pieces = Vec::new();
                decode_piece(inner, &mut pieces);
                let ch = match pieces.as_slice() {
                    [Piece::Text(s)] => s.chars().next().unwrap_or('\0'),
                    _ => inner.chars().next().unwrap_or('\0'),
                };
                let ct = Ty::prim(Prim::Char);
                (self.b.const_value(ct, u64::from(u32::from(ch))), ct)
            }
            Some(TokenKind::Number) => {
                let text = self.cx.src.text(t);
                let text = if strip {
                    crate::literals::split_suffix(text).0
                } else {
                    text
                }
                .replace('_', "");
                let radix = crate::literals::radix_digits(&text);
                let int = if let Some((radix, digits)) = radix {
                    u64::from_str_radix(digits, radix).ok()
                } else {
                    text.parse::<u64>().ok()
                };
                if let Some(v) = int {
                    let lt = self.infer.fresh(pool, VarKind::IntLit);
                    (self.b.const_value(lt, v), lt)
                } else if radix.is_some() || crate::literals::decimal_digits(&text) {
                    // An integer too large for u64 stays an integer,
                    // clamped to the maximum; the overflow bit travels
                    // with the constant so `check_literal_ranges`
                    // reports `integer-literal-range`
                    // (`types.literal.int-range`).
                    let lt = self.infer.fresh(pool, VarKind::IntLit);
                    let r = self.b.const_value(lt, u64::MAX);
                    self.overflow_lits.push(r);
                    (r, lt)
                } else if let Ok(f) = text.parse::<f64>() {
                    let ft = self.infer.fresh(pool, VarKind::FloatLit);
                    (self.b.const_value(ft, f.to_bits()), ft)
                } else {
                    // ruled out: lexer::number validates the numeric text,
                    // literal() strips suffixes, and range_bound rejects
                    // suffixed patterns. Damaged tokens retain their parse
                    // diagnostic through the ordinary poison value.
                    self.poison_value(n)
                }
            }
            // ruled out: primary() selects bool, pass, char or number;
            // pattern_literal() handles strings before calling here.
            _ => self.poison_value(n),
        }
    }

    /// A constant, or evaluated pieces measured before one result allocation
    /// (`expr.interp.builder.sized`, `expr.interp.write.measured`). A
    /// prefixed string goes to `prefixed_string`, and the parser rejects
    /// one as a pattern (`grammar.pattern.no-literal-call`).
    pub(crate) fn string_expr(&mut self, n: NodeRef<'_>) -> StageResult<Ref> {
        let mut out = Interpolation::default();
        self.interpolate(n, &mut out)?;
        // `expr.interp.constant`: no value, so no builder and no call.
        if out.pieces.is_empty() {
            return Ok(self.b.const_str(&out.text));
        }
        self.prepare_pending_text(&mut out);
        if let [(InterpolationPiece::Text(text), _)] = out.pieces.as_slice() {
            return Ok(*text);
        }
        let mut size = self.b.const_value(Ty::prim(Prim::Usize), 0);
        let mut offsets = Vec::with_capacity(out.pieces.len());
        for (_, width) in &out.pieces {
            offsets.push(size);
            size = self.b.prim(
                PrimOp::Add as u32,
                &[size, *width],
                Ty::prim(Prim::Usize),
                n.index(),
            );
        }
        let result = self.interpolation_internal("value_new", &[size], Ty::STRING, n)?;
        for ((piece, _), offset) in out.pieces.into_iter().zip(offsets) {
            match piece {
                InterpolationPiece::Text(text) => {
                    self.interpolation_internal(
                        "value_text",
                        &[result, offset, text],
                        Ty::VOID,
                        n,
                    )?;
                }
                InterpolationPiece::Signed(value, width) => {
                    self.interpolation_internal(
                        "value_signed",
                        &[result, offset, value, width],
                        Ty::VOID,
                        n,
                    )?;
                }
                InterpolationPiece::Unsigned(value, width) => {
                    self.interpolation_internal(
                        "value_unsigned",
                        &[result, offset, value, width],
                        Ty::VOID,
                        n,
                    )?;
                }
                InterpolationPiece::OpenInteger(value, ty, width) => {
                    let write = self.interpolation_internal(
                        "value_signed",
                        &[result, offset, value, width],
                        Ty::VOID,
                        n,
                    )?;
                    let unsigned = self.unsigned_form("value_unsigned")?;
                    self.open_integer_writes.push((ty, write, Some(unsigned)));
                }
                InterpolationPiece::Char(value) => {
                    self.interpolation_internal(
                        "value_char",
                        &[result, offset, value],
                        Ty::VOID,
                        n,
                    )?;
                }
                InterpolationPiece::Spec(write) => {
                    self.write_spec_piece(&[result, offset], write, n)?;
                }
            }
        }
        Ok(result)
    }

    /// `b.push("...")` of an interpolated literal, or `b.push(x.to_string())`
    /// (`expr.interp.builder.push`): the text is written to `b` itself,
    /// with no string of its own. Like `push`, the result is void.
    ///
    /// The values are evaluated left to right, as for any argument, before
    /// `b` takes any text: a value may leave the call early or reach `b`.
    /// So the values before the last one that may run code are gathered
    /// first, as a value interpolation gathers them, and that one's
    /// evaluation hands the gathered pieces to `b`. A name or a field path
    /// runs no code, so the values after it are written to `b` directly.
    /// This is Rust's `write!` into a `fmt::Write` sink, which evaluates
    /// every argument before the first write; unlike Rust, a user `write`
    /// still runs at its value's position (`expr.interp.write.order`), so
    /// only std's primitive and `string` writes, which have no effect but
    /// their text, wait for `b`. Cost: one pass over the values.
    pub(crate) fn push_interpolation(
        &mut self,
        method: DefId,
        recv: Ref,
        args: &crate::call::Args<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<Option<(Ref, Ty)>> {
        let ([arg], None, [], [], None) = (
            args.positional.as_slice(),
            args.spread,
            args.after_spread.as_slice(),
            args.named.as_slice(),
            args.trailing,
        ) else {
            return Ok(None);
        };
        if self
            .cx
            .lookup
            .item(method)
            .is_none_or(|i| self.cx.names.text(i.name) != "push")
            || !self.is_builder(self.b.ty_of(recv))
        {
            return Ok(None);
        }
        if self.is_to_string_call(*arg) {
            return self.push_to_string(recv, *arg, n).map(Some);
        }
        if !self.has_values(*arg) {
            return Ok(None);
        }
        let last_code = last_code_value(*arg);
        let builder = InterpolationBuilder::Existing(recv);
        let mut out = Interpolation {
            builder: last_code.is_none().then_some(builder),
            gather: last_code.map(|k| (k, builder)),
            text: String::new(),
            held: Vec::new(),
            reserved: false,
            pieces: Vec::new(),
        };
        self.interpolate(*arg, &mut out)?;
        if !out.text.is_empty() {
            let text = self.b.const_str(&std::mem::take(&mut out.text));
            return Ok(Some(self.builder_call("push", &[recv, text], n)?));
        }
        Ok(Some((Ref(NONE), Ty::VOID)))
    }

    /// `b.push(x.to_string())`: when `x` displays as a std primitive or a
    /// `string`, its text is written to `b` with no string of its own,
    /// as `b.push("$x")` writes it; otherwise the string is pushed.
    fn push_to_string(
        &mut self,
        recv: Ref,
        arg: NodeRef<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let ((r, t), written) = self.display_sink_expr(arg, Some(Ty::STRING))?;
        if written {
            let mut out = Interpolation {
                builder: Some(InterpolationBuilder::Existing(recv)),
                ..Interpolation::default()
            };
            self.interpolate_value(&mut out, (r, t, false), arg, arg)?;
            return Ok((Ref(NONE), Ty::VOID));
        }
        let r = self.coerce_argument(r, t, Ty::STRING, arg, "argument");
        self.builder_call("push", &[recv, r], n)
    }

    /// Checks `e`, an interpolated value or a pushed `x.to_string()`, so
    /// that a `to_string` call `e` makes on a std primitive or a `string`
    /// gives its receiver's value instead: `true` when it did. Its text is
    /// that call's result, and writing it makes no string
    /// (`expr.interp.to-string`).
    pub(crate) fn display_sink_expr(
        &mut self,
        e: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<((Ref, Ty), bool)> {
        let saved = self.display_sink.replace(e.index());
        let v = self.expr(e, want);
        let written = self.display_sink.is_none();
        self.display_sink = saved;
        Ok((v?, written))
    }

    /// Whether `t` is `&mut std.text.StringBuilder`.
    fn is_builder(&self, t: Ty) -> bool {
        let pool = self.pool();
        let sb = self.cx.names.known.string_builder;
        matches!(pool.get(self.resolved(t)), TyData::Ref { inner, mutable: true, .. }
            if matches!(pool.get(inner), TyData::Adt(AdtId::Declared(def), _) if def == sb))
    }

    /// Whether `e` is the call `x.to_string()`, with no arguments.
    fn is_to_string_call(&self, e: NodeRef<'_>) -> bool {
        e.kind() == SyntaxKind::CallExpr
            && matches!(e.kids().as_slice(), &[callee, al]
                if callee.kind() == SyntaxKind::FieldExpr
                    && self.cx.src.text(self.cx.src.last(callee)) == "to_string"
                    && al.children().next().is_none())
    }

    /// Whether `n` is an unprefixed string literal with at least one
    /// interpolated value.
    fn has_values(&self, n: NodeRef<'_>) -> bool {
        if n.kind() != SyntaxKind::StringExpr
            || !self.cx.src.text(self.cx.src.first(n)).starts_with('"')
        {
            return false;
        }
        let mut values = 0usize;
        for ip in n.children() {
            if ip.children().next().is_none() {
                return false;
            }
            values += 1;
        }
        for t in n.direct_tokens() {
            let Some(k) = self.cx.src.tkind(t) else {
                continue;
            };
            if matches!(
                k,
                TokenKind::String | TokenKind::StrHead | TokenKind::StrMid | TokenKind::StrTail
            ) {
                let mut pieces = Vec::new();
                decode_piece(strip_piece(self.cx.src.text(t), k), &mut pieces);
                values += pieces
                    .iter()
                    .filter(|p| matches!(p, Piece::Name(_)))
                    .count();
            }
        }
        values > 0
    }

    /// Lowers the pieces and values of the string literal `n` into `out`
    /// in source order: each value is evaluated, then written.
    fn interpolate(&mut self, n: NodeRef<'_>, out: &mut Interpolation) -> StageResult<()> {
        let mut kids = n.children().enumerate();
        for t in n.direct_tokens().collect::<Vec<_>>() {
            let Some(k) = self.cx.src.tkind(t) else {
                continue;
            };
            if !matches!(
                k,
                TokenKind::String | TokenKind::StrHead | TokenKind::StrMid | TokenKind::StrTail
            ) {
                continue;
            }
            // A piece after an interpolation: the interpolated expression first.
            if matches!(k, TokenKind::StrMid | TokenKind::StrTail)
                && let Some((i, ip)) = kids.next()
                && let Some(e) = ip.children().next()
            {
                // `expr.interp.display.ref`: a place passes its address.
                let (r, ty, held) = if self.display_place(e) {
                    let (r, ty) = self.index_place_receiver(e)?;
                    (r, ty, true)
                } else if ip
                    .direct_tokens()
                    .any(|t| self.cx.src.tkind(t) == Some(TokenKind::FormatSpec))
                {
                    // A spec formats by the value's type: `x.to_string()`
                    // pads as text.
                    let (r, ty) = self.expr(e, None)?;
                    (r, ty, false)
                } else {
                    let ((r, ty), _) = self.display_sink_expr(e, None)?;
                    (r, ty, false)
                };
                // A pushed literal's last value that may run code is
                // evaluated: the receiver takes what was gathered.
                if let Some((last, builder)) = out.gather
                    && last == i
                {
                    self.push_gathered(out, builder, e, n)?;
                }
                let before = self.diags.len();
                match self.interpolation_spec(ip) {
                    Some(spec) => self.interpolate_spec(out, (r, ty, held), &spec, e, n)?,
                    None => self.interpolate_value(out, (r, ty, held), e, n)?,
                }
                self.optional_interpolation_fixes(ty, self.cx.src.span(e), false, before);
            }
            let (raw, prefix) = hd_resolve::literal::strip_piece_offset(self.cx.src.text(t), k);
            let raw = raw.to_owned();
            let token = self.cx.src.token_span(t);
            let mut pieces = Vec::new();
            hd_resolve::literal::decode_piece_spanned(&raw, |piece, range| {
                pieces.push((piece, range));
            });
            for (p, range) in pieces {
                match p {
                    Piece::Text(s) => out.text.push_str(&s),
                    Piece::Name(name) => {
                        let sym = self.cx.names.syms.intern(&name);
                        // A local, which passes its address, else a
                        // top-level binding of the module.
                        let read = match self.find_local(sym) {
                            Some((l, d)) if self.display_local(l) => {
                                Some(self.local_display_ref(l, d, n))
                            }
                            Some((l, d)) => {
                                let (r, ty) = self.read_local(l, d, n);
                                Some((r, ty, false))
                            }
                            None => self.global_get(sym, n).map(|(r, ty)| (r, ty, false)),
                        };
                        let Some((r, ty, held)) = read else {
                            if !self.is_poison_name(&name) {
                                let best = self.value_typo(&name, crate::call::NameUse::Binding);
                                let did = hd_diag::suggest::did_you_mean(best.as_deref());
                                self.err(
                                    Code::UnknownName,
                                    n,
                                    &format!("`{name}` is not defined{did}"),
                                );
                                // `$name`: the name follows the `$`.
                                if let (Ok(lo), Ok(hi)) = (
                                    u32::try_from(token.lo as usize + prefix + range.start + 1),
                                    u32::try_from(token.lo as usize + prefix + range.end),
                                ) {
                                    let span = hd_base::Span { lo, hi, ..token };
                                    self.diags.add_typo_fix(span, best.as_deref());
                                }
                            }
                            continue;
                        };
                        let before = self.diags.len();
                        self.interpolate_value(out, (r, ty, held), n, n)?;
                        // Token spans already obey the source-file u32 byte limit.
                        if let (Ok(lo), Ok(hi)) = (
                            u32::try_from(token.lo as usize + prefix + range.start),
                            u32::try_from(token.lo as usize + prefix + range.end),
                        ) {
                            self.optional_interpolation_fixes(
                                ty,
                                hd_base::Span { lo, hi, ..token },
                                true,
                                before,
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A value with a format spec (`expr.interp.spec`): checked against
    /// its type, its counts read after it, then lowered.
    fn interpolate_spec(
        &mut self,
        out: &mut Interpolation,
        value: (Ref, Ty, bool),
        spec: &crate::interp_spec::Spec,
        e: NodeRef<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let column = self.spec_column(value.1);
        if !self.check_spec(spec, column, value.1) {
            return self.interpolate_value(out, value, e, n);
        }
        let Some(counts) = self.spec_counts(spec, n) else {
            return self.interpolate_value(out, value, e, n);
        };
        let Some(builder) = out.builder else {
            self.prepare_pending_text(out);
            let pieces = self.spec_pieces(value, spec, column, &counts, e)?;
            out.pieces.extend(pieces);
            return Ok(());
        };
        self.reserve_interpolation(out, builder, e, n)?;
        self.push_pending_text(out, builder, e)?;
        for (piece, _) in self.spec_pieces(value, spec, column, &counts, e)? {
            self.push_spec_piece(builder, piece, e)?;
        }
        Ok(())
    }

    /// Whether the interpolated expression `e` passes its address to
    /// `Display.write` (`expr.interp.display.ref`): a place outside
    /// any element whose value is no reference and no string, of a known
    /// type.
    fn display_place(&self, e: NodeRef<'_>) -> bool {
        !Self::in_element(e)
            && self
                .peek_place_ty(e)
                .is_some_and(|t| self.displayed_by_ref(t))
    }

    /// Whether the local `l`, interpolated by name, passes its address to
    /// `Display.write` (`expr.interp.display.ref`).
    fn display_local(&self, l: hd_base::LocalId) -> bool {
        !self.local_generics.contains_key(&l) && self.displayed_by_ref(self.b.local_ty(l))
    }

    /// Whether a place of type `t` is lent to `Display.write`: its
    /// value is no reference and no string, and its type is known.
    fn displayed_by_ref(&self, t: Ty) -> bool {
        let pool = self.pool();
        let v = self.resolved(self.infer.resolve(pool, t));
        self.ref_of(v).is_none() && v != Ty::STRING && !matches!(pool.get(v), TyData::Infer(_))
    }

    /// The address of the local `l` at scope depth `d`, interpolated by
    /// name, marked local as a call's receiver address is, with the type
    /// of its value (`expr.interp.display.ref`).
    fn local_display_ref(
        &mut self,
        l: hd_base::LocalId,
        d: usize,
        n: NodeRef<'_>,
    ) -> (Ref, Ty, bool) {
        let ty = self.b.local_ty(l);
        let place = crate::refs::Place {
            root: crate::refs::Root::Local(l, d),
            path: vec![],
            ty,
        };
        let rt = self.ref_ty(self.resolved(ty), false, false);
        let r = self.make_ref(&place, false, rt, n);
        (self.local_receiver(r), ty, true)
    }

    /// Evaluates one value for later assembly, or streams it into the
    /// existing builder after the text before it.
    fn interpolate_value(
        &mut self,
        out: &mut Interpolation,
        (r, t, held): (Ref, Ty, bool),
        n: NodeRef<'_>,
        source: NodeRef<'_>,
    ) -> StageResult<()> {
        let Some(builder) = out.builder else {
            // A pushed literal's gathered primitive or string: its
            // snapshot waits for the receiver (`expr.interp.value-snapshot`).
            if out.gather.is_some() && self.displays_purely(t) {
                self.prepare_pending_text(out);
                let (value, ty) = if held {
                    self.emit_deref(r, self.b.ty_of(r), n.index())
                } else {
                    (r, t)
                };
                let pieces = std::mem::take(&mut out.pieces);
                out.held
                    .extend(pieces.into_iter().map(|(piece, _)| Held::Piece(piece)));
                out.held.push(Held::Write(value, ty));
                return Ok(());
            }
            return self.prepare_interpolation_value(out, (r, t, held), n);
        };
        self.reserve_interpolation(out, builder, n, source)?;
        self.push_pending_text(out, builder, n)?;
        let display = self.cx.names.known.display;
        let value_receiver = self.eq_operand_ref((r, t, held), n);
        let receiver = self.interpolation_ref(builder, n);
        let bt = self.b.ty_of(receiver);
        self.trait_call_args(display, "write", value_receiver, t, &[(receiver, bt, n)], n)?;
        Ok(())
    }

    /// The first value of a streamed literal reserves its literal bytes.
    fn reserve_interpolation(
        &mut self,
        out: &mut Interpolation,
        builder: InterpolationBuilder,
        n: NodeRef<'_>,
        source: NodeRef<'_>,
    ) -> StageResult<()> {
        if !out.reserved {
            let size = self.interpolation_capacity(source);
            if size != 0 {
                let hint = self.b.const_value(Ty::prim(Prim::Usize), u64::from(size));
                let receiver = self.interpolation_ref(builder, n);
                self.builder_call("reserve", &[receiver, hint], n)?;
            }
            out.reserved = true;
        }
        Ok(())
    }

    /// Pushes one spec'd piece into the existing builder: the sized
    /// form's measure, then a push in place of the write
    /// (`expr.interp.builder.push`).
    fn push_spec_piece(
        &mut self,
        builder: InterpolationBuilder,
        piece: InterpolationPiece,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let recv = self.interpolation_ref(builder, n);
        match piece {
            InterpolationPiece::Text(text) => {
                self.builder_call("push", &[recv, text], n)?;
            }
            InterpolationPiece::Char(value) => {
                self.builder_call("push_char", &[recv, value], n)?;
            }
            InterpolationPiece::Spec(write) => self.write_spec_piece(&[recv], write, n)?,
            // A plain integer pushes as the decimal spec write it equals.
            InterpolationPiece::Signed(value, len) => {
                let write = self.decimal_write(value, true, len, None);
                self.write_spec_piece(&[recv], write, n)?;
            }
            InterpolationPiece::Unsigned(value, len) => {
                let write = self.decimal_write(value, false, len, None);
                self.write_spec_piece(&[recv], write, n)?;
            }
            InterpolationPiece::OpenInteger(value, ty, len) => {
                let write = self.decimal_write(value, true, len, Some(ty));
                self.write_spec_piece(&[recv], write, n)?;
            }
        }
        Ok(())
    }

    /// The pieces a pushed literal gathered, pushed in order onto its
    /// receiver, which then takes the rest of the literal itself.
    fn push_gathered(
        &mut self,
        out: &mut Interpolation,
        builder: InterpolationBuilder,
        n: NodeRef<'_>,
        source: NodeRef<'_>,
    ) -> StageResult<()> {
        out.gather = None;
        out.builder = Some(builder);
        self.reserve_interpolation(out, builder, n, source)?;
        let pieces = std::mem::take(&mut out.pieces);
        let held = std::mem::take(&mut out.held);
        let recv = self.interpolation_ref(builder, n);
        for held in held
            .into_iter()
            .chain(pieces.into_iter().map(|(piece, _)| Held::Piece(piece)))
        {
            match held {
                Held::Piece(piece) => self.push_spec_piece(builder, piece, n)?,
                // A string's `write` is its `push`.
                Held::Write(value, ty)
                    if self.resolved(self.infer.resolve(self.pool(), ty)) == Ty::STRING =>
                {
                    self.builder_call("push", &[recv, value], n)?;
                }
                Held::Write(value, ty) => {
                    let display = self.cx.names.known.display;
                    let value = self.eq_operand_ref((value, ty, false), n);
                    let bt = self.b.ty_of(recv);
                    self.trait_call_args(display, "write", value, ty, &[(recv, bt, n)], n)?;
                }
            }
        }
        Ok(())
    }

    /// Whether `t`'s `Display` is std's for a printable primitive or for
    /// `string`, whose `write` has no effect but its text
    /// (`expr.interp.std`). A numeric literal class still open settles
    /// to such a primitive.
    pub(crate) fn displays_purely(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, t));
        t == Ty::STRING
            || matches!(pool.get(t), TyData::Prim(p)
                if p.is_integer() || p.is_float() || matches!(p, Prim::Bool | Prim::Char))
            || matches!(
                self.infer.kind_of(pool, t),
                Some(VarKind::IntLit | VarKind::SignedIntLit | VarKind::FloatLit)
            )
    }

    /// Makes an empty local builder through its byte field's constructor.
    pub(crate) fn new_interpolation_builder(
        &mut self,
        n: NodeRef<'_>,
    ) -> StageResult<InterpolationBuilder> {
        let pool = self.pool();
        let def = self.cx.names.known.string_builder;
        let buffer_ty = interpolation_buffer_field(self.cx.lookup.item(def))?;
        // Initialize the owning field through its ordinary constructor.
        let (init, _, vars) = self.interpolation_inherent(buffer_ty, "new")?;
        self.note_call(init);
        let constructor = hd_tir::ir::Callee::Item {
            def: init,
            targs: pool.list(&vars),
        };
        let bytes = self.b.call(
            &constructor,
            &[],
            hd_tir::ir::Providers::None,
            buffer_ty,
            n.index(),
        );
        let fields = self.b.refs_record(&[bytes]);
        let ty = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&[])));
        let value = self.b.emit(Tag::NewStruct, NONE, fields, ty, n.index());
        let name = self.cx.names.syms.intern("$interpolation");
        let local = self.b.local(ty, name, local_flags::ASSIGNED, n.index());
        self.set_local(local, value, n.index());
        self.mut_locals.push(local);
        Ok(InterpolationBuilder::Local(local))
    }

    pub(crate) fn prepare_pending_text(&mut self, out: &mut Interpolation) {
        if !out.text.is_empty() {
            let text = std::mem::take(&mut out.text);
            let width = self.b.const_value(Ty::prim(Prim::Usize), text.len() as u64);
            let text = self.b.const_str(&text);
            out.pieces.push((InterpolationPiece::Text(text), width));
        }
    }

    /// The `StringBuilder` helper `name` that an open integer's signed
    /// call turns into if its class settles unsigned. Its call is noted
    /// now: the body's calls are recorded before it settles.
    pub(crate) fn unsigned_form(&mut self, name: &str) -> StageResult<DefId> {
        let def = self.string_builder_helper(name)?;
        self.note_call(def);
        Ok(def)
    }

    /// The private `std.text.StringBuilder` helper `name`.
    pub(crate) fn string_builder_helper(&mut self, name: &str) -> StageResult<DefId> {
        let pool = self.pool();
        let sb = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(self.cx.names.known.string_builder),
            pool.list(&[]),
        ));
        Ok(self.interpolation_inherent(sb, name)?.0)
    }

    /// A required std method, preserving the selected constructor's type arguments.
    pub(crate) fn interpolation_inherent(
        &mut self,
        receiver: Ty,
        name: &str,
    ) -> StageResult<(DefId, DefId, Vec<Ty>)> {
        self.find_inherent_any(receiver, name)
            .ok_or_else(|| invalid_interpolation_metadata(name))
    }

    /// A call to an ordinary private runtime helper, with no new intrinsic.
    pub(crate) fn interpolation_helper(
        &mut self,
        name: &str,
        args: &[Ref],
        n: NodeRef<'_>,
    ) -> StageResult<Ref> {
        self.interpolation_internal(name, args, Ty::prim(Prim::Usize), n)
    }

    /// Private methods are named in the inherent index but do not export
    /// signatures. These desugaring helpers have fixed, compiler-owned call
    /// shapes; their bodies are still checked as ordinary std code.
    pub(crate) fn interpolation_internal(
        &mut self,
        name: &str,
        args: &[Ref],
        ret: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let pool = self.pool();
        let def = self.string_builder_helper(name)?;
        self.note_call(def);
        let callee = hd_tir::ir::Callee::Item {
            def,
            targs: pool.list(&[]),
        };
        Ok(self
            .b
            .call(&callee, args, hd_tir::ir::Providers::None, ret, n.index()))
    }

    /// Snapshot primitives at their segment position. User writes also run at
    /// that position, once; their resulting bytes are the measurement. Neither
    /// phase reads an earlier place again after a later expression mutates it.
    pub(crate) fn prepare_interpolation_value(
        &mut self,
        out: &mut Interpolation,
        (r, t, held): (Ref, Ty, bool),
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        self.prepare_pending_text(out);
        let ty = self.resolved(self.infer.resolve(self.pool(), t));
        // An integer literal class still open here (`types.literal.local.
        // class.open`) admits only integer primitives, and only its sign
        // picks the lowering: it is measured and written as `i64` through
        // the sized helpers, and where the body settles an unsigned class
        // turns those instructions into their `u64` forms
        // (`settle_open_integer_writes`). The class stays open: a later
        // constraint may still pick `usize` or `i32`.
        if matches!(
            self.infer.kind_of(self.pool(), ty),
            Some(VarKind::IntLit | VarKind::SignedIntLit)
        ) {
            let value = if held {
                self.emit_deref(r, self.b.ty_of(r), n.index()).0
            } else {
                r
            };
            let wide = self.b.prim(
                PrimOp::Conv as u32,
                &[value],
                Ty::prim(Prim::I64),
                n.index(),
            );
            let width = self.interpolation_helper("signed_width", &[wide], n)?;
            let unsigned = self.unsigned_form("unsigned_width")?;
            self.open_integer_writes.push((ty, wide, None));
            self.open_integer_writes.push((ty, width, Some(unsigned)));
            out.pieces
                .push((InterpolationPiece::OpenInteger(wide, ty, width), width));
            return Ok(());
        }
        let piece = match self.pool().get(ty) {
            TyData::Prim(p) if p.is_integer() || p == Prim::Char => {
                let value = if held {
                    self.emit_deref(r, self.b.ty_of(r), n.index()).0
                } else {
                    r
                };
                if p == Prim::Char {
                    let width = self.interpolation_helper("char_width", &[value], n)?;
                    (InterpolationPiece::Char(value), width)
                } else {
                    let signed = !p.is_unsigned();
                    let wide = Ty::prim(if signed { Prim::I64 } else { Prim::U64 });
                    let value = self.b.prim(PrimOp::Conv as u32, &[value], wide, n.index());
                    let width = self.interpolation_helper(
                        if signed {
                            "signed_width"
                        } else {
                            "unsigned_width"
                        },
                        &[value],
                        n,
                    )?;
                    (
                        if signed {
                            InterpolationPiece::Signed(value, width)
                        } else {
                            InterpolationPiece::Unsigned(value, width)
                        },
                        width,
                    )
                }
            }
            _ => {
                let text = if ty == Ty::STRING {
                    r
                } else {
                    let receiver = self.eq_operand_ref((r, t, held), n);
                    let display = self.cx.names.known.display;
                    if matches!(self.pool().get(ty), TyData::Prim(p) if p.is_float() || p == Prim::Bool)
                    {
                        self.trait_call_args(display, "to_string", receiver, t, &[], n)?
                            .0
                    } else {
                        let builder = self.new_interpolation_builder(n)?;
                        let dest = self.interpolation_ref(builder, n);
                        let bt = self.b.ty_of(dest);
                        self.trait_call_args(display, "write", receiver, t, &[(dest, bt, n)], n)?;
                        let dest = self.interpolation_ref(builder, n);
                        self.builder_call("build", &[dest], n)?.0
                    }
                };
                let width = self.interpolation_helper("text_width", &[text], n)?;
                (InterpolationPiece::Text(text), width)
            }
        };
        out.pieces.push(piece);
        Ok(())
    }

    /// Rust's `Arguments::estimated_capacity` policy, computed entirely
    /// from decoded literal bytes. No interpolated expression or string
    /// place is read for this hint.
    /// <https://doc.rust-lang.org/src/core/fmt/mod.rs.html>
    fn interpolation_capacity(&self, source: NodeRef<'_>) -> u32 {
        let mut literal = 0usize;
        let mut starts_with_value = false;
        for token in source.direct_tokens() {
            let Some(kind) = self.cx.src.tkind(token) else {
                continue;
            };
            if !matches!(
                kind,
                TokenKind::String | TokenKind::StrHead | TokenKind::StrMid | TokenKind::StrTail
            ) {
                continue;
            }
            if matches!(kind, TokenKind::StrMid | TokenKind::StrTail) && literal == 0 {
                starts_with_value = true;
            }
            let mut pieces = Vec::new();
            decode_piece(strip_piece(self.cx.src.text(token), kind), &mut pieces);
            for piece in pieces {
                match piece {
                    Piece::Text(text) => literal = literal.saturating_add(text.len()),
                    Piece::Name(_) if literal == 0 => starts_with_value = true,
                    Piece::Name(_) => {}
                }
            }
        }
        if starts_with_value && literal < 16 {
            0
        } else {
            u32::try_from(literal).unwrap_or(0).wrapping_mul(2)
        }
    }

    /// Each local loan belongs to one call; it is not held across the
    /// evaluation or write of another segment.
    fn interpolation_ref(&mut self, builder: InterpolationBuilder, n: NodeRef<'_>) -> Ref {
        match builder {
            InterpolationBuilder::Existing(receiver) => receiver,
            InterpolationBuilder::Local(local) => {
                let ty = self.b.local_ty(local);
                let place = crate::refs::Place {
                    root: crate::refs::Root::Local(local, self.scopes.depth()),
                    path: Vec::new(),
                    ty,
                };
                self.make_ref(&place, true, self.ref_ty(ty, true, false), n)
            }
        }
    }

    /// Pushes the text gathered since the last value, if any.
    fn push_pending_text(
        &mut self,
        out: &mut Interpolation,
        builder: InterpolationBuilder,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        if out.text.is_empty() {
            return Ok(());
        }
        let text = self.b.const_str(&std::mem::take(&mut out.text));
        let receiver = self.interpolation_ref(builder, n);
        self.builder_call("push", &[receiver, text], n)?;
        Ok(())
    }

    /// A call of the `std.text.StringBuilder` method `name` that
    /// interpolation lowers to, each argument fitted to its parameter.
    pub(crate) fn builder_call(
        &mut self,
        name: &str,
        args: &[Ref],
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let def = self.cx.names.known.string_builder;
        let sb = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&[])));
        let (method, _, _) = self.interpolation_inherent(sb, name)?;
        let Some(sig) = self.sig_of(method) else {
            return Ok(self.poison_value(n));
        };
        self.note_call(method);
        let mut refs = Vec::with_capacity(args.len());
        for (r, p) in args.iter().zip(&sig.params) {
            let at = self.b.ty_of(*r);
            refs.push(self.coerce(*r, at, p.1, n, "operand", ExpectPosition::Operand));
        }
        let c = hd_tir::ir::Callee::Item {
            def: method,
            targs: pool.list(&[]),
        };
        let r = self
            .b
            .call(&c, &refs, hd_tir::ir::Providers::None, sig.ret, n.index());
        Ok((r, sig.ret))
    }

    /// The bits of the constant `bits` of type `ct`, negated: a float
    /// literal flips its sign, an integer is two's complement.
    pub(crate) fn negated_bits(&self, ct: Ty, bits: u64) -> u64 {
        let pool = self.pool();
        let is_float = matches!(self.infer.kind_of(pool, ct), Some(VarKind::FloatLit))
            || matches!(pool.get(self.infer.shallow(pool, ct)), TyData::Prim(p) if p.is_float());
        if is_float {
            (-f64::from_bits(bits)).to_bits()
        } else {
            bits.cast_signed().wrapping_neg().cast_unsigned()
        }
    }

    fn unary(
        &mut self,
        n: NodeRef<'_>,
        e: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let op = self.cx.src.tkind(self.cx.src.first(n));
        let (r, t) = self.expr(e, want)?;
        // `expr.op.ref-read`: `+x`, `-x` and `~x` read a `&T` operand's `T`.
        let (r, t) = match op {
            Some(k @ (TokenKind::Plus | TokenKind::Minus | TokenKind::Tilde)) => {
                let (r, t, _) = self.ref_operand(k, (r, t, false), e);
                (r, t)
            }
            _ => (r, t),
        };
        let pool = self.pool();
        // A negated literal is signed (`expr.power.negated-literal`,
        // `types.literal.local.signed`): parentheses are transparent, so
        // `-5` and `-(5)` mark the literal alike, and so is `**`, whose
        // value has its base's type, so `-2 ** 2` marks the `2`. Only an
        // unbound literal class is marked (`Infer::mark_signed`), so a
        // concrete unsigned operand still mismatches below.
        let mut core = e;
        while core.kind() == SyntaxKind::ParenExpr
            && let Some(inner) = core.children().next()
        {
            core = inner;
        }
        let mut powered = false;
        if core.kind() == SyntaxKind::PowerExpr
            && let Some(base) = core.children().next()
        {
            let mut b = base;
            while b.kind() == SyntaxKind::ParenExpr
                && let Some(inner) = b.children().next()
            {
                b = inner;
            }
            core = b;
            powered = true;
        }
        if matches!(op, Some(TokenKind::Plus | TokenKind::Minus))
            && (self.b.const_of(r).is_some() || powered)
            && self.cx.src.tkind(self.cx.src.first(core)) == Some(TokenKind::Number)
        {
            self.infer.mark_signed(pool, t);
        }
        let st = self.resolved(t);
        let numeric = self.numeric(t);
        let prim = match pool.get(st) {
            TyData::Prim(p) => Some(p),
            _ => None,
        };
        // `expr.arith.unary-plus`, `expr.arith.unary-minus`: unary `+` on
        // numbers only, `-` on signed numbers; `-` and `~` on other types
        // are the `Neg` and `Not` traits (`expr.op.desugar`).
        let mismatch = |me: &mut Self, what: &str| {
            let msg = format!("{what} does not apply to {}", me.show(t));
            me.err(Code::TypeMismatch, n, &msg);
            Ok((
                me.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()),
                Ty::POISON,
            ))
        };
        match op {
            Some(TokenKind::Plus) if !numeric || prim == Some(Prim::Char) => {
                return mismatch(self, "unary `+`");
            }
            Some(TokenKind::Minus) if prim.is_some_and(Prim::is_unsigned) => {
                return mismatch(self, "unary `-`");
            }
            Some(TokenKind::Tilde) if prim.is_some_and(|p| p.is_float() || p == Prim::Char) => {
                return mismatch(self, "`~`");
            }
            Some(TokenKind::Minus | TokenKind::Tilde) if !numeric => {
                let (trait_name, method) = if op == Some(TokenKind::Minus) {
                    ("Neg", "neg")
                } else {
                    ("Not", "not")
                };
                let tr = if op == Some(TokenKind::Minus) {
                    self.cx.names.known.neg
                } else {
                    self.cx.names.known.not
                };
                if !self.op_fits(tr, t, None)? {
                    return mismatch(self, &format!("`{trait_name}`"));
                }
                if let Some(v) = self.simd_vector(t) {
                    let op = if trait_name == "Neg" {
                        PrimOp::Neg
                    } else {
                        PrimOp::Not
                    };
                    return Ok((self.b.prim(op as u32, &[r], v, n.index()), v));
                }
                return self.trait_call_args(tr, method, r, t, &[], n);
            }
            // ruled out: every other unary operator and operand pair is valid here and is lowered
            // below; token kinds are an open set.
            _ => {}
        }
        Ok(match op {
            Some(TokenKind::Plus) => (r, t),
            Some(TokenKind::Minus) => {
                if let Some((ct, bits)) = self.b.const_of(r) {
                    let overflowed = self.overflow_lits.contains(&r);
                    self.lit_nodes.retain(|x| x.0 != r);
                    self.overflow_lits.retain(|x| *x != r);
                    let v = self.negated_bits(ct, bits);
                    let nr = self.b.const_value(ct, v);
                    self.lit_nodes.push((nr, n.index(), true));
                    if overflowed {
                        self.overflow_lits.push(nr);
                    }
                    (nr, t)
                } else {
                    self.neg_nodes.push((t, n.index()));
                    (self.b.prim(PrimOp::Neg as u32, &[r], t, n.index()), t)
                }
            }
            // `!` or `~`: the parser builds `UnaryExpr` for these four.
            _ => {
                if op == Some(TokenKind::Bang) {
                    self.expect_ty(t, Ty::BOOL, e, "operand", ExpectPosition::Operand);
                }
                (self.b.prim(PrimOp::Not as u32, &[r], t, n.index()), t)
            }
        })
    }

    /// Whether a type is a primitive number (or a parameter of a numeric
    /// family, or a literal variable), so operators are `Prim`.
    pub(crate) fn numeric(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.infer.shallow(pool, t);
        match pool.get(t) {
            TyData::Prim(p) => p.is_integer() || p.is_float() || p == Prim::Char,
            TyData::Infer(_) => self
                .infer
                .kind_of(pool, t)
                .is_some_and(|k| k != VarKind::General),
            TyData::Param(_) => {
                let known = self.cx.names.known;
                [known.num, known.integer, known.float]
                    .iter()
                    .any(|&bound| self.env.first_clause(t, bound).is_some())
            }
            TyData::Never | TyData::Poison => true,
            _ => false,
        }
    }

    pub(crate) fn left_binary(kind: SyntaxKind) -> bool {
        matches!(
            kind,
            SyntaxKind::AdditiveExpr
                | SyntaxKind::MultiplicativeExpr
                | SyntaxKind::ComparisonExpr
                | SyntaxKind::LogicalAndExpr
                | SyntaxKind::LogicalOrExpr
                | SyntaxKind::BitwiseAndExpr
                | SyntaxKind::BitwiseOrExpr
                | SyntaxKind::BitwiseXorExpr
                | SyntaxKind::ShiftExpr
        )
    }

    /// Walk a left spine before checking operands, just as recursive checking
    /// charged the outer nodes before reaching the first operand. Unwind the
    /// spine in evaluation order, checking each right operand in its own
    /// context, including the conditional flow of a short-circuit operator.
    ///
    /// An inner binary is not a contextual variant, so its parent's left
    /// expectation is either absent or `bool`. Neither can absorb an
    /// inference error. The outer expression still goes through `expr`
    /// with its caller's expectation, including a poisoned one.
    fn binary<'n>(
        &mut self,
        mut n: NodeRef<'n>,
        mut l: NodeRef<'n>,
        mut r: NodeRef<'n>,
    ) -> StageResult<(Ref, Ty)> {
        let mut pending = Vec::new();
        while Self::left_binary(l.kind())
            && !self.pipe_arg.is_some_and(|(at, _)| at == l.index())
            && !self.chain_recv.is_some_and(|(at, _)| at == l.index())
        {
            let mut children = l.children();
            let (Some(left), Some(right), None) =
                (children.next(), children.next(), children.next())
            else {
                break;
            };
            self.charge().map_err(|e| e.at(self.cx.src.span(l)))?;
            pending.push((n, l, r));
            (n, l, r) = (l, left, right);
        }
        let mut value = self
            .binary_step(n, l, r, None)
            .map_err(|e| e.at(self.cx.src.span(n)))?;
        for (n, l, r) in pending.into_iter().rev() {
            // This is the same normalization expr applies to the left
            // operand's result before it is used by the next operator.
            value.1 = self.norm_ty(value.1);
            value = self
                .binary_step(n, l, r, Some(value))
                .map_err(|e| e.at(self.cx.src.span(n)))?;
        }
        Ok(value)
    }

    fn binary_step(
        &mut self,
        n: NodeRef<'_>,
        l: NodeRef<'_>,
        r: NodeRef<'_>,
        checked_left: Option<(Ref, Ty)>,
    ) -> StageResult<(Ref, Ty)> {
        // The parser builds a binary node as left operand, operator, right.
        let op_tok = hd_base::TokenIdx::from_raw(self.cx.src.last(l).raw() + 1);
        let op = self.cx.src.parse.tokens.kind(op_tok);
        if matches!(op, TokenKind::AndAnd | TokenKind::OrOr) {
            let (a, at) = match checked_left {
                Some(value) => value,
                None => self.expr(l, Some(Ty::BOOL))?,
            };
            self.expect_ty(at, Ty::BOOL, l, "operand", ExpectPosition::Operand);
            let m = self.b.open_block();
            let mut rhs = None;
            self.short_circuit(n, (l, r), op == TokenKind::AndAnd, |ck| {
                let (c, ct) = ck.expr(r, Some(Ty::BOOL))?;
                ck.expect_ty(ct, Ty::BOOL, r, "operand", ExpectPosition::Operand);
                rhs = Some(c);
                Ok(())
            })?;
            let c = rhs.unwrap_or(Ref(NONE));
            let blk = self.b.close_block(m, Some(c), Ty::BOOL, r.index());
            let tag = if op == TokenKind::AndAnd {
                Tag::And
            } else {
                Tag::Or
            };
            return Ok((self.b.emit(tag, a.0, blk.0, Ty::BOOL, n.index()), Ty::BOOL));
        }
        // `expr.eq.contextual-operand`: a contextual variant on the left of
        // `==` or `!=` takes the right operand's type; `expr.eq.contextual-both`:
        // with a contextual variant on both sides neither has one.
        let contextual = |e: NodeRef<'_>| {
            e.kind() == SyntaxKind::VariantExpr
                || (e.kind() == SyntaxKind::CallExpr
                    && e.children()
                        .next()
                        .is_some_and(|c| c.kind() == SyntaxKind::VariantExpr))
        };
        let eq_op = matches!(op, TokenKind::EqEq | TokenKind::NotEq);
        let left_want = if eq_op && contextual(l) && !contextual(r) {
            Some(self.infer.fresh(self.pool(), VarKind::General))
        } else {
            None
        };
        // `expr.eq.trait.ref`, `expr.ord.trait.ref`: `Eq.eq` and
        // `PartialOrd.partial_cmp` take both operands by reference, so an
        // operand that is a place passes its address.
        let (a, at, la) = if let Some((a, at)) = checked_left {
            self.ref_operand(op, (a, at, false), l)
        } else if left_want.is_none() && self.operand_place(op, l, None) {
            let (a, at) = self.index_place_receiver(l)?;
            (a, at, true)
        } else {
            // `expr.op.ref-read`: a `&T` operand reads its `T`.
            let (a, at) = self.expr(l, left_want)?;
            self.ref_operand(op, (a, at, false), l)
        };
        let param = self.operator_param(op, at)?;
        let right_want = if left_want.is_none() && eq_op && contextual(l) {
            Ty::POISON
        } else {
            param.one().unwrap_or(at)
        };
        let (c, ct, lc) = if self.operand_place(op, r, Some(at)) {
            let (c, ct) = self.index_place_receiver(r)?;
            (c, ct, true)
        } else {
            let (c, ct) = self.expr(r, Some(right_want))?;
            let (c, ct, lc) = self.ref_operand(op, (c, ct, false), r);
            self.operand_takes(ct, &param);
            // A right `&T` that `Eq.eq` or `PartialOrd.partial_cmp` takes
            // as it is must refer to the left operand's type.
            if lc
                && self.op_by_trait(op, at)
                && self.expect_ty(ct, at, r, "operand", ExpectPosition::Operand)
            {
                let v = self.b.emit(Tag::Poison, NONE, NONE, Ty::BOOL, n.index());
                return Ok((v, Ty::BOOL));
            }
            (c, ct, lc)
        };
        if matches!(
            op,
            TokenKind::Lt | TokenKind::LtEq | TokenKind::Gt | TokenKind::GtEq
        ) {
            self.record_comparison(at, ct, n);
        }
        // `ref.identity.no-equality`: `==` between two counted references
        // is ambiguous, so it is an error with a fix-it for each meaning.
        // A local reference was read above.
        if eq_op && self.ref_of(at).is_some() && self.ref_of(ct).is_some() {
            self.reference_equality(op == TokenKind::NotEq, op_tok, (l, r), n);
            let v = self.b.emit(Tag::Poison, NONE, NONE, Ty::BOOL, n.index());
            return Ok((v, Ty::BOOL));
        }
        let v = self.binary_operands(op, (a, at, la), (c, ct, lc), n, r)?;
        let t = self.b.ty_of(v);
        Ok((v, t))
    }

    /// What a right operand of `op` is checked against, as a call argument
    /// is against its parameter (`expr.op.left-dispatch`): the candidates
    /// of the operator's trait that a left operand of type `at` selects,
    /// its implementations or the clauses on a parameter. One candidate's
    /// `Rhs` is the operand's expected type. Several wait for the operand's
    /// head ([`Self::operand_takes`]). `Open` for a comparison, whose trait
    /// takes `Self`, and for a left type that built-in rules cover or that
    /// has no candidate. Cost: one `Instantiations` goal, cached for a
    /// closed left type, or one probe of the clauses on a parameter.
    pub(crate) fn operator_param(&mut self, op: TokenKind, at: Ty) -> StageResult<OperandParam> {
        let k = self.cx.names.known;
        let tr = match op {
            TokenKind::Plus => k.add,
            TokenKind::Minus => k.sub,
            TokenKind::Star => k.mul,
            TokenKind::Slash => k.div,
            TokenKind::Percent => k.rem,
            TokenKind::Amp => k.bit_and,
            TokenKind::Pipe => k.bit_or,
            TokenKind::Caret => k.bit_xor,
            TokenKind::Shl => k.shl,
            TokenKind::Shr => k.shr,
            _ => return Ok(OperandParam::Open),
        };
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, at));
        if let Some(keys) = self.bound_keys(tr, t) {
            return Ok(match keys[..] {
                [] => OperandParam::Open,
                [one] => OperandParam::One(one),
                _ => OperandParam::Clauses(keys),
            });
        }
        if !self.nominal(t) || pool.has_infer(t) {
            return Ok(OperandParam::Open);
        }
        Ok(match self.instantiations(t, tr)? {
            Ok(found) => match &found.cands[..] {
                [] => OperandParam::Open,
                [only] => self
                    .candidate_key(only)
                    .map_or(OperandParam::Open, OperandParam::One),
                _ => OperandParam::Impls(found),
            },
            Err(_) => OperandParam::Open,
        })
    }

    /// Unifies a right operand's type `ct` with the `Rhs` of the one
    /// candidate in `param` it may take, when the two fit: that infers
    /// what the operand left open, as `Simd::splat(2.0)`'s lane type and
    /// width. Among several candidates, the operand's rigid head, known
    /// before its inside is (`trait.resolve.applies`), keeps those whose
    /// `Rhs` has that head or none; the operand takes the one left. A
    /// misfit, or a head several candidates share, is left for the
    /// operator's own check (`expr.op.no-impl`, `trait.resolve.many-apply`).
    /// Cost: one probe of the candidates' head index, or one pass over a
    /// parameter's clauses on the trait.
    pub(crate) fn operand_takes(&mut self, ct: Ty, param: &OperandParam) {
        let p = match (param, self.rigid_head(ct)) {
            (OperandParam::One(p), _) => Some(*p),
            (OperandParam::Clauses(keys), Some(h)) => {
                let mut fit =
                    (keys.iter()).filter(|&&k| self.rigid_head(k).is_none_or(|kh| kh == h));
                match (fit.next(), fit.next()) {
                    (Some(&k), None) => Some(k),
                    _ => None,
                }
            }
            (OperandParam::Impls(found), Some(h)) => {
                match (
                    found.heads[0].get(&h.code()).map(Vec::as_slice),
                    &found.open[0][..],
                ) {
                    (Some(&[one]), []) => self.candidate_key(&found.cands[one as usize]),
                    _ => None,
                }
            }
            (OperandParam::Open | OperandParam::Clauses(_) | OperandParam::Impls(_), _) => None,
        };
        let Some(p) = p else {
            return;
        };
        let (ct, p) = (self.norm_ty(ct), self.norm_ty(p));
        self.unify_now(ct, p);
    }

    /// Whether `e` is an operand of `==`, `!=` or an ordering operator
    /// `op` that passes its address to `Eq.eq` or `PartialOrd.partial_cmp`
    /// (`expr.eq.trait.ref`, `expr.ord.trait.ref`): a place outside any
    /// element whose value is no reference, with a type no built-in
    /// operator covers. A right operand's place must have the left's type
    /// `left`, or one that differs only in open literal classes, which the
    /// comparison itself decides (`types.literal.local.class.open`).
    fn operand_place(&mut self, op: TokenKind, e: NodeRef<'_>, left: Option<Ty>) -> bool {
        if !Self::by_ref_op(op) || Self::in_element(e) {
            return false;
        }
        let pool = self.pool();
        let Some(t) = self.peek_place_ty(e) else {
            return false;
        };
        let v = self.resolved(self.infer.resolve(pool, t));
        self.ref_of(v).is_none()
            && self.op_by_trait(op, v)
            && left.is_none_or(|l| {
                let l = self.resolved(self.infer.resolve(pool, l));
                l == v
                    || (self.only_literals_open(l)
                        && self.only_literals_open(v)
                        && self.can_unify(l, v))
            })
    }

    /// Whether every inference variable left in `t` is an open literal
    /// class.
    fn only_literals_open(&self, t: Ty) -> bool {
        let pool = self.pool();
        !pool.has_infer(hd_types::TyMap::ty(
            &mut crate::body::LiteralDefaults(self),
            t,
        ))
    }

    /// The operand `(r, t, held)` of the operator `op`, with a local
    /// reference type `&T` or `&mut T`, read as its `T`
    /// (`expr.op.ref-read`). `Eq.eq` and `PartialOrd.partial_cmp` take the
    /// reference itself as the operand's address
    /// (`expr.op.ref-read.compare`); every other operator reads the value.
    /// `is` and a counted reference keep the operand as it is.
    pub(crate) fn ref_operand(
        &mut self,
        op: TokenKind,
        (r, t, held): (Ref, Ty, bool),
        n: NodeRef<'_>,
    ) -> (Ref, Ty, bool) {
        if held || op == TokenKind::KwIs || self.ref_counted(t) != Some(false) {
            return (r, t, held);
        }
        let Some((inner, mutable)) = self.ref_of(t) else {
            return (r, t, held);
        };
        if self.op_by_trait(op, inner) {
            let pool = self.pool();
            let vt = self.resolved(self.infer.resolve(pool, inner));
            let shared = self.ref_ty(vt, false, false);
            let r = if mutable {
                self.retype(r, shared, n.index())
            } else {
                r
            };
            return (r, vt, true);
        }
        let (v, vt) = self.emit_deref(r, t, n.index());
        (v, vt, false)
    }

    /// Whether the place `e` lies in a list element or a map value. Its
    /// address would make the collection unique and pin it, so `==`
    /// reads such an operand into a new local instead.
    fn in_element(e: NodeRef<'_>) -> bool {
        match e.kind() {
            SyntaxKind::IndexExpr => true,
            SyntaxKind::ParenExpr | SyntaxKind::FieldExpr | SyntaxKind::DerefExpr => {
                e.children().next().is_some_and(Self::in_element)
            }
            _ => false,
        }
    }

    /// Whether `op` is `==`, `!=`, `<`, `<=`, `>` or `>=`, whose trait
    /// method takes its operands by reference.
    fn by_ref_op(op: TokenKind) -> bool {
        matches!(
            op,
            TokenKind::EqEq
                | TokenKind::NotEq
                | TokenKind::Lt
                | TokenKind::LtEq
                | TokenKind::Gt
                | TokenKind::GtEq
        )
    }

    /// Whether the comparison `op` with a left operand of type `t` calls
    /// `Eq.eq` or `PartialOrd.partial_cmp`: no built-in operator covers it
    /// (numbers and characters for all six, `bool` and `string` for `==`
    /// and `!=`), and its type is known.
    fn op_by_trait(&self, op: TokenKind, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, t));
        let eq = matches!(op, TokenKind::EqEq | TokenKind::NotEq);
        Self::by_ref_op(op)
            && !(self.numeric(t)
                || t == Ty::BOOL
                || (eq && t == Ty::STRING)
                || matches!(pool.get(t), TyData::Infer(_)))
    }

    /// An `Eq.eq` or `PartialOrd.partial_cmp` operand of type `t` as the
    /// reference the call takes (`expr.eq.trait.ref`, `expr.ord.trait.ref`):
    /// `held` when `r` already is the address of its place, else `r` held
    /// in a new local that the call refers to.
    pub(crate) fn eq_operand_ref(&mut self, (r, t, held): (Ref, Ty, bool), n: NodeRef<'_>) -> Ref {
        if held || matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
            return r;
        }
        // The unit value `()` is `NONE`; its local holds no value either.
        self.object_ref(r, t, (false, false), n).0
    }

    /// Reports `l == r` or `l != r` on two references
    /// (`ref.identity.no-equality`), with the fix-its `l is r`, which
    /// compares places, and `*l == *r`, which compares values.
    fn reference_equality(
        &mut self,
        negated: bool,
        op_tok: hd_base::TokenIdx,
        (l, r): (NodeRef<'_>, NodeRef<'_>),
        n: NodeRef<'_>,
    ) {
        let (op, cmp) = if negated {
            ("!=", "`!(a is b)`")
        } else {
            ("==", "`a is b`")
        };
        let msg = format!(
            "`{op}` between two references is ambiguous: write {cmp} to compare the places they refer to, or `*a {op} *b` to compare the values"
        );
        self.err(Code::ReferenceEquality, n, &msg);
        let file = self.cx.src.file;
        let at = |lo: u32, hi: u32| hd_base::Span { file, lo, hi };
        let (ls, rs) = (self.cx.src.span(l), self.cx.src.span(r));
        let os = self.cx.src.token_span(op_tok);
        if negated {
            self.diags.add_fix(
                "compare the places with `is`",
                FixSafety::Suggestion,
                &[
                    (at(ls.lo, ls.lo), "!("),
                    (at(os.lo, os.hi), "is"),
                    (at(rs.hi, rs.hi), ")"),
                ],
            );
        } else {
            self.diags.add_fix(
                "compare the places with `is`",
                FixSafety::Suggestion,
                &[(at(os.lo, os.hi), "is")],
            );
        }
        let wrap = |e: NodeRef<'_>| {
            !matches!(
                e.kind(),
                SyntaxKind::NameExpr
                    | SyntaxKind::FieldExpr
                    | SyntaxKind::CallExpr
                    | SyntaxKind::ParenExpr
                    | SyntaxKind::IndexExpr
                    | SyntaxKind::RefExpr
                    | SyntaxKind::DerefExpr
            )
        };
        let mut edits = Vec::new();
        for (e, sp) in [(l, ls), (r, rs)] {
            if wrap(e) {
                edits.push((at(sp.lo, sp.lo), "*("));
                edits.push((at(sp.hi, sp.hi), ")"));
            } else {
                edits.push((at(sp.lo, sp.lo), "*"));
            }
        }
        self.diags
            .add_fix("compare the values with `*`", FixSafety::Suggestion, &edits);
    }

    /// Records the operands' checked primitive types only when a tool
    /// requested facts; the operator and operands are read from `n`.
    fn record_comparison(&mut self, at: Ty, ct: Ty, n: NodeRef<'_>) {
        if self.cx.source_facts.is_none() {
            return;
        }
        let primitive = |ty| match self.pool().get(self.resolved(ty)) {
            TyData::Prim(p) => Some(p),
            _ => None,
        };
        let fact = crate::comparison::Comparison {
            node: n.index(),
            left: primitive(at),
            right: primitive(ct),
        };
        self.tool_facts.comparisons.push(fact);
        self.comparison_tys.push((at, ct));
    }

    /// Applies a binary operator to two checked operands.
    pub(crate) fn binary_values(
        &mut self,
        op: TokenKind,
        (a, at): (Ref, Ty),
        (c, ct): (Ref, Ty),
        n: NodeRef<'_>,
        rn: NodeRef<'_>,
    ) -> StageResult<Ref> {
        self.binary_operands(op, (a, at, false), (c, ct, false), n, rn)
    }

    /// Applies a binary operator to two checked operands, each a value of
    /// its type or, when its flag is set, the address of the place that
    /// holds it, which only `Eq.eq` and `PartialOrd.partial_cmp` take
    /// (`expr.eq.trait.ref`, `expr.ord.trait.ref`).
    fn binary_operands(
        &mut self,
        op: TokenKind,
        (a, at, la): (Ref, Ty, bool),
        (c, ct, lc): (Ref, Ty, bool),
        n: NodeRef<'_>,
        rn: NodeRef<'_>,
    ) -> StageResult<Ref> {
        if self.op_by_trait(op, at) {
            let prim = match op {
                TokenKind::EqEq => PrimOp::Eq,
                TokenKind::NotEq => PrimOp::Ne,
                TokenKind::Lt => PrimOp::Lt,
                TokenKind::LtEq => PrimOp::Le,
                TokenKind::Gt => PrimOp::Gt,
                _ => PrimOp::Ge,
            };
            return self.operator_trait_call(prim, (a, at, la), (c, ct, lc), n, rn);
        }
        // An address taken for a comparison trait is read where a built-in
        // rule applies after all.
        let (a, at) = if la {
            self.emit_deref(a, self.b.ty_of(a), n.index())
        } else {
            (a, at)
        };
        let (c, ct) = if lc {
            self.emit_deref(c, self.b.ty_of(c), rn.index())
        } else {
            (c, ct)
        };
        let pool = self.pool();
        if op == TokenKind::KwIs {
            // `ref.identity.same-place`: a reference compares its place.
            if self.ref_of(at).is_some() || self.ref_of(ct).is_some() {
                return self.ref_is((a, at), (c, ct), n, rn);
            }
            // `expr.is.value-operand`: both operands have identity. The
            // first that has none is the one error, so the second operand
            // adds no knock-on report.
            for (t, at) in [(at, n), (ct, rn)] {
                if !self.has_identity(t)? {
                    let msg = format!("{} has no identity to compare with `is`", self.show(t));
                    self.err(Code::IdentityRequiresReferences, at, &msg);
                    return Ok(self.b.emit(Tag::Is, a.0, c.0, Ty::BOOL, n.index()));
                }
            }
            // `expr.is.compatible.referent`, `expr.is.compatible.trait-value`,
            // `expr.is.incompatible.data`.
            if !self.identity_compatible(at, ct)? {
                let msg = format!(
                    "`is` compares {} with {}, which are not compatible reference types",
                    self.show(at),
                    self.show(ct)
                );
                self.err(Code::IncompatibleIdentityOperands, rn, &msg);
            }
            return Ok(self.b.emit(Tag::Is, a.0, c.0, Ty::BOOL, n.index()));
        }
        // The parser's other infix operators have their own nodes or
        // return above, so `>>` is the last.
        let prim = match op {
            TokenKind::Plus => PrimOp::Add,
            TokenKind::Minus => PrimOp::Sub,
            TokenKind::Star => PrimOp::Mul,
            TokenKind::Slash => PrimOp::Div,
            TokenKind::Percent => PrimOp::Rem,
            TokenKind::EqEq => PrimOp::Eq,
            TokenKind::NotEq => PrimOp::Ne,
            TokenKind::Lt => PrimOp::Lt,
            TokenKind::LtEq => PrimOp::Le,
            TokenKind::Gt => PrimOp::Gt,
            TokenKind::GtEq => PrimOp::Ge,
            TokenKind::Amp => PrimOp::BitAnd,
            TokenKind::Pipe => PrimOp::BitOr,
            TokenKind::Caret => PrimOp::BitXor,
            TokenKind::Shl => PrimOp::Shl,
            _ => PrimOp::Shr,
        };
        let cmp = matches!(
            prim,
            PrimOp::Eq | PrimOp::Ne | PrimOp::Lt | PrimOp::Le | PrimOp::Gt | PrimOp::Ge
        );
        let shift = matches!(prim, PrimOp::Shl | PrimOp::Shr);
        let bitwise = matches!(prim, PrimOp::BitAnd | PrimOp::BitOr | PrimOp::BitXor);
        let bool_ops = matches!(prim, PrimOp::Eq | PrimOp::Ne);
        let ats = self.infer.shallow(pool, at);
        let general = |me: &Self, x: Ty| {
            let x = me.infer.shallow(pool, x);
            matches!(pool.get(x), TyData::Infer(_))
                && me.infer.kind_of(pool, x) == Some(VarKind::General)
        };
        if general(self, at) && self.numeric(ct) && !shift {
            self.expect_ty(at, ct, n, "operand", ExpectPosition::Operand);
        }
        // `expr.op.primitive.types`: a primitive left operand with a
        // non-primitive right operand is the operator trait's call, so
        // `impl Mul[Money] for i64` fits `i64(3) * price`. A literal left
        // operand takes the class's width first
        // (`expr.op.left-literal.join`), which only its default can be
        // here, as an implementation alone never names a width.
        let trait_left = !cmp && self.primitive_left(at) && self.nominal(ct);
        if trait_left {
            let at = self.zonk(at);
            return self.operator_trait_call(prim, (a, at, false), (c, ct, false), n, rn);
        }
        if self.numeric(at) || (ats == Ty::BOOL && bool_ops) {
            let mut mixed = false;
            if shift {
                let _ = self.unsigned_count(ct, rn, "a shift count", true);
            } else {
                mixed = self.expect_ty(ct, at, rn, "operand", ExpectPosition::Operand);
            }
            // `expr.bit.non-integer-no-impl`: bitwise operators and shifts
            // take integers.
            if (bitwise || shift) && self.float_like(at) {
                let msg = format!("bitwise operators take integers, not {}", self.show(at));
                self.err(Code::TypeMismatch, n, &msg);
            }
            // A mismatched pair is reported at its operand; the result is not
            // checked again, so it adds no knock-on report.
            let result = if mixed {
                Ty::POISON
            } else if cmp {
                Ty::BOOL
            } else {
                at
            };
            return Ok(self.b.prim(prim as u32, &[a, c], result, n.index()));
        }
        // Strings: `+` and `==` are built in; others go through traits.
        if ats == Ty::STRING && matches!(prim, PrimOp::Add | PrimOp::Eq | PrimOp::Ne) {
            self.expect_ty(ct, Ty::STRING, rn, "operand", ExpectPosition::Operand);
            let (iop, t) = if prim == PrimOp::Add {
                (IntrinsicOp::StrConcat, Ty::STRING)
            } else {
                (IntrinsicOp::StrEq, Ty::BOOL)
            };
            let rec = self.b.refs_record(&[a, c]);
            let v = self.b.emit(Tag::Intrinsic, iop as u32, rec, t, n.index());
            if prim == PrimOp::Ne {
                return Ok(self.b.prim(PrimOp::Not as u32, &[v], Ty::BOOL, n.index()));
            }
            return Ok(v);
        }
        self.operator_trait_call(prim, (a, at, false), (c, ct, false), n, rn)
    }

    /// Whether an operand is a primitive number or character, or a
    /// number literal whose width is still open.
    fn primitive_left(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.resolved(t);
        match pool.get(t) {
            TyData::Prim(p) => p.is_integer() || p.is_float() || p == Prim::Char,
            TyData::Infer(_) => self
                .infer
                .kind_of(pool, t)
                .and_then(VarKind::literal_default)
                .is_some(),
            _ => false,
        }
    }

    /// Whether a type is a declared or structural type rather than a
    /// primitive, an open variable, or a type parameter.
    fn nominal(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.resolved(t);
        matches!(
            pool.get(t),
            TyData::Adt(..) | TyData::Fn { .. } | TyData::TraitValue { .. }
        )
    }

    /// The instantiation choice for an unsuffixed literal right operand or
    /// index key (`expr.op.left-dispatch`, `expr.index.trait.choice`,
    /// `trait.resolve.literal-arg`). The first of `args` is the operand
    /// or key; a store adds its value. When several implementations of the
    /// trait for the receiver apply, the literal joins the choice and
    /// takes its default type. None when the operand is no literal or
    /// fewer than two implementations exist. The trials are effect-free;
    /// the already-evaluated receiver is shared, so evaluation still runs
    /// left, right, call.
    pub(crate) fn literal_arg_choice(
        &mut self,
        tr: DefId,
        method: &str,
        (a, at): (Ref, Ty),
        (args, ct): (&[NodeRef<'_>], Ty),
        n: NodeRef<'_>,
    ) -> StageResult<Option<(Ref, Ty)>> {
        let pool = self.pool();
        let literal = args
            .first()
            .is_some_and(|k| k.kind() == SyntaxKind::LiteralExpr)
            && matches!(
                self.infer.kind_of(pool, self.resolved(ct)),
                Some(VarKind::IntLit | VarKind::SignedIntLit | VarKind::FloatLit)
            );
        if !literal {
            return Ok(None);
        }
        let t = self.resolved(at);
        // A receiver with bounds, not implementations: its clauses on `tr`
        // are the candidates, and the solver's bound answers the call once
        // the literal has its type.
        if let Some(keys) = self.bound_keys(tr, t) {
            self.narrow_keys(&keys, ct, &[ct]);
            return Ok(None);
        }
        let goal = hd_types::solver::Goal::Instantiations {
            self_ty: t,
            trait_: tr,
        };
        let Answer::Candidates(cands) = self.solve_goal(&goal)? else {
            return Ok(None);
        };
        if cands.len() < 2 {
            return Ok(None);
        }
        let method = self.cx.names.member(tr, PathKind::Member, method);
        let mut call = crate::call::Args::empty();
        call.positional.extend_from_slice(args);
        self.choose_method(
            (tr, method, t),
            (&cands, None),
            Some(a),
            &call,
            (n, false),
            None,
        )
        .map(Some)
    }

    /// The instantiation choice for a tuple key with unsuffixed literal
    /// elements (`expr.index.trait.choice`, `trait.resolve.literal-arg`),
    /// made element by element, so the key's type is known before the
    /// chosen implementation's `Out` is projected
    /// (`expr.index.trait.shared-place`). The candidates are the
    /// receiver's implementations of `tr`, or a parameter's or opaque
    /// result's clauses on it. `tr` is `Index`, `IndexMut` or `IndexSet`,
    /// whose first argument is the key.
    pub(crate) fn tuple_key_choice(&mut self, tr: DefId, at: Ty, kt: Ty) -> StageResult<()> {
        let pool = self.pool();
        let key = self.infer.resolve(pool, self.resolved(kt));
        if !matches!(pool.get(key), TyData::Adt(AdtId::Product { .. }, _)) {
            return Ok(());
        }
        let mut lits = Vec::new();
        self.open_tuple_literals(key, &mut lits);
        if lits.is_empty() {
            return Ok(());
        }
        let t = self.resolved(at);
        let keys = if let Some(keys) = self.bound_keys(tr, t) {
            keys
        } else {
            let goal = hd_types::solver::Goal::Instantiations {
                self_ty: t,
                trait_: tr,
            };
            let Answer::Candidates(cands) = self.solve_goal(&goal)? else {
                return Ok(());
            };
            cands.iter().filter_map(|c| self.candidate_key(c)).collect()
        };
        self.narrow_keys(&keys, key, &lits);
        Ok(())
    }

    /// The keys, first trait arguments, of the clauses on `tr` that bound
    /// a parameter or opaque result `t`, read from the environment's
    /// index by self type (`expr.index.trait.choice`). A trait value's one
    /// candidate is its own trait, which the solver answers, so it has
    /// none to narrow. None for any other receiver, whose candidates are
    /// implementations.
    fn bound_keys(&self, tr: DefId, t: Ty) -> Option<Vec<Ty>> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        match pool.get(t) {
            TyData::Param(_) | TyData::Opaque { .. } => {}
            TyData::TraitValue { .. } => return Some(Vec::new()),
            _ => return None,
        }
        let env = &self.env;
        Some(
            env.clauses_of(t)
                .iter()
                .map(|&i| i as usize)
                .filter(|&i| env.clause_trait()[i] == tr)
                .filter_map(|i| pool.list_items(env.clause_args()[i]).first().copied())
                .collect(),
        )
    }

    /// Narrows the candidate `keys` for a key of type `key` with the open
    /// literals `lits` (`trait.resolve.literal-arg`). A single key that
    /// fits gives the literals their types by context. Signed literals,
    /// written as `i32` values, narrow the candidates next. The other
    /// literals take their default type only to break a remaining tie.
    /// Each round tries every key once, so the work is three passes over
    /// the keys.
    fn narrow_keys(&mut self, keys: &[Ty], key: Ty, lits: &[Ty]) {
        let pool = self.pool();
        let all: Vec<usize> = (0..keys.len()).collect();
        let mut fits = self.fitting_keys(keys, &all, key);
        for signed in [true, false] {
            if fits.len() < 2 {
                break;
            }
            for &l in lits {
                let Some(k) = self.infer.kind_of(pool, l) else {
                    continue;
                };
                if (k == VarKind::SignedIntLit) != signed {
                    continue;
                }
                if let Some(d) = k.literal_default() {
                    self.note_fallback(l, k);
                    let _ = self.infer.unify(pool, l, d);
                }
            }
            fits = self.fitting_keys(keys, &fits, key);
        }
        if let [one] = fits[..] {
            let _ = self.infer.unify(pool, keys[one], key);
        }
    }

    /// The open literal classes among a tuple's elements, nested tuples
    /// included.
    fn open_tuple_literals(&self, t: Ty, out: &mut Vec<Ty>) {
        let pool = self.pool();
        let t = self.infer.shallow(pool, t);
        match pool.get(t) {
            TyData::Infer(_) => {
                let open = self
                    .infer
                    .kind_of(pool, t)
                    .and_then(VarKind::literal_default)
                    .is_some();
                if open && !out.contains(&t) {
                    out.push(t);
                }
            }
            TyData::Adt(AdtId::Product { .. }, _)
                if let Some((elems, _)) = pool.product_parts(t) =>
            {
                for &e in elems {
                    self.open_tuple_literals(e, out);
                }
            }
            // A tuple literal's open literals are its elements; no other
            // type is a tuple literal's.
            TyData::Prim(_) | TyData::Adt(..) | TyData::Ref { .. } => {}
            t => debug_assert!(t.is_inert(), "{t:?}"),
        }
    }

    /// The keys among `which` that unify with `key`, each tried without a
    /// trace left behind.
    fn fitting_keys(&mut self, keys: &[Ty], which: &[usize], key: Ty) -> Vec<usize> {
        let pool = self.pool();
        let mut fits = Vec::new();
        for &i in which {
            let mark = self.infer.trial_mark();
            let fit = self.infer.unify(pool, keys[i], key).is_ok();
            self.infer.rollback_trial(mark);
            if fit {
                fits.push(i);
            }
        }
        fits
    }

    /// A candidate's key, the trait's first argument, with a fresh
    /// variable for each implementation parameter the receiver left open.
    fn candidate_key(&mut self, c: &hd_types::solver::Candidate) -> Option<Ty> {
        let pool = self.pool();
        let def = self.cx.impl_table(c.row.module)?.def[c.row.row as usize];
        let first = *pool.list_items(c.args).first()?;
        let vars: Vec<Ty> = (0..pool.list_items(c.impl_args).len())
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        Some(pool.subst_owner(first, def, &vars))
    }

    /// `a op b` as the operator trait's method (`expr.op.desugar`), once
    /// the built-in rules do not type it. An operand whose flag is set is
    /// the address of its place, which `Eq.eq` and `PartialOrd.partial_cmp`
    /// take (`expr.eq.trait.ref`, `expr.ord.trait.ref`).
    fn operator_trait_call(
        &mut self,
        prim: PrimOp,
        (a, at, la): (Ref, Ty, bool),
        (c, ct, lc): (Ref, Ty, bool),
        n: NodeRef<'_>,
        rn: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let k = self.cx.names.known;
        let (tr, trait_name, method) = match prim {
            PrimOp::Add => (k.add, "Add", "add"),
            PrimOp::Sub => (k.sub, "Sub", "sub"),
            PrimOp::Mul => (k.mul, "Mul", "mul"),
            PrimOp::Div => (k.div, "Div", "div"),
            PrimOp::Rem => (k.rem, "Rem", "rem"),
            PrimOp::BitAnd => (k.bit_and, "BitAnd", "bit_and"),
            PrimOp::BitOr => (k.bit_or, "BitOr", "bit_or"),
            PrimOp::BitXor => (k.bit_xor, "BitXor", "bit_xor"),
            PrimOp::Shl => (k.shl, "Shl", "shl"),
            PrimOp::Shr => (k.shr, "Shr", "shr"),
            PrimOp::Eq | PrimOp::Ne => (k.eq, "Eq", "eq"),
            _ => (k.ord, "Ord", "cmp"),
        };
        if matches!(prim, PrimOp::Lt | PrimOp::Le | PrimOp::Gt | PrimOp::Ge) {
            return self.ordering((a, at, la), (c, ct, lc), prim, n, rn);
        }
        // `Eq` has no right operand type to choose by.
        if tr != k.eq
            && let Some((v, _)) = self.literal_arg_choice(tr, method, (a, at), (&[rn], ct), n)?
        {
            return Ok(v);
        }
        if let Some(info) = self.op_failure(tr, at, Some(ct))? {
            if let Some(msg) = self.unmet_derived_bound(&info) {
                self.err(Code::MissingDerivedBound, n, &msg);
                return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()));
            }
            if let Some(v) = self.fn_operand_hint(tr, trait_name, at, ct, n)? {
                return Ok(v);
            }
            let mut msg = format!(
                "{} does not implement `{trait_name}` for this operand",
                self.show(at)
            );
            let pool = self.pool();
            if tr == k.add
                && matches!(pool.get(self.resolved(self.infer.resolve(pool, at))), TyData::Adt(AdtId::Declared(def), _) if def == k.list)
                && matches!(pool.get(self.resolved(self.infer.resolve(pool, ct))), TyData::Adt(AdtId::Declared(def), _) if def == k.list)
                && let Some(left) = n.children().next()
            {
                let left = self.cx.src.span(left);
                let right = self.cx.src.span(rn);
                let text = self.cx.src.text;
                let _ = write!(
                    msg,
                    "; concatenate with `[{}..., {}...]`",
                    &text[left.lo as usize..left.hi as usize],
                    &text[right.lo as usize..right.hi as usize]
                );
            }
            self.err(Code::TypeMismatch, n, &msg);
            return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()));
        }
        // An operator on two `std.simd` vectors, or a vector shifted by an
        // integer count, is its lane-wise `Prim` (docs/compiler/lowering-catalog.md,
        // SIMD "TIR"); `==` compares whole. Only std implements those
        // forms; any other right operand runs the selected body.
        if tr != k.eq
            && let Some(v) = self.simd_vector(at)
            && (self.simd_vector(ct).is_some()
                || (matches!(prim, PrimOp::Shl | PrimOp::Shr) && self.integer_like(ct)))
        {
            return Ok(self.b.prim(prim as u32, &[a, c], v, n.index()));
        }
        // Resolve a contextual None on the left from the right operand
        // before choosing the tag-only path, just as Eq's ordinary call
        // resolves it while coercing that argument.
        let (c, ct) = if tr == k.eq && !lc {
            (
                self.coerce(c, ct, at, rn, "operand", ExpectPosition::Operand),
                at,
            )
        } else {
            (c, ct)
        };
        let pool = self.pool();
        let operand = self.infer.resolve(pool, self.resolved(at));
        // Option's standard Eq implementation only tests the tag when
        // either operand is None. Keep the ordinary trait/bound check
        // above, including the payload's Eq obligation. Newtypes and
        // user enum Eq implementations still follow their selected body.
        if tr == k.eq
            && self.option_arg(operand).is_some()
            && operand == self.infer.resolve(pool, self.resolved(ct))
        {
            let none = |r: Ref, held: bool| {
                !held
                    && r.as_inst().is_some_and(|i| {
                        self.b.body().tags[i.0 as usize] == Tag::NewVariant
                            && self.b.body().data[i.0 as usize][0] == 0
                    })
            };
            let target = if none(c, lc) {
                Some((a, at, la))
            } else if none(a, la) {
                Some((c, ct, lc))
            } else {
                None
            };
            if let Some(target) = target {
                // Keep Eq's evidence and implicit initialization edges even
                // though its standard Option body becomes a tag test.
                let goal = self.op_tref(tr, at, None);
                self.require_ref_noting(goal, n, Code::UnsatisfiedTraitBound)?;
                return Ok(self.option_none_test(target, prim == PrimOp::Eq, n));
            }
        }
        let (v, t) = if tr == k.eq {
            // `expr.eq.trait.ref`: `Eq.eq` takes both operands by reference.
            let a = self.eq_operand_ref((a, at, la), n);
            let c = self.eq_operand_ref((c, ct, lc), rn);
            let crt = self.b.ty_of(c);
            self.trait_call_args(tr, method, a, at, &[(c, crt, rn)], n)?
        } else {
            self.trait_call_args(tr, method, a, at, &[(c, ct, rn)], n)?
        };
        if prim == PrimOp::Ne {
            return Ok(self.b.prim(PrimOp::Not as u32, &[v], Ty::BOOL, n.index()));
        }
        let _ = t;
        Ok(v)
    }

    /// `t`, resolved, when it is a `std.simd` `Simd` or `Mask`.
    fn simd_vector(&self, t: Ty) -> Option<Ty> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, self.resolved(t));
        let k = self.cx.names.known;
        matches!(pool.get(t), TyData::Adt(AdtId::Declared(d), _) if d == k.simd || d == k.mask)
            .then_some(t)
    }

    /// Whether a type is an integer type, an integer literal's variable,
    /// or a parameter bounded by `Integer`. A still-open variable passes.
    fn integer_like(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.infer.shallow(pool, self.resolved(t));
        match pool.get(t) {
            TyData::Prim(p) => p.is_integer(),
            TyData::Infer(_) => !matches!(self.infer.kind_of(pool, t), Some(VarKind::FloatLit)),
            TyData::Param(_) => self
                .env
                .clauses_of(t)
                .iter()
                .any(|&i| self.env.clause_trait()[i as usize] == self.cx.names.known.integer),
            TyData::Never | TyData::Poison => true,
            _ => false,
        }
    }

    /// Whether a type may be a range bound (`expr.range.bound.numeric`):
    /// integer-like, floating-point, or a parameter bounded by `Float`.
    fn range_bound_like(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.infer.shallow(pool, self.resolved(t));
        self.integer_like(t)
            || self.float_like(t)
            || matches!(pool.get(t), TyData::Param(_))
                && self
                    .env
                    .clauses_of(t)
                    .iter()
                    .any(|&i| self.env.clause_trait()[i as usize] == self.cx.names.known.float)
    }

    /// Whether a type is floating-point, or a floating literal's variable.
    fn float_like(&self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.resolved(t);
        match pool.get(t) {
            TyData::Prim(p) => p.is_float(),
            TyData::Infer(_) => self.infer.kind_of(pool, t) == Some(VarKind::FloatLit),
            _ => false,
        }
    }

    /// A shift count (`expr.shift.count-unsigned`) or an integer exponent
    /// (`expr.power.int.exponent`): any unsigned integer type; an
    /// unsuffixed literal takes `u32`. A negated literal is signed. A
    /// shift count takes `u32` anyway and is checked at run time, but an
    /// exponent rejects it here (`expr.power.negated-literal`).
    fn unsigned_count(&mut self, ct: Ty, rn: NodeRef<'_>, what: &str, negated_ok: bool) -> bool {
        let pool = self.pool();
        let c = self.resolved(ct);
        let ok = match pool.get(c) {
            TyData::Infer(_) => match self.infer.kind_of(pool, c) {
                Some(VarKind::IntLit) => self.infer.unify(pool, c, Ty::prim(Prim::U32)).is_ok(),
                Some(VarKind::SignedIntLit) if negated_ok => {
                    self.infer.unify(pool, c, Ty::prim(Prim::U32)).is_ok()
                }
                _ => false,
            },
            TyData::Prim(p) => p.is_unsigned(),
            TyData::Never | TyData::Poison => true,
            _ => false,
        };
        if !ok {
            let msg = format!("{what} must be unsigned, found {}", self.show(ct));
            self.err(Code::TypeMismatch, rn, &msg);
        }
        ok
    }

    /// What a `**` base is (`expr.power.*`).
    fn power_base(&self, t: Ty) -> PowerBase {
        let pool = self.pool();
        let t = self.resolved(t);
        match pool.get(t) {
            TyData::Prim(p) if p.is_integer() => PowerBase::Int,
            TyData::Prim(p) if p.is_float() => PowerBase::Float,
            TyData::Infer(_) => match self.infer.kind_of(pool, t) {
                Some(VarKind::IntLit | VarKind::SignedIntLit) => PowerBase::Int,
                Some(VarKind::FloatLit) => PowerBase::Float,
                _ => PowerBase::Other,
            },
            TyData::Param(_) => {
                let known = self.cx.names.known;
                let bound = |tr: DefId| {
                    self.env
                        .clauses_of(t)
                        .iter()
                        .any(|&i| self.env.clause_trait()[i as usize] == tr)
                };
                if bound(known.integer) {
                    PowerBase::Int
                } else if bound(known.float) {
                    PowerBase::Float
                } else {
                    PowerBase::Other
                }
            }
            TyData::Never | TyData::Poison => PowerBase::Poison,
            _ => PowerBase::Other,
        }
    }

    /// `a ** b` (`expr.power.*`). `**` has no operator trait
    /// (`expr.op.not-overloaded`). An integer base takes an unsigned
    /// exponent, a float base an exponent of its own type, and the result
    /// has the base's type.
    fn power(&mut self, n: NodeRef<'_>, l: NodeRef<'_>, r: NodeRef<'_>) -> StageResult<(Ref, Ty)> {
        // `expr.op.ref-read`: a `&T` base or exponent reads its `T`.
        let (a, at) = self.expr(l, None)?;
        let (a, at, _) = self.ref_operand(TokenKind::StarStar, (a, at, false), l);
        let base = self.power_base(at);
        let want = match base {
            PowerBase::Int => Some(Ty::prim(Prim::U32)),
            PowerBase::Float => Some(at),
            PowerBase::Poison | PowerBase::Other => None,
        };
        let (c, ct) = self.expr(r, want)?;
        let (c, ct, _) = self.ref_operand(TokenKind::StarStar, (c, ct, false), r);
        // A rejected operand makes the whole expression an error value, so
        // its context reports nothing more.
        let rejected = match base {
            PowerBase::Int => !self.unsigned_count(ct, r, "an exponent", false),
            PowerBase::Float => {
                self.expect_ty(ct, at, r, "operand", ExpectPosition::Operand);
                false
            }
            PowerBase::Poison => false,
            PowerBase::Other => {
                let msg = format!("`**` takes integers or floats, found {}", self.show(at));
                self.err(Code::TypeMismatch, n, &msg);
                true
            }
        };
        if rejected {
            let p = self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index());
            return Ok((p, Ty::POISON));
        }
        let v = self.b.prim(PrimOp::Pow as u32, &[a, c], at, n.index());
        Ok((v, at))
    }

    /// Whether some implementation of operator trait `tr` fits a left
    /// operand of type `at` and a right operand of type `ct`
    /// (`expr.op.no-impl`).
    pub(crate) fn op_fits(&mut self, tr: DefId, at: Ty, ct: Option<Ty>) -> StageResult<bool> {
        Ok(self.op_failure(tr, at, ct)?.is_none())
    }

    /// Why no implementation of operator trait `tr` fits, or `None` when
    /// one does or the answer waits.
    pub(crate) fn op_failure(
        &mut self,
        tr: DefId,
        at: Ty,
        ct: Option<Ty>,
    ) -> StageResult<Option<Box<hd_types::solver::FailInfo>>> {
        let pool = self.pool();
        let t = self.resolved(at);
        if matches!(
            pool.get(t),
            TyData::Infer(_) | TyData::Poison | TyData::Never
        ) {
            return Ok(None);
        }
        let tref = self.op_tref(tr, at, ct);
        Ok(match self.solve(tref)? {
            Answer::Fails(info) => Some(info),
            _ => None,
        })
    }

    /// An operator goal's trait reference: fresh variables for the
    /// trait's arguments, with a known right operand fixing the first.
    /// `op_failure` and `fn_operand_hint` build their goals with it.
    fn op_tref(&mut self, tr: DefId, at: Ty, ct: Option<Ty>) -> TraitRef {
        let pool = self.pool();
        let t = self.resolved(at);
        let n_trait = self.cx.lookup.item(tr).map_or(0, |i| i.generics.len());
        let mut args: Vec<Ty> = (0..n_trait)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        if let (Some(first), Some(c)) = (args.first_mut(), ct) {
            let c = self.resolved(c);
            if !matches!(pool.get(c), TyData::Infer(_)) {
                *first = c;
            }
        }
        TraitRef {
            trait_: tr,
            self_ty: t,
            args: pool.list(&args),
        }
    }

    /// A function-typed left operand selects implementations by its own
    /// type: row subsumption does not apply
    /// (`expr.op.left-dispatch.exact-function`). When the operator's goal
    /// fails for such an operand, the error suggests a binding typed with
    /// the function type, of another row, that an implementation takes
    /// (`expr.op.left-dispatch.exact-function.message`); `None` when the
    /// operand is not a function or no row fits.
    ///
    /// The near implementation is found by its own lookup, as rustc's
    /// `find_similar_impl_candidates` does: the trait's rows in the
    /// operand's head-index bucket (`HeadKey::Fn`), and for each distinct
    /// closed head row other than the operand's, the goal solved again
    /// with the operand's row replaced by it; the first that holds is
    /// named. A head row that names the impl's parameters is skipped: it
    /// has no one type to suggest. Cost, on the error path only: one
    /// bucket probe, then one solve per distinct row in the bucket.
    fn fn_operand_hint(
        &mut self,
        tr: DefId,
        trait_name: &str,
        at: Ty,
        ct: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<Option<Ref>> {
        let pool = self.pool();
        let operand = self.infer.resolve(pool, self.resolved(at));
        // A closure's own type selects by that type too: an impl for its
        // signature, its own row included, takes it once bound with the
        // signature (`fn.closure.coerce`).
        let closure = matches!(pool.get(operand), TyData::Closure { .. });
        let TyData::Fn {
            params,
            result,
            row: own,
            suspends,
            inputs,
            deps,
        } = pool.get(pool.fn_view(operand))
        else {
            return Ok(None);
        };
        let operand = pool.fn_view(operand);
        let mut reads = hd_types::lookup::UniverseReads::default();
        let rows: Vec<hd_types::RowId> = hd_types::solver::Impls::Owned(self.cx.impls)
            .candidates(pool, tr, operand, &[], true, &mut reads)
            .into_iter()
            .filter_map(
                |(r, table)| match pool.get(table.head_self[r.row as usize]) {
                    TyData::Fn { row, .. } => Some(row),
                    // The bucket's `Param` rows: a sealed blanket
                    // (`trait.target.sealed-blanket`). A callable one
                    // takes the operand by its own type, whatever its row,
                    // so it has no row to suggest.
                    _ => None,
                },
            )
            .collect();
        let mut tried: hd_base::HashSet<hd_types::RowId> = hd_base::HashSet::default();
        if !closure {
            tried.insert(own);
        }
        for row in rows {
            if !tried.insert(row) || pool.has_param(pool.intern_ty(&TyData::Row(row))) {
                continue;
            }
            let near = pool
                .fn_ty(params, result, row)
                .suspends(suspends)
                .inputs(inputs)
                .deps(deps)
                .intern();
            let tref = self.op_tref(tr, near, Some(ct));
            if !matches!(self.solve(tref)?, Answer::Holds { .. }) {
                continue;
            }
            // The suggestion names the function type with its row: the
            // rows are the whole difference.
            let near = show_ty_rows_in(&self.cx.names, pool, near);
            let msg = format!(
                "{} does not implement `{trait_name}` for this operand; a function operand selects by its own type, so bind it with the implementation's type, as in `let handler: {near} = ...`",
                self.show(at),
            );
            self.err(Code::TypeMismatch, n, &msg);
            return Ok(Some(self.b.emit(
                Tag::Poison,
                NONE,
                NONE,
                Ty::POISON,
                n.index(),
            )));
        }
        Ok(None)
    }

    /// The type argument and bound that a derived implementation's
    /// failure lacks (`trait.derive.bound-unmet`), when the outermost
    /// implementation tried was derived.
    pub(crate) fn unmet_derived_bound(&self, info: &hd_types::solver::FailInfo) -> Option<String> {
        let first = info.chain.first()?;
        if !matches!(first.origin, hd_types::solver::ImplOrigin::Derived { .. }) {
            return None;
        }
        Some(format!(
            "{} does not implement {}, which the derived implementation requires of its type argument",
            self.show(info.leaf.self_ty),
            self.cx.names.display_name(info.leaf.trait_)
        ))
    }

    /// `a < b` and the other relational operators on non-primitive
    /// operands: `PartialOrd.partial_cmp`, then a test of its answer
    /// (`expr.ord.partial-cmp`; an unordered answer makes all four false).
    /// It takes both operands by reference (`expr.ord.trait.ref`): an
    /// operand whose flag is set is already the address of its place.
    fn ordering(
        &mut self,
        (a, at, la): (Ref, Ty, bool),
        (c, ct, lc): (Ref, Ty, bool),
        prim: PrimOp,
        n: NodeRef<'_>,
        rn: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let tr = self.cx.names.known.partial_ord;
        if let Some(info) = self.op_failure(tr, at, Some(ct))? {
            if let Some(msg) = self.unmet_derived_bound(&info) {
                self.err(Code::MissingDerivedBound, n, &msg);
                return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()));
            }
            let msg = format!("{} does not implement `PartialOrd`", self.show(at));
            self.err(Code::TypeMismatch, n, &msg);
            return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()));
        }
        let a = self.eq_operand_ref((a, at, la), n);
        let c = if lc {
            c
        } else {
            let c = self.coerce(c, ct, at, rn, "operand", ExpectPosition::Operand);
            self.eq_operand_ref((c, at, false), rn)
        };
        let crt = self.b.ty_of(c);
        let (v, _) = self.trait_call_args(tr, "partial_cmp", a, at, &[(c, crt, rn)], n)?;
        // `std.cmp.PartialOrd.partial_cmp` returns `Ordering?`.
        let ord_ty = self.ctor(self.cx.names.known.ordering, &[], n);
        // None is unordered, so every relational operator returns false.
        // In Some, <= excludes Greater and >= excludes Less. Ordinary
        // variant tests preserve the representation selected by the backend.
        let some = self.b.open_block();
        let ord = self.b.payload(v, 1, 0, ord_ty, n.index());
        let (variant, equal) = match prim {
            PrimOp::Lt => (0, true),
            PrimOp::Le => (2, false),
            PrimOp::Gt => (2, true),
            _ => (0, false),
        };
        let test = self.variant_bool(ord, variant, equal, n);
        let some = self.b.close_block(some, Some(test), Ty::BOOL, n.index());
        let none = self.bool_block(false, n);
        let cases = self.b.refs_record(&[Ref(1), some, none]);
        Ok(self.b.emit(Tag::SwitchTag, v.0, cases, Ty::BOOL, n.index()))
    }

    fn bool_block(&mut self, value: bool, n: NodeRef<'_>) -> Ref {
        let block = self.b.open_block();
        let value = self.b.const_value(Ty::BOOL, u64::from(value));
        self.b.close_block(block, Some(value), Ty::BOOL, n.index())
    }

    fn variant_bool(&mut self, value: Ref, variant: u32, equal: bool, n: NodeRef<'_>) -> Ref {
        let yes = self.bool_block(equal, n);
        let no = self.bool_block(!equal, n);
        let cases = self.b.refs_record(&[Ref(variant), yes, no]);
        self.b
            .emit(Tag::SwitchTag, value.0, cases, Ty::BOOL, n.index())
    }

    /// An Option tag read through an operand's place belongs to an ordinary
    /// match decision, so ownership lends the scrutinee rather than copying
    /// a counted or non-Copy payload just to inspect its tag.
    fn option_none_test(
        &mut self,
        (value, ty, held): (Ref, Ty, bool),
        equal: bool,
        n: NodeRef<'_>,
    ) -> Ref {
        let decision = self.b.open_block();
        let read = if held {
            let place = self.b.place(&hd_tir::ir::Place {
                root: hd_tir::ir::PlaceRoot::Value(value),
                proj: vec![hd_tir::ir::Proj::Deref],
            });
            self.b.emit(
                Tag::Read,
                place,
                hd_tir::ir::ReadMode::Use as u32,
                ty,
                n.index(),
            )
        } else {
            value
        };
        let mut arms = Vec::new();
        for arm in 0..2 {
            let block = self.b.open_block();
            self.b.emit(Tag::ToArm, arm, NONE, Ty::NEVER, n.index());
            arms.push(self.b.close_block(block, None, Ty::NEVER, n.index()));
        }
        let cases = self.b.refs_record(&[Ref(0), arms[0], arms[1]]);
        self.b
            .emit(Tag::SwitchTag, read.0, cases, Ty::NEVER, n.index());
        let decision = self.b.close_block(decision, None, Ty::NEVER, n.index());
        let yes = self.bool_block(equal, n);
        let no = self.bool_block(!equal, n);
        let blocks = self.b.refs_record(&[decision, yes, no]);
        self.b
            .emit(Tag::Match, value.0, blocks, Ty::BOOL, n.index())
    }

    /// Whether a type's values have identity: the solver's `AnyRef` row
    /// holds or waits (`crates/hd_check/DESIGN.md` (trait solver) §3.9). A diverging operand has no
    /// value to compare and passes.
    pub(crate) fn has_identity(&mut self, t: Ty) -> StageResult<bool> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if self.resolved(t) == Ty::NEVER {
            return Ok(true);
        }
        // An open literal class is a number, which has no identity.
        if matches!(pool.get(t), TyData::Infer(_))
            && self
                .infer
                .kind_of(pool, t)
                .and_then(VarKind::literal_default)
                .is_some()
        {
            return Ok(false);
        }
        let tref = TraitRef {
            trait_: self.cx.names.known.any_ref,
            self_ty: t,
            args: hd_types::TyList::EMPTY,
        };
        Ok(!matches!(self.solve(tref)?, Answer::Fails(_)))
    }

    /// Whether two `is` operands, both with identity, have compatible
    /// types (`expr.is.compatible.referent`,
    /// `expr.is.compatible.trait-value`): equal once `mut` is removed at every
    /// level, which unification does, or one is a trait value or `Any` type
    /// that the other converts to. A match fixes the types' open variables.
    fn identity_compatible(&mut self, l: Ty, r: Ty) -> StageResult<bool> {
        let (l, r) = (self.resolved(l), self.resolved(r));
        if l == Ty::NEVER || r == Ty::NEVER {
            return Ok(true);
        }
        if self.unify_now(l, r) {
            return Ok(true);
        }
        Ok(self.erases_into(l, r)? || self.erases_into(r, l)?)
    }

    /// Whether `t` coerces into the trait value `target` because it
    /// implements the trait (`types.assign.trait-value.ref`), or the answer waits for
    /// inference; `false` when `target` is no trait value.
    pub(crate) fn erases_into(&mut self, t: Ty, target: Ty) -> StageResult<bool> {
        let pool = self.pool();
        let TyData::TraitValue { def, args, .. } = pool.get(self.infer.resolve(pool, target))
        else {
            return Ok(false);
        };
        let tref = TraitRef {
            trait_: def,
            self_ty: self.infer.resolve(pool, t),
            args,
        };
        Ok(!matches!(self.solve(tref)?, Answer::Fails(_)))
    }

    pub(crate) fn b_empty_rec(&mut self) -> u32 {
        self.b.refs_record(&[])
    }

    /// A struct field by name: its index and type under the value's
    /// arguments.
    pub(crate) fn field_of(&self, t: Ty, name: &str) -> Option<(u32, Ty)> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        let (def, types) = pool.adt(t)?;
        let ItemData::Struct(fields, _) = &self.cx.lookup.item(def)?.data else {
            return None;
        };
        let sym = self.cx.names.syms.intern(name);
        let i = *self.field_index(def, fields).get(&sym)? as usize;
        let argv = pool.list_items(types);
        let ft = pool.subst_owner(fields[i].ty, def, argv);
        Some((u32::try_from(i).ok()?, ft))
    }

    /// The fields of struct `def`, `fields`, by name: the run's index,
    /// made on the first ask (`GlobalMemo::field_index`), so each name is
    /// one probe however many fields the struct has.
    pub(crate) fn field_index(
        &self,
        def: hd_base::DefId,
        fields: &[hd_resolve::Field],
    ) -> std::sync::Arc<hd_base::HashMap<hd_base::Symbol, u32>> {
        crate::work::scan_work(1);
        self.cx.global.field_index(def, || {
            crate::work::scan_work(fields.len());
            fields.iter().map(|f| f.name).collect()
        })
    }

    /// A tuple element by name, `_k`, the rest list included: its index
    /// and type (`types.tuple.rest.value`).
    pub(crate) fn tuple_elem_of(&self, t: Ty, name: &str) -> Option<(u32, Ty)> {
        let pool = self.pool();
        let t = self.resolved(self.infer.resolve(pool, t));
        let TyData::Adt(AdtId::Product { .. }, args) = pool.get(t) else {
            return None;
        };
        let i = name.strip_prefix('_')?.parse::<usize>().ok()?;
        let et = pool.list_items(args).get(i).copied()?;
        Some((u32::try_from(i).ok()?, et))
    }

    /// Whether `name` selects a shared enum parameter of `t`: a member
    /// that reads but is no place.
    pub(crate) fn is_read_only_member(&self, t: Ty, name: &str) -> bool {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        self.shared_param(t, name).is_some()
    }

    fn field_expr(
        &mut self,
        n: NodeRef<'_>,
        base: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let name = self.cx.src.text(self.cx.src.last(n)).to_owned();
        // `Type.Variant`, `module.item`, `module.Type.Variant`.
        if (base.kind() == SyntaxKind::NameExpr && self.find_local(self.sym_of(base)).is_none()
            || base.kind() == SyntaxKind::FieldExpr)
            && let Some(v) = self.static_member_value(base, &name, want, n)?
        {
            return Ok(v);
        }
        let based = self.expr(base, None)?;
        self.field_of_value(based, &name, (base, n))
    }

    /// The field `name` of the value `r` of type `bt`, which `base`
    /// evaluated, as the field expression `n` reads it.
    pub(crate) fn field_of_value(
        &mut self,
        (r, bt): (Ref, Ty),
        name: &str,
        (base, n): (NodeRef<'_>, NodeRef<'_>),
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let name = name.to_owned();
        let mut bt = self.infer.resolve(pool, bt);
        if matches!(pool.get(bt), TyData::Infer(_)) && self.learn_waiting(bt)? {
            bt = self.infer.resolve(pool, bt);
        }
        // Shallow readonly references preserve the declared field types.
        // `ref.read.auto`: through every reference level, as `(*(*x)).f`.
        let mut r = r;
        while self.ref_of(bt).is_some() {
            (r, bt) = self.emit_deref(r, bt, base.index());
            bt = self.infer.resolve(pool, bt);
        }
        let inner = bt;
        // A base that diverges or that an earlier error poisoned adds
        // nothing: the read keeps its type.
        if matches!(inner, Ty::NEVER | Ty::POISON) {
            return Ok((Ref(NONE), inner));
        }
        if let TyData::Adt(AdtId::Product { .. }, args) = pool.get(inner)
            && let Some(i) = name.strip_prefix('_').and_then(|d| d.parse::<usize>().ok())
        {
            // `types.tuple.rest.value`: the rest list follows the fixed
            // elements and is selected like any other element.
            let Some(t) = pool.list_items(args).get(i).copied() else {
                // A selection past the end is a missing field read
                // (`expr.tuple.select-underscore`).
                let msg = format!("no field `{name}` on {}", self.show(bt));
                self.err(Code::UnknownField, n, &msg);
                return Ok((Ref(NONE), Ty::POISON));
            };
            let idx = u32::try_from(i).unwrap_or(0);
            return Ok((self.field_read(r, idx, t, n.index()), t));
        }
        let (r, bt) = self.promote_base(r, bt, &name, n);
        if let Some((idx, ft)) = self.field_of(bt, &name) {
            self.check_field_visible(bt, &name, n);
            return Ok((self.field_read(r, idx, ft, n.index()), ft));
        }
        if let Some(v) = self.shared_field(r, inner, &name, n) {
            return Ok(v);
        }
        if matches!(pool.get(inner), TyData::Infer(_)) {
            self.err(
                Code::CannotInferType,
                n,
                "the receiver's type is not known here: annotate its binding before reading a field",
            );
            self.infer.rebind(pool, inner, Ty::POISON);
            return Ok((Ref(NONE), Ty::POISON));
        }
        // In a trait's default body, `self` is the trait itself, whose
        // members resolve as methods: naming one there that neither the
        // trait nor a supertrait declares is `unknown-method`
        // (`trait.default.no-self-members`).
        let trait_self = match pool.get(inner) {
            TyData::Param(p) => {
                p.index == 0
                    && self
                        .cx
                        .lookup
                        .item(p.owner)
                        .is_some_and(|i| matches!(i.data, ItemData::Trait(_)))
            }
            _ => false,
        };
        if trait_self {
            let msg = format!("no method `{name}` on {}", self.show(bt));
            self.err(Code::UnknownMethod, n, &msg);
        } else {
            self.unknown_field(bt, &name, n);
        }
        Ok((Ref(NONE), Ty::POISON))
    }

    /// The built-in index of a receiver type, its key type and its value
    /// type. A list element is read and written as a place; a map value
    /// is replaced with `MapSet`, and read, referred to or written through
    /// as a place at its entry (`Ck::elem_index`).
    pub(crate) fn index_kind(&mut self, t: Ty) -> Option<(Indexed, Ty, Ty)> {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if t == Ty::STRING {
            return Some((Indexed::Str, Ty::prim(Prim::Usize), Ty::prim(Prim::U8)));
        }
        let (def, types) = pool.adt(t)?;
        let argv = pool.list_items(types);
        let known = self.cx.names.known;
        match def {
            d if d == known.list => Some((Indexed::List, Ty::prim(Prim::Usize), *argv.first()?)),
            d if d == known.map => Some((Indexed::Map, *argv.first()?, *argv.get(1)?)),
            _ => None,
        }
    }

    /// The read of built-in index `get` of `base` at the key `key`, of
    /// value type `vt`: a list's element place, `Read [%base [%key]]`
    /// (`docs/compiler/tir-v2.md`, "Element reads and writes"), a map's
    /// value place at the key's entry, or the `StrIndex` intrinsic.
    pub(crate) fn index_read(
        &mut self,
        get: Indexed,
        (base, key): (Ref, Ref),
        vt: Ty,
        at: hd_base::NodeIdx,
    ) -> Ref {
        let op = match get {
            Indexed::List | Indexed::Map => {
                let index = self.elem_index(base, key, self.b.ty_of(base), at);
                return self.b.element(base, index, vt, at);
            }
            Indexed::Str => IntrinsicOp::StrIndex,
        };
        let rec = self.b.refs_record(&[base, key]);
        self.b.emit(Tag::Intrinsic, op as u32, rec, vt, at)
    }

    fn index_expr(
        &mut self,
        n: NodeRef<'_>,
        base: NodeRef<'_>,
        key: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        // `expr.index.trait.read-ref`: a place read through `Index` takes
        // the place's address, as a `&self` call does, so the read neither
        // copies nor moves the receiver.
        if let Some(pt) = self.peek_place_ty(base)
            && self.ref_of(pt).is_none()
        {
            let vt = self.infer.resolve(self.pool(), pt);
            let builtin = self.index_kind(vt);
            let traited = match builtin {
                None => true,
                Some((get, _, _)) => get != Indexed::Map && key.kind() == SyntaxKind::RangeExpr,
            };
            if traited {
                let (br, bt) = self.index_place_receiver(base)?;
                let (kr, kt) = self.index_key_value(key, builtin)?;
                return self.index_of_value((br, bt), builtin, (kr, kt), (key, n));
            }
        }
        let (br, bt) = self.expr(base, None)?;
        // A base that already failed, such as a type name written where a
        // value is needed, leaves nothing to index.
        if br.0 == NONE && matches!(bt, Ty::NEVER | Ty::POISON) {
            return Ok((br, bt));
        }
        let (br, bt) = self.deref_index_base(br, bt, base.index());
        let builtin = self.index_kind(bt);
        let (kr, kt) = self.index_key_value(key, builtin)?;
        self.index_of_value((br, bt), builtin, (kr, kt), (key, n))
    }

    /// The index expression `n` on the evaluated base `br` of type `bt`,
    /// whose built-in index operations are `builtin`, at the evaluated key
    /// `kr` of type `kt` that `key` wrote.
    pub(crate) fn index_of_value(
        &mut self,
        (br, bt): (Ref, Ty),
        builtin: Option<(Indexed, Ty, Ty)>,
        (kr, kt): (Ref, Ty),
        (key, n): (NodeRef<'_>, NodeRef<'_>),
    ) -> StageResult<(Ref, Ty)> {
        // Built-in element reads use their direct operation. A range has
        // no fitting Index implementation (`expr.index.range.unavailable`).
        if let Some((get, bkt, vt)) = builtin
            && !(get != Indexed::Map && self.is_range_ty(kt))
        {
            let kr = self.index_key((kr, kt), key, bkt);
            return Ok((self.index_read(get, (br, kr), vt, n.index()), vt));
        }
        let (r, rt) = self.index_reference((br, bt), (kr, kt), (key, n), false)?;
        Ok(self.emit_deref(r, rt, n.index()))
    }

    /// The element reference returned by `Index` or `IndexMut`. A normal
    /// index read dereferences it; a borrow or field write keeps its place.
    pub(crate) fn index_reference(
        &mut self,
        (br, bt): (Ref, Ty),
        (kr, kt): (Ref, Ty),
        (key, n): (NodeRef<'_>, NodeRef<'_>),
        mutable: bool,
    ) -> StageResult<(Ref, Ty)> {
        let (index, method) = if mutable {
            (self.cx.names.known.index_mut, "index_mut")
        } else {
            (self.cx.names.known.index, "index")
        };
        let (br, bt) = if mutable {
            (br, bt)
        } else {
            self.index_receiver(br, bt, n)
        };
        self.tuple_key_choice(index, bt, kt)?;
        if !self.op_fits(index, bt, Some(kt))? {
            let name = if mutable { "IndexMut" } else { "Index" };
            let msg = format!(
                "{} has no `{name}` implementation for this key",
                self.show(bt)
            );
            self.err(
                if mutable {
                    Code::NotWritable
                } else {
                    Code::TypeMismatch
                },
                n,
                &msg,
            );
            return Ok((
                self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()),
                Ty::POISON,
            ));
        }
        if let Some(chosen) = self.literal_arg_choice(index, method, (br, bt), (&[key], kt), n)? {
            return Ok(chosen);
        }
        self.trait_call_args(index, method, br, bt, &[(kr, kt, key)], n)
    }

    /// Whether a known place's indexing needs the trait's returned
    /// reference, rather than the built-in list/map element place.
    pub(crate) fn trait_index_base(&mut self, base: NodeRef<'_>) -> bool {
        let Some(mut t) = self.peek_place_ty(base) else {
            return false;
        };
        while let Some((inner, _)) = self.ref_of(t) {
            t = inner;
        }
        !matches!(self.index_kind(t), Some((Indexed::List | Indexed::Map, ..)))
    }

    /// A trait-indexed element, borrowing the receiver instead of copying
    /// it. `evaluated` keeps a non-place base from being evaluated twice.
    pub(crate) fn trait_index_place(
        &mut self,
        base: NodeRef<'_>,
        key: NodeRef<'_>,
        n: NodeRef<'_>,
        mutable: bool,
        evaluated: Option<(Ref, Ty)>,
    ) -> StageResult<Option<crate::refs::Operand>> {
        let receiver = match evaluated {
            Some((r, t)) if mutable => self.stored_through(r, t, "index_mut", base),
            Some((r, t)) => Some(self.index_receiver(r, t, base)),
            None if mutable => self.store_receiver(base, "index_mut")?,
            None if self
                .peek_place_ty(base)
                .is_some_and(|t| self.ref_of(t).is_none()) =>
            {
                Some(self.index_place_receiver(base)?)
            }
            None => {
                let (r, t) = self.expr(base, None)?;
                Some(self.index_receiver(r, t, base))
            }
        };
        let Some((br, bt)) = receiver else {
            return Ok(None);
        };
        if matches!(self.infer.resolve(self.pool(), bt), Ty::POISON | Ty::NEVER) {
            return Ok(None);
        }
        let builtin = self.index_kind(bt);
        let (kr, kt) = self.index_key_value(key, builtin)?;
        // A borrowed string byte accepts the same unsigned offsets as a
        // built-in byte read; its ordinary Index impl takes usize.
        let (kr, kt) = match builtin {
            Some((Indexed::Str, expected, _)) if !self.is_range_ty(kt) => {
                (self.index_key((kr, kt), key, expected), expected)
            }
            _ => (kr, kt),
        };
        let (r, rt) = self.index_reference((br, bt), (kr, kt), (key, n), mutable)?;
        let Some((inner, _)) = self.ref_of(rt) else {
            return Ok(None);
        };
        Ok(Some(crate::refs::Operand::Place(crate::refs::Place {
            root: crate::refs::Root::Deref(r, rt),
            path: vec![],
            ty: self.deref_ty(inner),
        })))
    }

    /// The reference to the place `base` that an `Index` read passes as
    /// its `&self` receiver, or `==` to `Eq.eq` (`expr.eq.trait.ref`),
    /// marked local as a call's receiver address is, with the type of the
    /// value it refers to.
    fn index_place_receiver(&mut self, base: NodeRef<'_>) -> StageResult<(Ref, Ty)> {
        self.address_of_place(base, "index", false, vec![])
    }

    /// The `&self` receiver of `Index::index` for the receiver `r` of type
    /// `t`: a reference passes on as a shared one, and any other value is
    /// held in a new local that the call refers to. The type is that of
    /// the value referred to.
    pub(crate) fn index_receiver(&mut self, r: Ref, t: Ty, n: NodeRef<'_>) -> (Ref, Ty) {
        if r.0 == NONE || matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
            return (r, t);
        }
        let rt = self.b.ty_of(r);
        if let Some((inner, _)) = self.ref_of(rt) {
            let vt = self.deref_ty(inner);
            let counted = self.ref_counted(rt).unwrap_or(true);
            let shared = self.ref_ty(self.resolved(vt), false, counted);
            return (self.retype(r, shared, n.index()), vt);
        }
        let (r, _) = self.object_ref(r, t, (false, false), n);
        (r, t)
    }

    /// An index key, checked with the expected type its built-in receiver
    /// gives it: `usize` for a list or string, or `Range[usize]` for a
    /// range expression, so a range's literal bounds are `usize`
    /// (`expr.index.expected`, `expr.range.expected`).
    pub(crate) fn index_key_value(
        &mut self,
        key: NodeRef<'_>,
        builtin: Option<(Indexed, Ty, Ty)>,
    ) -> StageResult<(Ref, Ty)> {
        let want = builtin.map(|(get, kt, _)| {
            if key.kind() == SyntaxKind::RangeExpr && get != Indexed::Map {
                let known = self.cx.names.known;
                self.pool().intern_ty(&TyData::Adt(
                    AdtId::Declared(known.range),
                    self.pool().list(&[kt]),
                ))
            } else {
                kt
            }
        });
        self.expr(key, want)
    }

    /// Whether `t` is one of std's range types.
    pub(crate) fn is_range_ty(&self, t: Ty) -> bool {
        let pool = self.pool();
        let known = self.cx.names.known;
        match pool.get(self.resolved(t)) {
            TyData::Adt(AdtId::Declared(def), _) => [
                known.range,
                known.range_from,
                known.range_to,
                known.range_full,
            ]
            .contains(&def),
            _ => false,
        }
    }

    /// A built-in index key of type `kt`. A `usize` key
    /// (`expr.index.list.unsigned`) admits every unsigned type: a narrower
    /// one widens, and a `u64` beyond the `usize` range saturates, so it
    /// fails the bounds check (`expr.index.list.range`).
    pub(crate) fn index_key(&mut self, (kr, ktt): (Ref, Ty), key: NodeRef<'_>, kt: Ty) -> Ref {
        let pool = self.pool();
        let usize_t = Ty::prim(Prim::Usize);
        let got = self.resolved(ktt);
        let p = match pool.get(got) {
            TyData::Prim(p) if kt == usize_t && p.is_unsigned() && p != Prim::Usize => p,
            _ => return self.coerce(kr, ktt, kt, key, "index", ExpectPosition::General),
        };
        let at = key.index();
        if p != Prim::U64 {
            return self.b.prim(PrimOp::Conv as u32, &[kr], usize_t, at);
        }
        let max = self.b.const_value(got, u64::from(u32::MAX));
        let over = self.b.prim(PrimOp::Gt as u32, &[kr, max], Ty::BOOL, at);
        let tb = self.b.open_block();
        let big = self.b.const_value(usize_t, u64::from(u32::MAX));
        let then = self.b.close_block(tb, Some(big), usize_t, at);
        let eb = self.b.open_block();
        let small = self.b.prim(PrimOp::Conv as u32, &[kr], usize_t, at);
        let els = self.b.close_block(eb, Some(small), usize_t, at);
        let rec = self.b.refs_record(&[then, els]);
        self.b.emit(Tag::If, over.0, rec, usize_t, at)
    }

    /// A tuple expression (`expr.tuple.comma`). Against an expected tuple
    /// type with a rest element, its elements fill the fixed elements and
    /// the rest are collected into the rest list, or a final spread
    /// supplies it (`expr.tuple.rest.*`).
    fn tuple_expr(
        &mut self,
        n: NodeRef<'_>,
        kids: &[NodeRef<'_>],
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let want = self.literal_want(want);
        let (wants, want_rest) =
            match want.and_then(|w| pool.product_parts(self.infer.shallow(pool, w))) {
                Some((elems, rest)) => (elems.iter().copied().map(Some).collect(), rest),
                _ => (Vec::<Option<Ty>>::new(), None),
            };
        // The element type each collected rest value is checked against.
        let rest_item = want_rest.and_then(|r| self.list_item(r));
        let spread = kids
            .last()
            .copied()
            .filter(|e| e.kind() == SyntaxKind::SpreadExpr);
        let plain = &kids[..kids.len() - usize::from(spread.is_some())];
        if kids.is_empty() && want_rest.is_none() {
            return Ok((Ref(NONE), Ty::VOID));
        }
        // An expected tuple of another arity is one mistake, reported once
        // for the whole tuple (by the caller's coercion, or by
        // `rest_tuple_value`), so its element types check no element.
        let fits = match (want_rest, spread) {
            (None, None) => plain.len() == wants.len(),
            (None, Some(_)) => false,
            (Some(_), None) => plain.len() >= wants.len(),
            (Some(_), Some(_)) => plain.len() == wants.len(),
        };
        let (wants, rest_item) = if fits {
            (wants, rest_item)
        } else {
            (Vec::new(), None)
        };
        let mut refs = Vec::new();
        let mut tys = Vec::new();
        for (i, e) in plain.iter().enumerate() {
            let w = wants.get(i).copied().flatten().or(rest_item);
            let (r, t) = self.stored_expr(*e, w, "in this tuple")?;
            let r = match w {
                Some(w) => self.coerce(r, t, w, *e, "tuple element", ExpectPosition::General),
                None => r,
            };
            refs.push(r);
            tys.push(w.unwrap_or(t));
        }
        let tail = match spread {
            Some(sp) => {
                let [operand] = sp.parts();
                let (r, t) = self.expr(operand, want_rest)?;
                Some((r, t, operand))
            }
            None => None,
        };
        let tt = match (want_rest, &tail) {
            (Some(_), _) => want.map_or(Ty::POISON, |w| self.infer.shallow(pool, w)),
            (None, Some((_, t, operand))) => {
                // `expr.tuple.rest.spread.list`: the spread operand is a
                // list, which gives the rest element.
                let t = self.resolved(*t);
                let list = self.cx.names.known.list;
                if !matches!(pool.get(t), TyData::Adt(AdtId::Declared(def), _) if def == list) {
                    if t == Ty::NEVER {
                        return Ok((Ref(NONE), Ty::NEVER));
                    }
                    if t != Ty::POISON {
                        let msg = format!("in spread: expected a list, found {}", self.show(t));
                        self.err(Code::TypeMismatch, *operand, &msg);
                    }
                    return Ok((Ref(NONE), Ty::POISON));
                }
                pool.product(pool.list(&tys), Some(t))
            }
            (None, None) => {
                let t = pool.product(pool.list(&tys), None);
                let rec = self.b.refs_record(&refs);
                return Ok((self.b.emit(Tag::NewTuple, NONE, rec, t, n.index()), t));
            }
        };
        let tail = match (&tail, want_rest) {
            (Some((r, t, operand)), Some(rest)) => Some(self.coerce(
                *r,
                *t,
                rest,
                *operand,
                "tuple spread",
                ExpectPosition::General,
            )),
            (Some((r, _, _)), None) => Some(*r),
            (None, _) => None,
        };
        let r = self.rest_tuple_value(tt, &refs, tail, n);
        Ok((r, tt))
    }

    /// The item type of a list type; none for any other type.
    pub(crate) fn list_item(&self, list_ty: Ty) -> Option<Ty> {
        let pool = self.pool();
        let list = self.cx.names.known.list;
        match pool.get(self.expected_shape(list_ty)) {
            TyData::Adt(AdtId::Declared(def), args) if def == list => {
                pool.list_items(args).first().copied()
            }
            _ => None,
        }
    }

    /// The value type of the map type `map_ty`.
    pub(crate) fn map_value_item(&self, map_ty: Ty) -> Option<Ty> {
        let pool = self.pool();
        let map = self.cx.names.known.map;
        match pool.get(self.expected_shape(map_ty)) {
            TyData::Adt(AdtId::Declared(def), args) if def == map => {
                pool.list_items(args).get(1).copied()
            }
            _ => None,
        }
    }

    /// The value of the rest tuple type `tt`: `items` fill the fixed
    /// elements and the rest are collected into a new list, or `tail` is
    /// the rest list (`expr.tuple.rest.collect`, `expr.tuple.rest.spread`,
    /// `expr.tuple.rest.value`). The items are already checked against
    /// their element types.
    pub(crate) fn rest_tuple_value(
        &mut self,
        tt: Ty,
        items: &[Ref],
        tail: Option<Ref>,
        at: NodeRef<'_>,
    ) -> Ref {
        let pool = self.pool();
        let Some((elems, Some(list_ty))) = pool.product_parts(tt) else {
            return Ref(NONE);
        };
        let fixed = elems.len();
        if items.len() < fixed || (tail.is_some() && items.len() != fixed) {
            let noun = if fixed == 1 { "element" } else { "elements" };
            let msg = format!(
                "{} takes {fixed} {noun} before its rest, found {}",
                self.show(tt),
                items.len()
            );
            self.err(Code::TypeMismatch, at, &msg);
            return Ref(NONE);
        }
        let rest = tail.unwrap_or_else(|| {
            let rec = self.b.refs_record(&items[fixed..]);
            self.b.emit(Tag::NewList, NONE, rec, list_ty, at.index())
        });
        let rec = self.b.refs_record(&items[..fixed]);
        self.b.emit(Tag::NewTuple, rest.0, rec, tt, at.index())
    }

    fn list_expr(
        &mut self,
        n: NodeRef<'_>,
        kids: &[NodeRef<'_>],
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let list = self.cx.names.known.list;
        let elem = match self
            .literal_want(want)
            .map(|w| self.infer.shallow(pool, w))
            .map(|w| pool.get(w))
        {
            Some(TyData::Adt(AdtId::Declared(def), args)) if def == list => {
                pool.list_items(args).first().copied()
            }
            _ => None,
        };
        let inferred = elem.is_none();
        let mut pending = None;
        let result = self.join_site(elem, |this, elem| {
            this.row_argument_vars(list, &[elem], n);
            let mut refs = Vec::new();
            let mut spreads = Vec::new();
            for (k, e) in kids.iter().enumerate() {
                if e.kind() == SyntaxKind::SpreadExpr {
                    let [operand] = e.parts();
                    let list_ty =
                        pool.intern_ty(&TyData::Adt(AdtId::Declared(list), pool.list(&[elem])));
                    let (r, t) = this.expr(operand, Some(list_ty))?;
                    // `expr.list.spread.type`: the operand is a list.
                    let Some(item) = this.list_item(this.infer.resolve(pool, t)) else {
                        let t = this.resolved(t);
                        if t == Ty::NEVER {
                            return Ok((Ref(NONE), Ty::NEVER));
                        }
                        if t != Ty::POISON {
                            let msg = format!("in spread: expected a list, found {}", this.show(t));
                            this.err(Code::TypeMismatch, operand, &msg);
                        }
                        return Ok((Ref(NONE), Ty::POISON));
                    };
                    // `expr.list.spread.expected`, `expr.list.spread.inferred`.
                    // Each element converts; a conversion with no run-time
                    // meaning leaves the list as it is.
                    if this.joins.is_site(elem) {
                        this.join_spread(item, elem, operand, "list spread");
                    } else {
                        let cp = this.b.checkpoint();
                        let before = this.diags.len();
                        let c = this.coerce(
                            r,
                            item,
                            elem,
                            operand,
                            "list spread",
                            ExpectPosition::General,
                        );
                        if c != r {
                            let body = this.b.body_mut();
                            let kind = c
                                .as_inst()
                                .filter(|i| body.tags[i.0 as usize] == Tag::Coerce)
                                .and_then(|i| {
                                    body.record(body.data[i.0 as usize][1]).first().copied()
                                });
                            let static_kinds =
                                [Coercion::Weaken, Coercion::Variance, Coercion::RowSubsume];
                            this.b.rollback(cp);
                            // A conversion with run-time meaning converts
                            // each element as a written one would
                            // (`expr.list.spread.convert`): the spread
                            // inserts a converted copy. One that failed
                            // was reported.
                            if this.diags.len() == before
                                && !kind
                                    .is_some_and(|k| static_kinds.iter().any(|s| *s as u32 == k))
                            {
                                let copy = this.convert_spread((r, t), (item, elem), operand);
                                // `[xs...]` alone is the copy itself.
                                if kids.len() == 1 {
                                    let t = this.b.ty_of(copy);
                                    return Ok((copy, t));
                                }
                                spreads.push(u32::try_from(k).unwrap_or(0));
                                refs.push(copy);
                                continue;
                            }
                        }
                    }
                    spreads.push(u32::try_from(k).unwrap_or(0));
                    refs.push(r);
                    continue;
                }
                let (r, t) = this.stored_expr(*e, Some(elem), "in this list")?;
                refs.push(this.coerce(r, t, elem, *e, "list element", ExpectPosition::General));
            }
            // An expected element type was checked where it is written.
            if inferred {
                this.check_collection_item(elem, n)?;
            }
            let t = pool.intern_ty(&TyData::Adt(AdtId::Declared(list), pool.list(&[elem])));
            if inferred {
                // The join closes before assembly, so every spread converts
                // to the final element type, even one widened by a later value.
                // Each operand was evaluated once to its captured list value.
                pending = Some((refs, spreads, elem));
                return Ok((Ref(NONE), t));
            }
            let rec = this.b.refs_record(&refs);
            let marks = if spreads.is_empty() {
                NONE
            } else {
                this.b.words_record(&spreads)
            };
            Ok((this.b.emit(Tag::NewList, marks, rec, t, n.index()), t))
        })?;
        let Some((mut refs, spreads, elem)) = pending else {
            return Ok(result);
        };
        let target = self.infer.resolve(pool, elem);
        for &index in &spreads {
            let index = index as usize;
            let r = refs[index];
            let t = self.b.ty_of(r);
            let Some(item) = self.list_item(self.infer.resolve(pool, t)) else {
                continue;
            };
            // Optional injection is the join's representation-changing
            // conversion. Static variance conversions keep the list as is.
            if self.option_layers(self.resolved(item)) < self.option_layers(target) {
                let [operand] = kids[index].parts();
                refs[index] = self.convert_spread((r, t), (item, target), operand);
            }
        }
        let rec = self.b.refs_record(&refs);
        let marks = if spreads.is_empty() {
            NONE
        } else {
            self.b.words_record(&spreads)
        };
        let t = result.1;
        Ok((self.b.emit(Tag::NewList, marks, rec, t, n.index()), t))
    }

    /// The elements of the list `r` (`List[item]`, or a reference to
    /// one) converted to `elem`, as a new list for a spread to insert
    /// (`expr.list.spread.convert`): one counted loop, the element type's
    /// coercion per element, into a list reserved to the source's length.
    fn convert_spread(
        &mut self,
        (r, t): (Ref, Ty),
        (item, elem): (Ty, Ty),
        operand: NodeRef<'_>,
    ) -> Ref {
        use hd_tir::ir::local_flags::ASSIGNED;
        let pool = self.pool();
        let at = operand.index();
        let us = Ty::prim(Prim::Usize);
        let list = self.cx.names.known.list;
        let list_t = pool.intern_ty(&TyData::Adt(AdtId::Declared(list), pool.list(&[elem])));
        let acc_t = list_t;
        let sym = |me: &Self, s: &str| me.cx.names.syms.intern(s);
        let src_l = self.b.local(t, sym(self, "$coll"), ASSIGNED, at);
        self.set_local(src_l, r, at);
        let source = |me: &mut Self| {
            let v = me.b.get(src_l, t, at);
            if me.ref_of(t).is_some() {
                me.emit_deref(v, t, at).0
            } else {
                v
            }
        };
        let intr = |me: &mut Self, op: IntrinsicOp, args: &[Ref], ty: Ty| {
            let rec = me.b.refs_record(args);
            me.b.emit(Tag::Intrinsic, op as u32, rec, ty, at)
        };
        let len_l = self.b.local(us, sym(self, "$len"), ASSIGNED, at);
        let pos_l = self.b.local(us, sym(self, "$pos"), ASSIGNED, at);
        let out_l = self.b.local(acc_t, sym(self, "$acc"), ASSIGNED, at);
        let c = source(self);
        let n = intr(self, IntrinsicOp::ListLen, &[c], us);
        self.set_local(len_l, n, at);
        let empty = self.b.refs_record(&[]);
        let fresh = self.b.emit(Tag::NewList, NONE, empty, acc_t, at);
        self.set_local(out_l, fresh, at);
        let count = self.b.get(len_l, us, at);
        self.reserve_room((out_l, acc_t), count, at);
        let zero = self.b.const_value(us, 0);
        self.set_local(pos_l, zero, at);
        let lp = self.b.open_loop();
        let lb = self.b.open_block();
        let (p, d) = (self.b.get(pos_l, us, at), self.b.get(len_l, us, at));
        let go = self.b.prim(PrimOp::Lt as u32, &[p, d], Ty::BOOL, at);
        // The round: read, advance, convert and push.
        let tb = self.b.open_block();
        let (c, p) = (source(self), self.b.get(pos_l, us, at));
        let x = self.b.element(c, p, item, at);
        self.step_pos(pos_l, p, at);
        let x = self.coerce(
            x,
            item,
            elem,
            operand,
            "list spread",
            ExpectPosition::General,
        );
        let acc = self.b.get(out_l, acc_t, at);
        intr(self, IntrinsicOp::ListPush, &[acc, x], Ty::VOID);
        let then = self.b.close_block(tb, None, Ty::VOID, at);
        let eb = self.b.open_block();
        self.b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, at);
        let els = self.b.close_block(eb, None, Ty::VOID, at);
        let rec = self.b.refs_record(&[then, els]);
        self.b.emit(Tag::If, go.0, rec, Ty::VOID, at);
        let lbody = self.b.close_block(lb, None, Ty::VOID, at);
        self.b.close_loop(lp, lbody, Ty::VOID, at);
        let v = self.b.get(out_l, acc_t, at);
        self.retype(v, list_t, at)
    }

    fn map_expr(
        &mut self,
        n: NodeRef<'_>,
        kids: &[NodeRef<'_>],
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let map = self.cx.names.known.map;
        let (kw, vw) = match self
            .literal_want(want)
            .map(|w| self.infer.shallow(pool, w))
            .map(|w| pool.get(w))
        {
            Some(TyData::Adt(AdtId::Declared(def), args)) if def == map => {
                let a = pool.list_items(args);
                (Some(a[0]), Some(a[1]))
            }
            _ => (None, None),
        };
        // `types.lct.sites`: the keys join, and so do the values.
        self.join_site(kw, |this, k| {
            this.join_site(vw, |this, v| {
                this.row_argument_vars(map, &[k, v], n);
                let mut refs = Vec::new();
                for e in kids {
                    let [ke, ve] = e.parts();
                    let (kr, kt) = this.stored_expr(ke, Some(k), "as this map key")?;
                    refs.push(this.coerce(kr, kt, k, ke, "map key", ExpectPosition::General));
                    let (vr, vt) = this.stored_expr(ve, Some(v), "as this map value")?;
                    refs.push(this.coerce(vr, vt, v, ve, "map value", ExpectPosition::General));
                }
                // A key type an expected map type did not fix meets the key
                // bound here (types.map-key.declared-bound). The key of an
                // empty `{}` is not known yet, so its bound waits for the
                // end of the body, as `m[1.5] = 1` decides it.
                if kw.is_none() {
                    this.check_map_key(k, n)?;
                }
                if kw.is_none() {
                    this.check_collection_item(k, n)?;
                }
                if vw.is_none() {
                    this.check_collection_item(v, n)?;
                }
                let t = pool.intern_ty(&TyData::Adt(AdtId::Declared(map), pool.list(&[k, v])));
                let rec = this.b.refs_record(&refs);
                Ok((this.b.emit(Tag::NewMap, NONE, rec, t, n.index()), t))
            })
        })
    }

    /// `unknown-field` for the field `fname` that the literal field `a` of
    /// struct `def` names, with the visible field it misspells. A shorthand
    /// field also names the value, so only a `name: value` takes the fix.
    fn unknown_literal_field(
        &mut self,
        def: hd_base::DefId,
        fields: &[hd_resolve::Field],
        fname: hd_base::Symbol,
        a: NodeRef<'_>,
    ) {
        let name = self.cx.names.text(fname);
        let visible = fields
            .iter()
            .filter(|f| self.member_visible(def, f.public || f.embedded))
            .map(|f| self.cx.names.text(f.name));
        let best = hd_diag::suggest::best_match(name, visible, |_| true);
        let did = hd_diag::suggest::did_you_mean(best);
        self.err(Code::UnknownField, a, &format!("no field `{name}`{did}"));
        if a.children().next().is_some() {
            let first = self.cx.src.first(a);
            self.diags.add_typo_fix(self.cx.src.token_span(first), best);
        }
    }

    /// `Name { field: value, ... }`, with `Name::[T]` or inferred arguments.
    fn data_expr(
        &mut self,
        n: NodeRef<'_>,
        name_node: NodeRef<'_>,
        inits: &[NodeRef<'_>],
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let mut name_parts = name_node.children();
        let (path_node, targ_nodes): (NodeRef<'_>, Vec<NodeRef<'_>>) =
            match (name_node.kind(), name_parts.next(), name_parts.next()) {
                (SyntaxKind::TypeArgsExpr, Some(inner), Some(tl)) => (
                    inner,
                    tl.children()
                        .filter(|c| c.kind().is_type() || c.kind() == SyntaxKind::ConstArgument)
                        .collect(),
                ),
                _ => (name_node, vec![]),
            };
        let segs = self.segments_expr(path_node);
        let Some(def) = self.resolve_path(&segs).or_else(|| {
            (segs.len() == 1 && segs[0] == "Self")
                .then(|| match self.self_ty.map(|t| pool.get(t)) {
                    Some(TyData::Adt(AdtId::Declared(def), _)) => Some(def),
                    _ => None,
                })
                .flatten()
        }) else {
            // Through a module in scope, a private or missing declaration
            // is `private-import` or `unknown-import`
            // (`expr.name.qualified.private`), as in a type (#2349).
            if let (Some(crate::ty::Named::Module(m)), [_, name]) =
                (self.scope_name(&segs[0]), segs.as_slice())
            {
                self.missing_export(m, name, name_node);
                return Ok((Ref(NONE), Ty::POISON));
            }
            let hint = match segs.as_slice() {
                [name] => self.import_hint(name),
                _ => hd_resolve::iface::ImportHint::default(),
            };
            let best = match segs.as_slice() {
                [name] if hint.text.is_empty() => self.type_typo(None, name),
                _ => None,
            };
            let did = hd_diag::suggest::did_you_mean(best.as_deref());
            let msg = format!("no type named `{}`{}{did}", segs.join("."), hint.text);
            self.err(Code::UnknownType, name_node, &msg);
            hint.add_fix(&self.cx.src, self.diags);
            let first = self.cx.src.first(path_node);
            self.diags
                .add_typo_fix(self.cx.src.token_span(first), best.as_deref());
            return Ok((Ref(NONE), Ty::POISON));
        };
        let item = self.cx.lookup.item(def);
        let Some((item, ItemData::Struct(fields, _))) = item.map(|i| (i, i.data.clone())) else {
            let msg = format!("no type named `{}`: not a data type", segs.join("."));
            self.err(Code::UnknownType, name_node, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        };
        self.check_literal_visible(def, n);
        // A local type's parameters from around it come first
        // (`names.local-type.refs`); none is written.
        let span = self.cx.src.span(name_node);
        let mut targs =
            hd_resolve::written::with_outer_args(self, def, &[], Some(span)).unwrap_or_default();
        let taken = targs.len();
        for (i, t) in targ_nodes.iter().enumerate() {
            targs.push(self.explicit_slot_arg(path_node, *t, item.generics.get(taken + i), i)?);
        }
        let generics = item.generics.clone();
        self.check_data_targ_kinds(def, &generics, &mut targs[taken..], name_node);
        let explicit = targs.len();
        while let Some(g) = item.generics.get(targs.len()) {
            // `ref.lifetime.struct`: a lifetime has its one argument.
            targs.push(if g.lifetime {
                hd_resolve::lifetime_arg(pool)
            } else {
                self.infer.fresh(pool, VarKind::General)
            });
        }
        self.row_argument_vars(def, &targs, n);
        // An expected type of the same declaration solves the inferred
        // arguments first, so a field sees its substituted type.
        if let Some(w) = want
            && let TyData::Adt(AdtId::Declared(wd), wa) = pool.get(self.expected_shape(w))
            && wd == def
        {
            for (v, a) in targs
                .iter_mut()
                .zip(pool.list_items(wa).iter().copied())
                .skip(explicit)
            {
                if self.strict_opaque_return(a) {
                    // Preserve a rigid return occurrence, even after it has
                    // a concrete choice; a fresh variable would forget its origin.
                    *v = a;
                } else {
                    let _ = self.infer.unify(pool, *v, a);
                }
            }
        }
        let inst = |t: Ty| pool.subst_owner(t, def, &targs);
        let mut vals = vec![Ref(NONE); fields.len()];
        let mut seen = vec![false; fields.len()];
        let index = self.field_index(def, &fields);
        // `expr.update.form`: a leading spread supplies every field the
        // literal does not name. The fields it names are replaced.
        let spread = inits
            .iter()
            .find(|a| a.kind() == SyntaxKind::SpreadExpr)
            .copied();
        let mut replaced = vec![false; fields.len()];
        for a in inits {
            if a.kind() != SyntaxKind::SpreadExpr
                && let Some(&i) = index.get(&self.sym_of(*a))
            {
                replaced[i as usize] = true;
            }
        }
        let mut source = None;
        // Whether a field of the literal already failed to resolve: an
        // unknown field, an unknown shorthand name, or a duplicate. The
        // literal's given/missing accounting cannot be trusted then, so
        // no missing-required-field follows.
        let mut failed = false;
        for a in inits {
            if a.kind() == SyntaxKind::SpreadExpr {
                if source.is_some() {
                    continue;
                }
                let target = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&targs)));
                let [inner] = a.parts();
                // `expr.update.spread-first`, `expr.update.exact-type`.
                let (sr, st) = self.expr(inner, Some(target))?;
                let failed = self.infer.resolve(pool, st);
                if matches!(failed, Ty::NEVER | Ty::POISON) {
                    return Ok((Ref(NONE), failed));
                }
                if !self.copy_source_fits(st, target, inner) {
                    return Ok((Ref(NONE), Ty::POISON));
                }
                // `expr.update.copy-time`: the copied fields are read now,
                // when an explicit field expression could change the
                // source before construction.
                if inits.iter().any(|f| may_run_code(*f)) {
                    self.copy_fields_now((sr, st), &replaced, &mut vals, *a);
                }
                source = Some((sr, st));
                continue;
            }
            let fname = self.sym_of(*a);
            let Some(i) = index.get(&fname).map(|&i| i as usize) else {
                self.unknown_literal_field(def, &fields, fname, *a);
                failed = true;
                continue;
            };
            // `data.literal.duplicate`: a field is given once.
            if seen[i] {
                let msg = format!("the field `{}` is given twice", self.cx.names.text(fname));
                self.err(Code::DuplicateField, *a, &msg);
                failed = true;
            }
            // A copy-update has its source's concrete type independently
            // of the result expectation; its fields keep ordinary conversions.
            let ft = source
                .and_then(|(_, ty)| match pool.get(self.expected_shape(ty)) {
                    TyData::Adt(_, args) => {
                        Some(pool.subst_owner(fields[i].ty, def, pool.list_items(args)))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| inst(fields[i].ty));
            let (r, t) = if let Some(e) = a.children().next() {
                // `ref.generic.outlives.field`: a closure for a field of a
                // type parameter may capture local references; the value
                // holds their origins.
                let saved = self.local_capture_argument;
                if e.kind() == SyntaxKind::ClosureExpr
                    && crate::local_refs::capturing_field(
                        pool,
                        self.cx.names.known.static_bound,
                        def,
                        &generics,
                        fields[i].ty,
                    )
                {
                    self.local_capture_argument = Some(e.index());
                }
                let result = self.stored_expr(e, Some(ft), "in this field");
                self.local_capture_argument = saved;
                result?
            } else {
                // Shorthand `Name { x }`.
                let Some((l, d)) = self.find_local(fname) else {
                    let text = self.cx.names.text(fname).to_owned();
                    if !self.is_poison_name(&text) {
                        let msg = format!("`{text}` is not defined");
                        self.err(Code::UnknownName, *a, &msg);
                    }
                    failed = true;
                    continue;
                };
                self.read_local(l, d, *a)
            };
            if a.children().next().is_none() {
                self.check_auto_closing(r, t, *a, || {
                    "an AutoClosing value cannot be stored in this field".to_owned()
                })?;
            }
            vals[i] = self.coerce(r, t, ft, *a, "field", ExpectPosition::General);
            // `fn.trait.read-only`: a field of a type parameter bounded by
            // `Fn` holds a value that changes no capture.
            if let TyData::Param(p) = pool.get(fields[i].ty)
                && p.owner == def
                && let Some(g) = generics.get(p.index as usize)
                && self.fn_bound_read_only(&g.bounds) == Some(true)
            {
                self.check_read_only_fn(vals[i], t, *a);
            }
            seen[i] = true;
        }
        let targ_list = pool.list(&targs);
        for (i, f) in fields.iter().enumerate() {
            // `data.update.supplies-all`, `data.update.no-defaults`.
            if !seen[i] && source.is_none() {
                if failed {
                    continue;
                }
                if f.has_default {
                    // The field's default body, at each construction that
                    // omits it (`crates/hd_tir/DESIGN.md` "Default calls").
                    let fname = self.cx.names.text(f.name).to_owned();
                    let body = self.cx.names.member(def, PathKind::Hidden, &fname);
                    let a = self.b.refs_record(&[Ref(body.raw()), Ref(targ_list.0)]);
                    let bw = self.b.call_args_record(&[], hd_tir::ir::Providers::None);
                    let ft = inst(f.ty);
                    vals[i] = self.b.emit(Tag::DefaultCall, a, bw, ft, n.index());
                    continue;
                }
                let msg = format!(
                    "`{}` is required in `{}`",
                    self.cx.names.text(f.name),
                    segs.join(".")
                );
                self.err(Code::MissingRequiredField, n, &msg);
            }
        }
        let ty = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&targs)));
        self.check_construct_bounds(def, &targs, n)?;
        if let Some((sr, _)) = source {
            let rec = self.copy_record(&vals);
            let at = spread.unwrap_or(n);
            return Ok((self.b.emit(Tag::CopyStruct, sr.0, rec, ty, at.index()), ty));
        }
        let rec = self.b.refs_record(&vals);
        Ok((self.b.emit(Tag::NewStruct, NONE, rec, ty, n.index()), ty))
    }

    /// The identifier segments of a name or field-path expression
    /// ([`hd_resolve::facts::name_path`]).
    pub(crate) fn segments_expr(&self, n: NodeRef<'_>) -> Vec<String> {
        let path = hd_resolve::facts::name_path(&self.cx.src, n);
        path.into_iter().map(str::to_owned).collect()
    }

    /// `if c: a else if d: b else: e` as a statement or a value. The
    /// chain is one node whose branches are siblings (`flow.if.else-if`).
    /// It lowers to nested `If`s, each later branch in the `else` block of
    /// the one before, built by a loop so a long chain takes no stack per
    /// branch.
    pub(crate) fn if_expr(&mut self, e: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let [cond, then_node] = e.parts();
        // Each branch: its node, condition, and suite.
        let mut branches = vec![(e, cond, then_node)];
        let mut last_else = None;
        for clause in e.children() {
            match clause.kind() {
                SyntaxKind::ElseIfClause => {
                    let [cond, blk] = clause.parts();
                    branches.push((clause, cond, blk));
                }
                SyntaxKind::ElseClause => {
                    let [blk] = clause.parts();
                    last_else = Some((clause, blk));
                }
                // ruled out: an `if`'s other children are its condition and first suite, read
                // above; syntax kinds are an open set.
                _ => {}
            }
        }
        let (c, ct) = self.expr(cond, Some(Ty::BOOL))?;
        self.expect_ty(ct, Ty::BOOL, cond, "condition", ExpectPosition::General);
        let first_flow = self.take_cond_flow(cond);
        // `flow.if.value.else`: an `if` used where a value is required
        // must have an `else`. A function-body tail is exempt: there the
        // fallthrough is `missing-return-value`.
        let missing_else =
            last_else.is_none() && want != Some(Ty::VOID) && self.fn_body_tail != Some(e.index());
        if missing_else {
            self.err(
                Code::TypeMismatch,
                e,
                "an `if` used as a value needs an `else`, for the value when the condition is false",
            );
        }
        // A value `if` needs an `else`; without one the chain is a
        // statement.
        let want = if last_else.is_none() {
            Some(Ty::VOID)
        } else {
            want
        };
        let last = branches.len() - 1;
        let out = self.join_site(want, |this, site| {
            struct Frame {
                node: hd_base::NodeIdx,
                c: Ref,
                then: Ref,
                tty: Ty,
                after_then: hd_base::HashSet<hd_base::LocalId>,
                els: Option<hd_tir::ir::BlockMark>,
            }
            let mut frames: Vec<Frame> = Vec::with_capacity(branches.len());
            let mut flow = Some((c, first_flow));
            for (k, &(node, cond, then_node)) in branches.iter().enumerate() {
                // A later branch's condition is checked in the `else`
                // block of the branch before it.
                let (c, (when_true, when_false)) = if let Some(first) = flow.take() {
                    first
                } else {
                    let (c, ct) = this.expr(cond, Some(Ty::BOOL))?;
                    this.expect_ty(ct, Ty::BOOL, cond, "condition", ExpectPosition::General);
                    (c, this.take_cond_flow(cond))
                };
                // Each branch starts from the condition's `when_true` or
                // `when_false`.
                let tb = this.b.open_block();
                this.set_uninit(when_true);
                let (tt, tty) = this.block_value(then_node, Some(site))?;
                let then = this.b.close_block(tb, tt, tty, then_node.index());
                let after_then = this.replace_uninit(when_false);
                let els = (k < last || last_else.is_some()).then(|| this.b.open_block());
                frames.push(Frame {
                    node: node.index(),
                    c,
                    then,
                    tty,
                    after_then,
                    els,
                });
            }
            let (mut els, mut ety) = match (last_else, frames.last().and_then(|f| f.els)) {
                (Some((clause, blk)), Some(eb)) => {
                    let (tail, ty) = this.block_value(blk, Some(site))?;
                    (this.b.close_block(eb, tail, ty, clause.index()), ty)
                }
                _ => (Ref(NONE), Ty::VOID),
            };
            // From the last branch back to the first: each `If` is the
            // value of the `else` block of the branch before it, which every
            // branch but the last opens. The first branch's `If` is the value.
            let mut value = (Ref(NONE), Ty::VOID);
            while let Some(f) = frames.pop() {
                let both_never = f.tty == Ty::NEVER && ety == Ty::NEVER;
                // `names.definite.merge`, `names.definite.diverging`: a
                // branch that diverges is not an incoming path.
                let merged = [(f.tty, &f.after_then), (ety, &this.uninit)]
                    .into_iter()
                    .filter(|(t, _)| *t != Ty::NEVER)
                    .flat_map(|(_, s)| s.iter().copied())
                    .collect();
                this.set_uninit(merged);
                let ty = if both_never { Ty::NEVER } else { site };
                let rec = this.b.refs_record(&[f.then, els]);
                let r = this.b.emit(Tag::If, f.c.0, rec, ty, f.node);
                value = (r, ty);
                let Some(eb) = frames.last().and_then(|outer| outer.els) else {
                    continue;
                };
                let t = this.infer.shallow(pool, ty);
                let tail = if t == Ty::VOID || r.0 == NONE {
                    None
                } else {
                    // A later branch's `If` has a type of its own, which
                    // then joins this site's.
                    let node = this.cx.src.parse.tree.node(f.node);
                    Some(this.coerce(r, t, site, node, "result", ExpectPosition::General))
                };
                els = this.b.close_block(eb, tail, t, f.node);
                ety = t;
            }
            Ok(value)
        })?;
        // The missing `else` is the one report: the statement's `()` is no
        // second mismatch against the wanted type.
        if missing_else {
            return Ok(self.poison_value(e));
        }
        Ok(out)
    }

    /// `while c: body` is `Loop { Block { if c { body } else { break } } }`.
    fn while_expr(&mut self, e: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        self.loop_site(e, want, |this, els| this.while_loop(e, els))
    }

    /// A `while` loop whose `else` suite, if any, is `els`.
    fn while_loop(
        &mut self,
        e: NodeRef<'_>,
        els: Option<(hd_base::NodeIdx, Ty)>,
    ) -> StageResult<(Ref, Ty)> {
        let [cond, body] = e.parts();
        let result = els.map(|(_, t)| t);
        // `flow.while.infinite`: `while true`, or `while (true)`, without
        // a `break` never completes.
        let infinite = self.infinite_while(cond, body);
        let lp = self.b.open_loop();
        let lb = self.b.open_block();
        let (c, ct) = self.expr(cond, Some(Ty::BOOL))?;
        self.expect_ty(ct, Ty::BOOL, cond, "condition", ExpectPosition::General);
        let (when_true, when_false) = self.take_cond_flow(cond);
        self.loops.push((lp, result));
        let tb = self.b.open_block();
        self.set_uninit(when_true);
        self.block_value(body, Some(Ty::VOID))?;
        for l in when_false {
            self.uninit_insert(l);
        }
        let then = self.b.close_block(tb, None, Ty::VOID, body.index());
        self.loops.pop();
        let eb = self.b.open_block();
        // The `else` suite of a `never` loop is still checked, but its
        // value reaches no loop result (`flow.while.infinite.else`).
        self.loop_exit(lp, els, e.index(), !infinite)?;
        let exit = self.b.close_block(eb, None, Ty::VOID, e.index());
        let rec = self.b.refs_record(&[then, exit]);
        self.b.emit(Tag::If, c.0, rec, Ty::VOID, e.index());
        let lbody = self.b.close_block(lb, None, Ty::VOID, e.index());
        let ty = if infinite {
            Ty::NEVER
        } else {
            result.unwrap_or(Ty::VOID)
        };
        Ok((self.b.close_loop(lp, lbody, ty, e.index()), ty))
    }

    /// Checks loop `e` with `run`, which gets the loop's `else` suite and
    /// result type (`flow.loop.else.value`), or none for a loop without
    /// `else`. A loop with `else` is a least-common-type site like a value
    /// `if`: its `break` values and its `else` value join by the same rules
    /// and take the same conversions (`flow.loop.else.type`, `types.lct`).
    fn loop_site(
        &mut self,
        e: NodeRef<'_>,
        want: Option<Ty>,
        run: impl FnOnce(&mut Self, Option<(hd_base::NodeIdx, Ty)>) -> StageResult<(Ref, Ty)>,
    ) -> StageResult<(Ref, Ty)> {
        let Some(clause) = Src::child(e, SyntaxKind::ElseClause) else {
            return run(self, None);
        };
        let [blk] = clause.parts();
        self.join_site(want, |this, result| run(this, Some((blk.index(), result))))
    }

    /// `flow.for.pattern.irrefutable`: a `for` pattern must always match.
    pub(crate) fn irrefutable_loop_pattern(&mut self, pat: NodeRef<'_>, t: Ty) -> StageResult<()> {
        if self.refutable(pat, t)? {
            self.err(
                Code::RefutableLetPattern,
                pat,
                "a `for` pattern must match every item",
            );
        }
        Ok(())
    }

    /// A loop's normal exit: its `else` suite's value, then `break`; the
    /// `break` carries the value only when `valued`.
    pub(crate) fn loop_exit(
        &mut self,
        lp: hd_tir::ir::LoopMark,
        els: Option<(hd_base::NodeIdx, Ty)>,
        at: hd_base::NodeIdx,
        valued: bool,
    ) -> StageResult<()> {
        let v = match els {
            None => NONE,
            Some((blk, t)) => {
                let node = self.cx.src.parse.tree.node(blk);
                let (tail, _) = self.block_value(node, Some(t))?;
                tail.filter(|_| valued).map_or(NONE, |r| r.0)
            }
        };
        self.b.emit(Tag::Break, lp.0.raw(), v, Ty::NEVER, at);
        Ok(())
    }

    /// A `for` round's arm: `pat` bound to an item of type `t`, which it
    /// must match whole, then `body` in a block of its own. Gives the
    /// bindings and the block.
    pub(crate) fn loop_arm(
        &mut self,
        pat: NodeRef<'_>,
        t: Ty,
        at: hd_base::NodeIdx,
        body: &mut dyn FnMut(&mut Self) -> StageResult<()>,
    ) -> StageResult<(Vec<(hd_base::NodeIdx, hd_base::LocalId)>, Ref)> {
        let mut binds = Vec::new();
        let before = self.diags.len();
        self.declare_pattern(pat, t, &mut binds)?;
        // A pattern that does not fit the item type already reported; its
        // refutability would only repeat that error.
        if self.diags.len() == before {
            self.irrefutable_loop_pattern(pat, t)?;
        }
        let ab = self.b.open_block();
        body(self)?;
        Ok((binds, self.b.close_block(ab, None, Ty::VOID, at)))
    }

    /// A `for` round's match of `item`, of type `t`, against `rows`, whose
    /// arms are the blocks `arms`.
    pub(crate) fn loop_match(
        &mut self,
        rows: &[crate::pat::Row<'_>],
        (item, t): (Ref, Ty),
        arms: &[Ref],
        at: hd_base::NodeIdx,
    ) -> StageResult<()> {
        let db = self.b.open_block();
        self.decide(rows, item, t)?;
        let dec = self.b.close_block(db, None, Ty::NEVER, at);
        let rec = self.b.refs_record(&[&[dec], arms].concat());
        self.b.emit(Tag::Match, item.0, rec, Ty::VOID, at);
        Ok(())
    }

    /// A counted loop's end: the round, block `tb`, closes and runs when
    /// `go` holds, else the loop's normal exit; then loop `lp`, of body
    /// block `lb`, closes. Gives the loop and its type.
    pub(crate) fn loop_tail(
        &mut self,
        (lp, lb, tb): (LoopMark, BlockMark, BlockMark),
        go: Ref,
        loop_else: Option<(hd_base::NodeIdx, Ty)>,
        at: hd_base::NodeIdx,
    ) -> StageResult<(Ref, Ty)> {
        self.scopes.pop();
        self.loops.pop();
        let then = self.b.close_block(tb, None, Ty::VOID, at);
        let eb = self.b.open_block();
        self.loop_exit(lp, loop_else, at, true)?;
        let els = self.b.close_block(eb, None, Ty::VOID, at);
        let rec = self.b.refs_record(&[then, els]);
        self.b.emit(Tag::If, go.0, rec, Ty::VOID, at);
        let lbody = self.b.close_block(lb, None, Ty::VOID, at);
        let ty = loop_else.map_or(Ty::VOID, |(_, t)| t);
        Ok((self.b.close_loop(lp, lbody, ty, at), ty))
    }

    /// Sets the `usize` local `pos` to `p + 1`.
    pub(crate) fn step_pos(&mut self, pos: hd_base::LocalId, p: Ref, at: hd_base::NodeIdx) {
        let us = Ty::prim(Prim::Usize);
        let one = self.b.const_value(us, 1);
        let next = self.b.prim(PrimOp::Add as u32, &[p, one], us, at);
        self.set_local(pos, next, at);
    }

    pub(crate) fn has_break(n: NodeRef<'_>) -> bool {
        n.children().any(|c| match c.kind() {
            SyntaxKind::BreakStmt => true,
            SyntaxKind::WhileExpr | SyntaxKind::ForExpr | SyntaxKind::ClosureExpr => false,
            _ => Self::has_break(c),
        })
    }

    /// `for p in e: body` over the iterator protocol: `iter` (unless `e`
    /// is already an `Iterator`), then a loop around `next` and a match on
    /// its option (`crates/hd_tir/DESIGN.md` "What The Checker Desugars").
    fn for_expr(&mut self, e: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let [pat, src, body] = e.parts();
        self.loop_site(e, want, |this, els| {
            this.loop_else = els;
            this.iterate(pat, src, e, &mut |me: &mut Self| {
                me.block_value(body, Some(Ty::VOID)).map(|_| ())
            })
        })
    }

    /// The loop of a `for` or a comprehension clause: `pat` binds each item
    /// of `src` while `body` runs.
    fn iterate(
        &mut self,
        pat: NodeRef<'_>,
        src: NodeRef<'_>,
        e: NodeRef<'_>,
        body: &mut dyn FnMut(&mut Self) -> StageResult<()>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let els = self.loop_else.take();
        let reserve = self.reserve_into.take();
        // `for p in &xs` and `for p in &mut xs` over a list bind element
        // references (`flow.for.ref`).
        let refsrc = crate::elem_refs::strip_parens(src);
        if refsrc.kind() == SyntaxKind::RefExpr
            && let Some(done) = self.ref_loop(pat, refsrc, els, e, body)?
        {
            return Ok(done);
        }
        // The source is evaluated once. A cursor value becomes the loop's
        // own writable copy; an explicit reference keeps sharing its target
        // (`flow.for.iterator.owned-binding`).
        let (sr, st) = self.expr(src, None)?;
        // A named reference to a collection is a value source; the
        // syntactic `&xs` element-reference loop was handled above.
        let (sr, st) = if self
            .ref_of(st)
            .is_some_and(|(inner, _)| self.is_coll_ty(inner))
        {
            self.emit_deref(sr, st, src.index())
        } else {
            (sr, st)
        };
        let st_r = self.infer.resolve(pool, st);
        let st_i = st_r;
        // A source whose type a waiting call or projection fixes, such as
        // `(1..4).iter()`'s cursor, is learned now, as a receiver's is.
        let st_i = if matches!(pool.get(st_i), TyData::Infer(_))
            && self.infer.kind_of(pool, st_i) == Some(VarKind::General)
            && self.learn_waiting(st_i)?
        {
            self.resolved(self.infer.resolve(pool, st_i))
        } else {
            st_i
        };
        // A literal source takes its default type, as a literal does once
        // a member is asked of it; no number is iterable
        // (`flow.for.protocol-required`).
        let st_i = match self.infer.kind_of(pool, st_i) {
            Some(k @ (VarKind::IntLit | VarKind::SignedIntLit | VarKind::FloatLit))
                if matches!(pool.get(st_i), TyData::Infer(_)) =>
            {
                let d = match k {
                    VarKind::SignedIntLit => Ty::I32,
                    VarKind::IntLit => Ty::prim(Prim::Usize),
                    _ => Ty::prim(Prim::F64),
                };
                let _ = self.infer.unify(pool, st_i, d);
                d
            }
            _ => st_i,
        };
        if let TyData::Adt(AdtId::Declared(def), args) = pool.get(st_i)
            && def == self.cx.names.known.range
            && matches!(
                pat.kind(),
                SyntaxKind::BindingPattern | SyntaxKind::WildcardPattern
            )
        {
            let et = pool.list_items(args).first().copied().unwrap_or(Ty::POISON);
            // A float range is not iterable (`flow.for.range.float`), so it
            // goes through the general `Iterable` call below and fails there.
            if self.numeric(et) && self.integer_like(et) {
                return self.range_loop(pat, (sr, et), (els, reserve), e, body);
            }
        }
        if let TyData::Adt(AdtId::Declared(def), args) = pool.get(st_i)
            && (def == self.cx.names.known.list || def == self.cx.names.known.map)
        {
            let items = pool.list_items(args);
            let map = def == self.cx.names.known.map;
            // A list has its one argument and a map its two (`ctor`).
            let item = match items {
                [k, v] => pool.product(
                    pool.list(&[self.ref_ty(*k, false, false), self.ref_ty(*v, false, false)]),
                    None,
                ),
                _ => items.first().copied().unwrap_or(Ty::POISON),
            };
            let reserve = reserve.filter(|_| !map);
            return self.collection_loop(pat, (sr, st, item, map), (els, reserve), e, body);
        }
        let (referent, writable) = self.ref_of(st_i).unwrap_or((st_i, false));
        let mut direct = self.iterator_item(referent)?;
        // A cursor over open literals, such as `(1..4).iter()`'s
        // `RangeIter[?]`, whose `Iterator` impl waits on their type: its
        // literals take their defaults, as a literal does once a member is
        // asked of it.
        if direct.is_none() && self.default_open_literals(referent) {
            direct = self.iterator_item(referent)?;
        }
        let (it, it_ty, item_ty) = match pool.get(st_i) {
            _ if direct.is_some() => {
                let cursor = if self.ref_of(st_i).is_some() {
                    if !writable {
                        self.err(
                            Code::NotWritable,
                            src,
                            "a loop cannot advance an iterator through a shared reference; use `&mut`",
                        );
                        return Ok(self.poison_value(e));
                    }
                    sr
                } else {
                    self.cursor_ref(sr, st_i, src)
                };
                (cursor, referent, direct.unwrap_or(Ty::POISON))
            }
            // An infer-typed source, such as an open numeric literal, goes
            // through the general `Iterable` call below: the solver waits
            // while the literal is open, and reports `unsatisfied-trait-bound`
            // when nothing fixes it to an iterable type.
            // Every std range is `Iterable[T] for Range[T]` (and `RangeFrom`).
            TyData::Adt(AdtId::Declared(def), args)
                if def == self.cx.names.known.range || def == self.cx.names.known.range_from =>
            {
                let et = pool.list_items(args).first().copied().unwrap_or(Ty::POISON);
                let iterable = self.cx.names.known.iterable;
                let tref = hd_types::solver::TraitRef {
                    trait_: iterable,
                    self_ty: st_i,
                    args: pool.list(&[et]),
                };
                // The element is often a literal still open here: its
                // impl is chosen when the loop's uses fix it. A float
                // literal's range has no impl whatever type it takes
                // (`flow.for.range.float`), so it is required now.
                let open = pool.has_infer(self.infer.resolve(pool, et));
                if (!open || self.float_like(self.infer.resolve(pool, et)))
                    && self.require_ref(tref, src)?.is_none()
                {
                    return Ok(self.poison_value(e));
                }
                let method = self.cx.names.member(iterable, PathKind::Member, "iter");
                // The one impl over every integer type names the std
                // cursor, so its type is known before the element type is
                // (`flow.for.range.cursor`).
                let cursor = if def == self.cx.names.known.range {
                    self.cx.names.known.range_iter
                } else {
                    self.cx.names.known.range_from_iter
                };
                let it_t = pool.intern_ty(&TyData::Adt(AdtId::Declared(cursor), pool.list(&[et])));
                let c = hd_tir::ir::Callee::TraitMethod {
                    trait_: iterable,
                    method,
                    self_ty: st_i,
                    targs: pool.list(&[et]),
                    choice: (hd_tir::ir::ChoiceKind::Builtin, 0),
                };
                let r = self
                    .b
                    .call(&c, &[sr], hd_tir::ir::Providers::None, it_t, src.index());
                (self.cursor_ref(r, it_t, src), it_t, et)
            }
            // `flow.for.iterable.cursor`: `iter` gives the type's own
            // cursor, `Self::IntoIter`, which the loop owns as a writable
            // copy and advances with no trait value.
            _ => {
                let iterable = self.cx.names.known.iterable;
                let (r, t, args) = self.trait_call_inferred(iterable, "iter", sr, st, &[], src)?;
                let t = self.normalize_deep(t)?;
                let t = self.resolved(self.infer.resolve(pool, t));
                // A source already reported, or one with no `Iterable`
                // impl, whose bound reported it.
                if pool.has_poison(t) || pool.has_poison(self.infer.resolve(pool, st)) {
                    return Ok(self.poison_value(e));
                }
                // `Iterable[T]::IntoIter` is bounded by `Iterator[T]`
                // (`flow.for.iterable.noncopy-cursor`); header checking
                // validates that bound, so its item is this call's `T`.
                let item = pool.list_items(args)[0];
                (self.cursor_ref(r, t, src), t, item)
            }
        };
        let it_ref = self.b.ty_of(it);
        let it_sym = self.cx.names.syms.intern("$iter");
        let itl = self
            .b
            .local(it_ref, it_sym, hd_tir::ir::local_flags::ASSIGNED, e.index());
        self.set_local(itl, it, e.index());
        let lp = self.b.open_loop();
        let lb = self.b.open_block();
        let cur = self.b.get(itl, it_ref, e.index());
        if matches!(pool.get(self.resolved(it_ty)), TyData::TraitValue { .. }) {
            self.dyn_recv = Some((true, e.index()));
        }
        let (next, nt) = self.method_on(
            cur,
            it_ty,
            "next",
            &crate::call::Args::empty(),
            (e, false),
            None,
        )?;
        let _ = nt;
        let opt = self.optional(item_ty);
        let result = els.map(|(_, t)| t);
        self.loops.push((lp, result));
        self.scopes.push(HashMap::default());
        let (binds, arm0) = self.loop_arm(pat, item_ty, e.index(), body)?;
        self.scopes.pop();
        self.loops.pop();
        let bb = self.b.open_block();
        self.loop_exit(lp, els, e.index(), true)?;
        let arm1 = self.b.close_block(bb, None, Ty::VOID, e.index());
        // Decision: `.Some(p)` to arm 0, `.None` to arm 1.
        let rows = [crate::pat::Row::some(pat, binds), crate::pat::Row::rest()];
        self.loop_match(&rows, (next, opt), &[arm0, arm1], e.index())?;
        let lbody = self.b.close_block(lb, None, Ty::VOID, e.index());
        let ty = result.unwrap_or(Ty::VOID);
        Ok((self.b.close_loop(lp, lbody, ty, e.index()), ty))
    }

    /// The loop's own writable copy of cursor `v` of type `t`, and a local
    /// `&mut` to it, as `for p in &mut it` advances `it`: its `next`
    /// results keep the origins the cursor holds (`ref.dep.call`).
    fn cursor_ref(&mut self, v: Ref, t: Ty, n: NodeRef<'_>) -> Ref {
        self.object_ref(v, t, (true, false), n).0
    }

    /// Gives each open literal variable in `t` its default type; whether
    /// there was one.
    fn default_open_literals(&mut self, t: Ty) -> bool {
        let pool = self.pool();
        let t = self.infer.resolve(pool, t);
        if !pool.has_infer(t) {
            return false;
        }
        let parts: Vec<Ty> = match pool.get(t) {
            TyData::Infer(_) => {
                return match self
                    .infer
                    .kind_of(pool, t)
                    .and_then(VarKind::literal_default)
                {
                    Some(d) => {
                        let k = self.infer.kind_of(pool, t).unwrap_or(VarKind::General);
                        self.note_fallback(t, k);
                        self.infer.unify(pool, t, d).is_ok()
                    }
                    None => false,
                };
            }
            TyData::Adt(AdtId::Product { .. }, _)
                if let Some((elems, _)) = pool.product_parts(t) =>
            {
                elems.to_vec()
            }
            TyData::Adt(_, args) => pool.list_items(args).to_vec(),
            TyData::Ref { inner: i, .. } => vec![i],
            _ => vec![],
        };
        let mut any = false;
        for p in parts {
            any |= self.default_open_literals(p);
        }
        any
    }

    /// Probes the cursor trait without reporting when the source is an
    /// iterable instead; a successful answer fixes its item type.
    fn iterator_item(&mut self, ty: Ty) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let ty = self.resolved(self.infer.resolve(pool, ty));
        if matches!(
            pool.get(ty),
            TyData::Infer(_) | TyData::Poison | TyData::Never
        ) {
            return Ok(None);
        }
        if let TyData::TraitValue { def, args, .. } = pool.get(ty)
            && def == self.cx.names.known.iterator
        {
            return Ok(pool.list_items(args).first().copied());
        }
        let snap = self.infer.snapshot();
        let item = self.infer.fresh(pool, VarKind::General);
        let goal = TraitRef {
            trait_: self.cx.names.known.iterator,
            self_ty: ty,
            args: pool.list(&[item]),
        };
        if let Answer::Holds { learned, .. } = self.solve(goal)? {
            for (v, t) in learned {
                let var = pool.intern_ty(&TyData::Infer(v));
                let _ = self.infer.unify(pool, var, t);
            }
            Ok(Some(self.infer.resolve(pool, item)))
        } else {
            self.infer.rollback(snap);
            Ok(None)
        }
    }

    /// `ListReserve` of the list in local `acc`: room for `count` more
    /// elements.
    fn reserve_room(
        &mut self,
        (acc, at_ty): (hd_base::LocalId, Ty),
        count: Ref,
        at: hd_base::NodeIdx,
    ) -> Ref {
        let a = self.b.get(acc, at_ty, at);
        let rec = self.b.refs_record(&[a, count]);
        self.b.emit(
            Tag::Intrinsic,
            IntrinsicOp::ListReserve as u32,
            rec,
            Ty::VOID,
            at,
        )
    }

    /// A comprehension's loop as one fill when its element allows
    /// ([`Self::fills`]): `count` rounds reserve room once, and the element,
    /// computed once, is stored `count` times by `ListFill`, which stores
    /// the length once. The round count goes in a local the element's
    /// `ListFill` reads ([`Self::clauses`]). The pattern `pat` of item
    /// type `et` is still declared, for its diagnostics; the element names
    /// none of its locals, so nothing binds them.
    ///
    /// The syntax only proposes: the fill is a trial the element's own
    /// instructions decide ([`Self::inert_since`]), since a data literal's
    /// field defaults and a variant's parameter defaults run code the
    /// syntax does not show. A trial that reports a diagnostic or whose
    /// element runs code rolls back, `None`, and the caller writes the
    /// loop, which checks the element as any loop body.
    fn fill_rounds(
        &mut self,
        (pat, et): (NodeRef<'_>, Ty),
        acc: (hd_base::LocalId, Ty),
        count: Ref,
        at: hd_base::NodeIdx,
        body: &mut dyn FnMut(&mut Self) -> StageResult<()>,
    ) -> StageResult<Option<(Ref, Ty)>> {
        let trial = self.checkpoint();
        let us = Ty::prim(Prim::Usize);
        let sym = self.cx.names.syms.intern("$rounds");
        let rounds = self.b.local(us, sym, hd_tir::ir::local_flags::ASSIGNED, at);
        self.set_local(rounds, count, at);
        let n = self.b.get(rounds, us, at);
        let r = self.reserve_room(acc, n, at);
        self.scopes.push(HashMap::default());
        let declared = self.declare_pattern(pat, et, &mut Vec::new());
        let element = self.b.body().len();
        self.fill_count = Some(rounds);
        let done = declared.and_then(|()| body(self));
        self.fill_count = None;
        self.scopes.pop();
        if done.is_ok() && !self.reported_since(&trial) && self.inert_since(element) {
            self.commit(trial);
            return Ok(Some((r, Ty::VOID)));
        }
        self.rollback(trial);
        done.map(|()| None)
    }

    /// Whether the instructions from `from` on, a fill's element and its
    /// `ListFill`, only read, build values and coerce, so computing the
    /// element once, or for no round, is the same as once a round: no
    /// call (a field default's `DefaultCall` too), no operator, which may
    /// trap (a negated literal is a constant), no element read, which
    /// tests its index, no control flow.
    fn inert_since(&self, from: usize) -> bool {
        let b = self.b.body();
        (from..b.len()).all(|i| match b.tags[i] {
            Tag::Read => b.decode_place(b.data[i][0]).is_some_and(|p| {
                !p.proj
                    .iter()
                    .any(|s| matches!(s, hd_tir::ir::Proj::Elem(_)))
            }),
            Tag::NewStruct | Tag::NewTuple | Tag::NewVariant | Tag::Coerce => true,
            Tag::Intrinsic => IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::ListFill),
            _ => false,
        })
    }

    /// The number of rounds of a range loop over `cur..end` (`..=` when
    /// `incl` holds), as a `usize`, for an element type of at most 32
    /// bits: computed in `i64`, where no step overflows. A range of
    /// unsigned literals whose type is still open counts here, from its
    /// constants. A 64-bit element type, or another open one, gives none.
    fn range_count(
        &mut self,
        (sr, cur_l, end_l, inc_l): (Ref, hd_base::LocalId, hd_base::LocalId, hd_base::LocalId),
        et: Ty,
        exclusive: bool,
        at: hd_base::NodeIdx,
    ) -> Option<Ref> {
        use Prim as P;
        let pool = self.pool();
        let et_r = self.infer.resolve(pool, et);
        let narrow = matches!(
            pool.get(et_r),
            TyData::Prim(P::I8 | P::I16 | P::I32 | P::U8 | P::U16 | P::U32 | P::Usize)
        );
        if !narrow {
            if !matches!(pool.get(et_r), TyData::Infer(_))
                || self.infer.kind_of(pool, et_r) != Some(VarKind::IntLit)
            {
                return None;
            }
            let b = self.b.body_mut();
            let i = sr.as_inst()?.0 as usize;
            if b.tags[i] != Tag::NewStruct {
                return None;
            }
            let fields = b.record(b.data[i][1]).to_vec();
            let value = |f: usize| {
                let r = Ref(*fields.get(f)?);
                (r.0 != NONE && r.as_inst().is_none())
                    .then(|| b.consts[(r.0 & !Ref::CONST_BIT) as usize].1)
            };
            let (start, end, inclusive) = (value(0)?, value(1)?, value(2)?);
            let count = end
                .checked_add(u64::from(inclusive != 0))?
                .saturating_sub(start);
            let count = u32::try_from(count).ok()?;
            return Some(self.b.const_value(Ty::prim(P::Usize), u64::from(count)));
        }
        let (wide, us) = (Ty::prim(P::I64), Ty::prim(P::Usize));
        let conv = PrimOp::Conv as u32;
        // `0..e` of an unsigned type runs `e` rounds: the count is the end
        // itself, which a later test `j < e` names, so the length bound a
        // fill or the pushes give compares with it (`hd_opt`'s
        // `prove::lengths`).
        let from_zero = sr.as_inst().is_some_and(|i| {
            let b = self.b.body_mut();
            b.tags[i.0 as usize] == Tag::NewStruct
                && b.record(b.data[i.0 as usize][1])
                    .first()
                    .copied()
                    .filter(|r| *r != NONE && Ref(*r).as_inst().is_none())
                    .is_some_and(|r| b.consts[(r & !Ref::CONST_BIT) as usize].1 == 0)
        });
        if exclusive
            && from_zero
            && matches!(
                pool.get(et_r),
                TyData::Prim(P::U8 | P::U16 | P::U32 | P::Usize)
            )
        {
            let d = self.b.get(end_l, et, at);
            return Some(if et_r == us {
                d
            } else {
                self.b.prim(conv, &[d], us, at)
            });
        }
        let c = self.b.get(cur_l, et, at);
        let start = self.b.prim(conv, &[c], wide, at);
        let d = self.b.get(end_l, et, at);
        let end = self.b.prim(conv, &[d], wide, at);
        // An inclusive range's end is one past its bound.
        let end = if exclusive {
            end
        } else {
            let tb = self.b.open_block();
            let one = self.b.const_value(wide, 1);
            let past = self.b.prim(PrimOp::Add as u32, &[end, one], wide, at);
            let then = self.b.close_block(tb, Some(past), wide, at);
            let eb = self.b.open_block();
            let els = self.b.close_block(eb, Some(end), wide, at);
            let incv = self.b.get(inc_l, Ty::BOOL, at);
            let rec = self.b.refs_record(&[then, els]);
            self.b.emit(Tag::If, incv.0, rec, wide, at)
        };
        let some = self.b.prim(PrimOp::Lt as u32, &[start, end], Ty::BOOL, at);
        let tb = self.b.open_block();
        let span = self.b.prim(PrimOp::Sub as u32, &[end, start], wide, at);
        let span = self.b.prim(conv, &[span], us, at);
        let then = self.b.close_block(tb, Some(span), us, at);
        let eb = self.b.open_block();
        let zero = self.b.const_value(us, 0);
        let els = self.b.close_block(eb, Some(zero), us, at);
        let rec = self.b.refs_record(&[then, els]);
        Some(self.b.emit(Tag::If, some.0, rec, us, at))
    }

    /// A `for` over a numeric `Range` as a counting loop (lowering-catalog
    /// "for over a range"): no iterator value. Each round tests
    /// `cur < end | (inclusive & cur == end)`, binds the item, then
    /// advances before the body runs, so `continue` needs no step of its
    /// own. A literal exclusive range uses only the less-than test and
    /// increments directly. Other ranges reuse that test when advancing.
    /// At the inclusive end it adds nothing and clears `inclusive`, with
    /// one branch per round.
    fn range_loop(
        &mut self,
        pat: NodeRef<'_>,
        (sr, et): (Ref, Ty),
        (loop_else, reserve): LoopEnds,
        e: NodeRef<'_>,
        body: &mut dyn FnMut(&mut Self) -> StageResult<()>,
    ) -> StageResult<(Ref, Ty)> {
        use hd_tir::ir::local_flags::ASSIGNED;
        // A literal exclusive range cannot reach its end in the body.
        // Its one top-of-loop comparison proves that incrementing fits.
        let exclusive = sr.as_inst().is_some_and(|i| {
            let b = self.b.body_mut();
            if b.tags[i.0 as usize] != Tag::NewStruct {
                return false;
            }
            b.record(b.data[i.0 as usize][1])
                .get(2)
                .copied()
                .filter(|r| *r != NONE && Ref(*r).as_inst().is_none())
                .is_some_and(|r| b.consts[(r & !Ref::CONST_BIT) as usize].1 == 0)
        });
        let result = loop_else.map(|(_, t)| t);
        let at = e.index();
        let sym = |me: &Self, s: &str| me.cx.names.syms.intern(s);
        let (cur_s, end_s, inc_s) = (sym(self, "$cur"), sym(self, "$end"), sym(self, "$incl"));
        let cur_l = self.b.local(et, cur_s, ASSIGNED, at);
        let end_l = self.b.local(et, end_s, ASSIGNED, at);
        let inc_l = self.b.local(Ty::BOOL, inc_s, ASSIGNED, at);
        let start = self.b.field(sr, 0, et, at);
        self.set_local(cur_l, start, at);
        let end = self.b.field(sr, 1, et, at);
        self.set_local(end_l, end, at);
        let inc = self.b.field(sr, 2, Ty::BOOL, at);
        self.set_local(inc_l, inc, at);
        if let Some((acc, fill)) = reserve
            && let Some(count) = self.range_count((sr, cur_l, end_l, inc_l), et, exclusive, at)
        {
            if fill && let Some(done) = self.fill_rounds((pat, et), acc, count, at, body)? {
                return Ok(done);
            }
            self.reserve_room(acc, count, at);
        }
        let lt = PrimOp::Lt as u32;
        let lp = self.b.open_loop();
        let lb = self.b.open_block();
        // The test.
        let (c, d) = (self.b.get(cur_l, et, at), self.b.get(end_l, et, at));
        let below = self.b.prim(lt, &[c, d], Ty::BOOL, at);
        let go = if exclusive {
            below
        } else {
            // One branch per round: the terms are plain comparisons, so
            // neither needs a jump of its own.
            let incv = self.b.get(inc_l, Ty::BOOL, at);
            let (c, d) = (self.b.get(cur_l, et, at), self.b.get(end_l, et, at));
            let at_end = self.b.prim(PrimOp::Eq as u32, &[c, d], Ty::BOOL, at);
            let last = self
                .b
                .prim(PrimOp::BitAnd as u32, &[incv, at_end], Ty::BOOL, at);
            self.b
                .prim(PrimOp::BitOr as u32, &[below, last], Ty::BOOL, at)
        };
        // The round: bind, advance, then the body.
        let tb = self.b.open_block();
        self.loops.push((lp, result));
        self.scopes.push(HashMap::default());
        let item = self.b.get(cur_l, et, at);
        let mut binds = Vec::new();
        self.declare_pattern(pat, et, &mut binds)?;
        for (_, l) in &binds {
            self.set_local(*l, item, at);
        }
        let c = self.b.get(cur_l, et, at);
        // At the inclusive end `below` adds nothing and clears `inclusive`,
        // so `0..=255u8` cannot overflow.
        let step = if exclusive {
            self.b.const_value(et, 1)
        } else {
            let incv = self.b.get(inc_l, Ty::BOOL, at);
            let more = self
                .b
                .prim(PrimOp::BitAnd as u32, &[incv, below], Ty::BOOL, at);
            self.set_local(inc_l, more, at);
            self.b.prim(PrimOp::Conv as u32, &[below], et, at)
        };
        let next = self.b.prim(PrimOp::Add as u32, &[c, step], et, at);
        self.set_local(cur_l, next, at);
        body(self)?;
        self.loop_tail((lp, lb, tb), go, loop_else, at)
    }

    /// The slot-entry operation for the fixed key/value pair a map loop yields.
    pub(crate) fn map_loop_entry(&self, item_ty: Ty) -> StageResult<IntrinsicOp> {
        let pool = self.pool();
        let TyData::Adt(AdtId::Product { rest: false }, elems) = pool.get(item_ty) else {
            return Err(invalid_map_loop_item());
        };
        let [_, value] = pool.list_items(elems) else {
            return Err(invalid_map_loop_item());
        };
        Ok(if self.ref_of(*value).is_some_and(|(_, mutable)| mutable) {
            IntrinsicOp::MapSlotEntryMut
        } else {
            IntrinsicOp::MapSlotEntry
        })
    }

    /// A `for` over a built-in `List` or `Map` as a counted loop
    /// (lowering-catalog "Loops"): no iterator value. The loop iterates a
    /// snapshot of the collection as it was when the loop began
    /// (`flow.for.snapshot`): `$coll` holds the source value, a copy of a
    /// place's collection sharing its buffer, which a change to the place
    /// during the loop copies first. Each round reads the next element or
    /// live entry, advances, and binds it.
    pub(crate) fn collection_loop(
        &mut self,
        pat: NodeRef<'_>,
        (sr, st, item_ty, map): (Ref, Ty, Ty, bool),
        (loop_else, reserve): LoopEnds,
        e: NodeRef<'_>,
        body: &mut dyn FnMut(&mut Self) -> StageResult<()>,
    ) -> StageResult<(Ref, Ty)> {
        use hd_tir::ir::local_flags::ASSIGNED;
        let map_entry = if map {
            Some(self.map_loop_entry(item_ty)?)
        } else {
            None
        };
        let result = loop_else.map(|(_, t)| t);
        let at = e.index();
        let us = Ty::prim(Prim::Usize);
        let intr = |me: &mut Self, op: IntrinsicOp, args: &[Ref], t: Ty| {
            let rec = me.b.refs_record(args);
            me.b.emit(Tag::Intrinsic, op as u32, rec, t, at)
        };
        let sym = |me: &Self, s: &str| me.cx.names.syms.intern(s);
        let (src_s, len_s, pos_s, end_s) = (
            sym(self, "$coll"),
            sym(self, "$len"),
            sym(self, "$pos"),
            sym(self, "$end"),
        );
        // An ordinary stored value: the ownership passes lend it when
        // nothing in the loop can change the place, and move it at the
        // place's last use.
        let src_l = self.b.local(st, src_s, ASSIGNED, at);
        self.set_local(src_l, sr, at);
        let collection = |me: &mut Self| {
            let value = me.b.get(src_l, st, at);
            if me.ref_of(st).is_some() {
                me.emit_deref(value, st, at).0
            } else {
                value
            }
        };
        let len_l = self.b.local(us, len_s, ASSIGNED, at);
        let pos_l = self.b.local(us, pos_s, ASSIGNED, at);
        let end_l = self.b.local(us, end_s, ASSIGNED, at);
        let c = collection(self);
        let len_op = if map {
            IntrinsicOp::MapLen
        } else {
            IntrinsicOp::ListLen
        };
        let n = intr(self, len_op, &[c], us);
        self.set_local(len_l, n, at);
        if let Some((acc, fill)) = reserve {
            let count = self.b.get(len_l, us, at);
            if fill && let Some(done) = self.fill_rounds((pat, item_ty), acc, count, at, body)? {
                return Ok(done);
            }
            self.reserve_room(acc, count, at);
        }
        // A map's loop visits the slots written when it began; a list's,
        // its captured length.
        let end = if map {
            let c = collection(self);
            intr(self, IntrinsicOp::MapSlots, &[c], us)
        } else {
            self.b.get(len_l, us, at)
        };
        self.set_local(end_l, end, at);
        let zero = self.b.const_value(us, 0);
        self.set_local(pos_l, zero, at);
        let lp = self.b.open_loop();
        let lb = self.b.open_block();
        if map {
            let (c, p, d) = (
                collection(self),
                self.b.get(pos_l, us, at),
                self.b.get(end_l, us, at),
            );
            let next = intr(self, IntrinsicOp::MapSlotNext, &[c, p, d], us);
            self.set_local(pos_l, next, at);
        }
        let (p, d) = (self.b.get(pos_l, us, at), self.b.get(end_l, us, at));
        let go = self.b.prim(PrimOp::Lt as u32, &[p, d], Ty::BOOL, at);
        // The round: read, advance, then bind and run the body.
        let tb = self.b.open_block();
        self.loops.push((lp, result));
        self.scopes.push(HashMap::default());
        let (c, p) = (collection(self), self.b.get(pos_l, us, at));
        // A map's live entry, or a list's element place `[%c [%p]]`.
        let item = if let Some(op) = map_entry {
            let record = self.b.refs_record(&[c, p]);
            self.b
                .emit(Tag::Intrinsic, op as u32, record, item_ty, pat.index())
        } else {
            self.b.element(c, p, item_ty, at)
        };
        let p = self.b.get(pos_l, us, at);
        self.step_pos(pos_l, p, at);
        let (binds, arm) = self.loop_arm(pat, item_ty, at, body)?;
        let rows = [crate::pat::Row::arm0(pat, binds)];
        self.loop_match(&rows, (item, item_ty), &[arm], at)?;
        self.loop_tail((lp, lb, tb), go, loop_else, at)
    }

    /// `_` in a pipe step: the piped value.
    fn placeholder_value(&mut self, n: NodeRef<'_>) -> (Ref, Ty) {
        if let Some(v) = self.placeholder.take() {
            return v;
        }
        self.err(
            Code::PlaceholderOutsidePipe,
            n,
            "`_` stands for a pipe's value only in its step",
        );
        self.poison_value(n)
    }

    /// `a |> f(_, b)`: `a` first, then the step with `a` in the
    /// placeholder's slot (`crates/hd_tir/DESIGN.md` "What The Checker Desugars").
    /// Whether the pipe step holds an indented suite: a `Block` starting
    /// on its own line (`expr.pipe.single-line`). Only blanks lie
    /// between such a block and its line break. A nested pipe's step
    /// belongs to that pipe, so only its left side is searched.
    fn pipe_step_suite(&self, step: NodeRef<'_>) -> bool {
        if step.kind() == SyntaxKind::Block {
            let span = self.cx.src.span(step);
            let bytes = self.cx.src.text.as_bytes();
            let mut start = usize::try_from(span.lo).unwrap_or(0).min(bytes.len());
            while start > 0 && matches!(bytes[start - 1], b' ' | b'\t' | b'\r') {
                start -= 1;
            }
            if start > 0 && bytes[start - 1] == b'\n' {
                return true;
            }
        }
        let mut kids = step.children();
        if step.kind() == SyntaxKind::PipeExpr {
            return kids.next().is_some_and(|lhs| self.pipe_step_suite(lhs));
        }
        kids.any(|child| self.pipe_step_suite(child))
    }

    fn pipe(
        &mut self,
        lhs: NodeRef<'_>,
        step: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        if self.pipe_step_suite(step) {
            self.err(
                Code::MultiLinePipeStep,
                step,
                "a pipe step must not contain an indented suite",
            );
            return Ok(self.poison_value(step));
        }
        let v = self.expr(lhs, None)?;
        if is_bare_path(step) {
            // `expr.pipe.bare.call`: `value |> path` is the call
            // `path(value)`, the value already evaluated.
            let mut args = crate::call::Args::empty();
            args.positional.push(lhs);
            let saved = self.pipe_arg.replace((lhs.index(), v));
            let saved_bare = std::mem::replace(&mut self.bare_step, true);
            let r = self.call_args(step, step, &args, want);
            self.bare_step = saved_bare;
            self.pipe_arg = saved;
            return r;
        }
        let (mut own, mut closed) = (Vec::new(), Vec::new());
        step_slots(step, false, &mut own, &mut closed);
        let mut rejected = false;
        for slot in &closed {
            self.err(
                Code::PipePlaceholderInClosure,
                *slot,
                "a closure cannot use the pipe's `_`; bind the value first",
            );
            rejected = true;
        }
        if let Some(second) = own.get(1) {
            self.err(
                Code::DuplicatePipePlaceholder,
                *second,
                "a pipe step takes exactly one `_`",
            );
            rejected = true;
        }
        if rejected {
            return Ok(self.poison_value(step));
        }
        if own.is_empty() {
            // `expr.pipe.bare.needs-placeholder`: not a bare step, no `_`.
            self.err(
                Code::PipeStepNeedsPlaceholder,
                step,
                "write `_` where the piped value goes",
            );
            // A call with no argument has one place for it: `f()` is `f(_)`.
            if step.kind() == SyntaxKind::CallExpr
                && let Some(list) = Src::child(step, SyntaxKind::ArgumentList)
                && list.children().next().is_none()
            {
                let at = self.cx.src.token_span(list.last_token()).lo;
                self.insert_fix("pass the piped value as `_`", at, "_");
            }
            return Ok((Ref(NONE), Ty::POISON));
        }
        let saved = self.placeholder.replace(v);
        let r = self.expr(step, want);
        let unused = self.placeholder.take().is_some();
        self.placeholder = saved;
        if unused {
            self.err(
                Code::PipeStepNeedsPlaceholder,
                step,
                "write `_` where the piped value goes",
            );
        }
        r
    }

    /// `[for p in xs if c => e]` and `{for p in xs => k: v}`: an empty
    /// list or map, the clauses' loops and tests, a push or an insert.
    fn comprehension(
        &mut self,
        n: NodeRef<'_>,
        clauses: &[NodeRef<'_>],
        element: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let is_map = self.cx.src.tkind(self.cx.src.first(n)) == Some(TokenKind::LBrace);
        let want = want.map(|w| self.resolved(w));
        let (def, args) = if is_map {
            let map = self.cx.names.known.map;
            let a = match want.map(|w| pool.get(w)) {
                Some(TyData::Adt(AdtId::Declared(def), args)) if def == map => {
                    pool.list_items(args).to_vec()
                }
                _ => vec![
                    self.infer.fresh(pool, VarKind::General),
                    self.infer.fresh(pool, VarKind::General),
                ],
            };
            (map, a)
        } else {
            let list = self.cx.names.known.list;
            let a = match want.map(|w| pool.get(w)) {
                Some(TyData::Adt(AdtId::Declared(def), args)) if def == list => {
                    pool.list_items(args).to_vec()
                }
                _ => vec![self.infer.fresh(pool, VarKind::General)],
            };
            (list, a)
        };
        self.row_argument_vars(def, &args, n);
        let t = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&args)));
        let mt = t;
        let acc_sym = self.cx.names.syms.intern("$acc");
        let acc = self
            .b
            .local(mt, acc_sym, hd_tir::ir::local_flags::ASSIGNED, n.index());
        let empty = self.b.refs_record(&[]);
        let tag = if is_map { Tag::NewMap } else { Tag::NewList };
        let fresh = self.b.emit(tag, NONE, empty, mt, n.index());
        self.set_local(acc, fresh, n.index());
        // A list comprehension of one `for` and no `if` pushes one element
        // per round: a source whose length is known before the loop, a
        // range or a list, reserves room for all of them once there, and
        // an element that may be the same every round may fill them
        // (`Self::fills`).
        if !is_map
            && let [c] = clauses
            && c.kind() == SyntaxKind::ComprehensionFor
        {
            let [pat, _] = c.parts();
            self.reserve_into = Some(((acc, mt), self.fills(pat, element)));
        }
        self.scopes.push(HashMap::default());
        let r = self.clauses(clauses, element, (acc, mt), &args, n);
        self.scopes.pop();
        r?;
        let v = self.b.get(acc, mt, n.index());
        Ok((self.retype(v, t, n.index()), t))
    }

    fn clauses(
        &mut self,
        clauses: &[NodeRef<'_>],
        last: NodeRef<'_>,
        acc: (hd_base::LocalId, Ty),
        args: &[Ty],
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let Some((c, rest)) = clauses.split_first() else {
            // The element: a push, or a map insert.
            let a = self.b.get(acc.0, acc.1, n.index());
            if last.kind() == SyntaxKind::MapEntry {
                let [k, v] = last.parts();
                let (kr, kt) = self.stored_expr(k, Some(args[0]), "as this map key")?;
                let kr = self.coerce(kr, kt, args[0], k, "map key", ExpectPosition::General);
                let (vr, vt) = self.stored_expr(v, Some(args[1]), "as this map value")?;
                let vr = self.coerce(vr, vt, args[1], v, "map value", ExpectPosition::General);
                let rec = self.b.refs_record(&[a, kr, vr]);
                self.b.emit(
                    Tag::Intrinsic,
                    IntrinsicOp::MapSet as u32,
                    rec,
                    Ty::VOID,
                    n.index(),
                );
            } else {
                let (r, t) = self.stored_expr(last, Some(args[0]), "in this list")?;
                let r = self.coerce(r, t, args[0], last, "element", ExpectPosition::General);
                let (op, rec) = match self.fill_count.take() {
                    Some(rounds) => {
                        let count = self.b.get(rounds, Ty::prim(Prim::Usize), n.index());
                        (IntrinsicOp::ListFill, self.b.refs_record(&[a, r, count]))
                    }
                    None => (IntrinsicOp::ListPush, self.b.refs_record(&[a, r])),
                };
                self.b
                    .emit(Tag::Intrinsic, op as u32, rec, Ty::VOID, n.index());
            }
            return Ok(());
        };
        if c.kind() == SyntaxKind::ComprehensionFor {
            let [pat, src] = c.parts();
            self.iterate(pat, src, *c, &mut |me: &mut Self| {
                me.clauses(rest, last, acc, args, n)
            })?;
        } else {
            // A `ComprehensionIf`, the parser's one other clause.
            let [cond] = c.parts();
            let (cr, ct) = self.expr(cond, Some(Ty::BOOL))?;
            self.expect_ty(ct, Ty::BOOL, cond, "condition", ExpectPosition::General);
            let tb = self.b.open_block();
            self.clauses(rest, last, acc, args, n)?;
            let then = self.b.close_block(tb, None, Ty::VOID, c.index());
            let rec = self.b.refs_record(&[then, Ref(NONE)]);
            self.b.emit(Tag::If, cr.0, rec, Ty::VOID, c.index());
        }
        Ok(())
    }

    /// Whether a comprehension over pattern `pat` may try to compute
    /// `element` once and store it every round (`ListFill`): it names
    /// nothing `pat` binds, so every round's value is the same, and it is
    /// built only of literals, plain strings, names, paths, parentheses,
    /// tuples, data and variant literals, and a negated literal, so that
    /// computing it likely calls no code, cannot panic and has no effect.
    /// Then computing it once, or for no round, is not observable, and,
    /// values being copies, neither is the rounds sharing one. Any other
    /// element, such as an operator a type may overload, a call or an
    /// index, keeps the loop without a trial. The element's instructions
    /// decide ([`Self::fill_rounds`]); this filter, like Go's
    /// `isStaticCompositeLiteral`, keeps trials to the elements that
    /// likely pass, in O(the element's nodes and tokens).
    fn fills(&self, pat: NodeRef<'_>, element: NodeRef<'_>) -> bool {
        let src = &self.cx.src;
        let names: Vec<&str> = src
            .tokens(pat)
            .filter(|&t| matches!(src.tkind(t), Some(TokenKind::Ident | TokenKind::RawIdent)))
            .map(|t| src.text(t))
            .collect();
        let invariant = src.tokens(element).all(|t| {
            !matches!(src.tkind(t), Some(TokenKind::Ident | TokenKind::RawIdent))
                || !names.contains(&src.text(t))
        });
        invariant
            && matches!(
                pat.kind(),
                SyntaxKind::BindingPattern | SyntaxKind::WildcardPattern
            )
            && Self::inert(element)
    }

    /// Whether expression `e`'s syntax shows no call but a variant's, no
    /// operator but a negated literal, no index and no interpolation
    /// ([`Self::fills`]).
    fn inert(e: NodeRef<'_>) -> bool {
        match e.kind() {
            SyntaxKind::LiteralExpr
            | SyntaxKind::NameExpr
            | SyntaxKind::PathExpr
            | SyntaxKind::VariantExpr => e.children().all(|c| c.kind().is_type()),
            SyntaxKind::StringExpr => e.children().next().is_none(),
            SyntaxKind::ParenExpr | SyntaxKind::TupleExpr | SyntaxKind::DataExpr => {
                e.children().all(|c| c.kind().is_type() || Self::inert(c))
            }
            SyntaxKind::DataFieldInit => e.children().all(Self::inert),
            // `.Some(x)`: a variant built of inert parts.
            SyntaxKind::CallExpr => {
                let mut parts = e.children();
                parts
                    .next()
                    .is_some_and(|f| f.kind() == SyntaxKind::VariantExpr && Self::inert(f))
                    && parts.all(|a| {
                        a.kind() == SyntaxKind::ArgumentList
                            && a.children().all(Self::inert_argument)
                    })
            }
            SyntaxKind::UnaryExpr => e.children().all(|c| c.kind() == SyntaxKind::LiteralExpr),
            _ => false,
        }
    }

    fn inert_argument(a: NodeRef<'_>) -> bool {
        match a.kind() {
            SyntaxKind::Argument | SyntaxKind::NamedArgument => a.children().all(Self::inert),
            _ => Self::inert(a),
        }
    }

    /// `fn(params) -> R: body`: a sub-body with its captures. It has a type
    /// of its own unless a type is expected (`fn.closure.own-type`): nothing,
    /// or a variable nothing has solved yet, as a `let` without an
    /// annotation, a generic result or a generic struct's field leave it.
    /// An expected `fn(..)` type keeps that type (`fn.closure.coerce`), and
    /// a bound's signature, which a call argument for a bare `F` expects,
    /// gets its own type at the call ([`Self::bounded_closure`]).
    /// Cost: one shallow resolve, plus [`Self::closure_type`].
    fn closure(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let parts = self.closure_parts(n);
        let (r, t) = self.closure_of(n, &parts, want)?;
        Ok((r, self.own_closure_type(r, t, want)))
    }

    /// The type of closure literal `r` of signature `t` where `want` is
    /// expected: its own where nothing fixes one, or where another
    /// closure's type is expected, which then reports the two
    /// (`fn.closure.own-type`, `fn.closure.type.distinct`).
    pub(crate) fn own_closure_type(&mut self, r: Ref, t: Ty, want: Option<Ty>) -> Ty {
        let pool = self.pool();
        if want.is_none_or(|w| {
            let w = self.infer.shallow(pool, w);
            matches!(pool.get(w), TyData::Infer(_) | TyData::Closure { .. })
        }) {
            self.closure_type(r, t, false).unwrap_or(t)
        } else {
            t
        }
    }

    /// The source parts of the `fn(params) -> R: body` expression `n`.
    pub(crate) fn closure_parts<'t>(&self, n: NodeRef<'t>) -> ClosureParts<'t> {
        // `fn(..): e` on one line is a suite too: the parser builds a block.
        let body = n.part(SyntaxKind::Block);
        ClosureParts {
            params: Src::child(n, SyntaxKind::ParameterList),
            ret: n
                .children()
                .find(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow),
            row: Src::child(n, SyntaxKind::RequirementRow),
            body,
            suspends: n
                .direct_token(&self.cx.src.parse.tokens, TokenKind::Bang)
                .is_some(),
            name: None,
            reassignable: false,
            generic: None,
            upto: None,
            form: None,
        }
    }

    /// A trailing block (`fn.trailing.closure`): a zero-argument closure
    /// whose result and row come from `want`, the callee's final
    /// parameter, and which suspends when that parameter does
    /// (`fn.trailing.suspending`, `fn.trailing.suspending.body`).
    pub(crate) fn trailing_closure(
        &mut self,
        block: NodeRef<'_>,
        want: Ty,
        scoped_capture: bool,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let w = self.infer.resolve(pool, want);
        let suspends = match pool.get(self.resolved(w)) {
            TyData::Fn { suspends, .. } => suspends,
            _ => false,
        };
        let parts = ClosureParts {
            params: None,
            ret: None,
            row: None,
            body: block,
            suspends,
            name: None,
            reassignable: false,
            generic: None,
            upto: None,
            form: None,
        };
        let saved = self.local_capture_argument;
        if scoped_capture {
            self.local_capture_argument = Some(block.index());
        }
        let result = self.closure_of(block, &parts, Some(want));
        self.local_capture_argument = saved;
        result
    }

    /// A closure from its parts; `n` is the node its `Closure` names.
    fn closure_of(
        &mut self,
        n: NodeRef<'_>,
        parts: &ClosureParts<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let (r, t, _) = self.closure_with(n, parts, want)?;
        Ok((r, t))
    }

    /// [`Self::closure_of`]; a local function's name (`parts.name`) is a
    /// local of the enclosing scope, bound before the body so the body can
    /// call it (`names.local-fn.visible`), and returned with it. The
    /// caller sets it to the closure.
    pub(crate) fn closure_with(
        &mut self,
        n: NodeRef<'_>,
        parts: &ClosureParts<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty, Option<hd_base::LocalId>)> {
        let pool = self.pool();
        let wanted = want
            .map(|w| self.infer.resolve(pool, w))
            .map(|w| pool.get(w));
        // Expected inputs of an arity not known here give no parameter
        // its type (`fn.type.ctor.inputs`).
        let poisoned = want.is_some_and(|w| self.infer.resolve(pool, w) == Ty::POISON);
        let (wparams, wret, wdeps, wrow) = match wanted {
            Some(TyData::Fn {
                params,
                result,
                inputs,
                deps,
                row,
                ..
            }) => {
                let ps = if inputs == hd_types::Inputs::Tuple {
                    vec![]
                } else {
                    pool.list_items(params).to_vec()
                };
                (ps, Some(result), deps, Some(row))
            }
            _ => (vec![], None, hd_types::FnDeps::NONE, None),
        };
        // `types.lct.sites`: a closure whose result type is inferred joins
        // its final value and `return` operands, and widens in place when
        // an optional one follows plain ones (`join_site`).
        if parts.ret.is_some() {
            return self.closure_body(n, parts, (&wparams, wret, poisoned, wdeps, wrow), None);
        }
        self.join_site(wret, |this, ret| {
            this.closure_body(n, parts, (&wparams, wret, poisoned, wdeps, wrow), Some(ret))
        })
    }

    /// A closure parameter's annotation `tn`, and when it writes a
    /// lifetime in scope, the lifetime each of its local reference slots
    /// writes (`fn.type.lifetime.call.written.closure`), 0 where none, in
    /// [`hd_types::Types::ref_slots`] order. A written lifetime is placed
    /// by the annotation's `&` forms in source order, so an annotation
    /// where that order is not the slots' is not checked yet
    /// (`ref.lifetime.not-yet.body`): one inside a function type, a union,
    /// an opaque type, a projection, a context or rest type, or a type
    /// alias that holds a reference, and one whose `&` forms are not its
    /// slots, as in a trait value's binding. `'static` and a name not in
    /// scope are not checked yet either.
    fn closure_param_annotation(&mut self, tn: NodeRef<'_>) -> StageResult<(Ty, Option<Vec<u16>>)> {
        let toks = &self.cx.src.parse.tokens;
        let nodes = || std::iter::once(tn).chain(tn.descendants());
        let lifetime = |r: NodeRef<'_>| r.direct_token(toks, TokenKind::Lifetime);
        let refs: Vec<NodeRef<'_>> = nodes()
            .filter(|r| r.kind() == SyntaxKind::RefType)
            .collect();
        if !refs.iter().any(|&r| lifetime(r).is_some()) {
            return Ok((self.ty_node(tn)?, None));
        }
        let placeable = nodes().all(|c| match c.kind() {
            SyntaxKind::UnionType
            | SyntaxKind::FunctionType
            | SyntaxKind::ImplType
            | SyntaxKind::ProjectionType
            | SyntaxKind::ContextType
            | SyntaxKind::RestType => false,
            // An alias places what it is given anywhere, so it may hold
            // no reference: `i32` is one.
            SyntaxKind::NamedType => {
                let alias = self.resolve_path(&self.segments(c)).and_then(|d| {
                    match &self.cx.lookup.item(d)?.data {
                        ItemData::Alias { body, .. } => Some(*body),
                        _ => None,
                    }
                });
                alias.is_none_or(|body| {
                    self.pool().ref_slots(body) == 0
                        && !c.descendants().any(|r| r.kind() == SyntaxKind::RefType)
                })
            }
            SyntaxKind::RefType => {
                lifetime(c).is_none() || c.direct_token(toks, TokenKind::Star).is_none()
            }
            _ => true,
        });
        let scope = placeable
            .then(|| self.lifetimes_in_scope(tn.index()))
            .flatten();
        let Some(scope) = scope else {
            return Ok((self.ty_node(tn)?, None));
        };
        let mut lts = Vec::new();
        for &r in &refs {
            if r.direct_token(toks, TokenKind::Star).is_some() {
                continue;
            }
            let Some(l) = lifetime(r) else {
                lts.push(0);
                continue;
            };
            let text = self.cx.src.text(l);
            let Some(k) = scope.iter().position(|s| s == text) else {
                // `'static` and an unknown name are not checked yet here,
                // as in any other body type.
                return Ok((self.ty_node(tn)?, None));
            };
            lts.push(u16::try_from(k + 1).unwrap_or(u16::MAX));
        }
        let before = self.written_lifetimes.replace(scope);
        let t = self.ty_node(tn);
        self.written_lifetimes = before;
        let t = t?;
        if self.pool().ref_slots(t) != lts.len() {
            self.err(
                Code::ReferencesNotYetChecked,
                tn,
                "a lifetime written in this parameter's type is not placed on its references yet",
            );
            return Ok((t, None));
        }
        Ok((t, Some(lts)))
    }

    /// [`Self::closure_with`] from its parameters on: `ret` is the joined
    /// result type, or `None` for the written one.
    fn closure_body(
        &mut self,
        n: NodeRef<'_>,
        parts: &ClosureParts<'_>,
        (wparams, wret, poisoned, wdeps, wrow): (
            &[Ty],
            Option<Ty>,
            bool,
            hd_types::FnDeps,
            Option<hd_types::RowId>,
        ),
        ret: Option<Ty>,
    ) -> StageResult<(Ref, Ty, Option<hd_base::LocalId>)> {
        let pool = self.pool();
        let suspends = parts.suspends;
        let local_base = self.b.body().local_ty.len();
        let mut params = Vec::new();
        let mut ptys = Vec::new();
        // The lifetime each input reference slot writes, when an
        // annotation writes one (`fn.type.lifetime.call.written.closure`). A
        // closure expression's only, bound to a name or not: a local
        // function's lifetimes are not checked yet
        // (`ref.lifetime.not-yet.body`).
        let records =
            n.kind() == SyntaxKind::ClosureExpr && parts.upto.is_none() && parts.generic.is_none();
        let mut written: Option<Vec<u16>> = None;
        let mut slots = 0;
        // The scope that declares the closure's own name, around its
        // parameters' scope.
        let declaring = self.scopes.depth();
        self.scopes.push(HashMap::default());
        if let Some(pl) = parts.params {
            let upto = parts.upto.unwrap_or(usize::MAX);
            for (i, p) in pl
                .children()
                .filter(|c| c.kind() == SyntaxKind::Parameter)
                .enumerate()
            {
                let toks = &self.cx.src.parse.tokens;
                let name = p
                    .name(toks)
                    .map_or_else(|| format!("${i}"), |t| self.cx.src.text(t).to_owned());
                // A default sees the earlier parameters only. The others
                // are named, so an enclosing local of the same name is not
                // read by mistake (`fn.default.later-parameter`).
                if i >= upto {
                    let t = match Src::type_child(p) {
                        Some(tn) => self.ty_node(tn)?,
                        None => Ty::POISON,
                    };
                    let sym = self.cx.names.syms.intern(&name);
                    let l = self.b.local(t, sym, local_flags::NOT_YET, p.index());
                    self.scopes.top_mut().insert(sym, l);
                    continue;
                }
                let t = match Src::type_child(p) {
                    Some(tn) if records => {
                        let (t, lts) = self.closure_param_annotation(tn)?;
                        if let Some(lts) = lts {
                            written.get_or_insert_with(|| vec![0; slots]).extend(lts);
                        }
                        t
                    }
                    Some(tn) => self.ty_node(tn)?,
                    None => {
                        if let Some(t) = wparams.get(i).copied() {
                            t
                        } else {
                            // `fn.closure.needs-annotation`: the poisoned
                            // type keeps the body from reporting more. A
                            // poisoned expectation already has its error.
                            if !poisoned {
                                self.err(
                                    Code::ClosureParameterNeedsAnnotation,
                                    p,
                                    "a closure parameter needs a type annotation here",
                                );
                            }
                            Ty::POISON
                        }
                    }
                };
                let sym = self.cx.names.syms.intern(&name);
                self.check_local_name(sym, p);
                // `names.fn.params.scope`: value parameters have distinct
                // names. A default's closure re-binds the earlier ones.
                if parts.upto.is_none() && self.scopes.top().contains_key(&sym) {
                    let msg = format!("`{name}` names an earlier parameter");
                    self.err(Code::DuplicateBinding, p, &msg);
                }
                self.check_prelude_shadow(sym, p);
                let l = self
                    .b
                    .local(t, sym, hd_tir::ir::local_flags::PARAM, p.index());
                self.scopes.top_mut().insert(sym, l);
                // `fn.param.mut`: a `mut` closure parameter is its own
                // changeable copy.
                if p.direct_token(&self.cx.src.parse.tokens, TokenKind::KwMut)
                    .is_some()
                {
                    self.mut_params.push((l, p.index()));
                    self.mut_locals.push(l);
                }
                params.push(l);
                ptys.push(t);
                slots += pool.ref_slots(t);
                if let Some(w) = &mut written {
                    w.resize(slots, 0);
                }
            }
        }
        if let Some(w) = written {
            self.closure_lifetimes.insert(n.index(), w);
        }
        let written_ret = if let Some(annotation) = parts.ret
            && parts.name.is_some()
            && parts.upto.is_none()
        {
            let borrows = ptys.iter().any(|&t| pool.ref_slots(t) > 0);
            Some(self.local_return_annotation(annotation, n, borrows)?)
        } else {
            None
        };
        let opaque = written_ret.filter(|&ty| pool.has_opaque(ty));
        let strict_before = self.strict_rets.len();
        let occurrences_before = self.opaque_rets.len();
        let ret = if let Some(opaque) = opaque {
            self.open_opaque_return(opaque)
        } else {
            match (ret, written_ret, parts.ret) {
                (Some(r), _, _) => r,
                (None, Some(r), _) => r,
                (None, None, Some(rt)) => self.ty_node(rt)?,
                (None, None, None) => self.join_target(None),
            }
        };
        let occurrences = occurrences_before..self.opaque_rets.len();
        let public_ret = opaque.unwrap_or(ret);
        // A written row, or the least row of the keys the body uses
        // (`req.row.omitted.closure-row`); the expected row is matched
        // against it afterwards, by row subsumption.
        let written = match parts.row {
            Some(r) => Some(self.row_of(r)?),
            None => None,
        };
        // The name's type before the body: the written row, or none yet.
        let mut own_row = written.unwrap_or(hd_types::RowId::EMPTY);
        let deps = self.closure_deps(&ptys, public_ret, (wparams, wret, wdeps), n);
        let own = parts.name.map(|name| {
            let t = pool
                .fn_ty(pool.list(&ptys), public_ret, own_row)
                .suspends(suspends)
                .deps(deps)
                .intern();
            let flags = if parts.reassignable {
                local_flags::ASSIGNED
            } else {
                local_flags::ASSIGNED | local_flags::SHORT
            };
            let l = self.b.local(t, name, flags, n.index());
            if let Some(f) = &parts.form {
                self.local_forms.insert(l, f.clone());
            }
            // The scope around the parameters' is the declaration's.
            self.scopes.at_mut(declaring).insert(name, l);
            l
        });
        let infer_recursive_row = own.is_some() && written.is_none();
        let source_base = self.row_sources.len();
        let bank = self.row_banks.len();
        let group_root = own.is_some() && self.local_rows.is_none();
        if group_root {
            self.row_banks.push(HashMap::default());
            self.local_rows = Some(crate::local_rows::LocalRows::Discover(
                crate::local_rows::Discovery::new(n.index(), self.gen_owner),
            ));
        }
        let header = infer_recursive_row
            .then(|| self.local_row_header(n.index()))
            .flatten();
        own_row = header.unwrap_or(own_row);
        loop {
            // One discovery and one final traversal per lexical group.
            // Nested declarations never retry their own subtrees.
            if let Some(l) = own {
                let t = pool
                    .fn_ty(pool.list(&ptys), public_ret, own_row)
                    .suspends(suspends)
                    .deps(deps)
                    .intern();
                self.b.body_mut().local_ty[l.idx()] = t;
            }
            let cp = (group_root
                && matches!(
                    self.local_rows,
                    Some(crate::local_rows::LocalRows::Discover(_))
                ))
            .then(|| self.checkpoint());
            let _result_scope = (n.kind() == SyntaxKind::FnDecl || parts.ret.is_some())
                .then(|| crate::results::local_scope(self.cx, n, parts.ret.is_none(), ret));
            crate::work::local_body(self, n.index());
            let first = self.b.body().len();
            let mark = self.b.open_sub(&params);
            self.local_capture_open(mark.sub().raw(), n.index(), local_base, own);
            // A generic local function's name: what its uses instantiate, over
            // its type so far (the written result and row), for a recursive
            // call in its body.
            if let (Some(l), Some(g)) = (own, &parts.generic) {
                let mut g = g.clone();
                g.sub = mark.sub().raw();
                g.fn_ty = self.b.local_ty(l);
                if let Some(caps) = self.local_capture_header(n.index()) {
                    g.caps = Some(caps);
                }
                self.local_generics.insert(l, g);
            }
            self.subs.push(OpenSub {
                mark,
                depth: self.scopes.depth(),
                writes: None,
            });
            self.rets.push(ret);
            self.rows.push(crate::body::RowFrame::Closure {
                written,
                used: hd_types::RowData::default(),
            });
            self.suspends.push(suspends);
            let saved_loops = std::mem::take(&mut self.loops);
            let blk = self.b.open_block();
            let e = parts.body;
            let (tail, _) = if e.kind() == SyntaxKind::Block {
                self.block_value(e, Some(ret))?
            } else {
                let (r, t) = self.expr(e, Some(ret))?;
                (
                    Some(self.coerce(r, t, ret, e, "result", ExpectPosition::General)),
                    ret,
                )
            };
            self.finish_tries(ret)?;
            if opaque.is_some() {
                self.check_opaque_occurrences(occurrences.clone(), n)?;
            }
            let root = self.b.close_block(blk, tail, ret, n.index());
            self.loops = saved_loops;
            let row = match self.rows.pop() {
                Some(crate::body::RowFrame::Closure {
                    written: Some(r), ..
                }) => r,
                Some(crate::body::RowFrame::Closure { used, .. }) => pool.row(&used),
                _ => hd_types::RowId::EMPTY,
            };
            self.rets.pop();
            self.suspends.pop();
            if let Some(l) = self.subs.pop().and_then(|s| s.writes) {
                self.closure_writes.insert(n.index(), l);
            }
            // An inferred result is known only now.
            let deps = if deps == hd_types::FnDeps::NONE {
                self.closure_deps(&ptys, public_ret, (wparams, wret, wdeps), n)
            } else {
                deps
            };
            if let Some(header) = header {
                if let Some(wrow) = wrow {
                    let mark = self.diags.mark();
                    self.fit_row(row, wrow, n, "closure");
                    self.diags.truncate(mark);
                }
                self.local_row_equation(header, row);
            }
            let exported_row = if matches!(
                self.local_rows,
                Some(crate::local_rows::LocalRows::Discover(_))
            ) {
                header.unwrap_or(row)
            } else {
                row
            };
            let ft = pool
                .fn_ty(pool.list(&ptys), public_ret, exported_row)
                .suspends(suspends)
                .deps(deps)
                .intern();
            // A local function that calls itself captures its own name: the
            // name is declared, a fresh shared cell, before the closure exists,
            // and set once it does (`fn.local.capture-rules`).
            if let Some(l) = own
                && self.b.body_mut().local_flags[l.idx()] & local_flags::CAPTURED != 0
            {
                self.set_local(l, Ref(NONE), n.index());
                self.add_flags(l, local_flags::CAPTURED_ASSIGNED);
            }
            let scoped = self.local_capture_argument == Some(n.index());
            self.local_ref_captures(mark, n, scoped);
            self.send_unique(mark, first, n);
            let lifted = self.wire_lift(mark, first, ft, n).unwrap_or(ft);
            let r = self.b.close_sub(mark, root, lifted, n.index());
            if matches!(
                self.local_rows,
                Some(crate::local_rows::LocalRows::Discover(_))
            ) {
                let caps = self.closure_caps(r);
                self.local_capture_close(mark.sub().raw(), &caps);
            }
            if let Some(cp) = cp {
                let discovery = self.local_rows.take();
                if let Some(crate::local_rows::LocalRows::Discover(discovery)) = discovery {
                    let crate::local_rows::Solution {
                        rows: settled,
                        errors,
                        captures,
                    } = discovery.solve(self)?;
                    // All rows share one variable/origin index for this
                    // group; no per-body scan of accumulated sources.
                    let rows: Vec<_> = settled.iter().map(|(_, row)| *row).collect();
                    let mut roots = ptys.clone();
                    roots.extend([public_ret, ret]);
                    roots.extend(wrow.map(|row| pool.intern_ty(&TyData::Row(row))));
                    roots.extend(self.closure_caps(r).into_iter().map(|l| self.b.local_ty(l)));
                    let seed = self.recursive_row_seeds(&rows, &roots, source_base);
                    self.rollback(cp);
                    let rows = self.restore_row_seeds(seed, bank);
                    let rows: HashMap<_, _> =
                        settled.into_iter().map(|(at, _)| at).zip(rows).collect();
                    own_row = rows.get(&n.index()).copied().unwrap_or(own_row);
                    self.local_rows = Some(crate::local_rows::LocalRows::Final {
                        rows,
                        errors,
                        diag_base: self.diags.code.len(),
                        captures,
                        replay: crate::local_rows::CaptureReplay::new(self.b.body().local_ty.len()),
                    });
                    continue;
                }
                self.commit(cp);
            }
            if opaque.is_some() {
                self.strict_rets.truncate(strict_before);
            }
            if group_root {
                self.finish_local_rows();
                self.row_banks.pop();
                if self.row_banks.is_empty() {
                    self.row_sources.truncate(source_base);
                }
            }
            self.scopes.pop();
            return Ok((r, ft, own));
        }
    }

    /// A closure's dependency map (`fn.closure.lifetime`): the expected
    /// function type's when it lines up with the closure's reference
    /// slots, else the elided one of its parameters' and result's types,
    /// which needs one source as a function type's does.
    fn closure_deps(
        &mut self,
        params: &[Ty],
        ret: Ty,
        (wparams, wret, want): (&[Ty], Option<Ty>, hd_types::FnDeps),
        n: NodeRef<'_>,
    ) -> hd_types::FnDeps {
        let pool = self.pool();
        let params: Vec<Ty> = params
            .iter()
            .map(|&t| self.infer.resolve(pool, t))
            .collect();
        let ret = self.infer.resolve(pool, ret);
        let n_in: usize = params.iter().map(|&t| pool.ref_slots(t)).sum();
        let n_out = pool.ref_slots(ret);
        if let Some((ins, outs)) = pool.deps_of(want)
            && ins.len() == n_in
            && outs.len() == n_out
        {
            return want;
        }
        // A scoped closure's expected type is its parameter's `Fn` bound,
        // whose result a type parameter may leave open until the closure
        // fills it in. The closure takes the map the bound takes once
        // that parameter is its result, so a result borrowing only
        // captures has the source it needs
        // (`fn.closure.lifetime.return.scoped`).
        let tree = &self.cx.src.parse.tree;
        if self.local_capture_argument == Some(n.index())
            && tree
                .parent(n.index())
                .is_none_or(|p| tree.kind(p) != SyntaxKind::DataFieldInit)
            && let Some(wret) = wret
            && let Some(deps) = pool.fn_deps_expected((wparams, wret, want), (&params, ret))
        {
            return deps;
        }
        let deps = pool.fn_deps_written(&params, ret, &[]);
        let sourceless = pool
            .deps_of(deps)
            .is_some_and(|(_, outs)| outs.contains(&0));
        // A local function's written signature reports at its declaration
        // (`ref.dep.elide`).
        if sourceless
            && n.kind() != SyntaxKind::FnDecl
            && crate::local_refs::holds_local_ref(pool, ret)
        {
            if n_in == 0 {
                self.err(
                    Code::ReferenceResultWithoutSource,
                    n,
                    "a reference result needs a reference parameter to borrow from",
                );
            } else {
                self.err(
                    Code::AmbiguousReferenceSource,
                    n,
                    "the closure's result may borrow from more than one reference parameter; give it an expected function type that writes a lifetime",
                );
            }
        }
        deps
    }

    /// `e?` on a `Result` or an `Option`: the success payload, or an early
    /// return of the failure (converted by `From` when the error types
    /// differ).
    fn try_expr(
        &mut self,
        n: NodeRef<'_>,
        e: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let target = *self.rets.top();
        let ret = self.infer.resolve(pool, target);
        let result = self.cx.names.known.result;
        // `expr.try.expected`: the operand's hint is `Result[T, E]` or `T?`,
        // by the nearest function's result kind.
        let success = match want {
            Some(w) => self.resolved(w),
            None => self.infer.fresh(pool, VarKind::General),
        };
        let option = self.cx.names.known.option;
        let hint = match pool.get(ret) {
            TyData::Adt(AdtId::Declared(def), _) if def == option => Some(self.optional(success)),
            TyData::Adt(AdtId::Declared(def), args) if def == result => {
                let err = pool.list_items(args)[1];
                Some(pool.intern_ty(&TyData::Adt(
                    AdtId::Declared(def),
                    pool.list(&[success, err]),
                )))
            }
            _ => None,
        };
        let (r, t) = self.expr(e, hint)?;
        let mut t = self.infer.resolve(pool, t);
        // A call whose result an expected type solves later, such as
        // `collect()`, is still open here: the hint gives its shape now
        // (`expr.try.expected`). An operand whose error type differs, which
        // `From` converts, keeps its own type.
        if pool.has_infer(t)
            && let Some(h) = hint
            && self.unify_now(t, h)
        {
            t = self.infer.resolve(pool, t);
        }
        // The nearest inferred return join can acquire its kind from a
        // later return (`expr.try.expected.inferred-kind`). Keep this
        // operand's variable and payload context until that body closes.
        if self.infer.kind_of(pool, ret) == Some(VarKind::General)
            && self.infer.kind_of(pool, t) == Some(VarKind::General)
            && self.joins.is_site(target)
        {
            let value = self.defer_try(target, (r, t), success, n, e);
            return Ok((value, success));
        }
        let ret = self.try_return(target, t, ret, n);
        self.lower_try(n, e, (r, t), (target, ret))
    }

    /// An inferred return joins the failure's own error type, without
    /// From conversion (`expr.try.convert.inferred-closure`).
    pub(crate) fn try_return(&mut self, target: Ty, t: Ty, ret: Ty, n: NodeRef<'_>) -> Ty {
        let pool = self.pool();
        let result = self.cx.names.known.result;
        if self.joins.is_site(target) {
            match pool.get(t) {
                TyData::Adt(AdtId::Declared(def), _) if def == self.cx.names.known.option => {
                    self.joins.propagate(target, true, n.index());
                    let value = self.infer.fresh(pool, VarKind::General);
                    self.optional(value)
                }
                TyData::Adt(AdtId::Declared(def), args) if def == result => {
                    self.joins.propagate(target, false, n.index());
                    let value = self.infer.fresh(pool, VarKind::General);
                    let error = pool.list_items(args)[1];
                    pool.intern_ty(&TyData::Adt(
                        AdtId::Declared(def),
                        pool.list(&[value, error]),
                    ))
                }
                _ => ret,
            }
        } else {
            ret
        }
    }

    /// Lower a known propagation shape in the current function body.
    pub(crate) fn lower_try(
        &mut self,
        n: NodeRef<'_>,
        e: NodeRef<'_>,
        (r, t): (Ref, Ty),
        (target, ret): (Ty, Ty),
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let (result, option) = (self.cx.names.known.result, self.cx.names.known.option);
        match (pool.get(t), pool.get(ret)) {
            (TyData::Adt(AdtId::Declared(def), args), TyData::Adt(AdtId::Declared(to), _))
                if def == option && to == option =>
            {
                let inner = pool.list_items(args)[0];
                let ok_b = self.b.open_block();
                let v = self.b.payload(r, 1, 0, inner, n.index());
                let ok = self.b.close_block(ok_b, Some(v), inner, n.index());
                let none_b = self.b.open_block();
                let empty = self.b_empty_rec();
                let nv = self.b.emit(Tag::NewVariant, 0, empty, ret, n.index());
                let nv = self.coerce(nv, ret, target, n, "result", ExpectPosition::General);
                self.b.emit(Tag::Return, nv.0, NONE, Ty::NEVER, n.index());
                let none = self.b.close_block(none_b, None, Ty::NEVER, n.index());
                let rec = self.b.refs_record(&[Ref(1), ok, none]);
                Ok((
                    self.b.emit(Tag::SwitchTag, r.0, rec, inner, n.index()),
                    inner,
                ))
            }
            (TyData::Adt(AdtId::Declared(d1), a1), TyData::Adt(AdtId::Declared(d2), a2))
                if d1 == result && d2 == result =>
            {
                let a1 = pool.list_items(a1);
                let a2 = pool.list_items(a2);
                let (okt, et, ret_e) = (a1[0], a1[1], a2[1]);
                let ok_b = self.b.open_block();
                let v = self.b.payload(r, 0, 0, okt, n.index());
                let ok = self.b.close_block(ok_b, Some(v), okt, n.index());
                let err_b = self.b.open_block();
                let ev = self.b.payload(r, 1, 0, et, n.index());
                let ev = if self.can_unify(et, ret_e) {
                    self.expect_ty(et, ret_e, e, "error", ExpectPosition::General);
                    ev
                } else if let Some((tv, mutable)) = self.dyn_ref_of(ret_e)
                    && self.dyn_fits(self.ref_of(et).map_or(et, |(inner, _)| inner), tv)
                {
                    let (ev, source) = if self.ref_of(et).is_none() {
                        self.new_object_ref(ev, et, mutable, e)
                    } else {
                        (ev, et)
                    };
                    self.coerce(ev, source, ret_e, e, "error", ExpectPosition::General)
                } else {
                    let from = self.cx.names.known.from;
                    let tref = hd_types::solver::TraitRef {
                        trait_: from,
                        self_ty: ret_e,
                        args: pool.list(&[et]),
                    };
                    // An error that neither is assignable nor converts is
                    // `invalid-result-propagation` (`expr.try.convert.none`).
                    let _ = self.require_ref_noting(tref, n, Code::InvalidResultPropagation)?;
                    let method = self.cx.names.member(from, PathKind::Member, "from");
                    let c = hd_tir::ir::Callee::TraitMethod {
                        trait_: from,
                        method,
                        self_ty: ret_e,
                        targs: pool.list(&[et]),
                        choice: (hd_tir::ir::ChoiceKind::Builtin, u32::MAX),
                    };
                    self.b
                        .call(&c, &[ev], hd_tir::ir::Providers::None, ret_e, n.index())
                };
                let rec = self.b.refs_record(&[ev]);
                let errv = self.b.emit(Tag::NewVariant, 1, rec, ret, n.index());
                let errv = self.coerce(errv, ret, target, n, "result", ExpectPosition::General);
                let errv = self.public_exit(errv, target, n);
                self.b.emit(Tag::Return, errv.0, NONE, Ty::NEVER, n.index());
                let err = self.b.close_block(err_b, None, Ty::NEVER, n.index());
                let rec = self.b.refs_record(&[Ref(0), ok, err]);
                Ok((self.b.emit(Tag::SwitchTag, r.0, rec, okt, n.index()), okt))
            }
            _ => {
                self.err(
                    Code::InvalidResultPropagation,
                    n,
                    "`?` needs a Result or an optional in a function returning one",
                );
                self.void_try_fixes(t, ret, n, e);
                self.infer.rebind(pool, t, Ty::POISON);
                self.infer.rebind(pool, ret, Ty::POISON);
                Ok((Ref(NONE), Ty::POISON))
            }
        }
    }

    /// `a..b`, `a..=b`, `a..`, `..b`: a value of std's range types.
    fn range_expr(
        &mut self,
        n: NodeRef<'_>,
        kids: &[NodeRef<'_>],
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let inclusive = n
            .direct_token(&self.cx.src.parse.tokens, TokenKind::DotDotEq)
            .is_some();
        // The expected type of the bounds: the element of an expected
        // range type (`expr.range.expected`).
        let known = self.cx.names.known;
        let bound_want = want.and_then(|w| {
            let w = self.resolved(w);
            match pool.get(w) {
                TyData::Adt(AdtId::Declared(def), args)
                    if [known.range, known.range_from, known.range_to].contains(&def) =>
                {
                    pool.list_items(args).first().copied()
                }
                _ => None,
            }
        });
        let first_tok = self.cx.src.first(n);
        let starts_open = matches!(
            self.cx.src.tkind(first_tok),
            Some(TokenKind::DotDot | TokenKind::DotDotEq)
        );
        // The parser builds at most two bounds.
        let def = match (kids.len(), starts_open) {
            // `expr.range.form.full`: `RangeFull {}`, with no bound and
            // no element type.
            (0, _) => {
                let t = pool.intern_ty(&TyData::Adt(
                    AdtId::Declared(known.range_full),
                    pool.list(&[]),
                ));
                let rec = self.b.refs_record(&[]);
                return Ok((self.b.emit(Tag::NewStruct, NONE, rec, t, n.index()), t));
            }
            (1, true) => known.range_to,
            (1, false) => known.range_from,
            _ => known.range,
        };
        let et = self.infer.fresh(pool, VarKind::General);
        let mut refs = Vec::new();
        let mut bound_tys = Vec::new();
        for f in kids {
            let (r, t) = self.expr(*f, Some(et))?;
            bound_tys.push(t);
            refs.push(self.coerce(r, t, et, *f, "range bound", ExpectPosition::Operand));
        }
        // Bounds that are all literals take the expected element type.
        if let Some(bw) = bound_want
            && let e = self.infer.resolve(pool, et)
            && matches!(pool.get(e), TyData::Infer(_))
            && self
                .infer
                .kind_of(pool, e)
                .is_some_and(|k| k.literal_default().is_some())
        {
            self.expect_ty(e, bw, kids[0], "range bound", ExpectPosition::Operand);
        }
        // `expr.range.bound.numeric`: the element type is an integer or a
        // floating-point type. The one error lands on the first bound that
        // is neither.
        if !self.range_bound_like(et)
            && let Some(i) = bound_tys.iter().position(|t| !self.range_bound_like(*t))
        {
            let msg = format!(
                "a range bound must have an integer or floating-point type, found {}",
                self.show(bound_tys[i])
            );
            self.err(Code::TypeMismatch, kids[i], &msg);
        }
        if def != known.range_from {
            refs.push(self.b.const_value(Ty::BOOL, u64::from(inclusive)));
        }
        let t = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&[et])));
        let rec = self.b.refs_record(&refs);
        Ok((self.b.emit(Tag::NewStruct, NONE, rec, t, n.index()), t))
    }

    /// The entries of `$.with(...)` or `$.context(...)` in source order
    /// (`req.context.order`), as `(key, value)` pairs, and every key they
    /// bind (`crates/hd_tir/DESIGN.md` §4.13.4, "Context values"). The keys are
    /// `None` when an entry's keys are unknown because it is already in
    /// error, so the caller reports nothing more about them.
    fn provider_entries(
        &mut self,
        al: NodeRef<'_>,
        lexical: bool,
    ) -> StageResult<(Vec<Ref>, Option<Vec<Ty>>)> {
        // A `$.with` block also compares with the keys its scopes show
        // (`req.with.collision.compared`).
        let visible = if lexical {
            self.visible_keys()
        } else {
            Vec::new()
        };
        let mut pairs = Vec::new();
        let mut keys = Vec::new();
        let mut known = true;
        for entry in al
            .children()
            .filter(|c| c.kind() == SyntaxKind::ContextEntry)
        {
            let kids = entry.kids();
            let before = keys.len();
            let (kn, vn) = match kids.as_slice() {
                [kn, vn] => (kn, vn),
                [sn] if sn.kind() == SyntaxKind::SpreadExpr => {
                    if let Some(vn) = sn.children().next() {
                        known &= self.context_spread(vn, &mut pairs, &mut keys)?;
                    }
                    self.check_key_collision(entry, &keys[before..], &keys[..before], &visible);
                    continue;
                }
                // The parser reported the malformed entry.
                _ => {
                    known = false;
                    continue;
                }
            };
            let Some((key, def)) = self.key_node(*kn)? else {
                known = false;
                continue;
            };
            // A provider outlives its scope (`req.use.value.outlives-scope`),
            // so a `$.use` provider installed again is counted
            // (`req.use.value.counted`).
            let hint = (crate::elem_refs::strip_parens(*vn).kind() == SyntaxKind::ContextExpr)
                .then(|| self.ref_ty(key, self.trait_is_mutable(def), true));
            let (r, t) = self.expr(*vn, hint)?;
            let r = self.install_provider(r, t, (key, def), *vn);
            pairs.push(Ref(key.0));
            pairs.push(r);
            self.check_key_collision(entry, &[key], &keys, &visible);
            keys.push(key);
        }
        Ok((pairs, known.then_some(keys)))
    }

    /// A spread entry `ctx...` (`req.context.spread`): the pair keeps the
    /// context value under its own context type, and the entry binds
    /// that context's keys. Anything but a context value is
    /// `type-mismatch`. Returns whether the entry's keys are known.
    fn context_spread(
        &mut self,
        vn: NodeRef<'_>,
        pairs: &mut Vec<Ref>,
        keys: &mut Vec<Ty>,
    ) -> StageResult<bool> {
        let pool = self.pool();
        let (r, t) = self.expr(vn, None)?;
        let ct = self.resolved(self.infer.resolve(pool, t));
        match pool.get(ct) {
            TyData::Context(row) => {
                pairs.push(Ref(ct.0));
                pairs.push(r);
                keys.extend(pool.row_data(row).keys);
                return Ok(true);
            }
            TyData::Poison | TyData::Never => {}
            TyData::Infer(_)
                if self
                    .infer
                    .kind_of(pool, ct)
                    .is_none_or(|k| k.literal_default().is_none()) =>
            {
                // `req.context.spread`: the spread's keys must be known where
                // it is written, as a member lookup's receiver must be
                // (`expr.member.field-read`); a later use does not fix them.
                self.err(
                    Code::CannotInferType,
                    vn,
                    "the type of this provider spread is not known here; annotate it as `$.Context[...]`",
                );
            }
            _ => {
                let msg = format!(
                    "a provider spread needs a context value `$.Context[...]`, found {}",
                    self.show(t)
                );
                self.err(Code::TypeMismatch, vn, &msg);
            }
        }
        Ok(false)
    }

    /// `$.with(K = p, ctx..., ...): block` (`req.with`): each provider is
    /// evaluated, must implement its key, and covers the key in the block.
    fn with_expr(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let [al, body] = n.parts();
        let (pairs, keys) = self.provider_entries(al, true)?;
        // An entry in error covers every key, so its block reports no
        // missing key on its account.
        let frame = match keys {
            Some(keys) => crate::body::RowFrame::With(pool.row(&hd_types::RowData {
                keys,
                params: vec![],
            })),
            None => crate::body::RowFrame::Any,
        };
        self.rows.push(frame);
        let bm = self.b.open_block();
        let r = self.block_value(body, want);
        self.rows.pop();
        let (tail, ty) = r?;
        let blk = self.b.close_block(bm, tail, ty, body.index());
        let rec = self.b.refs_record(&pairs);
        Ok((self.b.emit(Tag::With, rec, blk.0, ty, n.index()), ty))
    }

    /// `$.context(K = p, ctx..., ...)` (`req.context.create`): a context
    /// value over every key its entries bind, one provider per key
    /// (`req.context.one-per-key`).
    fn context_new(&mut self, n: NodeRef<'_>) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let [al] = n.parts();
        let (pairs, keys) = self.provider_entries(al, false)?;
        // An entry in error leaves the context's row unknown.
        let t = match keys {
            Some(keys) => pool.intern_ty(&TyData::Context(pool.row(&hd_types::RowData {
                keys,
                params: vec![],
            }))),
            None => Ty::POISON,
        };
        let rec = self.b.refs_record(&pairs);
        Ok((self.b.emit(Tag::ContextNew, rec, NONE, t, n.index()), t))
    }

    /// `$.use(K, ...)`: the covering provider of each `K`, which the body's
    /// row must name (spec/lang/11-requirements-and-suspension.md); `$.with` and
    /// `$.context` go to their own checks.
    fn context_expr(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let toks: Vec<String> = self
            .cx
            .src
            .tokens(n)
            .take(4)
            .map(|t| self.cx.src.text(t).to_owned())
            .collect();
        if toks.get(2).map(String::as_str) == Some("with") {
            return self.with_expr(n, want);
        }
        if toks.get(2).map(String::as_str) == Some("context") {
            return self.context_new(n);
        }
        // The parser admits only `use`, `context`, `with` and `Context`,
        // and `$.Context[..]` is a type (`names.type-as-value`).
        if toks.get(2).map(String::as_str) != Some("use") {
            self.err(
                Code::TypeUsedAsValue,
                n,
                "`$.Context[..]` is a type, not a value",
            );
            return Ok((Ref(NONE), Ty::POISON));
        }
        let mut refs = Vec::new();
        let mut tys = Vec::new();
        let keys: Vec<NodeRef<'_>> = n.children().filter(|c| c.kind().is_type()).collect();
        // `req.use.value.counted`: a provider is counted where a counted
        // reference is expected, for one key or for its tuple element.
        let want = want.map(|w| self.infer.resolve(pool, w));
        let counted_at = |me: &Self, i: usize| -> bool {
            let Some(w) = want else { return false };
            let w = if keys.len() == 1 {
                Some(w)
            } else if let Some((elems, _)) = pool.product_parts(w) {
                elems.get(i).copied()
            } else {
                None
            };
            w.and_then(|w| me.ref_counted(w)).unwrap_or(false)
        };
        for (i, &kn) in keys.iter().enumerate() {
            let counted = counted_at(self, i);
            let (r, t) = self.provider_get(kn, n, counted)?;
            if t == Ty::POISON {
                return Ok((Ref(NONE), Ty::POISON));
            }
            refs.push(r);
            tys.push(t);
        }
        // The parser reads at least one key (`context_use`).
        if let [t] = tys[..] {
            return Ok((refs[0], t));
        }
        // `$.use(A, B)` is the tuple of the providers in the requested key
        // order (`req.use.order`).
        let t = pool.product(pool.list(&tys), None);
        let rec = self.b.refs_record(&refs);
        Ok((self.b.emit(Tag::NewTuple, NONE, rec, t, n.index()), t))
    }

    /// The covering provider of the one key `kn` of `$.use` node `n`.
    fn provider_get(
        &mut self,
        kn: NodeRef<'_>,
        n: NodeRef<'_>,
        counted: bool,
    ) -> StageResult<(Ref, Ty)> {
        let Some((key, key_trait)) = self.key_node(kn)? else {
            return Ok((Ref(NONE), Ty::POISON));
        };
        self.require_key(key, n, kn);
        let supplier = self.selected_key_supplier(key);
        let TyData::TraitValue {
            def: supplier_trait,
            ..
        } = self.pool().get(supplier)
        else {
            return Ok((Ref(NONE), Ty::POISON));
        };
        let at = self.b.refs_record(&[Ref(supplier.0)]);
        let (pt, by_ref) = self.provider_ty(key, key_trait, counted);
        if by_ref {
            // The provider holds the trait value reference itself
            // (`Coercion::RefAsProvider`).
            let (source, _) = self.provider_ty(supplier, supplier_trait, counted);
            let p = self.b.emit(Tag::ProviderGet, at, NONE, supplier, n.index());
            let mut r = self
                .b
                .coerce(Coercion::ProviderAsRef, NONE, p, source, n.index());
            if supplier != key {
                r = self.build_dyn_ref_kind(
                    r,
                    source,
                    (key, self.trait_is_mutable(key_trait), counted),
                    Coercion::Supertrait,
                    n,
                );
            }
            return Ok((r, pt));
        }
        Ok((self.b.emit(Tag::ProviderGet, at, NONE, pt, n.index()), pt))
    }
}

#[cold]
fn invalid_map_loop_item() -> NotImplemented {
    NotImplemented::bug(Stage::Body, "map loop requires a fixed key/value pair item")
}

/// The source parts of a closure: a `fn(...)` expression's, or a trailing
/// block's, which has only a body.
pub(crate) struct ClosureParts<'t> {
    pub params: Option<NodeRef<'t>>,
    pub ret: Option<NodeRef<'t>>,
    pub row: Option<NodeRef<'t>>,
    /// A `Block`, or an inline suite's one expression.
    pub body: NodeRef<'t>,
    pub suspends: bool,
    /// The name of the local the closure initializes, visible in its own
    /// body: a local function's (`names.local-fn.visible`) or a binding's
    /// (`names.scope.recursive-closure`).
    pub name: Option<hd_base::Symbol>,
    /// Whether that local is a `let` binding, which `=` may reassign
    /// (`fn.recursion.closure.let`), not a `:=` or a local function.
    pub reassignable: bool,
    /// A generic local function's own type parameters: its name is
    /// instantiated at each use, never read as one closure value.
    pub generic: Option<crate::local::LocalGeneric>,
    /// Only the first this many parameters are the closure's: a local
    /// function's default is a closure of the earlier parameters.
    pub upto: Option<usize>,
    /// A local function's parameter names and default closures, kept for
    /// its calls (`fn.default.omit`, named arguments).
    pub form: Option<crate::local::LocalForm>,
}
