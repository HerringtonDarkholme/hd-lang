//! Closed const evaluation of const generic arguments
//! (`types.generic.const.argument` to `types.generic.const.nonconstant`).
//! It reads syntax only: the parameter's declared type types the literals,
//! so header lowering and body checks share it.

use hd_diag::Code;
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_types::{ConstValue, ParamRef, Prim};

use crate::Src;
use crate::literal::{Piece, decode_piece, radix_digits, split_suffix, strip_piece};
use crate::lower::TopBindings;
use hd_base::{HashMap, HashSet, WasmTarget};

/// What a name in a const argument denotes, as the scope it is read in sees
/// it: the argument's, or a named constant's initializer's, which is the
/// module's top level.
pub enum ConstName<'a> {
    /// A const parameter in scope (`types.generic.const.type-position`).
    Param(ParamRef),
    /// A top-level `:=` binding (`types.generic.const.named`): its
    /// initializer in its module's source.
    Binding { src: Src<'a>, init: NodeRef<'a> },
    /// A value known only at run time: a local, a parameter, a function.
    Runtime,
    /// No value of that name is in scope.
    Unknown,
    /// An enclosing declaration's parameter that a local impl around the
    /// use does not take (`names.local-type.refs.impl`).
    Untaken,
    /// A type, trait or row, which no const slot takes.
    Type,
    /// A name already reported, or one this evaluator cannot read yet.
    Poison,
}

/// A const argument: an evaluated value, or a bare const parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstArg {
    Value(ConstValue),
    Param(ParamRef),
    /// An error already reported elsewhere.
    Poison,
}

/// Why an argument is not a const value, as a diagnostic on the argument.
#[derive(Debug, PartialEq, Eq)]
pub struct ConstError {
    pub code: Code,
    pub message: String,
}

/// A value while evaluating; an integer is held wide and checked against
/// its type after each step.
#[derive(Clone, Debug, PartialEq)]
enum V {
    Int(i128, Prim),
    Bool(bool),
    Char(char),
    Str(String),
}

impl V {
    fn prim(&self) -> Prim {
        match self {
            V::Int(_, p) => *p,
            V::Bool(_) => Prim::Bool,
            V::Char(_) => Prim::Char,
            V::Str(_) => Prim::String,
        }
    }
}

enum Fail {
    Error(ConstError),
    Poison,
}

fn failed(what: &str) -> Fail {
    Fail::Error(ConstError {
        code: Code::ConstEvaluationFailed,
        message: format!("const evaluation failed: {what}"),
    })
}

/// Checks a const string's length in bytes against
/// [`hd_base::limits::CONST_STRING`] (`types.limit.const-string.error`)
/// before a string of that length is built.
fn string_fits(len: usize) -> Result<(), Fail> {
    if len > hd_base::limits::CONST_STRING {
        return Err(failed(&format!(
            "the value is longer than {} bytes",
            hd_base::limits::CONST_STRING
        )));
    }
    Ok(())
}

fn nonconstant(why: &str) -> Fail {
    Fail::Error(ConstError {
        code: Code::NonconstantGenericArgument,
        message: format!("a const generic argument must be a closed const expression: {why}"),
    })
}

fn mismatch_error(want: Prim, found: Prim) -> ConstError {
    ConstError {
        code: Code::TypeMismatch,
        message: format!(
            "this const argument has type `{}`, but `{}` is expected",
            found.name(),
            want.name()
        ),
    }
}

fn mismatch(want: Prim, found: Prim) -> Fail {
    Fail::Error(mismatch_error(want, found))
}

/// A unary `op` on an operand of type `found`, which it does not apply
/// to: an integer operator on a `bool`, `char` or `string`, or `-` on
/// an unsigned integer (`expr.arith.unary-minus`). The message names the
/// operator, as the operand's type may be the one the slot wants.
fn unary_mismatch(op: &str, found: Prim) -> Fail {
    Fail::Error(ConstError {
        code: Code::TypeMismatch,
        message: format!("unary `{op}` does not apply to {}", found.name()),
    })
}

/// The range of an integer type.
fn range(p: Prim, t: WasmTarget) -> (i128, i128) {
    match p {
        Prim::I8 => (i128::from(i8::MIN), i128::from(i8::MAX)),
        Prim::I16 => (i128::from(i16::MIN), i128::from(i16::MAX)),
        Prim::I32 => (i128::from(i32::MIN), i128::from(i32::MAX)),
        Prim::I64 => (i128::from(i64::MIN), i128::from(i64::MAX)),
        Prim::U8 => (0, i128::from(u8::MAX)),
        Prim::U16 => (0, i128::from(u16::MAX)),
        Prim::U32 => (0, i128::from(u32::MAX)),
        Prim::Usize => (0, i128::from(t.usize_max())),
        _ => (0, i128::from(u64::MAX)),
    }
}

fn width(p: Prim, t: WasmTarget) -> u32 {
    match p {
        Prim::I8 | Prim::U8 => 8,
        Prim::I16 | Prim::U16 => 16,
        Prim::I32 | Prim::U32 => 32,
        Prim::Usize => u32::from(t.ptr_bits()),
        _ => 64,
    }
}

fn int(v: i128, p: Prim, t: WasmTarget) -> Result<V, Fail> {
    let (lo, hi) = range(p, t);
    if (lo..=hi).contains(&v) {
        Ok(V::Int(v, p))
    } else {
        Err(failed(&format!(
            "overflow: the result does not fit `{}`",
            p.name()
        )))
    }
}

/// [`int`] of a wide step, `None` when it left even 128 bits: the product
/// of two `u64`s can.
fn checked(v: Option<i128>, p: Prim, t: WasmTarget) -> Result<V, Fail> {
    int(v.unwrap_or(i128::MAX), p, t)
}

/// `v` wrapped to the bits of `p` (a shift discards its high bits,
/// `expr.shift.fixed-width`).
fn wrap(v: i128, p: Prim, t: WasmTarget) -> i128 {
    let w = width(p, t);
    let bits = u128::from_ne_bytes(v.to_ne_bytes()) & ((1u128 << w) - 1);
    // At most 64 bits, so it fits.
    let bits = i128::try_from(bits).unwrap_or_default();
    if p.is_unsigned() || bits >> (w - 1) == 0 {
        bits
    } else {
        bits - (1i128 << w)
    }
}

/// Evaluates `arg`, the argument of a const parameter of type `want`
/// (`types.generic.const.evaluate`). `want` is `None` when the parameter's
/// declared type is itself an error. `lookup` reads a name in the
/// argument's scope, and `tops`, the module's top-level bindings, keeps
/// what was read of each named constant for the module's later arguments.
///
/// # Errors
///
/// The diagnostic for the argument when it is not a closed const
/// expression of type `want`, or its evaluation fails.
pub fn const_argument<'a>(
    src: &Src<'a>,
    arg: NodeRef<'a>,
    want: Option<Prim>,
    paths: &hd_intern::PathTable,
    target: WasmTarget,
    tops: &TopBindings,
    lookup: &mut dyn FnMut(&str, bool) -> ConstName<'a>,
) -> Result<ConstArg, ConstError> {
    let arg = match arg.kind() {
        SyntaxKind::ConstArgument => match arg.children().next() {
            Some(e) => e,
            None => return Ok(ConstArg::Poison),
        },
        _ => arg,
    };
    if let Some(name) = bare_name(src, arg)
        && let ConstName::Param(p) = lookup(name, false)
    {
        return Ok(ConstArg::Param(p));
    }
    let mut read = tops.read();
    let mut ev = Eval {
        lookup,
        active: HashSet::default(),
        read: &mut read,
        target,
    };
    let v = match ev.run(src, arg, want) {
        Ok(v) => v,
        Err(Fail::Poison) => return Ok(ConstArg::Poison),
        Err(Fail::Error(e)) => return Err(e),
    };
    let Some(want) = want else {
        return Ok(ConstArg::Poison);
    };
    if v.prim() != want {
        return Err(mismatch_error(want, v.prim()));
    }
    Ok(ConstArg::Value(match v {
        V::Str(s) => {
            ConstValue::Str(paths.intern(hd_base::PathId::NONE, hd_intern::PathKind::Text, &s))
        }
        // ruled out: every value but a string is a scalar.
        v => match scalar(&v) {
            Some(c) => c,
            None => return Ok(ConstArg::Poison),
        },
    }))
}

/// Evaluates `init`, a top-level binding's initializer, as a constant
/// expression of the binding's scalar type `want` (`module.init.constant`):
/// the closed const evaluation a const generic argument has, so both share
/// one definition. `Ok(None)` when it is not one, or its value is a
/// string, whose bytes are static data.
///
/// # Errors
///
/// Evaluation fails, as an overflow or a division by zero does
/// (`ConstEvaluationFailed`).
pub fn const_initializer<'a>(
    src: &Src<'a>,
    init: NodeRef<'a>,
    want: Prim,
    target: WasmTarget,
    tops: &TopBindings,
    lookup: &mut dyn FnMut(&str, bool) -> ConstName<'a>,
) -> Result<Option<ConstValue>, ConstError> {
    let mut read = tops.read();
    let mut ev = Eval {
        lookup,
        active: HashSet::default(),
        read: &mut read,
        target,
    };
    match ev.run(src, init, Some(want)) {
        Ok(v) if v.prim() == want => Ok(scalar(&v)),
        Err(Fail::Error(e)) if e.code == Code::ConstEvaluationFailed => Err(e),
        _ => Ok(None),
    }
}

/// A scalar's value: an integer's bits sign-extended (signed types) or
/// zero-extended to 64; `None` for a string.
fn scalar(v: &V) -> Option<ConstValue> {
    Some(match *v {
        // In range for `prim`, so a negative value fits `i64` and any
        // other `u64`.
        V::Int(i, prim) => ConstValue::Int {
            prim,
            bits: match i64::try_from(i) {
                Ok(v) if v < 0 => u64::from_ne_bytes(v.to_ne_bytes()),
                _ => u64::try_from(i).unwrap_or_default(),
            },
        },
        V::Bool(b) => ConstValue::Bool(b),
        V::Char(c) => ConstValue::Char(c),
        V::Str(_) => return None,
    })
}

/// The name an argument is when it is one bare name.
fn bare_name<'a>(src: &Src<'a>, n: NodeRef<'_>) -> Option<&'a str> {
    if !matches!(n.kind(), SyntaxKind::NameExpr | SyntaxKind::NamedType)
        || n.children().next().is_some()
    {
        return None;
    }
    let toks: Vec<_> = src.tokens(n).collect();
    match toks.as_slice() {
        [t] if matches!(src.tkind(*t), Some(TokenKind::Ident | TokenKind::RawIdent)) => {
            Some(src.text(*t).trim_start_matches("r#"))
        }
        _ => None,
    }
}

/// A named constant by its initializer: its file and node.
type BindingKey = (hd_base::FileId, hd_base::NodeIdx);

/// What was read of a module's named constants, kept in its
/// [`TopBindings`]: a constant's initializer sees only the module's top
/// level, so its value and type are the same for every use.
#[derive(Debug, Default)]
pub(crate) struct ConstRead {
    /// The value of each binding read so far, by the type its use gave
    /// it. A failed read ends the evaluation, so only values are kept.
    values: HashMap<(BindingKey, Option<Prim>), V>,
    /// The natural type of each binding read so far.
    naturals: HashMap<BindingKey, Option<Prim>>,
}

/// One step of the evaluation; a step that joins values takes them from
/// the value stack.
enum Step<'a> {
    /// Reads an expression at the type its context gives it.
    Eval(Src<'a>, NodeRef<'a>, Option<Prim>),
    /// The value is a `bool`, negated for `!`.
    Bool {
        negate: bool,
    },
    /// The left operand of `&&` (`and`) or `||` was read: the right one is
    /// read unless the left decides (`types.generic.const.short-circuit`).
    Logic {
        and: bool,
        src: Src<'a>,
        right: NodeRef<'a>,
    },
    /// A unary `-`, `+` or `~`.
    Unary(TokenKind),
    Compare(Option<TokenKind>),
    /// Joins the next operand of a flat `|` chain of type `.0`.
    Join(Prim),
    /// A shift or a power whose left operand was read at `prim`.
    Count {
        power: bool,
        op: Option<TokenKind>,
        prim: Prim,
    },
    Binary(Option<TokenKind>),
    /// A named constant's initializer was read.
    Bound(BindingKey, Option<Prim>),
}

/// A step of [`Eval::natural`].
enum Look<'a> {
    At(Src<'a>, NodeRef<'a>),
    /// A binding's initializer was read and has no type of its own.
    Untyped(BindingKey),
}

/// One argument's evaluation: a stack machine, so neither a long operator
/// chain nor a long chain of named constants recurses natively. A step
/// pushes the step that joins its operands and then the operands, last
/// first.
///
/// Each named constant's initializer is read once per type its uses give
/// it, and once for its natural type, over all the arguments and
/// initializers of its module ([`ConstRead`]), so a module's constants cost
/// time linear in their nodes, however long or shared the chain; only a
/// binding read while its own initializer is being read is a cycle
/// (`types.generic.const.evaluate`).
struct Eval<'l, 'a> {
    /// Looks a name up where it is read: in the argument's own scope, or,
    /// with `true`, in a named constant's initializer, where only the
    /// module's top-level names are in scope.
    lookup: &'l mut dyn FnMut(&str, bool) -> ConstName<'a>,
    /// The bindings whose initializers are being evaluated.
    active: HashSet<BindingKey>,
    read: &'l mut ConstRead,
    /// The build's Wasm target, the width of `usize` (`types.usize.behavior`).
    target: WasmTarget,
}

fn unavailable() -> Fail {
    nonconstant("this operation is not available to const evaluation")
}

fn pop(vals: &mut Vec<V>) -> Result<V, Fail> {
    vals.pop().ok_or(Fail::Poison)
}

fn pop_bool(vals: &mut Vec<V>) -> Result<bool, Fail> {
    match pop(vals)? {
        V::Bool(b) => Ok(b),
        v => Err(mismatch(Prim::Bool, v.prim())),
    }
}

impl<'a> Eval<'_, 'a> {
    /// The type `n` has on its own, before a context types its literals:
    /// a suffix, a non-integer literal, an operator's result, or a named
    /// constant's. `None` for an unsuffixed integer. The first typed
    /// operand in reading order decides, for every constant being read on
    /// the way to it.
    fn natural(&mut self, src: &Src<'a>, n: NodeRef<'a>) -> Option<Prim> {
        let mut typing: HashSet<BindingKey> = HashSet::default();
        let mut stack = vec![Look::At(*src, n)];
        let mut found = None;
        while let Some(look) = stack.pop() {
            let (src, n) = match look {
                Look::At(src, n) => (src, n),
                Look::Untyped(key) => {
                    typing.remove(&key);
                    self.read.naturals.insert(key, None);
                    continue;
                }
            };
            crate::work::const_node();
            let mut kids = n.children();
            // An arm that pushes a step has no type yet.
            found = match n.kind() {
                SyntaxKind::LiteralExpr => {
                    let t = src.first(n);
                    match src.tkind(t) {
                        Some(TokenKind::KwTrue | TokenKind::KwFalse) => Some(Prim::Bool),
                        Some(TokenKind::Char) => Some(Prim::Char),
                        Some(TokenKind::Number) => {
                            let (_, suffix) = split_suffix(src.text(t));
                            Prim::ALL.iter().copied().find(|p| p.name() == suffix)
                        }
                        _ => None,
                    }
                }
                SyntaxKind::StringExpr => Some(Prim::String),
                SyntaxKind::UnaryExpr if src.tkind(src.first(n)) == Some(TokenKind::Bang) => {
                    Some(Prim::Bool)
                }
                SyntaxKind::ComparisonExpr
                | SyntaxKind::LogicalAndExpr
                | SyntaxKind::LogicalOrExpr => Some(Prim::Bool),
                SyntaxKind::ParenExpr
                | SyntaxKind::UnaryExpr
                | SyntaxKind::ShiftExpr
                | SyntaxKind::PowerExpr => {
                    stack.extend(kids.next().map(|k| Look::At(src, k)));
                    None
                }
                SyntaxKind::AdditiveExpr
                | SyntaxKind::MultiplicativeExpr
                | SyntaxKind::BitwiseAndExpr
                | SyntaxKind::BitwiseOrExpr
                | SyntaxKind::BitwiseXorExpr => {
                    let (l, r) = (kids.next(), kids.next());
                    stack.extend(r.into_iter().chain(l).map(|k| Look::At(src, k)));
                    None
                }
                SyntaxKind::NameExpr | SyntaxKind::NamedType => {
                    let Some(name) = bare_name(&src, n) else {
                        continue;
                    };
                    let in_binding = !self.active.is_empty() || !typing.is_empty();
                    let ConstName::Binding { src, init } = (self.lookup)(name, in_binding) else {
                        continue;
                    };
                    let key = (src.file, init.index());
                    let read = self.read.naturals.get(&key).copied();
                    if read.is_none() && typing.insert(key) {
                        // A cycle has no type; evaluating it reports it.
                        stack.push(Look::Untyped(key));
                        stack.push(Look::At(src, init));
                    }
                    read.flatten()
                }
                // Any other kind has no type of its own; evaluating it
                // reports it.
                _ => None,
            };
            if found.is_some() {
                break;
            }
        }
        for key in typing {
            self.read.naturals.insert(key, found);
        }
        found
    }

    /// Reads the expression `n` of `src` at type `want`.
    fn run(&mut self, src: &Src<'a>, n: NodeRef<'a>, want: Option<Prim>) -> Result<V, Fail> {
        let mut steps = vec![Step::Eval(*src, n, want)];
        let mut vals: Vec<V> = Vec::new();
        while let Some(step) = steps.pop() {
            let v = match step {
                Step::Eval(src, n, want) => {
                    crate::work::const_node();
                    match self.enter(&src, n, want, &mut steps)? {
                        Some(v) => v,
                        None => continue,
                    }
                }
                Step::Bound(key, want) => {
                    self.active.remove(&key);
                    let v = pop(&mut vals)?;
                    self.read.values.insert((key, want), v.clone());
                    v
                }
                Step::Bool { negate } => V::Bool(pop_bool(&mut vals)? != negate),
                Step::Logic { and, src, right } => {
                    let left = pop_bool(&mut vals)?;
                    if left == and {
                        steps.push(Step::Bool { negate: false });
                        steps.push(Step::Eval(src, right, Some(Prim::Bool)));
                        continue;
                    }
                    V::Bool(left)
                }
                Step::Unary(op) => self.unary(op, &pop(&mut vals)?)?,
                Step::Compare(op) => {
                    let (b, a) = (pop(&mut vals)?, pop(&mut vals)?);
                    compare(op, &a, &b)?
                }
                Step::Join(p) => match (pop(&mut vals)?, pop(&mut vals)?) {
                    (V::Int(x, q), V::Int(acc, _)) if q == p => V::Int(acc | x, p),
                    (v, _) => return Err(mismatch(p, v.prim())),
                },
                Step::Count { power, op, prim } => {
                    let (b, a) = (pop(&mut vals)?, pop(&mut vals)?);
                    self.counted((power, op, prim), &a, &b)?
                }
                Step::Binary(op) => {
                    let (b, a) = (pop(&mut vals)?, pop(&mut vals)?);
                    self.binary(op, a, b)?
                }
            };
            vals.push(v);
        }
        pop(&mut vals)
    }

    /// Starts one expression: its value, or `None` with the steps that
    /// compute it pushed.
    fn enter(
        &mut self,
        src: &Src<'a>,
        n: NodeRef<'a>,
        want: Option<Prim>,
        steps: &mut Vec<Step<'a>>,
    ) -> Result<Option<V>, Fail> {
        let kids: Vec<_> = n.children().collect();
        match n.kind() {
            SyntaxKind::LiteralExpr => return literal(src, n, want, false, self.target).map(Some),
            SyntaxKind::StringExpr => return string(src, n).map(Some),
            SyntaxKind::NameExpr | SyntaxKind::NamedType => {
                return self.name(src, n, want, steps);
            }
            SyntaxKind::ParenExpr | SyntaxKind::ParenType => match kids.as_slice() {
                [e] => steps.push(Step::Eval(*src, *e, want)),
                _ => return Err(nonconstant("a tuple is not a scalar")),
            },
            // A `|` chain of names in a const slot: the parser cannot tell
            // it from a union type, so it keeps one flat node, which is a
            // left-to-right bitwise or (`grammar.generic.const.argument`).
            SyntaxKind::UnionType => {
                let p = want
                    .or_else(|| kids.iter().find_map(|k| self.natural(src, *k)))
                    .unwrap_or(Prim::I32);
                for k in kids.iter().rev() {
                    steps.push(Step::Join(p));
                    steps.push(Step::Eval(*src, *k, Some(p)));
                }
                return Ok(Some(V::Int(0, p)));
            }
            SyntaxKind::UnaryExpr => {
                let [e] = kids.as_slice() else {
                    return Err(Fail::Poison);
                };
                let op = match src.tkind(src.first(n)) {
                    Some(TokenKind::Bang) => {
                        steps.push(Step::Bool { negate: true });
                        steps.push(Step::Eval(*src, *e, Some(Prim::Bool)));
                        return Ok(None);
                    }
                    Some(op @ (TokenKind::Minus | TokenKind::Plus | TokenKind::Tilde)) => op,
                    _ => return Err(unavailable()),
                };
                let p = want.or_else(|| self.natural(src, *e)).unwrap_or(Prim::I32);
                if op == TokenKind::Minus
                    && e.kind() == SyntaxKind::LiteralExpr
                    && src.tkind(src.first(*e)) == Some(TokenKind::Number)
                {
                    return literal(src, *e, Some(p), true, self.target).map(Some);
                }
                steps.push(Step::Unary(op));
                steps.push(Step::Eval(*src, *e, Some(p)));
            }
            SyntaxKind::LogicalAndExpr | SyntaxKind::LogicalOrExpr => {
                let [l, r] = kids.as_slice() else {
                    return Err(Fail::Poison);
                };
                steps.push(Step::Logic {
                    and: n.kind() == SyntaxKind::LogicalAndExpr,
                    src: *src,
                    right: *r,
                });
                steps.push(Step::Eval(*src, *l, Some(Prim::Bool)));
            }
            SyntaxKind::ComparisonExpr
            | SyntaxKind::AdditiveExpr
            | SyntaxKind::MultiplicativeExpr
            | SyntaxKind::BitwiseAndExpr
            | SyntaxKind::BitwiseOrExpr
            | SyntaxKind::BitwiseXorExpr
            | SyntaxKind::ShiftExpr
            | SyntaxKind::PowerExpr => {
                let [l, r] = kids.as_slice() else {
                    return Err(Fail::Poison);
                };
                let op = op_after(src, *l);
                // A comparison's operands type each other, not from its use.
                let comparison = n.kind() == SyntaxKind::ComparisonExpr;
                let left = want
                    .filter(|_| !comparison)
                    .or_else(|| self.natural(src, *l));
                // A shift count and an exponent type apart from the left
                // operand (`expr.shift.count-literal`,
                // `expr.power.int.literal`).
                let (join, p, q) =
                    if matches!(n.kind(), SyntaxKind::ShiftExpr | SyntaxKind::PowerExpr) {
                        let prim = left.unwrap_or(Prim::I32);
                        let power = n.kind() == SyntaxKind::PowerExpr;
                        let count = self.natural(src, *r).unwrap_or(Prim::U32);
                        (Step::Count { power, op, prim }, prim, count)
                    } else {
                        let p = left.or_else(|| self.natural(src, *r)).unwrap_or(Prim::I32);
                        let join = if comparison {
                            Step::Compare(op)
                        } else {
                            Step::Binary(op)
                        };
                        (join, p, p)
                    };
                steps.push(join);
                steps.push(Step::Eval(*src, *r, Some(q)));
                steps.push(Step::Eval(*src, *l, Some(p)));
            }
            SyntaxKind::CallExpr => {
                return Err(nonconstant("a call or cast is not a const operation"));
            }
            _ => return Err(unavailable()),
        }
        Ok(None)
    }

    fn name(
        &mut self,
        src: &Src<'a>,
        n: NodeRef<'a>,
        want: Option<Prim>,
        steps: &mut Vec<Step<'a>>,
    ) -> Result<Option<V>, Fail> {
        let Some(name) = bare_name(src, n) else {
            return Err(unavailable());
        };
        match (self.lookup)(name, !self.active.is_empty()) {
            ConstName::Param(_) => Err(nonconstant(&format!(
                "`{name}` is a const parameter, and stage 1 has no symbolic const arithmetic"
            ))),
            ConstName::Runtime => Err(nonconstant(&format!("`{name}` depends on runtime data"))),
            ConstName::Poison => Err(Fail::Poison),
            ConstName::Unknown => Err(Fail::Error(ConstError {
                code: Code::UnknownName,
                message: format!("no value named `{name}` is in scope"),
            })),
            ConstName::Untaken => Err(Fail::Error(ConstError {
                code: Code::LocalImplOuterParameter,
                message: format!(
                    "`{name}` is an enclosing parameter this local impl does not take; a local impl names an enclosing parameter only through its local target or trait"
                ),
            })),
            ConstName::Type => Err(Fail::Error(ConstError {
                code: Code::GenericKindMismatch,
                message: format!(
                    "a const parameter takes a value, but `{name}` names a type, trait, or row"
                ),
            })),
            // The use's type types the initializer (`types.generic.const.evaluate`).
            ConstName::Binding { src: at, init } => {
                let key = (at.file, init.index());
                if let Some(v) = self.read.values.get(&(key, want)) {
                    return Ok(Some(v.clone()));
                }
                if !self.active.insert(key) {
                    return Err(nonconstant(&format!("`{name}` refers to itself")));
                }
                steps.push(Step::Bound(key, want));
                steps.push(Step::Eval(at, init, want));
                Ok(None)
            }
        }
    }

    fn unary(&self, op: TokenKind, v: &V) -> Result<V, Fail> {
        let sign = match op {
            TokenKind::Minus => "-",
            TokenKind::Plus => "+",
            _ => "~",
        };
        match (op, v) {
            // `expr.arith.unary-minus`.
            (TokenKind::Minus, V::Int(v, p)) if !p.is_unsigned() => int(-v, *p, self.target),
            (TokenKind::Plus, V::Int(v, p)) => Ok(V::Int(*v, *p)),
            (TokenKind::Tilde, V::Int(v, p)) => Ok(V::Int(wrap(!v, *p, self.target), *p)),
            (_, v) => Err(unary_mismatch(sign, v.prim())),
        }
    }

    /// A shift (`op`), or a power, of `a` read at `want` by the count or
    /// exponent `b`.
    fn counted(
        &self,
        (power, op, want): (bool, Option<TokenKind>, Prim),
        a: &V,
        b: &V,
    ) -> Result<V, Fail> {
        let (V::Int(x, p), V::Int(c, cp)) = (a, b) else {
            let bad = if matches!(a, V::Int(..)) { b } else { a };
            return Err(mismatch(want, bad.prim()));
        };
        let (x, p, c) = (*x, *p, *c);
        if power {
            if !cp.is_unsigned() {
                return Err(mismatch(Prim::U32, *cp));
            }
            // `expr.power.checked`: a base of magnitude two or more
            // overflows every type within 64 steps.
            let acc = match x {
                0 => i128::from(c == 0),
                1 => 1,
                -1 => 1 - 2 * (c % 2),
                _ => {
                    let mut acc: i128 = 1;
                    for _ in 0..c {
                        let next = acc.checked_mul(x);
                        checked(next, p, self.target)?;
                        acc = next.unwrap_or(acc);
                    }
                    acc
                }
            };
            return int(acc, p, self.target);
        }
        // `types.arith.shift-count`.
        if c < 0 || c >= i128::from(width(p, self.target)) {
            return Err(failed(&format!(
                "invalid shift: the count {c} is outside 0 to {} for `{}`",
                width(p, self.target) - 1,
                p.name()
            )));
        }
        if !cp.is_unsigned() {
            return Err(mismatch(Prim::U32, *cp));
        }
        let c = u32::try_from(c).unwrap_or(0);
        Ok(match op {
            Some(TokenKind::Shl) => V::Int(wrap(x << c, p, self.target), p),
            _ => V::Int(wrap(x, p, self.target) >> c, p),
        })
    }

    fn binary(&self, op: Option<TokenKind>, a: V, b: V) -> Result<V, Fail> {
        match (a, b) {
            (V::Str(x), V::Str(y)) if op == Some(TokenKind::Plus) => {
                string_fits(x.len().saturating_add(y.len()))?;
                Ok(V::Str(x + &y))
            }
            (V::Int(x, p), V::Int(y, q)) => {
                if p != q {
                    return Err(mismatch(p, q));
                }
                match op {
                    Some(TokenKind::Plus) => int(x + y, p, self.target),
                    Some(TokenKind::Minus) => int(x - y, p, self.target),
                    Some(TokenKind::Star) => checked(x.checked_mul(y), p, self.target),
                    Some(TokenKind::Slash | TokenKind::Percent) if y == 0 => {
                        Err(failed("division by zero"))
                    }
                    // `expr.arith.int.divide`: truncation toward zero.
                    Some(TokenKind::Slash) => int(x / y, p, self.target),
                    Some(TokenKind::Percent) => int(x % y, p, self.target),
                    Some(TokenKind::Amp) => Ok(V::Int(x & y, p)),
                    Some(TokenKind::Pipe) => Ok(V::Int(x | y, p)),
                    Some(TokenKind::Caret) => Ok(V::Int(x ^ y, p)),
                    _ => Err(unavailable()),
                }
            }
            (a, b) => Err(mismatch(a.prim(), b.prim())),
        }
    }
}

fn compare(op: Option<TokenKind>, a: &V, b: &V) -> Result<V, Fail> {
    if a.prim() != b.prim() {
        return Err(mismatch(a.prim(), b.prim()));
    }
    let ord = match (a, b) {
        (V::Int(x, _), V::Int(y, _)) => x.cmp(y),
        (V::Char(x), V::Char(y)) => x.cmp(y),
        (V::Str(x), V::Str(y)) => x.cmp(y),
        (V::Bool(x), V::Bool(y)) if matches!(op, Some(TokenKind::EqEq | TokenKind::NotEq)) => {
            x.cmp(y)
        }
        _ => return Err(mismatch(Prim::I32, a.prim())),
    };
    Ok(V::Bool(match op {
        Some(TokenKind::EqEq) => ord.is_eq(),
        Some(TokenKind::NotEq) => ord.is_ne(),
        Some(TokenKind::Lt) => ord.is_lt(),
        Some(TokenKind::LtEq) => ord.is_le(),
        Some(TokenKind::Gt) => ord.is_gt(),
        Some(TokenKind::GtEq) => ord.is_ge(),
        _ => return Err(unavailable()),
    }))
}

/// The operator token after a binary node's left operand.
fn op_after(src: &Src<'_>, l: NodeRef<'_>) -> Option<TokenKind> {
    src.tkind(hd_base::TokenIdx::from_raw(src.last(l).raw() + 1))
}

/// A literal typed by `want`: an unsuffixed integer takes it, or `i32`.
/// With `negated`, the literal is the operand of a unary `-` and is
/// negated before its range check, so `-128i8` fits.
fn literal(
    src: &Src<'_>,
    n: NodeRef<'_>,
    want: Option<Prim>,
    negated: bool,
    target: WasmTarget,
) -> Result<V, Fail> {
    let t = src.first(n);
    match src.tkind(t) {
        Some(TokenKind::KwTrue) => Ok(V::Bool(true)),
        Some(TokenKind::KwFalse) => Ok(V::Bool(false)),
        Some(TokenKind::KwPass) => Err(nonconstant("a no-op is not a scalar const value")),
        Some(TokenKind::Char) => {
            let raw = src.text(t);
            let inner = raw.strip_prefix('\'').unwrap_or(raw);
            let inner = inner.strip_suffix('\'').unwrap_or(inner);
            let mut pieces = Vec::new();
            decode_piece(inner, &mut pieces);
            match pieces.as_slice() {
                [Piece::Text(s)] => s.chars().next().map(V::Char).ok_or(Fail::Poison),
                _ => Err(Fail::Poison),
            }
        }
        Some(TokenKind::Number) => {
            let (digits, suffix) = split_suffix(src.text(t));
            let p = if suffix.is_empty() {
                match want {
                    Some(p) if !matches!(p, Prim::Bool | Prim::Char | Prim::String) => p,
                    _ => Prim::I32,
                }
            } else {
                match Prim::ALL.iter().copied().find(|p| p.name() == suffix) {
                    Some(p) => p,
                    None => {
                        return Err(nonconstant(&format!(
                            "the suffix `{suffix}` calls a function, not a const operation; use a built-in numeric conversion such as `i64(5)`"
                        )));
                    }
                }
            };
            if p.is_float() {
                return Err(mismatch(want.unwrap_or(Prim::I32), p));
            }
            let digits = digits.replace('_', "");
            let radix = radix_digits(&digits);
            let v = match radix {
                Some((radix, d)) => u128::from_str_radix(d, radix).ok(),
                None => digits.parse::<u128>().ok(),
            };
            match v.and_then(|v| i128::try_from(v).ok()) {
                // As the checker says of a body's literal (`types.literal.negation.unsigned`).
                Some(_) if negated && p.is_unsigned() => Err(Fail::Error(ConstError {
                    code: Code::TypeMismatch,
                    message: format!("a negated literal does not fit unsigned {}", p.name()),
                })),
                Some(v) => int(if negated { -v } else { v }, p, target),
                // A float literal, which no const type holds.
                None if radix.is_none() && digits.contains(['.', 'e', 'E']) => {
                    Err(mismatch(p, Prim::F64))
                }
                None => Err(failed("overflow: the literal is too large")),
            }
        }
        _ => Err(Fail::Poison),
    }
}

/// A plain string literal; interpolation and prefixes are not const
/// operations.
fn string(src: &Src<'_>, n: NodeRef<'_>) -> Result<V, Fail> {
    let toks: Vec<_> = src.tokens(n).collect();
    let unavailable =
        || nonconstant("string interpolation or a string prefix is not a const operation");
    let [t] = toks.as_slice() else {
        return Err(unavailable());
    };
    let text = src.text(*t);
    if src.tkind(*t) != Some(TokenKind::String) || !text.starts_with('"') {
        return Err(unavailable());
    }
    let mut pieces = Vec::new();
    decode_piece(strip_piece(text, TokenKind::String), &mut pieces);
    let mut out = String::new();
    for p in pieces {
        match p {
            Piece::Text(s) => out.push_str(&s),
            Piece::Name(_) => return Err(unavailable()),
        }
    }
    string_fits(out.len())?;
    Ok(V::Str(out))
}
