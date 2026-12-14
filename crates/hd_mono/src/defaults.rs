//! Specialization of pure, omitted defaults before reachability collection.
//! The transformed TIR keeps instruction indices stable for source locations
//! and call targets; code generation receives this same body.

use hd_base::{Hash128, Range32, StableHasher};
use hd_tir::ir::{
    Body, Coercion, NONE, Op, PlaceRoot, PrimOp, Proj, ReadMode, Ref, Root, Tag, VecOp, Word,
    local_flags, ref_word, slots,
};
use hd_types::Ty;

use crate::lanes::{self, Arg, Out, Shape};

pub mod immutable_fields;

/// The lanes of a vector type, `None` for any other type: the backend's
/// vector shape, which the driver supplies.
pub type Shapes<'a> = &'a dyn Fn(Ty) -> Option<Shape>;

/// Values that can be copied without allocating or repeating an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Value {
    Scalar(u64),
    Variant(u32),
}

impl Value {
    pub fn hash_into(self, h: &mut StableHasher) {
        match self {
            Self::Scalar(bits) => {
                h.u8(0);
                h.u64(bits);
            }
            Self::Variant(tag) => {
                h.u8(1);
                h.u32(tag);
            }
        }
    }
}

/// The mark of an exclusive copy's instance among its defaults (#1118): a
/// slot no parameter has. Like a default, it gives the copy a key and
/// emitted code of its own, and its closure bodies carry it.
pub const EXCLUSIVE: (u32, Value) = (u32::MAX, Value::Variant(u32::MAX));

/// The mark of a promoted copy's instance among its defaults (#1151): a
/// slot no parameter has, with the mask of the parameters it takes by
/// value. Like [`EXCLUSIVE`], it gives the copy a key and code of its own.
#[must_use]
pub const fn promoted(mask: u64) -> (u32, Value) {
    (u32::MAX - 1, Value::Scalar(mask))
}

/// The parameters an instance with `defaults` takes by value: the mask
/// of its [`promoted`] mark, 0 for any other instance.
#[must_use]
pub fn promoted_mask(defaults: &[(u32, Value)]) -> u64 {
    defaults
        .iter()
        .find_map(|&d| match d {
            (p, Value::Scalar(mask)) if p == u32::MAX - 1 => Some(mask),
            _ => None,
        })
        .unwrap_or(0)
}

/// Preserve all pre-existing keys when no default was specialized.
#[must_use]
pub fn digest(known: &[(u32, Hash128)], defaults: &[(u32, Value)]) -> Hash128 {
    if defaults.is_empty() {
        return crate::layout::known_digest(known);
    }
    let mut h = StableHasher::new("instance-defaults");
    h.hash(crate::layout::known_digest(known));
    h.u32(1); // Transformation version: also separates emitted-code cache entries.
    h.len(defaults.len());
    for &(p, value) in defaults {
        h.u32(p);
        value.hash_into(&mut h);
    }
    h.finish()
}

#[must_use]
pub fn key(plain: Hash128, known: &[(u32, Hash128)], defaults: &[(u32, Value)]) -> Hash128 {
    if defaults.is_empty() {
        return crate::layout::known_key(plain, known);
    }
    let mut h = StableHasher::new("instance-defaults-key");
    h.hash(plain);
    h.hash(digest(known, defaults));
    h.finish()
}

/// A default must consist entirely of constants and transparent coercions,
/// besides its parameters' exit releases, moot once no call passes them.
/// Returning a constant after a call or a write is deliberately not enough.
#[must_use]
pub fn constant(body: &Body) -> Option<Value> {
    if body.tags.iter().enumerate().any(|(i, tag)| match tag {
        Tag::Block | Tag::Release => false,
        Tag::NewVariant => !body.record(body.data[i][1]).is_empty(),
        Tag::Coerce => !transparent(body, i),
        _ => true,
    }) {
        return None;
    }
    let root = *body.sub_root.first()?;
    Values::compute(body, &[], &|_| None).word(body, root)
}

/// Whether variant construction `i` carries no value: no fields, or only
/// `void` ones (`.Ok(())`), which a match cannot read.
fn no_payload(body: &Body, i: usize) -> bool {
    body.record(body.data[i][1]).iter().all(|&f| {
        f == NONE
            || if f & Ref::CONST_BIT != 0 {
                body.consts
                    .get((f & !Ref::CONST_BIT) as usize)
                    .is_some_and(|c| c.0 == Ty::VOID)
            } else {
                body.ty.get(f as usize) == Some(&Ty::VOID)
            }
    })
}

fn transparent(body: &Body, i: usize) -> bool {
    matches!(body.record(body.data[i][1]).first().copied(),
        Some(k) if k == Coercion::Identity as u32 || k == Coercion::Weaken as u32)
}

const PURE: u8 = 1;
const LITERAL: u8 = 2;

/// The values a body's instructions are known to produce: pessimistic
/// forward constant propagation, the non-speculative half of SCCP
/// (Wegman and Zadeck) that rustc's MIR `ConstProp` and LLVM's
/// `InstSimplify` also run. One pass in index order suffices because TIR
/// is topological: an instruction's operands and a block's members come
/// before it (`hd_tir::ir::topo`). Where an operand comes later, its value
/// reads as unknown, which only loses a fold. A value is a scalar or a
/// fieldless variant, copied without allocating or repeating an effect;
/// knowing it never proves the instruction that made it has no effects,
/// so a fold keeps that instruction. Pure match decisions are cached in
/// this same forward pass: each switch reads its selected block's result,
/// and each block scans its members once, without a depth cutoff.
///
/// It follows inlined results (#1518): an inlined callee is a `Scope`
/// over a block its `return`s and final value leave with `Break`s, so a
/// block's value is the one value that its tail and every `Break` to it
/// agree on. A local stored once (whole) and never lent mutably reads as
/// the value stored. Cost: one pass over the instructions and one over
/// the `Break`s and block-member/case records, O(n + r) for n instructions
/// and r record words. Decision results use another four bytes per instruction.
struct Values {
    val: Vec<Option<Value>>,
    /// A pure decision's selected arm, or NONE when unknown. Blocks and
    /// switches are topological, so each result is available to its users.
    decision: Vec<u32>,
    /// PURE permits erasure; LITERAL copies construction IR intact.
    /// Constructors keep their ownership effects and cleanup scopes.
    pure: Vec<u8>,
    /// With vector shapes: a known vector's bytes in `bytes`, as an
    /// offset and a length, or `NONE` (an instruction that copies one
    /// shares its range); empty without shapes.
    vec: Vec<(u32, u32)>,
    bytes: Vec<u8>,
}

impl Values {
    /// `None` when a parameter `defaults` names does not exist. `calls`
    /// gives the result of a `Call` its caller knows (a flag method's
    /// solved value, `hd_opt::whole::solve_flags`); every other call's
    /// result is unknown.
    fn new(
        body: &Body,
        defaults: &[(u32, Value)],
        calls: &dyn Fn(usize) -> Option<Value>,
    ) -> Option<Self> {
        let params = params(body);
        let defaults = defaults
            .iter()
            .map(|&(parameter, value)| Some((*params.get(parameter as usize)?, value)))
            .collect::<Option<Vec<_>>>()?;
        Some(Self::compute(body, &defaults, calls))
    }

    /// Defaults already name valid local indices; call-only analysis has none.
    fn compute(
        body: &Body,
        defaults: &[(usize, Value)],
        calls: &dyn Fn(usize) -> Option<Value>,
    ) -> Self {
        Self::compute_with(body, defaults, calls, false, None, &mut || {})
    }

    /// With `arithmetic`, integer operators fold too, where exact
    /// ([`crate::scalar::arithmetic`]); with `shapes`, `std.simd`
    /// operations too, lane by lane ([`crate::lanes`]), into `vec`.
    fn compute_with(
        body: &Body,
        defaults: &[(usize, Value)],
        calls: &dyn Fn(usize) -> Option<Value>,
        arithmetic: bool,
        shapes: Option<Shapes<'_>>,
        visit: &mut impl FnMut(),
    ) -> Self {
        let n = body.len();
        let locals = body.local_ty.len();
        let mut writes = vec![0u32; locals];
        let mut assigned = vec![NONE; locals];
        // The local each reference value lends, through same-value
        // coercions, for the captures below.
        let mut lent = vec![NONE; n];
        // A store into a field or variant payload of a local writes it
        // too, with no value of the whole local; a mutable reference to it
        // may write it anywhere, so the local has no single value. So may
        // a shared one that a call may capture: a call with a result may
        // give the referent's address back (`address_of`), and a store
        // through that address writes the local where no row names it.
        // This is LLVM's `CaptureTracking` with `hd_opt::sroa`'s
        // nocapture test: a `void` or `bool` result cannot be the address.
        let mut has_constructor = false;
        let mut has_field_read = false;
        for i in 0..n {
            let [a, b] = body.data[i];
            let tag = body.tags[i];
            has_constructor |= matches!(tag, Tag::NewStruct | Tag::NewTuple);
            has_field_read |= tag == Tag::Read && a & hd_tir::ir::place::BARE_LOCAL == 0;
            let mutable = tag == Tag::Ref && b & ref_word::MUT != 0;
            if (tag == Tag::Store || mutable)
                && let Some(l) = body.local_in_place(a)
            {
                writes[l.idx()] += if mutable { 2 } else { 1 };
                assigned[l.idx()] = if !mutable && body.view(a).whole() {
                    b
                } else {
                    NONE
                };
            }
            if tag == Tag::Ref
                && let Some(l) = body.local_in_place(a)
            {
                lent[i] = l.raw();
            } else if body.same_value_coercion(i)
                && let Some(v) = Ref(a).as_inst()
                && (v.0 as usize) < i
            {
                lent[i] = lent[v.0 as usize];
            } else if matches!(
                tag,
                Tag::Call | Tag::CallValue | Tag::Await | Tag::AwaitValue
            ) && ![Ty::VOID, Ty::BOOL, Ty::NEVER].contains(&body.ty[i])
            {
                for &arg in body.call_args(i) {
                    if let Some(v) = Ref(arg).as_inst()
                        && let Some(&l) = lent.get(v.0 as usize)
                        && l != NONE
                    {
                        writes[l as usize] += 2;
                        assigned[l as usize] = NONE;
                    }
                }
            }
        }
        let mut seeded = vec![None; locals];
        for &(l, value) in defaults {
            if writes[l] == 0 && body.local_flags[l] & local_flags::CAPTURED_ASSIGNED == 0 {
                seeded[l] = Some(value);
            }
        }
        // The `Break`s to each block, bucketed by their target (a
        // counting sort: `from[t]..from[t + 1]` are target `t`'s values).
        let (from, breaks) = hd_tir::ir::buckets(n, |i| match body.tags[i] {
            Tag::Break => body
                .label_inst
                .get(body.data[i][0] as usize)
                .copied()
                .unwrap_or(NONE),
            _ => NONE,
        });
        let mut out = Self {
            val: vec![None; n],
            decision: vec![NONE; n],
            pure: vec![0; n],
            vec: if shapes.is_some() {
                vec![(NONE, 0); n]
            } else {
                Vec::new()
            },
            bytes: Vec::new(),
        };
        // A body with no closure captures nothing, whatever its checker
        // flags say (a template's derived body).
        let unread_flags = if body.sub_root.len() > 1 {
            local_flags::PARAM | local_flags::CAPTURED_ASSIGNED
        } else {
            local_flags::PARAM
        };
        let fields = arithmetic.then(|| hd_tir::ir::FieldStores::new(body));
        let immutable = (arithmetic && has_constructor && has_field_read)
            .then(|| immutable_fields::Fields::with_work(body, visit));
        // Constructor identity is separate from scalar value: knowing one
        // field never makes the whole aggregate a constant or erases effects.
        let mut constructors = if immutable.is_some() {
            vec![NONE; n]
        } else {
            Vec::new()
        };
        let mut arms = Arms::new(body);
        for i in 0..n {
            visit();
            let [a, b] = body.data[i];
            let constructor = |word: u32| {
                Ref(word)
                    .as_inst()
                    .and_then(|r| constructors.get(r.0 as usize))
                    .copied()
                    .unwrap_or(NONE)
            };
            if immutable.is_some() {
                constructors[i] = match body.tags[i] {
                    Tag::NewStruct | Tag::NewTuple => index(i),
                    Tag::Scope => constructor(a),
                    Tag::Coerce if transparent(body, i) => constructor(a),
                    Tag::Read => body
                        .local_read(i)
                        .and_then(|l| {
                            let fields = immutable.as_ref()?;
                            fields.whole_unchanged(l.idx()).then_some(())?;
                            let (_, value) = fields.initializer(l.idx())?;
                            Some(constructor(value))
                        })
                        .unwrap_or(NONE),
                    Tag::Block => {
                        let mut value = NONE;
                        let mut any = false;
                        let mut agree = true;
                        let tail = (b != NONE).then_some(b);
                        let live = breaks[from[i] as usize..from[i + 1] as usize]
                            .iter()
                            .filter(|&&k| arms.live(k, index(i)))
                            .map(|&k| body.data[k as usize][1]);
                        for word in tail.into_iter().chain(live) {
                            visit();
                            let next = constructor(word);
                            if next == NONE || any && value != next {
                                agree = false;
                            }
                            value = next;
                            any = true;
                        }
                        if any && agree { value } else { NONE }
                    }
                    _ => NONE,
                };
            }
            let v = match body.tags[i] {
                Tag::Block => {
                    out.decision[i] = out.block_arm(body, i, visit);
                    let breaks = &breaks[from[i] as usize..from[i + 1] as usize];
                    let tail = (b != NONE).then_some(b);
                    // A `Break` in an arm a decision rules out never runs.
                    let live = breaks
                        .iter()
                        .filter(|&&k| arms.live(k, index(i)))
                        .map(|&k| body.data[k as usize][1]);
                    out.agree(body, tail.into_iter().chain(live))
                }
                Tag::Scope => out.word(body, a),
                Tag::Call => calls(i),
                Tag::Read if let Some(word) = fields.as_ref().and_then(|rows| rows.reaching(i)) => {
                    out.word(body, word)
                }
                Tag::Read
                    if let Some(fields) = &immutable
                        && let Some((local, field)) = fields.field(i)
                        && crate::scalar::primitive(body.ty[i]).is_some()
                        && body.ty[i] != Ty::STRING =>
                {
                    fields
                        .initial_field(body, &constructors, local, field)
                        .filter(|&word| body.value_ty(word) == Some(body.ty[i]))
                        .and_then(|word| out.word(body, word))
                }
                Tag::Read if body.local_read(i).is_none() => {
                    // A whole copy of an instruction's value (a match's
                    // scrutinee) is that value.
                    body.decode_place(a).and_then(|p| match p.root {
                        hd_tir::ir::PlaceRoot::Value(r) if p.proj.is_empty() => out.word(body, r.0),
                        _ => None,
                    })
                }
                Tag::Read => body.local_read(i).and_then(|l| {
                    let l = l.idx();
                    seeded[l].or_else(|| {
                        // A body with no closure captures nothing, whatever
                        // its checker flags say (a template's derived body).
                        let flags = if body.sub_root.len() > 1 {
                            local_flags::PARAM | local_flags::CAPTURED_ASSIGNED
                        } else {
                            local_flags::PARAM
                        };
                        (writes[l] == 1 && body.local_flags[l] & flags == 0)
                            .then(|| out.word(body, assigned[l]))
                            .flatten()
                    })
                }),
                Tag::NewVariant if no_payload(body, i) => Some(Value::Variant(a)),
                Tag::Coerce if transparent(body, i) => out.word(body, a),
                Tag::Prim => {
                    let args = body.record(b);
                    let op = PrimOp::from_u32(a);
                    match (op, args) {
                        (Some(PrimOp::Not), [x]) if body.ty[i] == Ty::BOOL => {
                            match out.word(body, *x) {
                                Some(Value::Scalar(bits)) => {
                                    Some(Value::Scalar(u64::from(bits == 0)))
                                }
                                _ => None,
                            }
                        }
                        (Some(PrimOp::Conv), [x]) => {
                            let types = (
                                crate::scalar::primitive(body.value_ty(*x).unwrap_or(Ty::POISON)),
                                crate::scalar::primitive(body.ty[i]),
                            );
                            match (types, out.word(body, *x)) {
                                ((Some(from), Some(to)), Some(Value::Scalar(bits))) => {
                                    crate::scalar::convert(from, to, bits).map(Value::Scalar)
                                }
                                _ => None,
                            }
                        }
                        (Some(op), [x, y]) => match (
                            crate::scalar::primitive(body.value_ty(*x).unwrap_or(Ty::POISON)),
                            out.word(body, *x),
                            out.word(body, *y),
                        ) {
                            (Some(p), Some(Value::Scalar(x)), Some(Value::Scalar(y))) => {
                                crate::scalar::comparison(op, p, x, y)
                                    .or_else(|| {
                                        arithmetic
                                            .then(|| crate::scalar::arithmetic(op, p, x, y))
                                            .flatten()
                                    })
                                    .map(Value::Scalar)
                            }
                            _ => None,
                        },
                        _ => None,
                    }
                }
                Tag::And | Tag::Or if body.ty[i] == Ty::BOOL => {
                    match (body.tags[i], out.word(body, a), out.word(body, b)) {
                        (Tag::And, Some(Value::Scalar(0)), _) => Some(Value::Scalar(0)),
                        (Tag::Or, Some(Value::Scalar(bits)), _) if bits != 0 => {
                            Some(Value::Scalar(1))
                        }
                        // A non-deciding left operand: the right decides.
                        (_, Some(Value::Scalar(_)), right) => right,
                        // An unknown left operand: a right one that decides
                        // the operator alone decides it either way, as
                        // Kleene's strong three-valued `and` and `or` do.
                        (Tag::And, None, Some(Value::Scalar(0))) => Some(Value::Scalar(0)),
                        (Tag::Or, None, Some(Value::Scalar(bits))) if bits != 0 => {
                            Some(Value::Scalar(1))
                        }
                        _ => None,
                    }
                }
                Tag::If | Tag::Match => {
                    let chosen = out.chosen(body, i);
                    arms.decide(i, chosen);
                    if let Some(k) = chosen {
                        // A scalar-pattern decision can be an If chain as
                        // well as a switch. Its selected block may end in
                        // the enclosing match's ToArm marker.
                        out.decision[i] = out.decision[k as usize];
                        out.word(body, k)
                    } else {
                        // An undecided decision whose every arm makes one
                        // value makes it whichever runs.
                        let arms = body.record(b);
                        let arms = if body.tags[i] == Tag::Match {
                            arms.get(1..).unwrap_or_default()
                        } else {
                            arms
                        };
                        if arms.len() < 2 || arms.contains(&NONE) {
                            None
                        } else {
                            out.agree(body, arms.iter().copied())
                        }
                    }
                }
                Tag::SwitchTag | Tag::SwitchInt => {
                    let selected = out.switched_with(body, i, visit);
                    arms.decide(i, selected);
                    if let Some(block) = selected {
                        out.decision[i] = out.decision[block as usize];
                    }
                    None
                }
                _ => None,
            };
            let mut v = v;
            if let Some(shapes) = shapes
                && v.is_none()
            {
                // The one word whose vector this instruction copies.
                let copied = match body.tags[i] {
                    Tag::Scope => Some(a),
                    Tag::Coerce if transparent(body, i) => Some(a),
                    Tag::Read => match body.local_read(i) {
                        Some(l) => (writes[l.idx()] == 1
                            && body.local_flags[l.idx()] & unread_flags == 0)
                            .then_some(assigned[l.idx()]),
                        None => body.decode_place(a).and_then(|p| match p.root {
                            PlaceRoot::Value(r) if p.proj.is_empty() => Some(r.0),
                            _ => None,
                        }),
                    },
                    _ => None,
                };
                if let Some(w) = copied {
                    out.vec[i] = out.vector(w).unwrap_or((NONE, 0));
                } else if body.tags[i] == Tag::Block {
                    let breaks = &breaks[from[i] as usize..from[i + 1] as usize];
                    let tail = (b != NONE).then_some(b);
                    let live = breaks
                        .iter()
                        .filter(|&&k| arms.live(k, index(i)))
                        .map(|&k| body.data[k as usize][1]);
                    out.vec[i] = out.vector_agree(tail.into_iter().chain(live));
                } else {
                    match out.lanes(body, i, shapes) {
                        Some(Out::Scalar(bits)) => v = Some(Value::Scalar(bits)),
                        Some(Out::Vector(bytes)) => {
                            out.vec[i] = (index(out.bytes.len()), index(bytes.len()));
                            out.bytes.extend_from_slice(&bytes);
                        }
                        None => {}
                    }
                }
            }
            out.val[i] = v;
            out.pure[i] = out.pure_at(body, i);
        }
        out
    }

    /// The known vector of word `w`, as its range in `bytes`.
    fn vector(&self, w: u32) -> Option<(u32, u32)> {
        self.vec
            .get(w as usize)
            .copied()
            .filter(|&(at, _)| at != NONE && w & Ref::CONST_BIT == 0)
    }

    fn vector_bytes(&self, w: u32) -> Option<&[u8]> {
        let (at, len) = self.vector(w)?;
        self.bytes.get(at as usize..(at + len) as usize)
    }

    /// The one vector every word in `words` has, as [`Values::agree`].
    fn vector_agree(&self, words: impl Iterator<Item = u32>) -> (u32, u32) {
        let mut out: Option<(u32, u32)> = None;
        for w in words {
            let (Some(v), Some(bytes)) = (self.vector(w), self.vector_bytes(w)) else {
                return (NONE, 0);
            };
            if let Some(o) = out
                && self.bytes.get(o.0 as usize..(o.0 + o.1) as usize) != Some(bytes)
            {
                return (NONE, 0);
            }
            out = Some(v);
        }
        out.unwrap_or((NONE, 0))
    }

    /// `Prim` or `Vector` instruction `i` on known operands, lane by
    /// lane; a `Prim` only on vectors (its scalar form is above).
    fn lanes(&self, body: &Body, i: usize, shapes: Shapes<'_>) -> Option<Out> {
        let [a, b] = body.data[i];
        if !matches!(body.tags[i], Tag::Prim | Tag::Vector) {
            return None;
        }
        let words = body.record(b);
        let args: Option<Vec<Arg<'_>>> = words
            .iter()
            .map(|&w| match self.vector_bytes(w) {
                Some(bytes) => Some(Arg::Vector(bytes)),
                None => match self.word(body, w)? {
                    Value::Scalar(bits) => Some(Arg::Scalar(bits)),
                    Value::Variant(_) => None,
                },
            })
            .collect();
        let shape = |w: u32| shapes(body.value_ty(w).unwrap_or(Ty::POISON));
        match body.tags[i] {
            Tag::Prim => {
                let first = shape(*words.first()?)?;
                lanes::prim(PrimOp::from_u32(a)?, first, shapes(body.ty[i])?, &args?)
                    .map(Out::Vector)
            }
            Tag::Vector => {
                let operands: Vec<Option<Shape>> = words.iter().map(|&w| shape(w)).collect();
                lanes::vector(VecOp::from_u32(a)?, shapes(body.ty[i]), &operands, &args?)
            }
            _ => None,
        }
    }

    /// Erasure/copy flags from operands, in the existing topological walk.
    fn pure_at(&self, body: &Body, i: usize) -> u8 {
        let [a, b] = body.data[i];
        let word = |w: u32| {
            if w == NONE || w & Ref::CONST_BIT != 0 {
                PURE | LITERAL
            } else {
                self.pure[w as usize]
            }
        };
        let words = |xs: &[u32]| xs.iter().fold(PURE | LITERAL, |p, &r| p & word(r));
        match body.tags[i] {
            Tag::Block => {
                word(b)
                    & body.record(a).iter().fold(PURE | LITERAL, |p, &m| {
                        let [ma, mb] = body.data[m as usize];
                        p & match body.tags[m as usize] {
                            Tag::Block => PURE | LITERAL,
                            Tag::Break
                                if body.label_inst.get(ma as usize).map(|&t| t as usize)
                                    == Some(i) =>
                            {
                                word(mb)
                            }
                            _ => self.pure[m as usize],
                        }
                    })
            }
            Tag::Scope if body.record(b).is_empty() => word(a),
            Tag::Read if body.local_read(i).is_some() => {
                PURE | (u8::from(self.val[i].is_some()) * LITERAL)
            }
            // A read through fields and references, which cannot fail
            // and writes nothing, goes when nothing uses it, as a local's
            // does: a load from a valid pointer is trivially dead
            // (LLVM's `isInstructionTriviallyDead`).
            Tag::Read if b != ReadMode::Move as u32 => {
                let view = body.view(a);
                let steps = view
                    .steps(body)
                    .all(|p| matches!(p, Proj::Field(_) | Proj::Deref));
                match view.root {
                    _ if !steps => 0,
                    Root::Local(_) => PURE,
                    Root::Value(v) => PURE & word(v),
                    _ => 0,
                }
            }
            Tag::NewVariant if no_payload(body, i) => PURE | LITERAL,
            Tag::NewStruct | Tag::NewVariant => LITERAL & words(body.record(b)),
            Tag::NewTuple => LITERAL & word(a) & words(body.record(b)),
            Tag::Coerce if transparent(body, i) => word(a),
            Tag::Prim if total_primitive(a) || self.known(i) => words(body.record(b)),
            Tag::Vector if self.known(i) => words(body.record(b)),
            Tag::And | Tag::Or => word(a) & word(b),
            _ => 0,
        }
    }

    /// Whether instruction `i`'s scalar or vector value is known.
    fn known(&self, i: usize) -> bool {
        self.val[i].is_some() || self.vector(index(i)).is_some()
    }

    /// The value of operand word `w`: a constant, or an instruction's.
    fn word(&self, body: &Body, w: u32) -> Option<Value> {
        if w == NONE {
            return None;
        }
        if w & Ref::CONST_BIT != 0 {
            let &(ty, bits) = body.consts.get((w & !Ref::CONST_BIT) as usize)?;
            return (ty != Ty::STRING).then_some(Value::Scalar(bits));
        }
        self.val.get(w as usize).copied().flatten()
    }

    /// The one value every word in `words` has, if there is at least one.
    fn agree(&self, body: &Body, words: impl Iterator<Item = u32>) -> Option<Value> {
        let mut out = None;
        for w in words {
            let v = self.word(body, w)?;
            if out.is_some_and(|o| o != v) {
                return None;
            }
            out = Some(v);
        }
        out
    }

    /// The block decision `i` (an `If` on a `bool` or a `Match`) runs,
    /// where its operand's value decides it.
    fn chosen(&self, body: &Body, i: usize) -> Option<u32> {
        let blocks = body.record(body.data[i][1]);
        let block = match body.tags[i] {
            Tag::Match => blocks.get(self.arm(blocks[0])? as usize + 1),
            Tag::If => blocks.get(self.taken(body, i)?),
            _ => None,
        };
        block.copied().filter(|&k| k != NONE)
    }

    /// The arm `If` `i` on a `bool` runs, 0 or 1, where its condition's
    /// value decides it; the arm may be absent (`NONE`).
    fn taken(&self, body: &Body, i: usize) -> Option<usize> {
        let a = body.data[i][0];
        let bool_cond = body.ty.get(a as usize) == Some(&Ty::BOOL)
            || (a & Ref::CONST_BIT != 0
                && body
                    .consts
                    .get((a & !Ref::CONST_BIT) as usize)
                    .is_some_and(|c| c.0 == Ty::BOOL));
        match self.word(body, a).filter(|_| bool_cond)? {
            Value::Scalar(bits) => Some(usize::from(bits == 0)),
            Value::Variant(_) => None,
        }
    }

    /// The block switch `i` runs, where its operand's value decides it.
    fn switched(&self, body: &Body, i: usize) -> Option<u32> {
        self.switched_with(body, i, &mut || {})
    }

    fn switched_with(&self, body: &Body, i: usize, visit: &mut impl FnMut()) -> Option<u32> {
        let rec = body.record(body.data[i][1]);
        // A switch of no cases runs its default, whatever its operand
        // (`hd_opt::known_variant` leaves a decided test so).
        if let &[default] = rec {
            return (default != NONE).then_some(default);
        }
        let key = match (body.tags[i], self.word(body, body.data[i][0])?) {
            (Tag::SwitchTag, Value::Variant(tag)) => tag,
            (Tag::SwitchInt, Value::Scalar(bits)) => {
                u32::try_from(bits & u64::from(u32::MAX)).ok()?
            }
            _ => return None,
        };
        let (&default, pairs) = rec.split_last()?;
        let block = pairs
            .as_chunks::<2>()
            .0
            .iter()
            .find(|case| {
                visit();
                case[0] == key
            })
            .map_or(default, |case| case[1]);
        (block != NONE).then_some(block)
    }

    /// A cached pure decision result; unknown conditions and effects stay
    /// unknown. No query walks a shared decision path again.
    fn arm(&self, block: u32) -> Option<u32> {
        let arm = self.decision[block as usize];
        (arm != NONE).then_some(arm)
    }

    /// Summarize a block after its members. Each block-member edge is read
    /// once here, and each switch reads its already computed successor.
    /// Total work is O(instructions + record words), with no native recursion
    /// or depth limit; the cache costs one u32 per instruction.
    fn block_arm(&self, body: &Body, block: usize, visit: &mut impl FnMut()) -> u32 {
        for &i in body.record(body.data[block][0]) {
            visit();
            let i = i as usize;
            let a = body.data[i][0];
            match body.tags[i] {
                Tag::Block => {}
                Tag::Read if self.pure[i] & PURE != 0 || self.val[i].is_some() => {}
                Tag::ToArm => return a,
                Tag::If | Tag::SwitchTag | Tag::SwitchInt => {
                    return self.decision[i];
                }
                // Scalar folding can leave pure operations and identity
                // coercions before a switch or arm marker. They do not
                // change its decision; a known but effectful call still does.
                _ if self.pure[i] & PURE != 0 => {}
                _ => return NONE,
            }
        }
        NONE
    }
}

/// Which arms the decisions seen so far rule out, for [`Values`]: the
/// executable-edge half of SCCP (Wegman and Zadeck) for the one question a
/// block's value asks, whether a `Break` to it can run. Each block knows
/// its enclosing block, and each arm its decision; a decision comes before
/// the block that holds it (`hd_tir::ir::topo`), so by the time a block
/// reads its `Break`s, every decision between them and it is settled. The
/// walk up from a `Break` keeps union-find's path compression: `jump[x]`
/// skips blocks already found live, so all walks together cost near O(n).
struct Arms {
    /// Per instruction: the block that lists it, or `NONE`.
    parent: Vec<u32>,
    /// Per arm block: its decision, or `NONE`.
    decision: Vec<u32>,
    /// Per decision: the arm block it runs, once settled, or `NONE`.
    chosen: Vec<u32>,
    /// Per block: an enclosing block such that every block strictly
    /// between them is live, or `NONE` for the parent.
    jump: Vec<u32>,
}

impl Arms {
    fn new(body: &Body) -> Self {
        let n = body.len();
        let mut parent = vec![NONE; n];
        let mut decision = vec![NONE; n];
        for i in 0..n {
            let [a, b] = body.data[i];
            let tag = body.tags[i];
            if tag == Tag::Block {
                for &m in body.record(a) {
                    if let Some(p) = parent.get_mut(m as usize) {
                        *p = index(i);
                    }
                }
            }
            // A switch's odd record words and its final default are
            // successors; an If or Match lists blocks directly.
            let switch = matches!(tag, Tag::SwitchTag | Tag::SwitchInt);
            let arms = match tag {
                Tag::If | Tag::Match | Tag::SwitchTag | Tag::SwitchInt => body.record(b),
                _ => &[],
            };
            for (j, &k) in arms.iter().enumerate() {
                if (!switch || j % 2 == 1 || j + 1 == arms.len())
                    && let Some(d) = decision.get_mut(k as usize)
                {
                    *d = index(i);
                }
            }
        }
        Self {
            parent,
            decision,
            chosen: vec![NONE; n],
            jump: vec![NONE; n],
        }
    }

    fn decide(&mut self, i: usize, arm: Option<u32>) {
        self.chosen[i] = arm.unwrap_or(NONE);
    }

    /// The block enclosing `x`: the block that lists it, or for an arm
    /// listed by none, the one that lists its decision.
    fn up(&self, x: u32) -> u32 {
        match self.parent[x as usize] {
            NONE => match self.decision[x as usize] {
                NONE => NONE,
                d => self.parent[d as usize],
            },
            p => p,
        }
    }

    /// Whether `Break` `k` can run as far as its target block `t`: no
    /// block between them is an arm its settled decision does not run.
    fn live(&mut self, k: u32, t: u32) -> bool {
        let mut seen = Vec::new();
        let mut x = self.up(k);
        let alive = loop {
            if x == NONE || x >= t {
                break true;
            }
            let d = self.decision[x as usize];
            if d != NONE && self.chosen[d as usize] != NONE && self.chosen[d as usize] != x {
                break false;
            }
            seen.push(x);
            x = match self.jump[x as usize] {
                NONE => self.up(x),
                j => j,
            };
        };
        for s in seen {
            self.jump[s as usize] = x;
        }
        alive
    }
}

/// `n`, a length or position in a body's columns, as a TIR word.
fn index(n: usize) -> u32 {
    hd_tir::ir::u32_of(n)
}

/// The value of `body`'s root when its local `param` holds `value`, with
/// exact integer arithmetic folded as well, for a closure the program is
/// built with (`std-simd.from-fn.constant`). `None` when the value is not
/// known, a step would panic in a debug build included. Cost: [`Values`].
#[must_use]
pub fn result_given(body: &Body, param: usize, value: u64) -> Option<u64> {
    let root = *body.sub_root.first()?;
    let seed = [(param, Value::Scalar(value))];
    match Values::compute_with(body, &seed, &|_| None, true, None, &mut || {}).word(body, root)? {
        Value::Scalar(bits) => Some(bits),
        Value::Variant(_) => None,
    }
}

/// The known scalar value of each instruction of `body`, exact integer
/// arithmetic folded too: the build-time constants of a list literal
/// (`std-simd.from-list.constant`). `None` where unknown, a step that
/// would panic in a debug build included. Cost: [`Values`], O(n).
#[must_use]
pub fn known_scalars(body: &Body) -> Vec<Option<u64>> {
    let values = Values::compute_with(body, &[], &|_| None, true, None, &mut || {});
    values
        .val
        .into_iter()
        .map(|v| match v? {
            Value::Scalar(bits) => Some(bits),
            Value::Variant(_) => None,
        })
        .collect()
}

/// The item's parameter locals, excluding parameters of nested functions.
fn params(body: &Body) -> Vec<usize> {
    let mut nested = vec![false; body.local_ty.len()];
    for sub in 1..body.sub_params.len() {
        for &l in body.sub_param_locals(sub) {
            nested[l as usize] = true;
        }
    }
    body.local_flags
        .iter()
        .enumerate()
        .filter_map(|(l, &f)| (f & local_flags::PARAM != 0 && !nested[l]).then_some(l))
        .collect()
}

/// Fold the decisions [`Values`] decides and remove what they no longer
/// run: LLVM `SimplifyCFG`'s constant-branch fold, over the values `defaults`
/// seeds and those the body computes itself (an inlined trait method's
/// constant result among them, #1518). Ordinary instances with nothing to
/// fold keep their original identity: `None`, and no copy is made. Cost:
/// [`Values`], then, only when something folds, one copy and one marking
/// walk, O(n).
#[must_use]
pub fn specialize(body: &Body, defaults: &[(u32, Value)]) -> Option<Body> {
    specialize_values(body, &Values::new(body, defaults, &|_| None)?, None)
}

/// [`specialize`] after inlining, in a release build: the integer
/// operators fold too where exact ([`crate::scalar::arithmetic`]), and
/// each `std.simd` operation on known operands becomes its constant
/// ([`crate::lanes`]), as LLVM's `InstCombine` and `SCCP` fold an inlined
/// callee's vector constants; then each value only folded operations
/// read goes, as LLVM's trivially dead instructions do. A vector result
/// is a `Vector` `Const`, or a `Splat` of its one lane, a form each
/// backend lowers; a `Splat` or `Const` already is one, and a mask stays
/// as built. Cost: [`Values`], O(n) plus the folded vectors' bytes, then
/// as [`specialize`], and one backward sweep for the dead values.
/// With `swept`, an earlier pass left instructions nothing reaches (a
/// decided test's other targets), which go even when nothing here folds.
#[must_use]
pub fn fold(body: &Body, shapes: Shapes<'_>, swept: bool) -> Option<Body> {
    let values = Values::compute_with(body, &[], &|_| None, true, Some(shapes), &mut || {});
    specialize_swept(body, &values, Some(shapes), swept)
}

fn specialize_values(body: &Body, values: &Values, shapes: Option<Shapes<'_>>) -> Option<Body> {
    specialize_swept(body, values, shapes, false)
}

fn specialize_swept(
    body: &Body,
    values: &Values,
    shapes: Option<Shapes<'_>>,
    swept: bool,
) -> Option<Body> {
    // A decisive short-circuit operand is itself a branch. Replace the
    // operator, not just an enclosing decision, so reachability does not
    // retain the unevaluated right-hand block. Keep the left operand as an
    // identity coercion because proving its value does not prove it has no
    // effects. A non-deciding left operand leaves the operator: its
    // right-hand block runs.
    let decisive = |i: usize| match (body.tags[i], values.word(body, body.data[i][0])) {
        (Tag::And, Some(Value::Scalar(0))) => body.ty[i] == Ty::BOOL,
        (Tag::Or, Some(Value::Scalar(bits))) => bits != 0 && body.ty[i] == Ty::BOOL,
        _ => false,
    };
    let folds: Vec<(usize, Fold)> = (0..body.len())
        .filter_map(|i| match body.tags[i] {
            Tag::And | Tag::Or if decisive(i) => Some((i, Fold::Left)),
            Tag::And | Tag::Or => {
                let left = body.data[i][0];
                let pure = left & Ref::CONST_BIT != 0
                    || values
                        .pure
                        .get(left as usize)
                        .is_some_and(|p| p & PURE != 0);
                let identity = match (body.tags[i], values.word(body, left)) {
                    (Tag::And, Some(Value::Scalar(bits))) => bits != 0,
                    (Tag::Or, Some(Value::Scalar(0))) => true,
                    _ => false,
                };
                (pure && identity).then_some((i, Fold::Right))
            }
            // Primitive evaluation records scalar bits or no value. Share
            // the fallback with every other operation that cannot fold.
            Tag::Prim | Tag::Vector
                if values.pure[i] & PURE != 0
                    && let Some(Value::Scalar(bits)) = values.val[i] =>
            {
                Some((i, Fold::Scalar(bits)))
            }
            Tag::Prim | Tag::Vector
                if values.pure[i] & PURE != 0
                    && !(body.tags[i] == Tag::Vector
                        && matches!(
                            VecOp::from_u32(body.data[i][0]),
                            Some(VecOp::Const | VecOp::Splat)
                        ))
                    && let Some(shape) = shapes.and_then(|f| f(body.ty[i])).filter(|s| !s.mask)
                    && let Some(bytes) = values.vector_bytes(index(i)) =>
            {
                Some((i, Fold::Vector(shape, bytes)))
            }
            // A literal condition is the backend's to fold, as it folds
            // `if true:` (with no block left around the arm): this pass
            // folds what only the instance's own values decide.
            Tag::If if body.data[i][0] & Ref::CONST_BIT == 0 => {
                values.taken(body, i).map(|k| (i, Fold::Arm(k)))
            }
            Tag::Match => values.chosen(body, i).map(|k| (i, Fold::Scope(k))),
            _ => None,
        })
        .collect();
    if folds.is_empty() && !swept {
        return None;
    }
    // A pure condition only its folded decision used goes too, as
    // dead-code elimination would remove it: an inlined trait method's
    // constant body leaves no empty block behind.
    let mut uses = vec![0u32; body.len()];
    for i in 0..body.len() {
        slots(body, i, |_, v, w| {
            if matches!(w, Word::Value(_) | Word::Provider)
                && v & Ref::CONST_BIT == 0
                && let Some(u) = uses.get_mut(v as usize)
            {
                *u += 1;
            }
        });
    }
    let mut out = body.clone();
    let empty = index(out.extra.len());
    out.extra.push(0);
    for (i, fold) in folds {
        match fold {
            // A decision left with one arm that never finishes never
            // finishes either, so what follows it in its block is dead
            // (`mark`): a let-else whose `else` is the arm that runs
            // leaves its bindings unstored, and their reads go with it.
            Fold::Scope(block) => {
                out.tags[i] = Tag::Scope;
                out.data[i] = [block, empty];
                if body.ty[block as usize] == Ty::NEVER {
                    out.ty[i] = Ty::NEVER;
                }
            }
            // The `if` stays, on its condition's constant, so the backend
            // folds it as it folds `if true:` (no block is left around the
            // arm); the arm that cannot run keeps only an `Unreachable`.
            Fold::Arm(k) => {
                let [cond, arms] = body.data[i];
                let at = index(out.consts.len());
                out.consts.push((Ty::BOOL, u64::from(k == 0)));
                out.data[i][0] = Ref::konst(at).0;
                let c = cond as usize;
                if uses.get(c) == Some(&1) && values.pure[c] & PURE != 0 {
                    out.tags[c] = Tag::Block;
                    out.data[c] = [empty, NONE];
                    out.ty[c] = Ty::VOID;
                }
                if let Some(&dead) = body.record(arms).get(1 - k) {
                    unreachable_arm(&mut out, dead);
                }
                if let Some(&taken) = body.record(arms).get(k)
                    && body.ty.get(taken as usize) == Some(&Ty::NEVER)
                {
                    out.ty[i] = Ty::NEVER;
                }
            }
            Fold::Right => {
                // A short-circuit RHS is an owned block, not an already
                // computed value. Scope executes that block exactly once.
                out.tags[i] = Tag::Scope;
                out.data[i] = [body.data[i][1], empty];
            }
            Fold::Left => identity_value(&mut out, i, body.data[i][0]),
            Fold::Scalar(bits) => {
                let at = index(out.consts.len());
                out.consts.push((body.ty[i], bits));
                identity_value(&mut out, i, Ref::konst(at).0);
            }
            Fold::Vector(shape, bytes) => constant_vector(&mut out, i, shape, bytes),
        }
    }
    // Remove unreachable instructions, not just their calls: otherwise the
    // emitter could still reserve suspension states and frame fields.
    let mut live = mark(&out);
    // A loan begun in an arm that never runs never begins, so its close
    // after the decision goes too.
    for i in 0..out.len() {
        if live[i]
            && out.tags[i] == Tag::LoanClose
            && live.get(out.data[i][0] as usize) == Some(&false)
        {
            live[i] = false;
        }
    }
    for (i, reached) in live.iter().enumerate() {
        if !reached {
            out.tags[i] = Tag::Block;
            out.data[i] = [empty, NONE];
            out.ty[i] = Ty::VOID;
        }
    }
    if shapes.is_some() {
        dead_values(&mut out, values, &mut live, empty);
    }
    // A block whose tail comes after a member that never finishes has no
    // value, as a dead arm's block has none (`unreachable_arm`).
    for i in 0..out.len() {
        let tail = out.data[i][1];
        if live[i]
            && out.tags[i] == Tag::Block
            && tail != NONE
            && tail & Ref::CONST_BIT == 0
            && !live[tail as usize]
        {
            out.data[i][1] = NONE;
        }
    }
    out.fallback.retain(|f| live[f[0] as usize]);
    out.held_args
        .retain(|r| live[r.0 as usize] && live[r.1 as usize]);
    // A call the fold replaced by its value is a call no more: its
    // call-loan rows go with it, as a dead one's do (invariant 16).
    out.loan_slots
        .retain(|r| live[r.call as usize] && out.tags[r.call as usize].takes_call_loans());
    Some(out)
}

/// A copy of `body` that only makes its result, where the result is a
/// known value and running the body has no effect: the inliner's copy of
/// a function whose every way out gives one constant (a derived per-type
/// flag over its members' flags, once their copies are folded too, #1518)
/// is one instruction, however large it was. Like LLVM's IPSCCP
/// replacing a call to a function that returns a constant. `None` for any
/// other body, one with sub-bodies, or one already that small. Cost: one
/// pass of [`Values`], O(n).
#[must_use]
pub fn collapse(body: &Body) -> Option<Body> {
    let &[root] = body.sub_root.as_slice() else {
        return None;
    };
    let values = Values::compute(body, &[], &|_| None);
    values
        .word(body, root)
        .filter(|_| values.pure[root as usize] & PURE != 0)
        .and_then(|value| collapsed(body, root, value))
        .or_else(|| (values.pure[root as usize] & LITERAL != 0).then(|| body.clone()))
}

/// [`collapse`] for a body whose effects all stay in its own frame: it
/// writes only its own locals, makes values, and calls only what
/// `quiet(body, i)` vouches for (a `Call` or a `Drop` with no effect a
/// caller sees: a generated structure handle, a type with no drop glue).
/// A derived flag runs a describer over its type, which binds handles and
/// lends a describer local, and still only makes its result (#1445). Like
/// LLVM's `FunctionAttrs` inferring `readnone` from local-only stores
/// before IPSCCP folds its calls. Cost: one pass, O(n).
#[must_use]
pub fn collapse_quiet(body: &Body, quiet: &dyn Fn(&Body, usize) -> bool) -> Option<Body> {
    if !local_only(body, quiet) {
        return None;
    }
    constant_copy(body, value_given(body, &|_| None)?)
}

/// Whether running `body` has no effect its caller sees: its one root
/// only writes its own locals, makes values, and calls only what
/// `quiet(body, i)` vouches for ([`collapse_quiet`]'s test). Cost: one
/// pass, O(n).
#[must_use]
pub fn local_only(body: &Body, quiet: &dyn Fn(&Body, usize) -> bool) -> bool {
    if body.sub_root.len() != 1 {
        return false;
    }
    for i in 0..body.len() {
        let a = body.data[i][0];
        let ok = match body.tags[i] {
            Tag::Block
            | Tag::Scope
            | Tag::Break
            | Tag::ToArm
            | Tag::If
            | Tag::Match
            | Tag::SwitchTag
            | Tag::SwitchInt
            | Tag::Unreachable
            | Tag::Read
            | Tag::Ref
            | Tag::LoanEnd
            // A run-time loan's statements change nothing a caller sees.
            | Tag::LoanBegin
            | Tag::LoanClose
            | Tag::OwnLoans
            | Tag::Release
            | Tag::NewStruct
            | Tag::NewVariant
            | Tag::NewTuple
            | Tag::And
            | Tag::Or => true,
            Tag::Coerce => transparent(body, i),
            Tag::Prim => PrimOp::from_u32(a) == Some(PrimOp::Not),
            // A store into a local of its own, not a parameter's referent.
            Tag::Store => body.decode_place(a).is_some_and(|p| {
                matches!(p.root, hd_tir::ir::PlaceRoot::Local(l)
                    if body.local_flags[l.idx()] & local_flags::PARAM == 0)
                    && !p.proj.contains(&hd_tir::ir::Proj::Deref)
            }),
            Tag::Call | Tag::Drop => quiet(body, i),
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// The value `body`'s root makes when each `Call` `calls` answers
/// returns that answer ([`Values`] over the seeded results), or `None`
/// when that does not decide it. An unknown result decides an operator or
/// a decision only where every value it could take gives one answer, as
/// Kleene's strong three-valued logic reads unknowns. Cost: one pass,
/// O(n).
#[must_use]
pub fn value_given(body: &Body, calls: &dyn Fn(usize) -> Option<Value>) -> Option<Value> {
    let &[root] = body.sub_root.as_slice() else {
        return None;
    };
    Values::compute(body, &[], calls).word(body, root)
}

/// The explicit case targets and the default of a switch record.
fn switch_blocks(body: &Body, record: u32) -> impl Iterator<Item = u32> + '_ {
    let row = body.record(record);
    row.iter()
        .enumerate()
        .filter_map(move |(j, &block)| (j % 2 == 1 || j + 1 == row.len()).then_some(block))
}

/// Reachable instructions under independently proved call results, without
/// copying or rewriting the body. Known results never erase their producers.
/// Values and normal completion are computed once in topological order; an
/// explicit worklist marks each reachable instruction and its operand edges.
#[must_use]
pub fn reachable_given(body: &Body, calls: &dyn Fn(usize) -> Option<Value>) -> Vec<bool> {
    reachable_given_with(body, calls, &mut || {})
}

fn reachable_given_with(
    body: &Body,
    calls: &dyn Fn(usize) -> Option<Value>,
    visit: &mut impl FnMut(),
) -> Vec<bool> {
    let values = Values::compute(body, &[], calls);
    let chosen = |i: usize| match body.tags[i] {
        Tag::If | Tag::Match => values.chosen(body, i),
        Tag::SwitchTag | Tag::SwitchInt => values.switched(body, i),
        _ => None,
    };
    let mut finishes = vec![true; body.len()];
    for i in 0..body.len() {
        visit();
        finishes[i] = if let Some(block) = chosen(i) {
            block == NONE || finishes.get(block as usize).copied().unwrap_or(true)
        } else if body.tags[i] == Tag::Block {
            let [members, tail] = body.data[i];
            let mut end = true;
            for &member in body.record(members) {
                visit();
                if body.tags[member as usize] != Tag::Block && !finishes[member as usize] {
                    end = false;
                    break;
                }
            }
            end && (tail == NONE || Ref(tail).as_inst().is_none_or(|v| finishes[v.0 as usize]))
        } else {
            body.ty[i] != Ty::NEVER
        };
    }
    let mut live = vec![false; body.len()];
    let mut work = body
        .sub_root
        .first()
        .copied()
        .into_iter()
        .collect::<Vec<_>>();
    while let Some(word) = work.pop() {
        visit();
        let Some(at) = Ref(word).as_inst().filter(|v| (v.0 as usize) < body.len()) else {
            continue;
        };
        let i = at.0 as usize;
        if live[i] {
            continue;
        }
        live[i] = true;
        let [a, b] = body.data[i];
        if body.tags[i] == Tag::Block {
            let mut end = true;
            for &member in body.record(a) {
                visit();
                if body.tags[member as usize] == Tag::Block {
                    continue;
                }
                work.push(member);
                if !finishes[member as usize] {
                    end = false;
                    break;
                }
            }
            if end {
                work.push(b);
            }
            continue;
        }
        if let Some(block) = chosen(i) {
            work.push(a);
            work.push(block);
            continue;
        }
        if matches!(body.tags[i], Tag::And | Tag::Or)
            && let Some(Value::Scalar(value)) = values.word(body, a)
            && ((body.tags[i] == Tag::And && value == 0) || (body.tags[i] == Tag::Or && value != 0))
        {
            work.push(a);
            continue;
        }
        if body.tags[i] == Tag::Closure
            && let Some(&root) = body.sub_root.get(a as usize)
        {
            work.push(root);
        }
        if let Some(arguments) = body.value_operands(i) {
            work.extend(arguments);
        }
        if matches!(body.tags[i], Tag::If | Tag::Match) {
            work.push(a);
            work.extend_from_slice(body.record(b));
            continue;
        }
        if matches!(body.tags[i], Tag::SwitchTag | Tag::SwitchInt) {
            work.push(a);
            work.extend(switch_blocks(body, b));
            continue;
        }
        for (op, word) in [body.tags[i].operands().0, body.tags[i].operands().1]
            .into_iter()
            .zip([a, b])
        {
            match op {
                Op::Value => work.push(word),
                Op::Block => {
                    if body.tags.get(word as usize) == Some(&Tag::Block) {
                        work.push(word);
                    }
                }
                Op::Blocks => work.extend_from_slice(body.record(word)),
                // Value lists were visited by value_operands; metadata,
                // identities and places do not select a control-flow block.
                Op::None
                | Op::Inst
                | Op::Label
                | Op::Meta
                | Op::Values
                | Op::Record
                | Op::Place => {}
            }
        }
    }
    live
}

/// `body` as one instruction that makes `value` ([`collapse`]'s copy);
/// `None` for a body already that small.
#[must_use]
pub fn constant_copy(body: &Body, value: Value) -> Option<Body> {
    let &[root] = body.sub_root.as_slice() else {
        return None;
    };
    collapsed(body, root, value)
}

/// `body` as one instruction that makes `value`, its root's result.
fn collapsed(body: &Body, root: u32, value: Value) -> Option<Body> {
    let (ty, syn) = (body.ty[root as usize], body.syn[root as usize]);
    let mut out = Body::new(body.item, body.kind);
    // A constant copy has no operands, labels or non-parameter locals.
    // Keeping their dead tables makes a one-row result grow with every
    // enclosing copy, defeating both folding and the inliner's metadata
    // bound. Preserve only the argument contract; Values excludes string
    // constants, so no literal table is referenced by the known value.
    for local in hd_tir::own::params(body) {
        let local = local as usize;
        out.local_ty.push(body.local_ty[local]);
        out.local_name.push(body.local_name[local]);
        out.local_syn.push(body.local_syn[local]);
        out.local_flags.push(body.local_flags[local]);
    }
    out.sub_params.push(Range32::default());
    out.sub_flags.clone_from(&body.sub_flags);
    out.label.clone_from(&body.label);
    // An instruction the fold made has no checker instruction of its own;
    // a body with no anchors (the checker's) keeps none.
    let anchored = !body.anchors.is_empty();
    let mut push = |tag: Tag, data: [u32; 2], ty: Ty| {
        out.tags.push(tag);
        out.data.push(data);
        out.ty.push(ty);
        out.syn.push(syn);
        if anchored {
            out.anchors.push(NONE);
        }
        index(out.tags.len() - 1)
    };
    // Records: an empty one, then the root's list.
    let empty = 0;
    let (members, tail) = match value {
        Value::Scalar(bits) => {
            let at = index(out.consts.len());
            out.consts.push((ty, bits));
            (Vec::new(), Ref::konst(at).0)
        }
        Value::Variant(tag) => {
            let made = push(Tag::NewVariant, [tag, empty], ty);
            (vec![made], made)
        }
    };
    if body.len() <= members.len() + 1 {
        return None;
    }
    out.extra.push(0);
    out.extra.push(index(members.len()));
    out.extra.extend_from_slice(&members);
    let root = push(Tag::Block, [empty + 1, tail], ty);
    out.sub_root = vec![root];
    Some(out)
}

/// How [`specialize`] folds one decision.
enum Fold<'a> {
    /// A pure scalar operation's concrete result.
    Scalar(u64),
    /// A pure vector operation's lanes, little-endian.
    Vector(Shape, &'a [u8]),
    /// A pure identity left operand, so only the right operand runs.
    Right,
    /// A decisive `&&` or `||`: its left operand.
    Left,
    /// An `If`: arm 0 or 1 runs.
    Arm(usize),
    /// A `Match`: the arm block that runs.
    Scope(u32),
}

/// Instruction `i` as the constant vector of `shape` with lanes `bytes`:
/// a `Splat` of the one lane when every lane is the same, else a `Const`.
fn constant_vector(out: &mut Body, i: usize, shape: Shape, bytes: &[u8]) {
    let size = bytes.len() / shape.lanes.max(1) as usize;
    let lane = |k: usize| {
        let mut word = [0u8; 8];
        word[..size].copy_from_slice(&bytes[k * size..(k + 1) * size]);
        u64::from_le_bytes(word)
    };
    let n = shape.lanes as usize;
    let uniform = (1..n).all(|k| lane(k) == lane(0));
    let refs: Vec<u32> = (0..if uniform { 1 } else { n })
        .map(|k| {
            out.consts.push((Ty::prim(shape.lane), lane(k)));
            Ref::konst(index(out.consts.len() - 1)).0
        })
        .collect();
    let op = if uniform { VecOp::Splat } else { VecOp::Const };
    out.data[i] = [op as u32, out.push_record(&refs)];
    out.tags[i] = Tag::Vector;
}

/// Removes each known scalar or vector value of `out` that nothing reads
/// any more, once its readers folded to constants, and then what only it
/// read: one backward sweep, as TIR is topological (operands first), so
/// a value's last reader is gone before it is reached. O(n + r).
fn dead_values(out: &mut Body, values: &Values, live: &mut [bool], empty: u32) {
    let mut uses = vec![0u32; out.len()];
    let count = |out: &Body, i: usize, uses: &mut [u32], by: i32| {
        slots(out, i, |_, v, w| {
            if matches!(w, Word::Value(_) | Word::Provider)
                && v & Ref::CONST_BIT == 0
                && let Some(u) = uses.get_mut(v as usize)
            {
                *u = u.saturating_add_signed(by);
            }
        });
    };
    for i in (0..out.len()).filter(|&i| live[i]) {
        count(out, i, &mut uses, 1);
    }
    for i in (0..out.len()).rev() {
        let known = values.val[i].is_some_and(|v| matches!(v, Value::Scalar(_)))
            || values.vector(index(i)).is_some();
        if !live[i]
            || uses[i] != 0
            || !known
            || values.pure[i] & PURE == 0
            || !matches!(
                out.tags[i],
                Tag::Prim | Tag::Vector | Tag::Coerce | Tag::Read
            )
            || out.sub_root.contains(&index(i))
        {
            continue;
        }
        count(out, i, &mut uses, -1);
        out.tags[i] = Tag::Block;
        out.data[i] = [empty, NONE];
        out.ty[i] = Ty::VOID;
        live[i] = false;
    }
}

/// Makes arm `dead` of an `If` or a `Match`, which never runs, hold only
/// an `Unreachable`: the first instruction it lists becomes one (its index
/// comes before the block's, as TIR's order needs), and every other
/// instruction of the arm
/// is left unreachable for [`specialize`]'s marking to remove. An arm that
/// lists no instruction (its tail a constant or an earlier value) stays.
pub fn unreachable_arm(out: &mut Body, dead: u32) {
    if dead == NONE || out.tags.get(dead as usize) != Some(&Tag::Block) {
        return;
    }
    let list = out.data[dead as usize][0];
    let member = out
        .record(list)
        .iter()
        .copied()
        .find(|&m| out.tags[m as usize] != Tag::Block);
    let Some(u) = member else {
        return;
    };
    out.tags[u as usize] = Tag::Unreachable;
    out.data[u as usize] = [NONE, NONE];
    out.ty[u as usize] = Ty::NEVER;
    let rec = index(out.extra.len());
    out.extra.push(1);
    out.extra.push(u);
    out.data[dead as usize] = [rec, NONE];
}

/// The instructions reachable from the body's roots, by a worklist: each
/// is pushed once, so the walk is O(n) and its depth is the heap's, not
/// the stack's. The roots are the item's own sub-body and each sub-body
/// no `Closure` of the body makes (a local function's, which the backend
/// emits on its own); a closure's sub-body is reached through its
/// `Closure`. A block's members run in order, so none after one that
/// never finishes (`never`: a `return`, a `break`, a folded decision whose
/// arm returns) is reached, and neither is the block's tail.
fn mark(body: &Body) -> Vec<bool> {
    let mut made = vec![false; body.sub_root.len()];
    for i in 0..body.len() {
        if body.tags[i] == Tag::Closure
            && let Some(m) = made.get_mut(body.data[i][0] as usize)
        {
            *m = true;
        }
    }
    let mut live = vec![false; body.len()];
    let mut work: Vec<u32> = (body.sub_root.iter().enumerate())
        .filter(|&(k, _)| k == 0 || !made[k])
        .map(|(_, &root)| root)
        .collect();
    while let Some(i) = work.pop() {
        if i == NONE || i & Ref::CONST_BIT != 0 {
            continue;
        }
        let i = i as usize;
        if i >= live.len() || live[i] {
            continue;
        }
        live[i] = true;
        let [a, b] = body.data[i];
        if body.tags[i] == Tag::Block {
            let mut finishes = true;
            for &child in body.record(a) {
                if body.tags[child as usize] == Tag::Block {
                    continue;
                }
                work.push(child);
                if body.ty[child as usize] == Ty::NEVER {
                    finishes = false;
                    break;
                }
            }
            if finishes {
                work.push(b);
            }
            continue;
        }
        if body.tags[i] == Tag::Closure
            && let Some(&root) = body.sub_root.get(a as usize)
        {
            work.push(root);
        }
        if let Some(values) = body.value_operands(i) {
            work.extend(values);
        }
        if body.tags[i] == Tag::Match || body.tags[i] == Tag::If {
            work.extend_from_slice(body.record(b));
            work.push(a);
            continue;
        }
        if matches!(body.tags[i], Tag::SwitchTag | Tag::SwitchInt) {
            work.extend(switch_blocks(body, b));
            work.push(a);
            continue;
        }
        for (op, word) in [body.tags[i].operands().0, body.tags[i].operands().1]
            .into_iter()
            .zip([a, b])
        {
            match op {
                Op::Value => work.push(word),
                Op::Block => {
                    if body.tags.get(word as usize) == Some(&Tag::Block) {
                        work.push(word);
                    }
                }
                Op::Blocks => work.extend_from_slice(body.record(word)),
                // value_operands handles outlined value lists, records and
                // places above. Identity/metadata roles add no edges here.
                Op::None
                | Op::Inst
                | Op::Label
                | Op::Meta
                | Op::Values
                | Op::Record
                | Op::Place => {}
            }
        }
    }
    live
}

// Only total operations: checked arithmetic keeps its possible panic.
fn total_primitive(op: u32) -> bool {
    matches!(
        PrimOp::from_u32(op),
        Some(
            PrimOp::Not
                | PrimOp::Conv
                | PrimOp::Eq
                | PrimOp::Ne
                | PrimOp::Lt
                | PrimOp::Le
                | PrimOp::Gt
                | PrimOp::Ge
        )
    )
}

fn identity_value(body: &mut Body, i: usize, value: u32) {
    let coercion = index(body.extra.len());
    body.extra
        .extend_from_slice(&[2, Coercion::Identity as u32, NONE]);
    body.tags[i] = Tag::Coerce;
    body.data[i] = [value, coercion];
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, Providers, TirBuilder};
    use hd_types::TyList;

    #[test]
    fn primitive_folding_requires_known_scalar_inputs_and_a_total_operation() -> Result<(), String>
    {
        for (op, input_ty, result_ty, bits, expected) in [
            (PrimOp::Not, Ty::BOOL, Ty::BOOL, 0, Some(1)),
            (PrimOp::Not, Ty::BOOL, Ty::BOOL, 1, Some(0)),
            (
                PrimOp::Conv,
                Ty::I32,
                Ty::prim(hd_types::Prim::I64),
                7,
                Some(7),
            ),
            (PrimOp::Eq, Ty::I32, Ty::BOOL, 1, Some(1)),
            (PrimOp::Eq, Ty::I32, Ty::BOOL, 2, Some(0)),
            (
                PrimOp::Add,
                Ty::I32,
                Ty::I32,
                u64::from(i32::MAX.cast_unsigned()),
                None,
            ),
        ] {
            let n = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            let parameter = b.local(input_ty, Symbol::from_raw(0), local_flags::PARAM, n);
            let input = b.get(parameter, hd_tir::ir::ReadMode::Copy, input_ty, n);
            let args = if matches!(op, PrimOp::Eq | PrimOp::Add) {
                let one = b.const_value(input_ty, 1);
                b.refs_record(&[input, one])
            } else {
                b.refs_record(&[input])
            };
            let operation = b.emit(Tag::Prim, op as u32, args, result_ty, n);
            let root = b.close_block(root, Some(operation), result_ty, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            assert_eq!(hd_tir::ir::verify(&body), []);
            assert!(specialize(&body, &[]).is_none(), "unknown {op:?}");
            let folded = specialize(&body, &[(0, Value::Scalar(bits))]);
            if let Some(expected) = expected {
                let out = folded.ok_or_else(|| format!("known total {op:?} must fold"))?;
                assert_eq!(out.tags[operation.0 as usize], Tag::Coerce);
                let value = out.data[operation.0 as usize][0];
                assert_ne!(value & Ref::CONST_BIT, 0);
                assert_eq!(
                    out.consts[(value & !Ref::CONST_BIT) as usize],
                    (result_ty, expected)
                );
                assert_eq!(hd_tir::ir::verify(&out), []);
            } else {
                assert!(
                    folded.is_none(),
                    "checked {op:?} must retain its possible panic"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn constant_result_after_a_call_is_not_a_constant_default() {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Default);
        let block = b.open_block();
        b.call(
            &Callee::Item {
                def: DefId::from_raw(2),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let result = b.const_value(Ty::BOOL, 0);
        let root = b.close_block(block, Some(result), Ty::BOOL, NodeIdx::NONE);
        let body = b.finish(root, &[]).expect("valid default body");
        assert_eq!(constant(&body), None);
    }

    #[test]
    fn folding_drops_the_unselected_calls_and_retains_source_indices() {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let param = b.local(
            Ty::BOOL,
            Symbol::from_raw(0),
            local_flags::PARAM,
            NodeIdx::NONE,
        );
        let cond = b.get(param, hd_tir::ir::ReadMode::Copy, Ty::BOOL, NodeIdx::NONE);
        let yes = b.open_block();
        let dead = b.call(
            &Callee::Item {
                def: DefId::from_raw(2),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let yes = b.close_block(yes, None, Ty::VOID, NodeIdx::NONE);
        let no = b.open_block();
        let kept = b.call(
            &Callee::Item {
                def: DefId::from_raw(3),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let no = b.close_block(no, None, Ty::VOID, NodeIdx::NONE);
        let blocks = b.refs_record(&[yes, no]);
        b.emit(Tag::If, cond.0, blocks, Ty::VOID, NodeIdx::NONE);
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        let body = b.finish(root, &[]).expect("valid function body");
        let out = specialize(&body, &[(0, Value::Scalar(0))]).expect("constant false branch");
        assert_eq!(out.tags.len(), body.tags.len());
        assert_eq!(out.syn, body.syn);
        assert!(gone(&out, dead));
        assert_eq!(out.tags[kept.0 as usize], Tag::Call);
        let errors = hd_tir::ir::verify(&out);
        assert!(errors.is_empty(), "specialized TIR: {errors:?}");
    }

    #[test]
    fn decisive_short_circuit_drops_its_rhs_and_unselected_branch() {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let left = b.open_block();
        let left_call = b.call(
            &Callee::Item {
                def: DefId::from_raw(5),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let left_value = b.const_value(Ty::BOOL, 0);
        let left = b.close_block(left, Some(left_value), Ty::BOOL, NodeIdx::NONE);
        let rhs = b.open_block();
        let rhs_call = b.call(
            &Callee::Item {
                def: DefId::from_raw(2),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let rhs_value = b.const_value(Ty::BOOL, 1);
        let rhs = b.close_block(rhs, Some(rhs_value), Ty::BOOL, NodeIdx::NONE);
        let cond = b.emit(Tag::And, left.0, rhs.0, Ty::BOOL, NodeIdx::NONE);
        let yes = b.open_block();
        let yes_call = b.call(
            &Callee::Item {
                def: DefId::from_raw(3),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let yes = b.close_block(yes, None, Ty::VOID, NodeIdx::NONE);
        let no = b.open_block();
        let no_call = b.call(
            &Callee::Item {
                def: DefId::from_raw(4),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let no = b.close_block(no, None, Ty::VOID, NodeIdx::NONE);
        let blocks = b.refs_record(&[yes, no]);
        b.emit(Tag::If, cond.0, blocks, Ty::VOID, NodeIdx::NONE);
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        let body = b.finish(root, &[]).expect("valid function body");

        let out = specialize(&body, &[]).expect("constant false short circuit");
        assert_eq!(out.tags[left_call.0 as usize], Tag::Call);
        assert!(gone(&out, rhs_call));
        assert!(gone(&out, yes_call));
        assert_eq!(out.tags[no_call.0 as usize], Tag::Call);
        let errors = hd_tir::ir::verify(&out);
        assert!(errors.is_empty(), "specialized TIR: {errors:?}");
    }

    /// Whether instruction `r` no longer runs: removed, or the
    /// `Unreachable` a dead arm keeps.
    fn gone(out: &Body, r: Ref) -> bool {
        matches!(out.tags[r.0 as usize], Tag::Block | Tag::Unreachable)
    }

    fn item(def: u32) -> Callee {
        Callee::Item {
            def: DefId::from_raw(def),
            targs: TyList::EMPTY,
        }
    }

    /// `if <cond>: 2() else: 3()` closed into a function body, where
    /// `cond` builds the condition; gives the body and the two calls.
    fn decide(cond: impl FnOnce(&mut TirBuilder) -> Ref) -> (Body, Ref, Ref) {
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let cond = cond(&mut b);
        let yes = b.open_block();
        let two = b.call(&item(2), &[], Providers::None, Ty::VOID, n);
        let yes = b.close_block(yes, None, Ty::VOID, n);
        let no = b.open_block();
        let three = b.call(&item(3), &[], Providers::None, Ty::VOID, n);
        let no = b.close_block(no, None, Ty::VOID, n);
        let blocks = b.refs_record(&[yes, no]);
        b.emit(Tag::If, cond.0, blocks, Ty::VOID, n);
        let root = b.close_block(root, None, Ty::VOID, n);
        (
            b.finish(root, &[]).expect("valid function body"),
            two,
            three,
        )
    }

    /// An inlined callee's shape: a `Scope` over a labelled block that
    /// leaves with `Break`s carrying `results`, and `tail` as its value.
    fn inlined(b: &mut TirBuilder, results: &[u64], tail: Option<u64>) -> Ref {
        let n = NodeIdx::NONE;
        let label = b.open_loop();
        let inner = b.open_block();
        for &r in results {
            let v = b.const_value(Ty::BOOL, r);
            b.emit(Tag::Break, label.0.raw(), v.0, Ty::NEVER, n);
        }
        let tail = tail.map(|t| b.const_value(Ty::BOOL, t));
        let inner = b.close_block(inner, tail, Ty::BOOL, n);
        b.body_mut().label_inst[label.0.idx()] = inner.0;
        let scope = b.open_scope();
        b.close_scope(scope, inner, Ty::BOOL, n)
    }

    /// #1445: a `return` in an arm its own constant condition rules out
    /// (a `?` on a known `.Ok`) never runs, so the copy's tail alone is
    /// its value and the caller's branch folds.
    #[test]
    fn a_break_in_a_ruled_out_arm_does_not_unsettle_its_block() {
        let n = NodeIdx::NONE;
        let mut cond = Ref(NONE);
        let (body, two, three) = decide(|b| {
            let label = b.open_loop();
            let inner = b.open_block();
            let yes = b.open_block();
            let yes = b.close_block(yes, None, Ty::VOID, n);
            let no = b.open_block();
            let zero = b.const_value(Ty::BOOL, 0);
            b.emit(Tag::Break, label.0.raw(), zero.0, Ty::NEVER, n);
            let no = b.close_block(no, None, Ty::NEVER, n);
            let known = b.const_value(Ty::BOOL, 1);
            let arms = b.refs_record(&[yes, no]);
            b.emit(Tag::If, known.0, arms, Ty::VOID, n);
            let one = b.const_value(Ty::BOOL, 1);
            let inner = b.close_block(inner, Some(one), Ty::BOOL, n);
            b.body_mut().label_inst[label.0.idx()] = inner.0;
            let scope = b.open_scope();
            cond = b.close_scope(scope, inner, Ty::BOOL, n);
            cond
        });
        // ruled out: the constant condition settles the `if`, so the fold
        // has a decision to make.
        let out = specialize(&body, &[]).expect("the dead arm's break is no value");
        assert_eq!(out.tags[two.0 as usize], Tag::Call);
        assert!(gone(&out, three));
        // The condition's `if` is no pure value, so the scope stays.
        assert_eq!(out.tags[cond.0 as usize], Tag::Scope);
    }

    /// #1518: an inlined trait method's constant result decides the
    /// branch; the pure condition and the other arm's call go, and the
    /// `if` stays on a literal for the backend to fold.
    #[test]
    fn an_inlined_constant_result_drops_the_other_arm() {
        let mut cond = Ref(NONE);
        let (body, two, three) = decide(|b| {
            cond = inlined(b, &[1], None);
            cond
        });
        let out = specialize(&body, &[]).expect("a constant inlined result");
        assert_eq!(out.tags[two.0 as usize], Tag::Call);
        assert!(gone(&out, three));
        assert_eq!(out.tags[cond.0 as usize], Tag::Block);
        let at = out.tags.iter().position(|t| *t == Tag::If).expect("the if");
        let word = out.data[at][0];
        assert_ne!(word & Ref::CONST_BIT, 0);
        assert_eq!(out.consts[(word & !Ref::CONST_BIT) as usize], (Ty::BOOL, 1));
        let errors = hd_tir::ir::verify(&out);
        assert!(errors.is_empty(), "specialized TIR: {errors:?}");
    }

    /// A constant result after an effect still decides the branch, but
    /// the condition stays, so its call still runs.
    #[test]
    fn an_effect_before_a_constant_result_stays() {
        let n = NodeIdx::NONE;
        let (mut effect, mut cond) = (Ref(NONE), Ref(NONE));
        let (body, two, three) = decide(|b| {
            let label = b.open_loop();
            let inner = b.open_block();
            effect = b.call(&item(5), &[], Providers::None, Ty::VOID, n);
            let v = b.const_value(Ty::BOOL, 0);
            b.emit(Tag::Break, label.0.raw(), v.0, Ty::NEVER, n);
            let inner = b.close_block(inner, None, Ty::BOOL, n);
            b.body_mut().label_inst[label.0.idx()] = inner.0;
            let scope = b.open_scope();
            cond = b.close_scope(scope, inner, Ty::BOOL, n);
            cond
        });
        let out = specialize(&body, &[]).expect("a constant after an effect");
        assert_eq!(out.tags[effect.0 as usize], Tag::Call);
        assert_eq!(out.tags[cond.0 as usize], Tag::Scope);
        assert!(gone(&out, two));
        assert_eq!(out.tags[three.0 as usize], Tag::Call);
        let errors = hd_tir::ir::verify(&out);
        assert!(errors.is_empty(), "specialized TIR: {errors:?}");
    }

    /// A block's value is the one its tail and every `Break` to it agree
    /// on: an early `return false` before a final `true` decides nothing.
    #[test]
    fn breaks_that_disagree_with_the_tail_decide_nothing() {
        let (body, ..) = decide(|b| inlined(b, &[0], Some(1)));
        assert!(specialize(&body, &[]).is_none());
        let (body, two, three) = decide(|b| inlined(b, &[0, 0], Some(0)));
        let out = specialize(&body, &[]).expect("every way out agrees");
        assert!(gone(&out, two));
        assert_eq!(out.tags[three.0 as usize], Tag::Call);
    }

    #[test]
    fn only_dominating_stores_to_a_field_of_an_unborrowed_local_decide_a_branch() {
        use hd_tir::ir::Place;
        let pool = hd_types::InternPool::default();
        let n = NodeIdx::NONE;
        let ty = pool.product(pool.list(&[Ty::BOOL, Ty::BOOL]), None);
        for (conditional, borrow, replace) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let (body, yes, no) = decide(|b| {
                let input = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, n);
                let local = b.local(ty, Symbol::from_raw(1), 0, n);
                let truth = b.const_value(Ty::BOOL, 1);
                let unknown = b.get(input, ReadMode::Copy, Ty::BOOL, n);
                let fields = b.refs_record(&[unknown, unknown]);
                let value = b.emit(Tag::NewTuple, NONE, fields, ty, n);
                b.set(local, value, n);
                let place = b.place(&Place {
                    root: PlaceRoot::Local(local),
                    proj: vec![Proj::Field(0)],
                });
                let inner = b.open_block();
                b.emit(Tag::Store, place, truth.0, Ty::VOID, n);
                let block = b.close_block(inner, None, Ty::VOID, n);
                if conditional {
                    let arms = b.refs_record(&[block, Ref(NONE)]);
                    b.emit(Tag::If, unknown.0, arms, Ty::VOID, n);
                } else {
                    let scope = b.open_scope();
                    b.close_scope(scope, block, Ty::VOID, n);
                }
                if borrow {
                    b.emit(
                        Tag::Ref,
                        place,
                        ref_word::MUT,
                        pool.reference(Ty::BOOL, true, false),
                        n,
                    );
                }
                if replace {
                    b.set(local, value, n);
                }
                b.emit(Tag::Read, place, ReadMode::Copy as u32, Ty::BOOL, n)
            });
            let folded = fold(&body, &|_| None, false).unwrap_or(body);
            assert!(!gone(&folded, yes));
            assert_eq!(gone(&folded, no), !conditional && !borrow && !replace);
        }
    }

    /// A local stored once but lent mutably may change anywhere, so a
    /// read of it is no constant.
    #[test]
    fn a_mutably_lent_local_is_no_constant() {
        let n = NodeIdx::NONE;
        for lend in [false, true] {
            let (body, ..) = decide(|b| {
                let l = b.local(Ty::BOOL, Symbol::from_raw(0), 0, n);
                let t = b.const_value(Ty::BOOL, 1);
                b.set(l, t, n);
                if lend {
                    let place = b.place(&hd_tir::ir::Place::local(l));
                    b.emit(Tag::Ref, place, hd_tir::ir::ref_word::MUT, Ty::VOID, n);
                }
                b.get(l, hd_tir::ir::ReadMode::Copy, Ty::BOOL, n)
            });
            assert_eq!(specialize(&body, &[]).is_some(), !lend, "lent: {lend}");
        }
    }

    /// A local stored once and lent shared to a call that may give its
    /// address back (`address_of`, a result other than `void` or `bool`)
    /// may change through that address: a read of it is no constant. A
    /// lend to a `void` call, which cannot keep the address, leaves it one.
    #[test]
    fn a_shared_lend_a_call_may_capture_is_no_constant() {
        let n = NodeIdx::NONE;
        for (result, folds) in [(Ty::VOID, true), (Ty::BOOL, true), (Ty::I32, false)] {
            let (body, ..) = decide(|b| {
                let l = b.local(Ty::BOOL, Symbol::from_raw(0), 0, n);
                let t = b.const_value(Ty::BOOL, 1);
                b.set(l, t, n);
                let place = b.place(&hd_tir::ir::Place::local(l));
                let lend = b.emit(Tag::Ref, place, 0, Ty::VOID, n);
                let weak = b.coerce(Coercion::Weaken, NONE, lend, Ty::VOID, n);
                b.call(&item(5), &[weak], Providers::None, result, n);
                b.get(l, hd_tir::ir::ReadMode::Copy, Ty::BOOL, n)
            });
            assert_eq!(
                specialize(&body, &[]).is_some(),
                folds,
                "result: {result:?}"
            );
        }
    }

    /// A decided `if` whose arm that runs returns ends its block: a read
    /// after it of a local only the other arm stores goes with the block's
    /// tail, as in a let-else whose `else` is known to run.
    #[test]
    fn a_decision_whose_arm_returns_drops_what_follows() {
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let param = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, n);
        let bound = b.local(Ty::I32, Symbol::from_raw(1), 0, n);
        let cond = b.get(param, hd_tir::ir::ReadMode::Copy, Ty::BOOL, n);
        let yes = b.open_block();
        let minus = b.const_value(Ty::I32, 1);
        b.emit(Tag::Return, minus.0, NONE, Ty::NEVER, n);
        let yes = b.close_block(yes, None, Ty::NEVER, n);
        let no = b.open_block();
        let five = b.const_value(Ty::I32, 5);
        b.set(bound, five, n);
        let no = b.close_block(no, None, Ty::VOID, n);
        let blocks = b.refs_record(&[yes, no]);
        b.emit(Tag::If, cond.0, blocks, Ty::VOID, n);
        let read = b.get(bound, hd_tir::ir::ReadMode::Copy, Ty::I32, n);
        let root = b.close_block(root, Some(read), Ty::I32, n);
        let body = b.finish(root, &[]).expect("valid function body");
        let store = body
            .tags
            .iter()
            .position(|t| *t == Tag::Store)
            .expect("the store");
        let out = specialize(&body, &[(0, Value::Scalar(1))]).expect("a decided if");
        assert!(gone(&out, Ref(index(store))));
        assert!(gone(&out, read));
        assert_eq!(out.data[root.0 as usize][1], NONE);
        let errors = hd_tir::ir::verify(&out);
        assert!(errors.is_empty(), "specialized TIR: {errors:?}");
    }

    /// A body whose only effect is one known result collapses to it; one
    /// that also calls something does not.
    #[test]
    fn a_pure_constant_body_collapses_to_its_value() {
        let n = NodeIdx::NONE;
        for call in [false, true] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            if call {
                b.call(&item(2), &[], Providers::None, Ty::VOID, n);
            }
            let left = inlined(&mut b, &[1], None);
            let rhs = b.open_block();
            let right = inlined(&mut b, &[1, 1], Some(1));
            let rhs = b.close_block(rhs, Some(right), Ty::BOOL, n);
            let and = b.emit(Tag::And, left.0, rhs.0, Ty::BOOL, n);
            let root = b.close_block(root, Some(and), Ty::BOOL, n);
            let body = b.finish(root, &[]).expect("valid function body");
            let Some(out) = collapse(&body) else {
                assert!(call, "a pure constant body collapses");
                continue;
            };
            assert!(!call, "a call is an effect");
            assert_eq!(out.len(), 1);
            let tail = out.data[0][1];
            assert_eq!(out.consts[(tail & !Ref::CONST_BIT) as usize], (Ty::BOOL, 1));
            let errors = hd_tir::ir::verify(&out);
            assert!(errors.is_empty(), "collapsed TIR: {errors:?}");
        }
    }

    #[test]
    fn literal_aggregates_keep_their_ir_and_are_not_scalar_facts() -> Result<(), String> {
        let pool = hd_types::InternPool::default();
        let ty = pool.product(pool.list(&[Ty::I32, Ty::STRING]), None);
        for effect in [false, true] {
            for unknown in [false, true] {
                let n = NodeIdx::NONE;
                let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                let root = b.open_block();
                if effect {
                    b.call(&item(2), &[], Providers::None, Ty::VOID, n);
                }
                let number = if unknown {
                    let arg = b.local(Ty::I32, Symbol::from_raw(0), local_flags::PARAM, n);
                    b.get(arg, hd_tir::ir::ReadMode::Copy, Ty::I32, n)
                } else {
                    b.const_value(Ty::I32, 7)
                };
                let text = b.const_str("literal");
                let fields = b.refs_record(&[number, text]);
                let tuple = b.emit(Tag::NewTuple, NONE, fields, ty, n);
                let root = b.close_block(root, Some(tuple), ty, n);
                let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                let folded = collapse(&body);
                assert_eq!(folded.is_some(), !effect && !unknown);
                if let Some(out) = folded {
                    assert_eq!(out.tags, body.tags);
                    assert_eq!(out.strings, body.strings);
                }
                assert_eq!(value_given(&body, &|_| None), None);
                if !effect && !unknown {
                    let mut scalar = body.clone();
                    let root = scalar.sub_root[0] as usize;
                    scalar.ty[root] = Ty::I32;
                    scalar.data[root][1] = number.0;
                    let out = collapse(&scalar).ok_or("a retained literal body")?;
                    assert!(
                        out.tags.contains(&Tag::NewTuple),
                        "constructors are not erasable"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn constant_copies_keep_parameters_without_dead_metadata() -> Result<(), String> {
        for width in [1000, 10000] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            // A dead local before the parameter also checks its dense remap.
            b.local(Ty::BOOL, Symbol::from_raw(0), 0, NodeIdx::NONE);
            b.local(
                Ty::I32,
                Symbol::from_raw(1),
                local_flags::PARAM,
                NodeIdx::NONE,
            );
            for _ in 0..width {
                b.local(Ty::BOOL, Symbol::from_raw(0), 0, NodeIdx::NONE);
                b.words_record(&[1, 2, 3]);
                b.const_str("dead literal");
            }
            let value = b.const_value(Ty::BOOL, 1);
            let args = b.refs_record(&[value]);
            let not = b.emit(Tag::Prim, PrimOp::Not as u32, args, Ty::BOOL, NodeIdx::NONE);
            let args = b.refs_record(&[not]);
            let value = b.emit(Tag::Prim, PrimOp::Not as u32, args, Ty::BOOL, NodeIdx::NONE);
            let root = b.close_block(root, Some(value), Ty::BOOL, NodeIdx::NONE);
            let body = b
                .finish(root, &[])
                .map_err(|errors| format!("{errors:?}"))?;
            let out = collapse(&body).ok_or("pure boolean collapses")?;
            assert_eq!(out.local_ty, [Ty::I32]);
            assert_eq!(out.local_name, [Symbol::from_raw(1)]);
            assert_eq!(hd_tir::own::params(&out), [0]);
            assert_eq!(out.extra, [0, 0]);
            assert_eq!(out.consts, [(Ty::BOOL, 1)]);
            assert!(out.strings.is_empty());
            assert_eq!(hd_tir::ir::verify(&out), []);
        }
        Ok(())
    }

    #[test]
    fn specialization_keys_separate_values_and_keep_plain_keys() {
        let plain = Hash128(42);
        assert_eq!(key(plain, &[], &[]), plain);
        assert_ne!(
            key(plain, &[], &[(0, Value::Scalar(0))]),
            key(plain, &[], &[(0, Value::Variant(0))])
        );
        assert_ne!(
            key(plain, &[], &[(0, Value::Scalar(0))]),
            key(plain, &[], &[(1, Value::Scalar(0))])
        );
    }
    #[test]
    fn known_call_result_keeps_its_producer_and_stops_after_a_returning_arm() -> Result<(), String>
    {
        use hd_tir::ir::{BodyKind, Callee, Providers, TirBuilder};
        use hd_types::TyList;
        let mut b = TirBuilder::new(DefId::from_raw(20), BodyKind::Fn);
        let root = b.open_block();
        let condition = b.call(
            &Callee::Item {
                def: DefId::from_raw(21),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::BOOL,
            NodeIdx::NONE,
        );
        let yes = b.open_block();
        let unit = b.const_value(Ty::VOID, 0);
        b.emit(Tag::Return, unit.0, NONE, Ty::NEVER, NodeIdx::NONE);
        let yes = b.close_block(yes, None, Ty::NEVER, NodeIdx::NONE);
        let arms = b.refs_record(&[yes, Ref(NONE)]);
        b.emit(Tag::If, condition.0, arms, Ty::VOID, NodeIdx::NONE);
        let later = b.call(
            &Callee::Item {
                def: DefId::from_raw(22),
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        let known = reachable_given(&body, &|i| {
            (i == condition.0 as usize).then_some(Value::Scalar(1))
        });
        assert!(known[condition.0 as usize]);
        assert!(!known[later.0 as usize]);
        assert!(reachable_given(&body, &|_| None)[later.0 as usize]);
        Ok(())
    }
    #[test]
    fn reachability_follows_closure_roots_and_rejects_single_result_analysis() -> Result<(), String>
    {
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(30), BodyKind::Fn);
        let root = b.open_block();
        let pool = hd_types::InternPool::default();
        let fn_ty = pool.intern_ty(&hd_types::TyData::Fn {
            params: TyList::EMPTY,
            result: Ty::VOID,
            row: hd_types::RowId::EMPTY,
            suspends: false,
            inputs: hd_types::Inputs::Fixed,
            deps: hd_types::FnDeps::NONE,
        });
        let sub = b.open_sub(&[]);
        let inner = b.open_block();
        let effect = b.call(&item(31), &[], Providers::None, Ty::VOID, n);
        let inner = b.close_block(inner, None, Ty::VOID, n);
        let closure = b.close_sub(sub, inner, fn_ty, n);
        let root = b.close_block(root, Some(closure), fn_ty, n);
        let scope = b.open_scope();
        let root = b.close_scope(scope, root, fn_ty, n);
        let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        assert!(reachable_given(&body, &|_| None)[effect.0 as usize]);
        assert_eq!(value_given(&body, &|_| None), None);
        Ok(())
    }

    #[test]
    fn reachability_short_circuits_only_the_selected_boolean_rhs() -> Result<(), String> {
        let n = NodeIdx::NONE;
        for tag in [Tag::And, Tag::Or] {
            for left in [0, 1] {
                let mut b = TirBuilder::new(DefId::from_raw(32), BodyKind::Fn);
                let root = b.open_block();
                let lhs = b.const_value(Ty::BOOL, left);
                let rhs = b.open_block();
                let effect = b.call(&item(33), &[], Providers::None, Ty::BOOL, n);
                let rhs = b.close_block(rhs, Some(effect), Ty::BOOL, n);
                let value = b.emit(tag, lhs.0, rhs.0, Ty::BOOL, n);
                let root = b.close_block(root, Some(value), Ty::BOOL, n);
                let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                let live = reachable_given(&body, &|_| None);
                assert_eq!(live[effect.0 as usize], (tag == Tag::And) == (left != 0));
            }
        }
        Ok(())
    }

    #[test]
    fn reachability_preserves_unknown_switch_arms_and_selects_known_ones() -> Result<(), String> {
        let n = NodeIdx::NONE;
        for known in [false, true] {
            let mut b = TirBuilder::new(DefId::from_raw(34), BodyKind::Fn);
            let root = b.open_block();
            let selector = b.call(&item(35), &[], Providers::None, Ty::I32, n);
            let yes = b.open_block();
            let yes_call = b.call(&item(36), &[], Providers::None, Ty::VOID, n);
            let yes = b.close_block(yes, None, Ty::VOID, n);
            let no = b.open_block();
            let no_call = b.call(&item(37), &[], Providers::None, Ty::VOID, n);
            let no = b.close_block(no, None, Ty::VOID, n);
            let arms = b.words_record(&[7, yes.0, no.0]);
            b.emit(Tag::SwitchInt, selector.0, arms, Ty::VOID, n);
            let root = b.close_block(root, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let live = reachable_given(&body, &|i| {
                (known && i == selector.0 as usize).then_some(Value::Scalar(7))
            });
            assert!(live[selector.0 as usize] && live[yes_call.0 as usize]);
            assert_eq!(live[no_call.0 as usize], !known);
        }
        Ok(())
    }
    #[test]
    fn flat_switch_reachability_selects_each_case_and_the_default() -> Result<(), String> {
        let n = NodeIdx::NONE;
        for tag in [Tag::SwitchInt, Tag::SwitchTag] {
            for key in [None, Some(7), Some(8), Some(9)] {
                let mut b = TirBuilder::new(DefId::from_raw(41), BodyKind::Fn);
                let root = b.open_block();
                let selector = b.call(&item(42), &[], Providers::None, Ty::I32, n);
                let mut blocks = Vec::new();
                let mut effects = Vec::new();
                for _ in 0..3 {
                    let block = b.open_block();
                    effects.push(b.call(&item(43), &[], Providers::None, Ty::VOID, n));
                    blocks.push(b.close_block(block, None, Ty::VOID, n));
                }
                let arms = b.words_record(&[7, blocks[0].0, 8, blocks[1].0, blocks[2].0]);
                b.emit(tag, selector.0, arms, Ty::VOID, n);
                let root = b.close_block(root, None, Ty::VOID, n);
                let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                let live = reachable_given(&body, &|i| {
                    (i == selector.0 as usize)
                        .then_some(key)
                        .flatten()
                        .map(|key| {
                            if tag == Tag::SwitchTag {
                                Value::Variant(key)
                            } else {
                                Value::Scalar(u64::from(key))
                            }
                        })
                });
                for (arm, effect) in effects.iter().enumerate() {
                    let selected = match key {
                        Some(7) => 0,
                        Some(8) => 1,
                        _ => 2,
                    };
                    assert_eq!(
                        live[effect.0 as usize],
                        key.is_none() || arm == selected,
                        "{tag:?} {key:?} arm {arm}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn call_only_value_queries_distinguish_constants_known_calls_and_unknown_calls()
    -> Result<(), String> {
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(38), BodyKind::Default);
        let root = b.open_block();
        let literal = b.const_value(Ty::BOOL, 1);
        let root = b.close_block(root, Some(literal), Ty::BOOL, n);
        let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        assert_eq!(constant(&body), Some(Value::Scalar(1)));
        assert_eq!(value_given(&body, &|_| None), Some(Value::Scalar(1)));

        let mut b = TirBuilder::new(DefId::from_raw(39), BodyKind::Fn);
        let root = b.open_block();
        let called = b.call(&item(40), &[], Providers::None, Ty::BOOL, n);
        let root = b.close_block(root, Some(called), Ty::BOOL, n);
        let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            value_given(&body, &|_| Some(Value::Scalar(0))),
            Some(Value::Scalar(0))
        );
        assert_eq!(value_given(&body, &|_| None), None);
        assert_eq!(constant(&body), None);
        Ok(())
    }

    fn match_decision_chains(width: usize, depth: usize) -> Result<(Body, Vec<u32>), String> {
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(44), BodyKind::Fn);
        let root = b.open_block();
        let selector = b.const_value(Ty::I32, 7);
        let mut decisions = Vec::new();
        let mut result = b.const_value(Ty::I32, 0);
        for _ in 0..width {
            let marks: Vec<_> = (0..depth).map(|_| b.open_block()).collect();
            let leaf = b.open_block();
            // Scalar folds can leave a pure operation or its identity copy
            // before the arm marker. Neither changes the selected arm.
            let args = b.refs_record(&[selector, selector]);
            let equal = b.emit(Tag::Prim, PrimOp::Eq as u32, args, Ty::BOOL, n);
            let identity = b.words_record(&[Coercion::Identity as u32, NONE]);
            b.emit(Tag::Coerce, equal.0, identity, Ty::BOOL, n);
            b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, n);
            let mut decision = b.close_block(leaf, None, Ty::NEVER, n);
            for (level, mark) in marks.into_iter().rev().enumerate() {
                let fallback = b.open_block();
                b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, n);
                let fallback = b.close_block(fallback, None, Ty::NEVER, n);
                if level % 2 == 0 {
                    let cases = b.words_record(&[7, decision.0, fallback.0]);
                    b.emit(Tag::SwitchInt, selector.0, cases, Ty::NEVER, n);
                } else {
                    let args = b.refs_record(&[selector, selector]);
                    let equal = b.emit(Tag::Prim, PrimOp::Eq as u32, args, Ty::BOOL, n);
                    let arms = b.refs_record(&[decision, fallback]);
                    b.emit(Tag::If, equal.0, arms, Ty::NEVER, n);
                }
                decision = b.close_block(mark, None, Ty::NEVER, n);
            }
            decisions.push(decision.0);
            let yes = b.open_block();
            let value = b.const_value(Ty::I32, 11);
            let yes = b.close_block(yes, Some(value), Ty::I32, n);
            let no = b.open_block();
            let value = b.const_value(Ty::I32, 22);
            let no = b.close_block(no, Some(value), Ty::I32, n);
            let arms = b.refs_record(&[decision, yes, no]);
            result = b.emit(Tag::Match, selector.0, arms, Ty::I32, n);
        }
        let root = b.close_block(root, Some(result), Ty::I32, n);
        let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        Ok((body, decisions))
    }

    #[test]
    fn pure_match_decisions_do_not_stop_at_depth_64() -> Result<(), String> {
        for depth in [20, 65, 20_000] {
            let (body, decisions) = match_decision_chains(1, depth)?;
            let values = Values::compute(&body, &[], &|_| None);
            assert_eq!(values.arm(decisions[0]), Some(0), "depth {depth}");
            assert_eq!(value_given(&body, &|_| None), Some(Value::Scalar(11)));
        }
        Ok(())
    }

    #[test]
    fn match_decision_work_is_linear_at_width_and_depth() -> Result<(), String> {
        for (width, depth) in [(1_000, 20), (10_000, 20), (1, 20_000)] {
            let (body, decisions) = match_decision_chains(width, depth)?;
            let mut work = 0;
            let values =
                Values::compute_with(&body, &[], &|_| None, false, None, &mut || work += 1);
            for decision in decisions {
                assert_eq!(values.arm(decision), Some(0));
            }
            let edges: usize = body
                .tags
                .iter()
                .enumerate()
                .filter(|(_, tag)| **tag == Tag::Block)
                .map(|(i, _)| body.record(body.data[i][0]).len())
                .sum();
            let cases: usize = body
                .tags
                .iter()
                .enumerate()
                .filter(|(_, tag)| matches!(tag, Tag::SwitchTag | Tag::SwitchInt))
                .map(|(i, _)| body.record(body.data[i][1]).len() / 2)
                .sum();
            assert!(
                work <= body.len() + edges + cases,
                "{width} x {depth}: {work}"
            );
        }
        Ok(())
    }

    /// A chain of `n` lane-wise `^` of splats ends in one known lane: the
    /// fold makes it a constant, every vector it read goes, and the walk
    /// visits each instruction once (`fold` stays linear in the body).
    #[test]
    fn a_vector_chain_folds_to_its_lane_in_linear_work() -> Result<(), String> {
        // `Ty::STRING` stands for `Simd[u8, 16]` in this body.
        let v = Ty::STRING;
        let shapes = |t: Ty| {
            (t == v).then_some(Shape {
                lane: hd_types::Prim::U8,
                lanes: 16,
                mask: false,
            })
        };
        let u8_ty = Ty::prim(hd_types::Prim::U8);
        for n in [10_u64, 1_000, 10_000] {
            let at = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = b.open_block();
            let seven = b.const_value(u8_ty, 7);
            let rec = b.refs_record(&[seven]);
            let mut acc = b.emit(Tag::Vector, VecOp::Splat as u32, rec, v, at);
            let mut expected = 7_u64;
            for k in 0..n {
                let lane = b.const_value(u8_ty, k & 255);
                let rec = b.refs_record(&[lane]);
                let splat = b.emit(Tag::Vector, VecOp::Splat as u32, rec, v, at);
                let rec = b.refs_record(&[acc, splat]);
                acc = b.emit(Tag::Prim, PrimOp::BitXor as u32, rec, v, at);
                expected ^= k & 255;
            }
            let three = b.const_value(Ty::prim(hd_types::Prim::Usize), 3);
            let rec = b.refs_record(&[acc, three]);
            let lane = b.emit(Tag::Vector, VecOp::Lane as u32, rec, u8_ty, at);
            let root = b.close_block(root, Some(lane), u8_ty, at);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let mut work = 0;
            let values =
                Values::compute_with(&body, &[], &|_| None, true, Some(&shapes), &mut || {
                    work += 1;
                });
            // One visit per instruction and one per block member.
            let members: usize = (0..body.len())
                .filter(|&i| body.tags[i] == Tag::Block)
                .map(|i| body.record(body.data[i][0]).len())
                .sum();
            assert!(work <= body.len() + members, "{n}: {work}");
            assert_eq!(values.word(&body, lane.0), Some(Value::Scalar(expected)));
            let out = fold(&body, &shapes, false).ok_or("the chain must fold")?;
            let tail = out.data[out.sub_root[0] as usize][1] as usize;
            assert_eq!(out.tags[tail], Tag::Coerce, "{n}");
            assert!(
                !out.tags
                    .iter()
                    .any(|&t| matches!(t, Tag::Prim | Tag::Vector)),
                "{n}: a vector only the folded lane read is left"
            );
        }
        Ok(())
    }
    fn immutable_constructor_fixture(
        width: usize,
        depth: usize,
        invalidate: u8,
    ) -> (Body, Vec<u32>) {
        use hd_tir::ir::Place;
        let pool = hd_types::InternPool::default();
        let pair = pool.product(pool.list(&[Ty::BOOL, Ty::BOOL]), None);
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let outer = b.open_block();
        let mut reads = Vec::new();
        for _ in 0..width {
            let root = b.local(
                pair,
                Symbol::NONE,
                if invalidate == 3 {
                    local_flags::PARAM
                } else {
                    0
                },
                n,
            );
            let truth = b.const_value(Ty::BOOL, 1);
            let falsity = b.const_value(Ty::BOOL, 0);
            let mut scopes = Vec::new();
            for _ in 0..depth {
                scopes.push((b.open_scope(), b.open_block()));
            }
            let fields = b.refs_record(&[falsity, falsity]);
            let mut value = b.emit(Tag::NewTuple, NONE, fields, pair, n);
            while let Some((scope, block)) = scopes.pop() {
                let block = b.close_block(block, Some(value), pair, n);
                value = b.close_scope(scope, block, pair, n);
            }
            b.set(root, value, n);
            let sibling = b.place(&Place {
                root: PlaceRoot::Local(root),
                proj: vec![Proj::Field(u32::from(invalidate == 1))],
            });
            b.emit(Tag::Store, sibling, truth.0, Ty::VOID, n);
            if invalidate == 2 {
                let whole = b.place(&Place::local(root));
                b.emit(
                    Tag::Ref,
                    whole,
                    ref_word::MUT,
                    pool.reference(pair, true, false),
                    n,
                );
            }
            let field = b.place(&Place {
                root: PlaceRoot::Local(root),
                proj: vec![Proj::Field(1)],
            });
            let value = b.emit(Tag::Read, field, ReadMode::Copy as u32, Ty::BOOL, n);
            reads.push(b.prim(PrimOp::Not as u32, &[value], Ty::BOOL, n).0);
        }
        let outer = b.close_block(outer, None, Ty::VOID, n);
        (b.finish(outer, &[]).expect("aggregate fixture"), reads)
    }

    #[test]
    fn constant_constructor_fields_survive_only_disjoint_sibling_mutation() {
        for invalidate in 0..4 {
            let (body, reads) = immutable_constructor_fixture(1, 20, invalidate);
            let values = Values::compute_with(&body, &[], &|_| None, true, None, &mut || {});
            assert_eq!(
                values.word(&body, reads[0]),
                match invalidate {
                    0 => Some(Value::Scalar(1)),
                    // Existing FieldStores correctly forwards the explicit overwrite.
                    1 => Some(Value::Scalar(0)),
                    _ => None,
                }
            );
        }
    }

    #[test]
    fn constructor_field_constants_cost_linear_width_and_scope_depth() {
        for (width, depth) in [(100, 0), (1000, 0), (1000, 20), (1, 1000)] {
            let (body, reads) = immutable_constructor_fixture(width, depth, 0);
            let mut work = 0;
            let values = Values::compute_with(&body, &[], &|_| None, true, None, &mut || {
                work += 1;
            });
            for read in reads {
                assert_eq!(values.word(&body, read), Some(Value::Scalar(1)));
            }
            assert!(
                work <= 8 * (body.len() + body.extra.len() + body.local_ty.len()),
                "{width}/{depth}: {work}"
            );
        }
    }
}
