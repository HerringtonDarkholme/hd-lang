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
use hd_diag::Code;
use hd_syntax::format_spec::{Count, FormatSpec};
use hd_syntax::{NodeRef, TokenKind};
use hd_tir::ir::Ref;
use hd_types::{Prim, Ty, TyData, VarKind};

use crate::body::Ck;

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
    /// (`expr.interp.spec.count`). False after a count's error.
    pub(crate) fn spec_counts(&mut self, spec: &Spec, n: NodeRef<'_>) -> bool {
        [spec.fields.width, spec.fields.precision]
            .into_iter()
            .flatten()
            .all(|count| self.spec_count(spec, count, n).is_some())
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
}
