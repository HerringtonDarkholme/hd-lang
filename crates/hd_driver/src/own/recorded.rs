//! What the jobs of a release build find of its instances and tell each other
//! (`docs/compiler/optimizer.md` §9, "What a summary says"). A fact is bytes that
//! the driver stores, compares and gives a later job, and does not read
//! (`pkg.program.memory`, `pkg.program.effects`), so equal facts have equal
//! bytes. Only looked up, never iterated, so output stays deterministic.
//!
//! What a stored result read of them, it states with its answer (#3303):
//! [`Env::told_of`] notes the one it returns, never a second lookup's.

use std::sync::{Arc, Mutex};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, StableHasher};

use super::Node;
use super::kept::KeptBody;
use super::reads::{Kind, Reads};
use crate::{Env, lock};

pub(crate) type Section = Arc<[u8]>;

/// A fact of an instance.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Fact {
    /// One that the passes over another component read.
    Read(Kind),
    /// The text of its line in the `own` view.
    View,
    /// The parameters that it and its exclusive copy can take by value, which
    /// collection alone reads (`pkg.program.promoted`).
    Takes,
    /// What a call of it does as the inliner reads it: never partial, unlike
    /// [`Kind::Memory`].
    Effects,
}

impl Fact {
    /// The kinds up to `Lent` are the summary's; no job tells another.
    const PLACES: usize = 4 + Kind::Lent as usize;

    fn place(self) -> usize {
        match self {
            Self::View => 0,
            Self::Takes => 1,
            Self::Effects => 2,
            Self::Read(kind) => 3 + kind as usize,
        }
    }
}

/// What the passes over an instance tell of it, as the job wrote it and an
/// entry of the store holds it: the blob of each of [`Summary::FACTS`], and then
/// what the scans of its body and of its exclusive copy ask for
/// (`pkg.mono.scans`), of each first without the syntax nodes, and then those.
#[derive(Clone)]
pub(crate) struct Summary(Section);

impl Summary {
    const FACTS: [Fact; 5] = [
        Fact::Read(Kind::Exclusive),
        Fact::Read(Kind::Fields),
        Fact::Read(Kind::Lent),
        Fact::View,
        Fact::Takes,
    ];

    pub(crate) fn read(r: &mut Reader<'_>) -> Self {
        Self(r.blob().into())
    }

    pub(crate) fn write(&self, w: &mut Writer) {
        w.blob(&self.0);
    }

    fn sections(&self) -> [&[u8]; 6] {
        let r = &mut Reader::new(&self.0);
        std::array::from_fn(|_| r.blob())
    }

    /// Whether it has an exclusive copy, which relies on some parameter.
    pub(crate) fn has_copy(&self) -> bool {
        !self.sections()[0].is_empty()
    }

    /// What the scans ask for: empty where none is kept.
    pub(super) fn scans(&self) -> &[u8] {
        self.sections()[5]
    }

    /// Whether it tells what `other` does. The syntax nodes that the scans hold
    /// are left out: a body that only moved in its file has others.
    pub(super) fn agrees(&self, other: &Self) -> bool {
        self.sections()[..5] == other.sections()[..5] && asks(self.scans()) == asks(other.scans())
    }
}

/// What `scans` ask for, without the syntax nodes after each.
fn asks(scans: &[u8]) -> Vec<&[u8]> {
    let mut r = Reader::new(scans);
    let mut out = Vec::new();
    while r.ok() && !r.at_end() {
        out.push(r.blob());
        r.blob();
    }
    out
}

/// What is known of one instance.
#[derive(Default)]
struct Told {
    /// By [`Fact::place`], each with the hash that a stored read of it is
    /// compared with, once one asked.
    facts: [Option<(Section, Option<Hash128>)>; Fact::PLACES],
    /// The body after the passes in exclusive mode (`sub_flags::EXCLUSIVE`),
    /// where they would borrow through a `&T` or `&mut T` parameter across a
    /// call that may write (#1118). Collection gives it to the calls whose
    /// arguments stage 7 keeps exclusive (`pkg.mono.exclusive.exclusive_args`).
    copy: Option<Arc<KeptBody>>,
}

impl Told {
    fn set(&mut self, fact: Fact, told: Section) {
        debug_assert!(fact.place() < Fact::PLACES, "a summary has no such fact");
        if let Some(held) = self.facts.get_mut(fact.place()) {
            *held = Some((told, None));
        }
    }

    fn get(&self, fact: Fact) -> Option<Section> {
        let (told, _) = self.facts.get(fact.place())?.as_ref()?;
        Some(told.clone())
    }
}

/// The facts of a run. Type checking never reads them.
#[derive(Default)]
pub(crate) struct Summaries(Mutex<HashMap<Hash128, Told>>);

impl Summaries {
    pub(crate) fn get(&self, node: Node, fact: Fact) -> Option<Section> {
        lock(&self.0).get(&node.id)?.get(fact)
    }

    pub(crate) fn tell(&self, node: Node, fact: Fact, told: Section) {
        lock(&self.0).entry(node.id).or_default().set(fact, told);
    }

    /// The effects of `nodes`, all as they are at one moment: those of a call
    /// cycle come and are read together, so that a job never has some of its
    /// members alone.
    pub(crate) fn effects_of(&self, nodes: &[Node]) -> Vec<Option<Section>> {
        let table = lock(&self.0);
        let told = nodes
            .iter()
            .map(|node| table.get(&node.id)?.get(Fact::Effects));
        told.collect()
    }

    /// Keeps the effects that one search found, at one moment.
    pub(crate) fn effects_found(&self, found: Vec<(Node, Section)>) {
        let mut table = lock(&self.0);
        for (node, told) in found {
            table.entry(node.id).or_default().set(Fact::Effects, told);
        }
    }

    /// Records what the passes made of `node`.
    pub(super) fn keep(&self, node: Node, summary: &Summary, copy: Option<KeptBody>) {
        let mut table = lock(&self.0);
        let of = table.entry(node.id).or_default();
        for (fact, told) in Summary::FACTS.into_iter().zip(summary.sections()) {
            of.set(fact, told.into());
        }
        if let Some(copy) = copy {
            of.copy = Some(Arc::new(copy));
        }
    }

    pub(crate) fn copy(&self, node: Node) -> Option<Arc<KeptBody>> {
        lock(&self.0).get(&node.id)?.copy.clone()
    }

    /// The answer of query `kind` of the instance named `id`, as the facts
    /// are now: what a stored ask is compared with. Cost: one lookup, and the
    /// first ask of a fact hashes it.
    pub(super) fn answer(&self, kind: Kind, id: Hash128) -> Hash128 {
        let mut table = lock(&self.0);
        let fact = (table.get_mut(&id))
            .and_then(|told| told.facts.get_mut(Fact::Read(kind).place())?.as_mut());
        fact.map_or_default(|(told, hash)| *hash.get_or_insert_with(|| answer(Some(told))))
    }
}

fn answer(told: Option<&Section>) -> Hash128 {
    told.map_or_default(|told| {
        let mut h = StableHasher::new("summary-section");
        h.bytes(told);
        h.finish()
    })
}

impl Env<'_> {
    /// What a job told of `node`, which `reads` states.
    pub(crate) fn told_of(&self, node: Node, kind: Kind, reads: &mut Reads) -> Option<Section> {
        let told = (self.run.summaries.as_ref()?).get(node, Fact::Read(kind));
        reads.note(kind, node.id, answer(told.as_ref()));
        told
    }

    /// The same for collection, whose result no store keeps.
    pub(crate) fn fact(&self, node: Node, fact: Fact) -> Section {
        let all = self.run.summaries.as_ref();
        (all.and_then(|all| all.get(node, fact))).unwrap_or_default()
    }
}
