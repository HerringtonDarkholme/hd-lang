//! A place word read where it lies ([`Body::view`]): its root and the
//! `extra` range of its projection words, which the ownership passes, the
//! verifier and the shape helpers decode without allocating.

use hd_base::{DefId, LocalId};
use hd_types::Ty;

use super::{Body, NONE, Proj, Ref, Tag, place};

/// The step codes [`PlaceView::push_steps`] writes: a field's index, a
/// variant's index with `VARIANT` set, and `DEREF` and `ELEM`.
pub const ELEM: u32 = NONE - 1;
pub const DEREF: u32 = NONE - 2;
pub const VARIANT: u32 = 1 << 30;

/// What a place starts at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    /// A local of the body, `$n`.
    Local(u32),
    /// An instruction's value, `%n`.
    Value(u32),
    /// A constant value, `%cK` (its `Ref` word).
    Const(u32),
    /// A top-level binding and its type, `@d:t`.
    Global(DefId, Ty),
    /// The target of the pointer value `p`, `ptr %p`.
    Ptr(u32),
    /// A frame slot, or a malformed word.
    Other,
}

/// A decoded place word: its root, and the `extra` range `from..to` of its
/// projection words (empty for a bare local or [`Root::Other`]).
#[derive(Clone, Copy, Debug)]
pub struct PlaceView {
    pub root: Root,
    pub from: u32,
    pub to: u32,
}

/// The projections of a [`PlaceView`], left to right.
pub struct Steps<'a>(&'a [u32]);

impl Iterator for Steps<'_> {
    type Item = Proj;

    fn next(&mut self) -> Option<Proj> {
        let (&w, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(match w & place::PROJ_KIND {
            place::PROJ_FIELD => Proj::Field(w & place::PROJ_INDEX),
            place::PROJ_DEREF => Proj::Deref,
            place::PROJ_ELEM => {
                let (&index, rest) = self.0.split_first().unwrap_or((&NONE, &[]));
                self.0 = rest;
                Proj::Elem(Ref(index))
            }
            _ => Proj::Variant(w & place::PROJ_INDEX),
        })
    }
}

impl Body {
    /// Decodes place word `word` ([`place`]) where it lies. A value root
    /// must be a constant or an instruction of the body, and a record
    /// local a local of it; any other root, or a record out of range, is
    /// [`Root::Other`].
    #[must_use]
    pub fn view(&self, word: u32) -> PlaceView {
        let other = PlaceView {
            root: Root::Other,
            from: 0,
            to: 0,
        };
        if word & place::BARE_LOCAL != 0 {
            return PlaceView {
                root: Root::Local(word & !place::BARE_LOCAL),
                ..other
            };
        }
        let Some(&n) = self.extra.get(word as usize) else {
            return other;
        };
        let to = match word.checked_add(1).and_then(|x| x.checked_add(n)) {
            Some(to) if to as usize <= self.extra.len() => to,
            _ => return other,
        };
        let (root, k) = match self.extra[word as usize + 1..to as usize] {
            [place::ROOT_LOCAL, l, ..] if (l as usize) < self.local_ty.len() => (Root::Local(l), 2),
            [place::ROOT_VALUE, v, ..] if Ref(v).as_inst().is_none() => (Root::Const(v), 2),
            [place::ROOT_VALUE, v, ..] if (v as usize) < self.len() => (Root::Value(v), 2),
            [place::ROOT_GLOBAL, d, t, ..] => (Root::Global(DefId::from_raw(d), Ty(t)), 3),
            [place::ROOT_PTR, p, ..] => (Root::Ptr(p), 2),
            _ => return other,
        };
        PlaceView {
            root,
            from: word + 1 + k,
            to,
        }
    }

    /// The place root behind each `Read`'s chain of reads (`%h` after
    /// `%h = Read [$0]`, `%e = Read [%h [%i]]` is `$0` for both): a local or
    /// a top-level binding, else [`Root::Other`], as for every other
    /// instruction. One pass in instruction order, with no cap on a chain's
    /// length: the verifier defines a place's root value before the place.
    #[must_use]
    pub fn read_roots(&self) -> Vec<Root> {
        let mut roots = vec![Root::Other; self.len()];
        for i in 0..self.len() {
            if self.tags[i] == Tag::Read {
                roots[i] = match self.view(self.data[i][0]).root {
                    root @ (Root::Local(_) | Root::Global(..)) => root,
                    Root::Value(v) if (v as usize) < i => roots[v as usize],
                    _ => Root::Other,
                };
            }
        }
        roots
    }

    /// The local place word `word` is rooted at, directly or through the
    /// chain of reads its root value is ([`Body::read_roots`], `roots`).
    #[must_use]
    pub fn root_local(&self, roots: &[Root], word: u32) -> Option<u32> {
        let root = match self.view(word).root {
            Root::Value(v) => roots[v as usize],
            root => root,
        };
        match root {
            Root::Local(l) => Some(l),
            _ => None,
        }
    }
}

impl PlaceView {
    /// Whether the place is all of its root: no projection.
    #[must_use]
    pub fn whole(self) -> bool {
        self.from == self.to
    }

    /// The local the place is rooted at.
    #[must_use]
    pub fn local(self) -> Option<u32> {
        match self.root {
            Root::Local(l) => Some(l),
            _ => None,
        }
    }

    /// The instruction value the place is rooted at.
    #[must_use]
    pub fn value(self) -> Option<u32> {
        match self.root {
            Root::Value(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub fn steps(self, b: &Body) -> Steps<'_> {
        Steps(&b.extra[self.from as usize..self.to as usize])
    }

    /// The first projection.
    #[must_use]
    pub fn first(self, b: &Body) -> Option<Proj> {
        self.steps(b).next()
    }

    /// Whether every step is a field or a variant, which name a part of
    /// the value at the root itself.
    #[must_use]
    pub fn in_place(self, b: &Body) -> bool {
        self.steps(b)
            .all(|p| matches!(p, Proj::Field(_) | Proj::Variant(_)))
    }

    /// How many dereferences the steps hold, and whether an element is
    /// among them.
    #[must_use]
    pub fn kinds(self, b: &Body) -> (u32, bool) {
        self.steps(b).fold((0, false), |(d, e), p| match p {
            Proj::Deref => (d + 1, e),
            Proj::Elem(_) => (d, true),
            _ => (d, e),
        })
    }

    /// Appends the step codes ([`ELEM`], [`DEREF`], [`VARIANT`]) to `out`;
    /// how many dereferences there are, and whether an element is among
    /// them.
    pub fn push_steps(self, b: &Body, out: &mut Vec<u32>) -> (u32, bool) {
        let (mut derefs, mut elem) = (0, false);
        for p in self.steps(b) {
            out.push(match p {
                Proj::Field(k) => k,
                Proj::Variant(k) => VARIANT | k,
                Proj::Deref => {
                    derefs += 1;
                    DEREF
                }
                Proj::Elem(_) => {
                    elem = true;
                    ELEM
                }
            });
        }
        (derefs, elem)
    }
}

impl Body {
    /// The `extra` offset of step `k`'s word in the place `Read`, `Store`
    /// or `Ref` `i` names, when that step is an element; one walk of the
    /// record's words.
    fn elem_word(&self, i: usize, k: usize) -> Option<usize> {
        if !matches!(self.tags.get(i), Some(Tag::Read | Tag::Store | Tag::Ref)) {
            return None;
        }
        let v = self.view(self.data[i][0]);
        let mut at = v.from as usize;
        for _ in 0..k {
            let w = *self.extra.get(at)?;
            at += if w & place::PROJ_KIND == place::PROJ_ELEM {
                2
            } else {
                1
            };
        }
        (at < v.to as usize && self.extra[at] & place::PROJ_KIND == place::PROJ_ELEM).then_some(at)
    }

    /// Whether step `k` of the place instruction `i` names is an element
    /// whose bounds check a proof removed ([`place::ELEM_UNCHECKED`]).
    #[must_use]
    pub fn elem_unchecked(&self, i: usize, k: usize) -> bool {
        self.elem_word(i, k)
            .is_some_and(|at| self.extra[at] & place::PROJ_INDEX == place::ELEM_UNCHECKED)
    }

    /// The local holding the length that step `k` of the place
    /// instruction `i` names is checked against, when that step is an
    /// element a proof marked so ([`place::ELEM_LEN_BASE`]).
    #[must_use]
    pub fn elem_len(&self, i: usize, k: usize) -> Option<LocalId> {
        let payload = self.extra[self.elem_word(i, k)?] & place::PROJ_INDEX;
        (payload >= place::ELEM_LEN_BASE).then(|| LocalId::from_raw(payload - place::ELEM_LEN_BASE))
    }

    /// Roots instruction `i`'s place at value `root` from its first
    /// element step, which keeps its index: `[*$l [%i] .x]` becomes
    /// `[%h [%i] .x]`. The step stays unchecked if a proof cleared it,
    /// else it is checked against the length in local `len`
    /// ([`place::ELEM_LEN_BASE`]). A new record: the old may be shared.
    pub fn reroot_elem(&mut self, i: usize, root: Ref, len: LocalId) {
        let v = self.view(self.data[i][0]);
        // Steps before the first element are one word each.
        let Some(at) = (v.from..v.to)
            .map(|at| at as usize)
            .find(|&at| self.extra[at] & place::PROJ_KIND == place::PROJ_ELEM)
        else {
            return;
        };
        let word = self.data[i][0] as usize;
        let end = word + 1 + self.extra[word] as usize;
        let payload = if self.extra[at] & place::PROJ_INDEX == place::ELEM_UNCHECKED {
            place::ELEM_UNCHECKED
        } else {
            len.raw() + place::ELEM_LEN_BASE
        };
        assert!(payload <= place::PROJ_INDEX, "local out of range");
        let copy = self.extra.len();
        self.extra
            .extend([super::u32_of(2 + end - at), place::ROOT_VALUE, root.0]);
        self.extra.push(place::PROJ_ELEM | payload);
        self.extra.extend_from_within(at + 1..end);
        self.data[i][0] = super::u32_of(copy);
    }

    /// Marks step `k` of instruction `i`'s place, an element, unchecked.
    /// The record may be shared, so `i` gets a copy with the bit set: the
    /// record's length in new words.
    pub fn uncheck_elem(&mut self, i: usize, k: usize) {
        let Some(at) = self.elem_word(i, k) else {
            return;
        };
        let word = self.data[i][0] as usize;
        let n = self.extra[word] as usize;
        let copy = self.extra.len();
        self.extra.extend_from_within(word..=word + n);
        self.extra[copy + (at - word)] = place::PROJ_ELEM | place::ELEM_UNCHECKED;
        self.data[i][0] = super::u32_of(copy);
    }
}
