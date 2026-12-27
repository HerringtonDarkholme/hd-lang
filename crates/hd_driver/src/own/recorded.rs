//! What the jobs of a release build find of its instances and tell each other
//! (`docs/compiler/optimizer.md` §9, "What a summary says"). A fact is bytes that
//! the driver stores, compares and gives a later job, and does not read
//! (`pkg.program.memory`, `pkg.program.effects`), so equal facts have equal
//! bytes. Only looked up, never iterated, so output stays deterministic.
//!
//! What a stored result read of them, it states with its answer (#3303):
//! [`Env::told_of`] notes the one it returns, never a second lookup's.

use std::sync::{Arc, Mutex};

use crate::tir::u32_of;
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

/// What the passes over an instance tell of it, in the job's order.
#[derive(PartialEq)]
pub(crate) struct Summary([Section; 5]);

impl Summary {
    const FACTS: [Fact; 5] = [
        Fact::Read(Kind::Exclusive),
        Fact::Read(Kind::Fields),
        Fact::Read(Kind::Lent),
        Fact::View,
        Fact::Takes,
    ];

    pub(crate) fn write(&self, w: &mut Writer) {
        for fact in &self.0 {
            w.blob(fact);
        }
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Self {
        Self(std::array::from_fn(|_| r.blob().into()))
    }

    /// Whether it has an exclusive copy, which relies on some parameter.
    pub(crate) fn has_copy(&self) -> bool {
        !self.0[0].is_empty()
    }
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

/// The instances of a run, each at one place in `told`.
#[derive(Default)]
struct Table {
    told: Vec<Told>,
    nodes: HashMap<Node, u32>,
    /// By their names ([`Env::name`]): a stored component's recorded read
    /// names its callee so (`reads`).
    names: HashMap<Hash128, u32>,
}

impl Table {
    fn place(&mut self, node: Node) -> u32 {
        let next = u32_of(self.told.len());
        let place = *self.nodes.entry(node).or_insert(next);
        if place == next {
            self.told.push(Told::default());
        }
        place
    }

    fn of(&mut self, node: Node) -> &mut Told {
        let place = self.place(node);
        &mut self.told[place as usize]
    }

    fn known(&self, node: Node) -> Option<&Told> {
        self.told.get(*self.nodes.get(&node)? as usize)
    }
}

/// The facts of a run. Type checking never reads them.
#[derive(Default)]
pub(crate) struct Summaries(Mutex<Table>);

impl Summaries {
    pub(crate) fn get(&self, node: Node, fact: Fact) -> Option<Section> {
        lock(&self.0).known(node)?.get(fact)
    }

    pub(crate) fn tell(&self, node: Node, fact: Fact, told: Section) {
        lock(&self.0).of(node).set(fact, told);
    }

    /// Notes what `nodes` are called across builds.
    pub(super) fn name(&self, nodes: impl Iterator<Item = (Hash128, Node)>) {
        let mut table = lock(&self.0);
        for (name, node) in nodes {
            let place = table.place(node);
            table.names.insert(name, place);
        }
    }

    /// The effects of `nodes`, all as they are at one moment: those of a call
    /// cycle come and are read together, so that a job never has some of its
    /// members alone.
    pub(crate) fn effects_of(&self, nodes: &[Node]) -> Vec<Option<Section>> {
        let table = lock(&self.0);
        let told = nodes
            .iter()
            .map(|&node| table.known(node)?.get(Fact::Effects));
        told.collect()
    }

    /// Keeps the effects that one search found, at one moment.
    pub(crate) fn effects_found(&self, found: Vec<(Node, Section)>) {
        let mut table = lock(&self.0);
        for (node, told) in found {
            table.of(node).set(Fact::Effects, told);
        }
    }

    /// Records what the passes made of `node`.
    pub(super) fn keep(&self, node: Node, summary: Summary, copy: Option<KeptBody>) {
        let mut table = lock(&self.0);
        let of = table.of(node);
        for (fact, told) in Summary::FACTS.into_iter().zip(summary.0) {
            of.set(fact, told);
        }
        if let Some(copy) = copy {
            of.copy = Some(Arc::new(copy));
        }
    }

    pub(crate) fn copy(&self, node: Node) -> Option<Arc<KeptBody>> {
        lock(&self.0).known(node)?.copy.clone()
    }

    /// The answer of query `kind` of the instance named `id`, as the facts
    /// are now: what a stored ask is compared with. Cost: one lookup, and the
    /// first ask of a fact hashes it.
    pub(super) fn answer(&self, kind: Kind, id: Hash128) -> Hash128 {
        let mut table = lock(&self.0);
        let place = table.names.get(&id).copied();
        let told = place.and_then(|place| table.told.get_mut(place as usize));
        let fact = told.and_then(|told| told.facts.get_mut(Fact::Read(kind).place())?.as_mut());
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
        reads.note(kind, self.name(node).id, answer(told.as_ref()));
        told
    }

    /// The same for collection, whose result no store keeps.
    pub(crate) fn fact(&self, node: Node, fact: Fact) -> Section {
        let all = self.run.summaries.as_ref();
        (all.and_then(|all| all.get(node, fact))).unwrap_or_default()
    }
}
