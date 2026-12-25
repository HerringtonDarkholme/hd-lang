//! The operand-slot schema: what each word of an instruction's operands
//! names, read from the tag table ([`Tag::operands`]) and the layout of
//! each record. The passes' uses ([`crate::own::operands`]), the splice's
//! renumbering, the blocks an instruction runs (`topo::for_blocks`),
//! [`Body::value_operands`], the verifier's constant rows and the
//! emitter's alias check all read operands through [`slots`].

use super::{Body, NONE, Op, Ref, Tag, place};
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
    /// value parameter (`passes` in selfhost/src/program/calls.hd); a context consumes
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
    /// An instruction that is no operand value: a block's statement.
    Inst,
}

impl Word {
    /// Whether the slot uses the value it names, as a value or a
    /// provider, rather than naming a block or a statement to run.
    #[must_use]
    pub const fn uses_value(self) -> bool {
        matches!(self, Self::Value(_) | Self::Provider | Self::ProviderRef)
    }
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
/// cost: O(catalog entries) at compile time; O(1) lookup per instruction.
const LAYOUTS: [[Layout; 2]; Tag::TABLE_LEN] = {
    let mut out = [[L::Opaque; 2]; Tag::TABLE_LEN];
    let mut k = 0;
    while k < Tag::ALL.len() {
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

            Tag::NewStruct | Tag::NewVariant => [a, L::Each(consume)],
            Tag::NewTuple => [L::One(consume), L::Each(consume)],
            Tag::CopyStruct => [a, L::Pairs(consume)],
            Tag::With | Tag::ContextNew => [L::Pairs(Word::Provider), b],
            Tag::SwitchTag | Tag::SwitchInt => [a, L::Cases],
            Tag::Intrinsic => [a, L::Stored],
            // A defer suite sits in metadata words.
            Tag::Defer => [L::One(Word::Block), b],
            _ => [a, b],
        };
        k += 1;
    }
    out
};

/// Whether [`slots`] can give an instruction of each tag a
/// [`Word::Block`], by tag number: no override in [`slots`] makes one.
pub(crate) const RUNS_BLOCKS: [bool; Tag::TABLE_LEN] = {
    let mut out = [false; Tag::TABLE_LEN];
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
    // Optional injection makes `.Some(v)` as `NewVariant` does, so it
    // takes `v`'s count, and a value that owns a `Drop` moves into it.
    if b.same_value_coercion(i)
        || b.row_adaptation(i).is_some()
        || b.closure_to_fn(i)
        || b.wraps_some(i)
    {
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
            L::Each(w) => (0..n).for_each(|x| put(rec + x, w)),
            L::Pairs(w) => (1..n).step_by(2).for_each(|x| put(rec + x, w)),
            // The odd words, and the last.
            L::Cases => (1..n)
                .step_by(2)
                .chain(n.checked_sub(1).filter(|_| n % 2 == 1))
                .for_each(|x| put(rec + x, Word::Block)),
            // An intrinsic lends its operands.
            L::Stored => (0..n).for_each(|x| put(rec + x, Word::Value(Role::Lend))),

            L::Call => {
                let args = super::u32_of(b.call_args(i).len());
                (0..args).for_each(|x| put(rec + x, Word::Value(Role::Arg(x))));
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

/// The value word of the place record at `at`: a value or pointer root,
/// with its position.
pub(super) fn place_words(b: &Body, at: u32, mut f: impl FnMut(u32, Loc)) {
    let rec = at + 1;
    let word = |x: u32| b.extra.get(x as usize).copied().unwrap_or(0);
    if b.extra.get(at as usize).is_some()
        && matches!(word(rec), place::ROOT_VALUE | place::ROOT_PTR)
    {
        f(word(rec + 1), Loc::Extra(rec + 1));
    }
}

/// How many slots of instructions `rows` name each instruction's value,
/// counting the slots `counts` keeps ([`Word::uses_value`] for every
/// use). Constants and `NONE` are not counted. `visit` sees each slot
/// walked, so a pass charges its work per slot.
/// cost: one walk of the rows' slots.
pub fn use_counts(
    b: &Body,
    rows: impl IntoIterator<Item = usize>,
    counts: impl Fn(Word) -> bool,
    mut visit: impl FnMut(Word),
) -> Vec<u32> {
    let mut uses = vec![0u32; b.len()];
    for i in rows {
        slots(b, i, |_, value, word| {
            visit(word);
            if counts(word)
                && let Some(v) = Ref(value).as_inst()
                && let Some(u) = uses.get_mut(v.0 as usize)
            {
                *u += 1;
            }
        });
    }
    uses
}

/// One value operand of an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operand {
    pub value: u32,
    pub role: Role,
    pub at: Loc,
}

/// The value operands instruction `i` reads, in emission order, each with
/// its role and position: its value and provider [`slots`], which are the
/// operands of `Body::value_operands`, a call's providers, `With`'s and
/// `ContextNew`'s provider values, a block's tail, and the value operands
/// of control flow (a condition, a scrutinee, a `Return` or `Break`
/// value). Constants and `NONE` are left out. One definition serves the
/// passes, their verifier and the emitter, so all three agree on what a
/// use is.
pub fn operands(b: &Body, i: usize, out: &mut Vec<Operand>) {
    out.clear();
    let mut provider = 0;
    slots(b, i, |at, value, slot| {
        let role = match slot {
            Word::Value(role) => role,
            Word::Provider if b.tags[i] == Tag::ContextNew => {
                // Pair slots are emitted in order, including constants,
                // before the value-operand filter below.
                let role = Role::Arg(provider);
                provider += 1;
                role
            }
            Word::Provider | Word::ProviderRef => Role::Lend,
            Word::Block | Word::Inst => return,
        };
        if Ref(value).as_inst().is_some() && (value as usize) < b.len() {
            out.push(Operand { value, role, at });
        }
    });
}
