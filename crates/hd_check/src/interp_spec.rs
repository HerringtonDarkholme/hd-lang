//! Format specs in interpolation, `${x:>8.2}` (`expr.interp.spec`). The
//! parser checked the spec's grammar; here it is read against the value's
//! static type (the type table of `expr.interp.spec.types`), its `$w` and
//! `$p` are read after the value (`expr.interp.value-snapshot`), and it is
//! lowered to pieces of the one measured allocation
//! (`expr.interp.spec.lowering`). A spec is constant: its fields become
//! call arguments, and nothing parses at run time. Like Rust's
//! `format_args!`, every check is at compile time; unlike it, there is no
//! run-time template interpreter.

use hd_base::Span;
use hd_base::StageResult;
use hd_diag::Code;
use hd_syntax::format_spec::{Align, Count, FormatSpec, Letter};
use hd_syntax::{NodeRef, TokenKind};
use hd_tir::ir::{Callee, PrimOp, Providers, Ref, TirSink};
use hd_types::{Prim, Ty, TyData, VarKind};

use crate::body::Ck;
use crate::expr::{Interpolation, InterpolationPiece, SpecWrite};

/// The column of the type table a value's type falls in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    /// A built-in integer, or an integer literal class still open.
    Int,
    /// `f32`, `f64`, or a float literal class still open.
    Float,
    Str,
    /// Any other `Display`, a generic `T` included: padding only.
    Other,
}

/// A spec read at its use: its fields, its token's span, and its text
/// after the `:`, which `$name` ranges index.
pub(crate) struct Spec {
    pub fields: FormatSpec,
    pub span: Span,
    pub text: String,
}

/// The counts of a spec, read after its value.
pub(crate) struct Counts {
    pub width: Option<Ref>,
    pub precision: Option<Ref>,
}

impl Ck<'_, '_> {
    /// The spec of the interpolation node `ip`, if it has one whose
    /// grammar holds (the parser reported any other).
    pub(crate) fn interpolation_spec(&self, ip: NodeRef<'_>) -> Option<Spec> {
        let t = ip
            .direct_tokens()
            .find(|&t| self.cx.src.tkind(t) == Some(TokenKind::FormatSpec))?;
        let text = self.cx.src.text(t).get(1..)?.to_owned();
        let fields = hd_syntax::format_spec::parse(&text).ok()?;
        Some(Spec {
            fields,
            span: self.cx.src.token_span(t),
            text,
        })
    }

    /// The column of `t`, through references: a reference formats as its
    /// referent (`expr.interp.reference`).
    pub(crate) fn spec_column(&self, t: Ty) -> Column {
        let pool = self.pool();
        let mut v = self.resolved(self.infer.resolve(pool, t));
        while let Some((inner, _)) = self.ref_of(v) {
            v = self.resolved(self.infer.resolve(pool, inner));
        }
        match pool.get(v) {
            TyData::Prim(p) if p.is_integer() => Column::Int,
            TyData::Prim(p) if p.is_float() => Column::Float,
            TyData::Prim(Prim::String) => Column::Str,
            TyData::Infer(_) => match self.infer.kind_of(pool, v) {
                Some(VarKind::IntLit | VarKind::SignedIntLit) => Column::Int,
                Some(VarKind::FloatLit) => Column::Float,
                _ => Column::Other,
            },
            _ => Column::Other,
        }
    }

    /// Checks `spec` against the column of the value's type `t`
    /// (`expr.interp.spec.types`); false after a `format-spec-type`.
    pub(crate) fn check_spec(&mut self, spec: &Spec, column: Column, t: Ty) -> bool {
        let f = &spec.fields;
        let numeric = matches!(column, Column::Int | Column::Float);
        let refused = if f.plus && !numeric {
            Some("'+'")
        } else if f.zero && !numeric {
            Some("'0'")
        } else if f.group && !numeric {
            Some("','")
        } else if f.group && f.letter.is_some() {
            Some("',' with a radix letter")
        } else if f.precision.is_some() && !matches!(column, Column::Float | Column::Str) {
            Some("a precision")
        } else if f.alternate && column != Column::Int {
            Some("'#'")
        } else if f.letter.is_some() && column != Column::Int {
            Some("a radix letter")
        } else {
            None
        };
        let Some(option) = refused else {
            return true;
        };
        let rule = match column {
            Column::Int if f.group => "',' groups decimal digits only",
            Column::Int => "an integer takes no precision",
            Column::Float => "a float takes no '#' or radix letter",
            Column::Str => "a string takes fill, align, width and precision only",
            Column::Other => {
                "a value other than a built-in number or string takes fill, align and width only"
            }
        };
        let message = format!(
            "{option} in a format spec does not apply to {}: {rule}",
            self.show(t)
        );
        self.diags.error(Code::FormatSpecType, spec.span, &message);
        false
    }

    /// Reads the spec's width, then its precision, after the value: a
    /// literal is a `usize` constant, and `$name` reads a `usize` binding
    /// (`expr.interp.spec.count`). `None` after a count's error.
    pub(crate) fn spec_counts(&mut self, spec: &Spec, n: NodeRef<'_>) -> Option<Counts> {
        let read = |me: &mut Self, count: Option<Count>| match count {
            None => Some(None),
            Some(count) => me.spec_count(spec, count, n).map(Some),
        };
        let width = read(self, spec.fields.width)?;
        let precision = read(self, spec.fields.precision)?;
        Some(Counts { width, precision })
    }

    fn spec_count(&mut self, spec: &Spec, count: Count, n: NodeRef<'_>) -> Option<Ref> {
        let usize_ty = Ty::prim(Prim::Usize);
        let (lo, hi) = match count {
            Count::Literal(value) => return Some(self.b.const_value(usize_ty, u64::from(value))),
            Count::Name(lo, hi) => (lo, hi),
        };
        let name = &spec.text[lo as usize..hi as usize];
        // The name's bytes: the token, its `:`, then the range.
        let span = Span {
            lo: spec.span.lo + 1 + lo,
            hi: spec.span.lo + 1 + hi,
            ..spec.span
        };
        let sym = self.cx.names.syms.intern(name);
        let read = match self.find_local(sym) {
            Some((l, d)) => Some(self.read_local(l, d, n)),
            None => self.global_get(sym, n),
        };
        let Some((r, t)) = read else {
            if !self.is_poison_name(name) {
                let best = self.value_typo(name, crate::call::NameUse::Binding);
                let did = hd_diag::suggest::did_you_mean(best.as_deref());
                self.diags.error(
                    Code::UnknownName,
                    span,
                    &format!("`{name}` is not defined{did}"),
                );
                self.diags.add_typo_fix(span, best.as_deref());
            }
            return None;
        };
        let pool = self.pool();
        let resolved = self.resolved(self.infer.resolve(pool, t));
        if resolved == usize_ty {
            return Some(r);
        }
        // An integer literal class settles to `usize` here.
        if matches!(self.infer.kind_of(pool, resolved), Some(VarKind::IntLit))
            && self.infer.unify(pool, resolved, usize_ty).is_ok()
        {
            return Some(r);
        }
        let message = format!(
            "`${name}` in a format spec must be `usize`, found `{}`; bind `usize({name})` to a name first",
            self.show(t)
        );
        self.diags.error(Code::TypeMismatch, span, &message);
        None
    }

    /// The pieces of one spec'd value (`expr.interp.spec.lowering`): its
    /// text measured and written as the type table says, with fill pieces
    /// around it. Each piece keeps its byte width, so the result is still
    /// one allocation; a number's text is ASCII, so its bytes count its
    /// scalars.
    pub(crate) fn spec_pieces(
        &mut self,
        (r, t, held): (Ref, Ty, bool),
        spec: &Spec,
        column: Column,
        counts: &Counts,
        n: NodeRef<'_>,
    ) -> StageResult<Vec<(InterpolationPiece, Ref)>> {
        let f = spec.fields;
        let numeric = matches!(column, Column::Int | Column::Float);
        let usize_ty = Ty::prim(Prim::Usize);
        let u32_ty = Ty::prim(Prim::U32);
        let zero = self.b.const_value(usize_ty, 0);
        // `0` pads a number with zeros after its sign, up to the width,
        // in place of any fill (`expr.interp.spec.zero`).
        let zeros = match counts.width {
            Some(width) if f.zero && numeric => width,
            _ => zero,
        };
        let padded = counts.width.filter(|_| !(f.zero && numeric));
        let flags = u32::from(f.plus)
            | u32::from(f.alternate) << 1
            | u32::from(f.group) << 2
            | u32::from(f.letter == Some(Letter::UpperHex)) << 3;
        let flags = self.b.const_value(u32_ty, u64::from(flags));
        let (piece, bytes, chars) = match column {
            Column::Int => {
                let (value, ty) = self.spec_value(r, t, held, n);
                let radix = f.letter.map_or(10, Letter::radix);
                let pool = self.pool();
                let open = matches!(
                    self.infer.kind_of(pool, ty),
                    Some(VarKind::IntLit | VarKind::SignedIntLit)
                );
                let signed = open || matches!(pool.get(ty), TyData::Prim(p) if !p.is_unsigned());
                // A signed value in a radix is its type's bit pattern; an
                // open class settles before `bit_pattern` is instantiated.
                let (value, signed) = if radix != 10 && signed {
                    let def = self.string_builder_helper("bit_pattern")?;
                    self.note_call(def);
                    let callee = Callee::Item {
                        def,
                        targs: pool.list(&[ty]),
                    };
                    let bits = Ty::prim(Prim::U64);
                    let r = self
                        .b
                        .call(&callee, &[value], Providers::None, bits, n.index());
                    (r, false)
                } else {
                    let wide = Ty::prim(if signed { Prim::I64 } else { Prim::U64 });
                    let r = self.b.prim(PrimOp::Conv as u32, &[value], wide, n.index());
                    if open {
                        self.open_integer_writes.push((ty, r, None));
                    }
                    (r, signed)
                };
                let open = (open && radix == 10).then_some(ty);
                let radix = self.b.const_value(u32_ty, u64::from(radix));
                let measure = if signed { "int_len" } else { "uint_len" };
                let len = self.interpolation_internal(
                    measure,
                    &[value, radix, flags, zeros],
                    usize_ty,
                    n,
                )?;
                if let Some(ty) = open {
                    let unsigned = self.unsigned_form("uint_len")?;
                    self.open_integer_writes.push((ty, len, Some(unsigned)));
                }
                let piece = InterpolationPiece::Spec(SpecWrite::Int {
                    value,
                    signed,
                    radix,
                    flags,
                    len,
                    open,
                });
                (piece, len, len)
            }
            Column::Float => {
                let text = if let Some(digits) = counts.precision {
                    let (value, ty) = self.spec_value(r, t, held, n);
                    let f64_ty = Ty::prim(Prim::F64);
                    // `f32` widens exactly; an open class may still settle to it.
                    let value = if ty == f64_ty {
                        value
                    } else {
                        self.b
                            .prim(PrimOp::Conv as u32, &[value], f64_ty, n.index())
                    };
                    self.interpolation_internal("fixed_text", &[value, digits], Ty::STRING, n)?
                } else {
                    let receiver = self.eq_operand_ref((r, t, held), n);
                    let display = self.cx.names.known.display;
                    self.trait_call_args(display, "to_string", receiver, t, &[], n)?
                        .0
                };
                if f.plus || f.group || f.zero {
                    let len = self.interpolation_internal(
                        "float_len",
                        &[text, flags, zeros],
                        usize_ty,
                        n,
                    )?;
                    (
                        InterpolationPiece::Spec(SpecWrite::Float { text, flags, len }),
                        len,
                        len,
                    )
                } else {
                    let len = self.interpolation_helper("text_width", &[text], n)?;
                    (InterpolationPiece::Text(text), len, len)
                }
            }
            Column::Str if counts.precision.is_some() => {
                let (text, _) = self.spec_value(r, t, held, n);
                let mut count = counts.precision.unwrap_or(zero);
                // A `$p` above the limit panics (`expr.interp.spec.precision-max`).
                if matches!(f.precision, Some(Count::Name(..))) {
                    count = self.interpolation_helper("spec_precision", &[count], n)?;
                }
                let text =
                    self.interpolation_internal("char_prefix", &[text, count], Ty::STRING, n)?;
                let bytes = self.interpolation_helper("text_width", &[text], n)?;
                let chars = self.spec_chars(padded, &InterpolationPiece::Text(text), n)?;
                (InterpolationPiece::Text(text), bytes, chars)
            }
            Column::Str | Column::Other => {
                // Today's piece for the value, then its scalars.
                let mut one = Interpolation::default();
                self.prepare_interpolation_value(&mut one, (r, t, held), n)?;
                let Some((piece, bytes)) = one.pieces.pop() else {
                    return Ok(Vec::new());
                };
                let chars = self.spec_chars(padded, &piece, n)?;
                (piece, bytes, chars)
            }
        };
        let Some(width) = padded else {
            return Ok(vec![(piece, bytes)]);
        };
        let pad = self.interpolation_helper("pad_len", &[width, chars], n)?;
        let fill = f.fill.unwrap_or(' ');
        let align = f
            .align
            .unwrap_or(if numeric { Align::Right } else { Align::Left });
        let fills = |me: &mut Self, count: Ref| {
            let c =
                me.b.const_value(Ty::prim(Prim::Char), u64::from(u32::from(fill)));
            let size = if fill.len_utf8() == 1 {
                count
            } else {
                let k = me.b.const_value(usize_ty, fill.len_utf8() as u64);
                me.b.prim(PrimOp::Mul as u32, &[count, k], usize_ty, n.index())
            };
            (InterpolationPiece::Spec(SpecWrite::Fill(c, count)), size)
        };
        Ok(match align {
            Align::Left => vec![(piece, bytes), fills(self, pad)],
            Align::Right => vec![fills(self, pad), (piece, bytes)],
            Align::Center => {
                // Rust's split: the odd fill goes after.
                let two = self.b.const_value(usize_ty, 2);
                let before = self
                    .b
                    .prim(PrimOp::Div as u32, &[pad, two], usize_ty, n.index());
                let after = self
                    .b
                    .prim(PrimOp::Sub as u32, &[pad, before], usize_ty, n.index());
                vec![fills(self, before), (piece, bytes), fills(self, after)]
            }
        })
    }

    /// Writes a spec'd piece: `value_*` at `[result, offset]` of the sized
    /// result, or `push_*` onto the builder `[receiver]`. An open class
    /// that settles unsigned turns the call into its `uint` form.
    pub(crate) fn write_spec_piece(
        &mut self,
        dest: &[Ref],
        piece: SpecWrite,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let prefix = if dest.len() == 1 { "push" } else { "value" };
        let (form, args, open) = match piece {
            SpecWrite::Int {
                value,
                signed,
                radix,
                flags,
                len,
                open,
            } => {
                let form = if signed { "int" } else { "uint" };
                (form, vec![value, radix, flags, len], open)
            }
            SpecWrite::Float { text, flags, len } => ("float", vec![text, flags, len], None),
            SpecWrite::Fill(fill, count) => ("fill", vec![fill, count], None),
        };
        let args = [dest, &args].concat();
        let call = self.interpolation_internal(&format!("{prefix}_{form}"), &args, Ty::VOID, n)?;
        if let Some(ty) = open {
            let unsigned = self.unsigned_form(&format!("{prefix}_uint"))?;
            self.open_integer_writes.push((ty, call, Some(unsigned)));
        }
        Ok(())
    }

    /// The decimal spec write of a plain integer of measured length `len`:
    /// radix 10 and no flags, so its text is what `${n}` writes.
    pub(crate) fn decimal_write(
        &mut self,
        value: Ref,
        signed: bool,
        len: Ref,
        open: Option<Ty>,
    ) -> SpecWrite {
        let u32_ty = Ty::prim(Prim::U32);
        SpecWrite::Int {
            value,
            signed,
            radix: self.b.const_value(u32_ty, 10),
            flags: self.b.const_value(u32_ty, 0),
            len,
            open,
        }
    }

    /// The value behind any reference, for a primitive's helpers.
    fn spec_value(&mut self, r: Ref, t: Ty, held: bool, n: NodeRef<'_>) -> (Ref, Ty) {
        let (mut r, mut rt) = if held { (r, self.b.ty_of(r)) } else { (r, t) };
        while self.ref_of(rt).is_some() {
            (r, rt) = self.emit_deref(r, rt, n.index());
        }
        (r, self.resolved(self.infer.resolve(self.pool(), rt)))
    }

    /// The scalars of a text or char piece, when a width needs them.
    fn spec_chars(
        &mut self,
        padded: Option<Ref>,
        piece: &InterpolationPiece,
        n: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let usize_ty = Ty::prim(Prim::Usize);
        Ok(match (padded, piece) {
            (None, _) => self.b.const_value(usize_ty, 0),
            (Some(_), InterpolationPiece::Text(text)) => {
                self.interpolation_helper("text_chars", &[*text], n)?
            }
            // A char, or a number's ASCII text: one scalar per byte.
            (Some(_), InterpolationPiece::Char(_)) => self.b.const_value(usize_ty, 1),
            (Some(_), _) => self.b.const_value(usize_ty, 0),
        })
    }
}
