//! A place word read where it lies ([`Body::view`]): its root and the
//! `extra` range of its projection words, which the ownership passes, the
//! verifier and the shape helpers decode without allocating.

use hd_base::DefId;
use hd_types::Ty;

use super::{Body, Ref, place};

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
}

impl PlaceView {
    /// Whether the place is all of its root: no projection.
    #[must_use]
    pub(crate) fn whole(self) -> bool {
        self.from == self.to
    }

    /// The local the place is rooted at.
    #[must_use]
    pub(crate) fn local(self) -> Option<u32> {
        match self.root {
            Root::Local(l) => Some(l),
            _ => None,
        }
    }
}
