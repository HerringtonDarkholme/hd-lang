//! What the jobs of a release build find of its instances and tell each other
//! (`crates/hd_opt/DESIGN.md` §9, "What a summary says"). A fact is bytes that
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

/// The facts of a run. Type checking never reads them.
#[derive(Default)]
pub(crate) struct Summaries {
    facts: Mutex<HashMap<(Node, Fact), Section>>,
    /// Each body after the passes in exclusive mode (`sub_flags::EXCLUSIVE`),
    /// where they would borrow through a `&T` or `&mut T` parameter across a
    /// call that may write (#1118). Collection gives it to the calls whose
    /// arguments stage 7 keeps exclusive (`pkg.mono.exclusive.exclusive_args`).
    copies: Mutex<HashMap<Node, Arc<KeptBody>>>,
    /// The named instances, by their names ([`Env::name`]): a
    /// stored component's recorded read names its callee so (`reads`).
    pub(super) nodes: Mutex<HashMap<Hash128, Node>>,
}

impl Summaries {
    pub(crate) fn get(&self, node: Node, fact: Fact) -> Option<Section> {
        lock(&self.facts).get(&(node, fact)).cloned()
    }

    pub(crate) fn tell(&self, node: Node, fact: Fact, told: Section) {
        lock(&self.facts).insert((node, fact), told);
    }

    /// The effects of `nodes`, all as they are at one moment: those of a call
    /// cycle come and are read together, so that a job never has some of its
    /// members alone.
    pub(crate) fn effects_of(&self, nodes: &[Node]) -> Vec<Option<Section>> {
        let facts = lock(&self.facts);
        let told = nodes.iter().map(|&node| facts.get(&(node, Fact::Effects)));
        told.map(Option::<&Section>::cloned).collect()
    }

    /// Keeps the effects that one search found, at one moment.
    pub(crate) fn effects_found(&self, found: Vec<(Node, Section)>) {
        let found = found.into_iter();
        lock(&self.facts).extend(found.map(|(node, told)| ((node, Fact::Effects), told)));
    }

    /// Records what the passes made of `node`.
    pub(super) fn keep(&self, node: Node, summary: Summary, copy: Option<KeptBody>) {
        let told = Summary::FACTS.into_iter().zip(summary.0);
        lock(&self.facts).extend(told.map(|(fact, told)| ((node, fact), told)));
        if let Some(copy) = copy {
            lock(&self.copies).insert(node, Arc::new(copy));
        }
    }

    pub(crate) fn copy(&self, node: Node) -> Option<Arc<KeptBody>> {
        lock(&self.copies).get(&node).cloned()
    }

    /// The answer of query `kind` of the instance named `id`, as the facts
    /// are now: what a stored ask is compared with.
    pub(super) fn answer(&self, kind: Kind, id: Hash128) -> Hash128 {
        let node = lock(&self.nodes).get(&id).copied();
        let told = node.and_then(|node| self.get(node, Fact::Read(kind)));
        answer(told.as_ref())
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
