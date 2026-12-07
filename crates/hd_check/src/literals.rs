//! Literal functions (spec/lang/05-expressions.md "Literal Suffixes" and
//! "Prefixed Strings"): a suffixed number `250ms` is the call `ms(250)` of
//! a function marked `@num_suffix`, and a prefixed string `sql"..."` is the
//! call `sql(t)` of a function marked `@str_prefix`, with a
//! `std.ops.Template` value `t`.

use hd_base::{DefId, StageResult};
use hd_diag::Code;
use hd_resolve::BindingKind;
use hd_resolve::iface::{LITERAL_PREFIX, LITERAL_SUFFIX};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{NONE, Ref, Tag};
use hd_types::AdtId;
use hd_types::{Prim, Ty, TyData, VarKind};

use crate::body::{Ck, ExpectPosition};
use crate::call::Args;
use crate::expr::{normalize_line_endings, strip_piece};

pub(crate) use hd_resolve::literal::{decimal_digits, radix_digits, split_suffix};

/// Built-in duration units (`types.literal.duration.std-type`).
/// The `std.time` function of the duration suffix `name` and its scale in
/// milliseconds.
fn duration_scale(known: &hd_resolve::KnownItems, name: &str) -> Option<(DefId, u64)> {
    let [ms, s, min, h] = known.duration_suffix;
    Some(match name {
        "ms" => (ms, 1),
        "s" => (s, 1_000),
        "min" => (min, 60_000),
        "h" => (h, 3_600_000),
        _ => return None,
    })
}

/// An exact, whole-millisecond replacement for a decimal fraction.
/// Integer arithmetic keeps the suggested spelling independent of float rounding.
fn duration_fraction(digits: &str, scale: u64) -> Option<u128> {
    let digits = digits.replace('_', "");
    let (whole, fraction) = digits.split_once('.')?;
    let denominator = 10u128.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    let numerator = whole
        .parse::<u128>()
        .ok()?
        .checked_mul(denominator)?
        .checked_add(fraction.parse::<u128>().ok()?)?
        .checked_mul(u128::from(scale))?;
    (numerator % denominator == 0).then_some(numerator / denominator)
}

/// Primitive names are reserved for type suffixes, never user suffix functions.
pub(crate) fn primitive_suffix(name: &str) -> Option<Prim> {
    Prim::ALL.into_iter().find(|p| p.name() == name)
}

/// A piece of a prefixed string's raw text: text kept exactly as written
/// (`expr.prefix.raw-parts`), or a `$name` value.
enum Raw {
    Text(String),
    Name(String),
}

/// Splits raw text at its `$name` references. A backslash keeps the next
/// character as text, so `\$x` is not a reference, and `$5` is text.
fn split_raw(raw: &str, out: &mut Vec<Raw>) {
    let raw = &normalize_line_endings(raw);
    let mut text = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                text.push('\\');
                if let Some(n) = chars.next() {
                    text.push(n);
                }
            }
            '$' if chars.peek().is_some_and(|n| n.is_alphabetic() || *n == '_') => {
                let mut name = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_alphanumeric() || n == '_' {
                        name.push(n);
                        chars.next();
                    } else {
                        break;
                    }
                }
                out.push(Raw::Text(std::mem::take(&mut text)));
                out.push(Raw::Name(name));
            }
            _ => text.push(c),
        }
    }
    out.push(Raw::Text(text));
}

impl Ck<'_, '_> {
    pub(crate) fn poison(&mut self, n: NodeRef<'_>) -> (Ref, Ty) {
        (
            self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()),
            Ty::POISON,
        )
    }

    /// The call of the literal function `name` with the literal at `n` as
    /// its one argument (`expr.suffix.user-call`, `expr.prefix.fn-call`).
    pub(crate) fn literal_fn_call(
        &mut self,
        n: NodeRef<'_>,
        name: &str,
        kind: u8,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let duration = (kind == LITERAL_SUFFIX)
            .then(|| duration_scale(self.cx.names.known, name))
            .flatten()
            .filter(|&(unit, _)| {
                self.scope_literal_fn(name, kind)
                    .is_none_or(|def| def == unit)
            });
        let item = if let Some((suffix, scale)) = duration {
            let text = self.cx.src.text(self.cx.src.first(n));
            let digits = split_suffix(text).0;
            if !decimal_digits(digits) {
                let msg = format!("duration literal `{text}` needs a whole decimal integer");
                let Some(millis) =
                    duration_fraction(digits, scale).filter(|&m| m <= i64::MAX as u128)
                else {
                    self.err(Code::TypeMismatch, n, &msg);
                    return Ok(self.poison(n));
                };
                let fixed = format!("{millis}ms");
                self.err(Code::TypeMismatch, n, &format!("{msg}; write `{fixed}`"));
                let span = self.cx.src.token_span(self.cx.src.first(n));
                let title = format!("write `{fixed}`");
                self.diags
                    .add_fix(&title, hd_diag::FixSafety::Exact, &[(span, &fixed)]);
                return Ok(self.poison(n));
            }
            let count = digits.replace('_', "").parse::<u64>().ok();
            if count
                .and_then(|v| v.checked_mul(scale))
                .is_none_or(|v| i64::try_from(v).is_err())
            {
                self.err(
                    Code::IntegerLiteralRange,
                    n,
                    "duration literal exceeds 9223372036854775807 milliseconds",
                );
                return Ok(self.poison(n));
            }
            self.cx.lookup.item(suffix)
        } else {
            let sym = self.cx.names.syms.intern(name);
            if self.is_poison_name(name) {
                return Ok(self.poison(n));
            }
            let Some(b) = self.cx.scope_at(self.at).lookup(sym) else {
                let msg = format!(
                    "`{name}` is not defined{}",
                    hd_resolve::iface::numeric_type_hint(name)
                );
                self.err(Code::UnknownName, n, &msg);
                return Ok(self.poison(n));
            };
            let def = DefId::from_raw(b.value);
            (b.kind == BindingKind::Item)
                .then(|| self.cx.lookup.item(def))
                .flatten()
                .filter(|item| item.fn_attrs().is_some_and(|a| a.literal_fn == kind))
        };
        let Some(item) = item else {
            let (code, name_of, what) = if kind == LITERAL_SUFFIX {
                (
                    Code::InvalidLiteralSuffix,
                    "invalid-literal-suffix",
                    "suffix",
                )
            } else {
                (Code::InvalidStringPrefix, "invalid-string-prefix", "prefix")
            };
            let msg = format!("{name_of}: `{name}` is not a function marked for a literal {what}");
            self.err(code, n, &msg);
            return Ok(self.poison(n));
        };
        let args = Args {
            positional: vec![n],
            ..Args::empty()
        };
        self.lit_arg = Some(n.index());
        let r = self.call_item(item, &[], &args, n, false, want);
        self.lit_arg = None;
        r
    }

    /// The function `name` names in scope when it is a literal function of
    /// `kind`. A marked `ms`, `s`, `min` or `h` shadows its duration unit,
    /// and any other binding of that name leaves the unit alone
    /// (`types.literal.duration.shadow`, `types.literal.duration.unmarked`).
    /// One scope lookup, as the ordinary suffix path makes.
    fn scope_literal_fn(&mut self, name: &str, kind: u8) -> Option<DefId> {
        let sym = self.cx.names.syms.intern(name);
        let b = self.cx.scope_at(self.at).lookup(sym)?;
        let def = DefId::from_raw(b.value);
        (b.kind == BindingKind::Item)
            .then(|| self.cx.lookup.item(def))
            .flatten()
            .is_some_and(|item| item.fn_attrs().is_some_and(|a| a.literal_fn == kind))
            .then_some(def)
    }

    /// A number literal's type meeting a trait value type is its default.
    fn default_literal(&mut self, got: Ty, want: Ty) -> Ty {
        let pool = self.pool();
        let g = self.resolved(self.infer.resolve(pool, got));
        if matches!(pool.get(self.resolved(want)), TyData::TraitValue { .. })
            && matches!(pool.get(g), TyData::Infer(_))
            && matches!(
                self.infer.kind_of(pool, g),
                Some(VarKind::IntLit | VarKind::FloatLit)
            )
        {
            return self.zonk(g);
        }
        got
    }

    /// Interpolation owns a fresh object when its erased element is a reference.
    fn template_value(&mut self, r: Ref, ty: Ty, elem: Ty, n: NodeRef<'_>) -> Ref {
        let (r, ty) = if self.dyn_ref_of(elem).is_some() && self.ref_of(ty).is_none() {
            self.new_object_ref(r, ty, false, n)
        } else {
            (r, ty)
        };
        self.coerce(r, ty, elem, n, "argument", ExpectPosition::General)
    }

    /// The `Template[T]` argument of a prefix function: the raw text
    /// pieces and the interpolated values (`expr.prefix.template`).
    /// `want` is the parameter type, whose `T` checks each value.
    pub(crate) fn template_arg(
        &mut self,
        n: NodeRef<'_>,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let template = self.cx.names.known.template;
        let want = want.map(|w| self.infer.resolve(pool, w));
        let Some(elem) = want.and_then(|w| match pool.get(self.resolved(w)) {
            TyData::Adt(AdtId::Declared(def), args) if def == template => {
                pool.list_items(args).first().copied()
            }
            _ => None,
        }) else {
            let found = want.map_or_else(|| "a value".into(), |w| self.show(w));
            let msg = format!("in argument: expected Template[T], found {found}");
            self.err(Code::TypeMismatch, n, &msg);
            return Ok(self.poison(n));
        };
        let mut pieces: Vec<Ref> = Vec::new();
        let mut values: Vec<Ref> = Vec::new();
        let mut cur = String::new();
        let mut kids = n.children();
        for t in self.cx.src.tokens(n).collect::<Vec<_>>() {
            let Some(k) = self.cx.src.tkind(t) else {
                continue;
            };
            if !matches!(
                k,
                TokenKind::String | TokenKind::StrHead | TokenKind::StrMid | TokenKind::StrTail
            ) {
                continue;
            }
            // A piece after an interpolation: its expression first.
            if matches!(k, TokenKind::StrMid | TokenKind::StrTail)
                && let Some(ip) = kids.next()
                && let Some(e) = ip.children().next()
            {
                // `expr.interp.spec.template`: the prefix function gets
                // values, not text, so there is nothing to format.
                if let Some(spec) = self.interpolation_spec(ip) {
                    let message = "a prefixed string takes no format spec: its function receives the values, not their text";
                    self.diags
                        .error(Code::FormatSpecInTemplate, spec.span, message);
                }
                pieces.push(self.b.const_str(&std::mem::take(&mut cur)));
                let (r, ty) = self.expr(e, Some(elem))?;
                let ty = self.default_literal(ty, elem);
                values.push(self.template_value(r, ty, elem, e));
            }
            let raw = strip_piece(self.cx.src.text(t), k).to_owned();
            let mut parts = Vec::new();
            split_raw(&raw, &mut parts);
            for p in parts {
                match p {
                    Raw::Text(s) => cur.push_str(&s),
                    Raw::Name(name) => {
                        let sym = self.cx.names.syms.intern(&name);
                        let read = match self.find_local(sym) {
                            Some((l, d)) => Some(self.read_local(l, d, n)),
                            None => self.global_get(sym, n),
                        };
                        let Some((r, ty)) = read else {
                            if !self.is_poison_name(&name) {
                                let msg = format!("`{name}` is not defined");
                                self.err(Code::UnknownName, n, &msg);
                            }
                            continue;
                        };
                        pieces.push(self.b.const_str(&std::mem::take(&mut cur)));
                        let ty = self.default_literal(ty, elem);
                        values.push(self.template_value(r, ty, elem, n));
                    }
                }
            }
        }
        pieces.push(self.b.const_str(&cur));
        let list = self.cx.names.known.list;
        let list_of = |me: &mut Self, items: &[Ref], el: Ty| {
            let lt = pool.intern_ty(&TyData::Adt(AdtId::Declared(list), pool.list(&[el])));
            let rec = me.b.refs_record(items);
            me.b.emit(Tag::NewList, NONE, rec, lt, n.index())
        };
        let raw_parts = list_of(self, &pieces, Ty::STRING);
        let vals = list_of(self, &values, elem);
        let tt = pool.intern_ty(&TyData::Adt(AdtId::Declared(template), pool.list(&[elem])));
        let rec = self.b.refs_record(&[raw_parts, vals]);
        Ok((self.b.emit(Tag::NewStruct, NONE, rec, tt, n.index()), tt))
    }

    /// A prefixed string `x"..."`: a call of the prefix function `x`, whose
    /// name the caller found before the quote.
    pub(crate) fn prefixed_string(
        &mut self,
        n: NodeRef<'_>,
        prefix: &str,
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        if self.lit_arg == Some(n.index()) {
            self.lit_arg = None;
            return self.template_arg(n, want);
        }
        self.literal_fn_call(n, prefix, LITERAL_PREFIX, want)
    }
}

impl Ck<'_, '_> {
    /// The check of `@num_suffix` and `@str_prefix` before the function
    /// `def`, reported at the decorator: the marker's signature is
    /// `fn(N) -> R` with `N < Num`, or `fn(Template[T]) -> R`, and a
    /// literal function never suspends (`annot.typed-fact.check`).
    pub(crate) fn check_literal_marker(&mut self, def: DefId, node: NodeRef<'_>) {
        let pool = self.pool();
        let Some(item) = self.cx.lookup.item(def) else {
            return;
        };
        let kind = item.fn_attrs().map_or(0, |a| a.literal_fn);
        let Some(sig) = item.sig().cloned() else {
            return;
        };
        let wanted = if kind == LITERAL_SUFFIX {
            "num_suffix"
        } else if kind == LITERAL_PREFIX {
            "str_prefix"
        } else {
            return;
        };
        let Some(dec) = node.children().find(|c| {
            c.kind() == SyntaxKind::Decorator
                && crate::facts::literal_marker(self.cx, *c) == Some(kind)
        }) else {
            return;
        };
        let mismatch = |me: &mut Self, why: &str| {
            let msg = format!("`@{wanted}` {why}");
            me.err(Code::TypeMismatch, dec, &msg);
        };
        if sig.suspends {
            return mismatch(self, "does not fit a suspending function");
        }
        let [(_, ty)] = sig.params.as_slice() else {
            return mismatch(self, "needs a function of exactly one parameter");
        };
        let ty = self.infer.resolve(pool, *ty);
        if kind == LITERAL_SUFFIX {
            if !self.numeric(ty) {
                let msg = format!(
                    "`@num_suffix` needs a `Num` parameter, found {}",
                    self.show(ty)
                );
                self.err(Code::UnsatisfiedTraitBound, dec, &msg);
            }
            return;
        }
        let template = self.cx.names.known.template;
        if !matches!(pool.get(ty), TyData::Adt(AdtId::Declared(d), _) if d == template) {
            mismatch(self, "needs a `Template` parameter");
        }
    }
}
