//! Constant-only lexical continuations. No value analysis lives here: SCCP
//! supplies the lattice; this proves that crossing the suffix skips no effect.
use super::{Body, NONE, Nest, Ref, Tag, Topology, Value, u32_of};
use hd_base::HashMap;
use hd_tir::ir::{Word, slots};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cont {
    pub root: u32,
    pub word: u32,
}
impl Cont {
    const NONE: Self = Self {
        root: NONE,
        word: NONE,
    };
    pub fn known(self) -> bool {
        self.root != NONE
    }
}

pub(super) struct Contexts {
    pub after: Vec<Cont>,
    pub fall: Vec<Cont>,
    pub aliases: Vec<Cont>,
}

enum Frame {
    Node(u32, Cont),
    Finish(u32, Cont),
    Block(u32, usize, Cont),
    Resume(u32, usize, u32),
}

pub(super) fn compute(
    b: &Body,
    topo: &Topology,
    nest: &Nest,
    known: &[Option<Value>],
    eligible: &[bool],
) -> Contexts {
    let n = b.len();
    let declaration = |m: u32| {
        let i = m as usize;
        b.tags[i] == Tag::Block
            && (topo.owner[i] != NONE
                || (topo.label_of[i] == NONE
                    && b.data[i][1] == NONE
                    && b.record(b.data[i][0]).is_empty()))
    };
    // Literal materializers only. Loads, stores, loans, calls and arithmetic
    // are barriers even when their result is known. A constructor stays too.
    let mut literal = vec![false; n];
    for i in 0..n {
        super::super::charge(1);
        let word = |w: u32| w != NONE && (Ref(w).as_inst().is_none() || literal[w as usize]);
        literal[i] = match b.tags[i] {
            Tag::Coerce => b.same_value_coercion(i) && word(b.data[i][0]),
            Tag::Block => {
                let tail = b.data[i][1];
                (tail == NONE || word(tail))
                    && b.record(b.data[i][0]).iter().all(|&r| {
                        super::super::charge(1);
                        declaration(r) || literal[r as usize]
                    })
            }
            Tag::Scope => b.record(b.data[i][1]).is_empty() && literal[b.data[i][0] as usize],
            _ => false,
        };
    }
    // Canonical existing constant words make equal continuations compare in
    // O(1), even where the pool contains duplicate scalar literal entries.
    let mut constants = HashMap::default();
    for (k, &entry) in b.consts.iter().enumerate() {
        super::super::charge(1);
        constants.entry(entry).or_insert(Ref::konst(u32_of(k)).0);
    }
    let literal_word = |w: u32| {
        if w == NONE {
            return None;
        }
        if let Some(r) = Ref(w).as_inst() {
            if !literal[r.0 as usize] {
                return None;
            }
            let Value::Scalar(bits) = known[r.0 as usize]? else {
                return None;
            };
            constants.get(&(b.ty[r.0 as usize], bits)).copied()
        } else {
            constants
                .get(b.consts.get((w & !Ref::CONST_BIT) as usize)?)
                .copied()
        }
    };
    let mut out = Contexts {
        after: vec![Cont::NONE; n],
        fall: vec![Cont::NONE; n],
        aliases: vec![Cont::NONE; b.label_inst.len()],
    };
    let mut before = vec![Cont::NONE; n];
    let mut seen = vec![false; n];
    let mut work: Vec<_> = b
        .sub_root
        .iter()
        .rev()
        .map(|&r| Frame::Node(r, Cont::NONE))
        .collect();
    while let Some(frame) = work.pop() {
        super::super::charge(1);
        match frame {
            Frame::Node(r, after) => {
                let i = r as usize;
                if seen[i] {
                    continue;
                }
                seen[i] = true;
                out.after[i] = after;
                match b.tags[i] {
                    Tag::Block => {
                        let tail = b.data[i][1];
                        let label = topo.label_of[i];
                        let end = if tail == NONE {
                            after
                        } else if label != NONE && eligible[label as usize] {
                            literal_word(tail).map_or(Cont::NONE, |word| Cont { root: label, word })
                        } else {
                            Cont::NONE
                        };
                        out.fall[i] = end;
                        work.push(Frame::Block(r, b.record(b.data[i][0]).len(), end));
                    }
                    Tag::Scope => {
                        let block = b.data[i][0];
                        let l = topo.label_of[block as usize];
                        let suites = b.record(b.data[i][1]);
                        let plain = suites.is_empty();
                        if plain
                            && b.ty[i] == hd_types::Ty::VOID
                            && b.ty[block as usize] == hd_types::Ty::VOID
                            && l != NONE
                            && after.known()
                            && eligible[after.root as usize]
                        {
                            let target = b.label_inst[after.root as usize];
                            if topo.sub[i] == topo.sub[target as usize]
                                && nest.entry(target) < nest.entry(block)
                                && nest.entry(block) <= nest.exit(target)
                            {
                                out.aliases[l as usize] = after;
                            }
                        }
                        work.push(Frame::Finish(r, after));
                        let body_after = if plain
                            && matches!(b.ty[i], hd_types::Ty::VOID | hd_types::Ty::NEVER)
                        {
                            after
                        } else {
                            Cont::NONE
                        };
                        work.push(Frame::Node(block, body_after));
                        for &suite in suites {
                            work.push(Frame::Node(suite, Cont::NONE));
                        }
                    }
                    Tag::If | Tag::Match => {
                        work.push(Frame::Finish(r, after));
                        let blocks = b.record(b.data[i][1]);
                        for (k, &block) in blocks.iter().enumerate().rev() {
                            if block != NONE {
                                work.push(Frame::Node(
                                    block,
                                    if b.tags[i] == Tag::Match && k == 0 {
                                        Cont::NONE
                                    } else {
                                        after
                                    },
                                ));
                            }
                        }
                    }
                    Tag::Break => {
                        let l = b.data[i][0] as usize;
                        before[i] = if eligible[l] {
                            literal_word(b.data[i][1]).map_or(Cont::NONE, |word| Cont {
                                root: u32_of(l),
                                word,
                            })
                        } else if b.data[i][1] == NONE {
                            out.aliases[l]
                        } else {
                            Cont::NONE
                        };
                    }
                    _ => {
                        before[i] = if literal[i] { after } else { Cont::NONE };
                        slots(b, i, |_, child, word| {
                            if word == Word::Block
                                && child != NONE
                                && topo.owner[child as usize] == r
                            {
                                work.push(Frame::Node(child, Cont::NONE));
                            }
                        });
                    }
                }
            }
            Frame::Finish(r, after) => {
                let i = r as usize;
                before[i] = match b.tags[i] {
                    Tag::Scope if literal[i] => after,
                    Tag::Scope
                        if b.record(b.data[i][1]).is_empty()
                            && matches!(b.ty[i], hd_types::Ty::VOID | hd_types::Ty::NEVER) =>
                    {
                        before[b.data[i][0] as usize]
                    }
                    Tag::If => {
                        let mut same = None;
                        for &arm in b.record(b.data[i][1]) {
                            super::super::charge(1);
                            let value = if arm == NONE {
                                after
                            } else {
                                before[arm as usize]
                            };
                            same = Some(match same {
                                None => value,
                                Some(old) if old == value => value,
                                _ => Cont::NONE,
                            });
                        }
                        same.unwrap_or(Cont::NONE)
                    }
                    // A match's decision may perform ordinary loads; it is
                    // retained, never skipped as a transparent continuation.
                    _ => Cont::NONE,
                };
            }
            Frame::Block(r, mut pos, current) => {
                let members = b.record(b.data[r as usize][0]);
                while pos > 0 && declaration(members[pos - 1]) {
                    super::super::charge(1);
                    pos -= 1;
                }
                if pos == 0 {
                    before[r as usize] = current;
                } else {
                    let child = members[pos - 1];
                    work.push(Frame::Resume(r, pos - 1, child));
                    work.push(Frame::Node(child, current));
                }
            }
            Frame::Resume(r, pos, child) => work.push(Frame::Block(r, pos, before[child as usize])),
        }
    }
    out
}
