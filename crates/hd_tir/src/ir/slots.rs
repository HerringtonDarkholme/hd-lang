//! The operand-slot schema: what each word of an instruction's operands
//! names, read from the tag table ([`Tag::operands`]) and the layout of
//! each record. The passes' uses ([`crate::own::operands`]), the splice's
//! renumbering, the blocks an instruction runs (`topo::for_blocks`),
//! [`Body::value_operands`], the verifier's constant rows and the
//! emitter's alias check all read operands through [`slots`].

use super::{Body, IntrinsicOp, NONE, Op, Tag, place};
use Layout as L;

/// How an instruction uses one of its value operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The use reads the value and keeps nothing: an operand of `Prim`, a
    /// place's root or element index, a borrowed argument.
    Lend,
    /// The use takes the value's count: a stored value (a list push's and
    /// a map store's too), a construction part, a `Return` or `Break`
    /// value.
    Consume,
    /// Argument `k` of a call or context constructor. A call consumes a
    /// value parameter ([`crate::own::OwnCx::pass`]); a context consumes
    /// a direct provider and borrows a spread context.
    Arg(u32),
    /// A block's tail, which its block's value takes when the block's
    /// owner uses that value.
    Tail,
    /// The place of a `Drop`: no use, the value's end.
    Dropped,
}

/// Where an operand word sits, so a pass can rewrite it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loc {
    /// Data word `k` of the instruction.
    Data(u8),
    /// A word of `extra`.
    Extra(u32),
}

/// What an operand word names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    /// A value, an instruction's or a constant, and how it is used.
    Value(Role),
    /// A provider's value: a call's, or one a `With` or `ContextNew` binds.
    /// `own::operands` gives constructor entries argument roles; calls
    /// and lexical scopes borrow their providers.
    Provider,
    /// The provider of one of a call's `(key, provider)` pairs
    /// (`Providers::Pairs`). It lends the callable; unlike `ContextNew` providers it never transfers a count.
    ProviderRef,
    /// A block the instruction runs.
    Block,
    /// An instruction that is no operand value: a block's statement, the
    /// one a `Hook` observes.
    Inst,
}

/// The slots of one data word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// None: a `None`, `Meta` or `Label` word, or a record of IDs.
    Opaque,
    /// The word itself.
    One(Word),
    /// A place word's value root and element indices.
    Place(Role),
    /// A record, each word the same: values, blocks or statements.
    Each(Word),
    /// A call's record: its arguments, then three provider words: none
    /// (0), `(key, value)` pairs in an `extra` range (1), or a context
    /// value (2).
    Call,
    /// A dynamic call's record: method, type arguments, evidence count,
    /// evidence operands, arguments, then the same three provider words as
    /// [`Layout::Call`].
    DynCall,
    /// A record of `(key, value)` pairs.
    Pairs(Word),
    /// A switch's record: `(key, Block)` cases, then a default or `NONE`.
    Cases,
    /// An intrinsic's operands, lent but for the value a list push or a
    /// map store keeps.
    Stored,
}

/// The layout of each tag, by its number, made at compile time as LLVM's
/// `TableGen` makes its operand tables: [`slots`] runs per instruction in
/// every pass, so it reads the table rather than matching the tag again.
const LAYOUTS: [[Layout; 2]; Tag::ALL.len()] = {
    let mut out = [[L::Opaque; 2]; Tag::ALL.len()];
    let mut k = 0;
    while k < out.len() {
        let tag = Tag::ALL[k];
        let ops = [tag.operands().0, tag.operands().1];
        let mut plain = [L::Opaque; 2];
        let mut word = 0;
        while word < 2 {
            plain[word] = match ops[word] {
                Op::Inst => L::One(Word::Inst),
                Op::Value => L::One(Word::Value(Role::Lend)),
                Op::Block => L::One(Word::Block),
                Op::Place => L::Place(Role::Lend),
                Op::Values => L::Each(Word::Value(Role::Lend)),
                Op::Blocks => L::Each(Word::Block),
                _ => L::Opaque,
            };
            word += 1;
        }
        let [a, b] = plain;
        let consume = Word::Value(Role::Consume);
        out[tag as usize] = match tag {
            Tag::Block => [L::Each(Word::Inst), L::One(Word::Value(Role::Tail))],
            Tag::Drop | Tag::LoanEnd => [L::Place(Role::Dropped), b],
            // A drop flag writes its flag local, not its path's root.
            Tag::FlagSet | Tag::FlagClear => [L::Opaque, b],
            Tag::Store | Tag::Break => [a, L::One(consume)],
            Tag::Return => [L::One(consume), b],
            Tag::Call | Tag::Await | Tag::CallValue | Tag::AwaitValue | Tag::DefaultCall => {
                [a, L::Call]
            }
            Tag::CallDyn => [a, L::DynCall],
            Tag::NewStruct | Tag::NewVariant | Tag::NewMap | Tag::NewList => [a, L::Each(consume)],
            Tag::NewTuple => [L::One(consume), L::Each(consume)],
            Tag::CopyStruct => [a, L::Pairs(consume)],
            Tag::With | Tag::ContextNew => [L::Pairs(Word::Provider), b],
            Tag::SwitchTag | Tag::SwitchInt | Tag::SwitchChar | Tag::SwitchStr => [a, L::Cases],
            Tag::Intrinsic => [a, L::Stored],
            // A defer suite and Hook instruction sit in metadata words.
            Tag::Defer => [L::One(Word::Block), b],
            Tag::Hook => [a, L::One(Word::Inst)],
            _ => [a, b],
        };
        k += 1;
    }
    out
};

/// Whether [`slots`] can give an instruction of each tag a
/// [`Word::Block`], by tag number: no override in [`slots`] makes one.
pub(crate) const RUNS_BLOCKS: [bool; Tag::ALL.len()] = {
    let mut out = [false; Tag::ALL.len()];
    let mut k = 0;
    while k < out.len() {
        let [a, b] = LAYOUTS[k];
        out[k] = matches!(a, L::One(Word::Block) | L::Each(Word::Block) | L::Cases)
            || matches!(b, L::One(Word::Block) | L::Each(Word::Block) | L::Cases);
        k += 1;
    }
    out
};

/// Calls `f` with each slot of instruction `i`: its position, its word and
/// what the word names, data word `a`'s slots before `b`'s (a tuple's
/// elements before its first operand), each in emission order. A `NONE`
/// data word has none.
pub fn slots(b: &Body, i: usize, mut f: impl FnMut(Loc, u32, Word)) {
    let tag = b.tags[i];
    let mut layouts = LAYOUTS[tag as usize];
    if tag == Tag::Return && b.data[i][1] == super::return_word::BORROWED {
        layouts[0] = L::One(Word::Value(Role::Lend));
    }
    // Same-value coercions transfer the count; a row adapter owns its
    // original callable in its new environment, as a closure's function
    // value owns the closure's value (`fn.closure.coerce`). Its evidence
    // is opaque.
    if b.same_value_coercion(i) || b.row_adaptation(i).is_some() || b.closure_to_fn(i) {
        layouts[0] = L::One(Word::Value(Role::Consume));
    }
    for k in if tag == Tag::NewTuple { [1, 0] } else { [0, 1] } {
        let word = b.data[i][k];
        if word == NONE {
            continue;
        }
        let at = |x: u32| b.extra.get(x as usize).copied().unwrap_or(0);
        let (rec, n) = (word + 1, at(word));
        let mut put = |x: u32, slot| {
            if let Some(&v) = b.extra.get(x as usize) {
                f(Loc::Extra(x), v, slot);
            }
        };
        match layouts[k] {
            L::Opaque => {}
            L::One(w) => f(Loc::Data(u8::from(k == 1)), word, w),
            L::Place(r) if word & place::BARE_LOCAL == 0 => {
                place_words(b, word, |v, x| f(x, v, Word::Value(r)));
            }
            L::Place(_) => {}
            // A list literal's spread lends its list: the new buffer
            // copies its elements, each with a count of its own.
            L::Each(w) if tag == Tag::NewList && k == 1 && b.data[i][0] != NONE => {
                let spreads = b.record(b.data[i][0]);
                for x in 0..n {
                    let lent = spreads.contains(&x);
                    put(rec + x, if lent { Word::Value(Role::Lend) } else { w });
                }
            }
            L::Each(w) => (0..n).for_each(|x| put(rec + x, w)),
            L::Pairs(w) => (1..n).step_by(2).for_each(|x| put(rec + x, w)),
            // The odd words, and the last.
            L::Cases => (1..n)
                .step_by(2)
                .chain(n.checked_sub(1).filter(|_| n % 2 == 1))
                .for_each(|x| put(rec + x, Word::Block)),
            L::Stored => {
                let kept = match IntrinsicOp::from_u32(b.data[i][0]) {
                    Some(IntrinsicOp::ListPush) => 1,
                    Some(IntrinsicOp::MapSet) => 2,
                    _ => NONE,
                };
                for x in 0..n {
                    let role = if x == kept { Role::Consume } else { Role::Lend };
                    put(rec + x, Word::Value(role));
                }
            }
            L::DynCall | L::Call => {
                let head = if layouts[k] == L::DynCall {
                    let evidence = at(rec + 2).min(n.saturating_sub(6));
                    (0..evidence).for_each(|x| put(rec + 3 + x, Word::Value(Role::Lend)));
                    3 + evidence
                } else {
                    0
                };
                let args = super::u32_of(b.call_args(i).len());
                (0..args).for_each(|x| put(rec + head + x, Word::Value(Role::Arg(x))));
                if let Some(p) = b.call_footer(i) {
                    let p = super::u32_of(p);
                    match b.call_providers(i) {
                        super::Providers::Pairs(r) => (1..r.len)
                            .step_by(2)
                            .for_each(|y| put(r.start + y, Word::ProviderRef)),
                        super::Providers::Context(_) => put(p + 1, Word::Provider),
                        super::Providers::None => {}
                    }
                }
            }
        }
    }
}

/// The words of instruction `i`'s slots that `keep` keeps, in [`slots`]
/// order.
pub fn slot_words(b: &Body, i: usize, keep: impl Fn(Word) -> bool) -> Vec<u32> {
    let mut out = Vec::new();
    slots(b, i, |_, v, s| {
        if keep(s) {
            out.push(v);
        }
    });
    out
}

/// The value words of the place record at `at`: a value or pointer root,
/// then each element index, with their positions.
pub(super) fn place_words(b: &Body, at: u32, mut f: impl FnMut(u32, Loc)) {
    let Some(&n) = b.extra.get(at as usize) else {
        return;
    };
    let rec = at + 1;
    let end = rec + n;
    let word = |x: u32| b.extra.get(x as usize).copied().unwrap_or(0);
    let mut x = match word(rec) {
        place::ROOT_VALUE | place::ROOT_PTR => {
            f(word(rec + 1), Loc::Extra(rec + 1));
            rec + 2
        }
        place::ROOT_GLOBAL => rec + 3,
        _ => rec + 2,
    };
    while x < end {
        if word(x) & place::PROJ_KIND == place::PROJ_ELEM {
            f(word(x + 1), Loc::Extra(x + 1));
            x += 2;
        } else {
            x += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use hd_base::DefId;
    use hd_types::Ty;

    use super::{Role, Word, slots};
    use crate::ir::{Body, BodyKind, Tag};

    #[test]
    fn dynamic_call_exposes_evidence_arguments_and_providers() {
        let mut body = Body::new(DefId::from_raw(1), BodyKind::Fn);
        // `[method, type arguments, evidence count, evidence, arguments...,
        // provider kind, provider value, provider length]`.
        body.extra = vec![9, 10, 20, 1, 2, 3, 4, 2, 5, 0];
        body.tags.push(Tag::CallDyn);
        body.data.push([1, 0]);
        body.ty.push(Ty::VOID);
        body.syn.push(hd_base::NodeIdx::NONE);
        let mut found = Vec::new();
        slots(&body, 0, |_, value, word| found.push((value, word)));
        assert_eq!(
            found,
            [
                (1, Word::Value(Role::Lend)),
                (2, Word::Value(Role::Lend)),
                (3, Word::Value(Role::Arg(0))),
                (4, Word::Value(Role::Arg(1))),
                (5, Word::Provider),
            ]
        );
    }
}
