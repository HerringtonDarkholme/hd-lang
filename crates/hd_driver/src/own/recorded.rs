//! What the jobs of a release build find of its instances and tell each other
//! (`docs/compiler/optimizer.md` §9, "What a summary says"). A fact is bytes
//! that the driver stores, compares and gives a later job without reading.

use std::sync::{Arc, Mutex};

use crate::tables::Told as WireTold;
use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, StableHasher};

use super::Node;
use super::kept::KeptBody;
use super::reads::{Kind, Reads};
use crate::opt_answers::opt;
use crate::opt_stage::Message;
use crate::{Env, lock};

pub(crate) type Section = Arc<[u8]>;

/// A fact of an instance.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Fact {
    /// One that the passes over another component read.
    Read(Kind),
    /// The text of its line in the `own` view.
    View,
    /// The parameters that it and its exclusive copy can take by value.
    Takes,
    /// What a call of it does as the inliner reads it.
    Effects,
}

impl Fact {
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

/// What the passes over an instance tell of it: five summary blobs plus the
/// scans blob (`pkg.mono.scans`).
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

    pub(crate) fn has_copy(&self) -> bool {
        !self.sections()[0].is_empty()
    }

    pub(super) fn scans(&self) -> &[u8] {
        self.sections()[5]
    }
}

/// What is known of one instance.
#[derive(Default)]
struct Told {
    facts: [Option<(Section, Option<Hash128>)>; Fact::PLACES],
    copy: Option<Arc<KeptBody>>,
}

/// The facts of a run. Type checking never reads them.
#[derive(Default)]
pub(crate) struct Summaries(Mutex<HashMap<Hash128, Told>>);

impl Summaries {
    pub(crate) fn get(&self, node: Node, fact: Fact) -> Option<Section> {
        let table = lock(&self.0);
        let (told, _) = table.get(&node.id)?.facts.get(fact.place())?.as_ref()?;
        Some(told.clone())
    }

    pub(crate) fn tell(&self, node: Node, fact: Fact, told: Section) {
        if let Some(slot) = lock(&self.0)
            .entry(node.id)
            .or_default()
            .facts
            .get_mut(fact.place())
        {
            *slot = Some((told, None));
        }
    }

    pub(crate) fn effects_of(&self, nodes: &[Node]) -> Vec<Option<Section>> {
        let table = lock(&self.0);
        nodes
            .iter()
            .map(|n| {
                Some(
                    table.get(&n.id)?.facts[Fact::Effects.place()]
                        .as_ref()?
                        .0
                        .clone(),
                )
            })
            .collect()
    }

    pub(crate) fn effects_found(&self, found: Vec<(Node, Section)>) {
        let mut table = lock(&self.0);
        for (node, told) in found {
            table.entry(node.id).or_default().facts[Fact::Effects.place()] = Some((told, None));
        }
    }

    pub(super) fn keep(&self, node: Node, summary: &Summary, copy: Option<KeptBody>) {
        let mut table = lock(&self.0);
        let of = table.entry(node.id).or_default();
        for (fact, told) in Summary::FACTS.into_iter().zip(summary.sections()) {
            of.facts[fact.place()] = Some((told.into(), None));
        }
        if let Some(copy) = copy {
            of.copy = Some(Arc::new(copy));
        }
    }

    pub(crate) fn copy(&self, node: Node) -> Option<Arc<KeptBody>> {
        lock(&self.0).get(&node.id)?.copy.clone()
    }

    pub(super) fn answer(&self, kind: Kind, id: Hash128) -> Hash128 {
        let mut table = lock(&self.0);
        let fact = (table.get_mut(&id))
            .and_then(|told| told.facts.get_mut(Fact::Read(kind).place())?.as_mut());
        fact.map_or_default(|(told, hash)| *hash.get_or_insert_with(|| hash_section(Some(told))))
    }
}

fn hash_section(told: Option<&Section>) -> Hash128 {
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
        reads.note(kind, node.id, hash_section(told.as_ref()));
        told
    }

    /// The same for collection, whose result no store keeps.
    pub(crate) fn fact(&self, node: Node, fact: Fact) -> Section {
        let all = self.run.summaries.as_ref();
        all.and_then(|all| all.get(node, fact)).unwrap_or_default()
    }

    /// The answer to `"own_summaries"` for several callees, each after what it read.
    pub(crate) fn summaries_answer(&self, bytes: &[u8], told: &mut WireTold) -> Option<Vec<u8>> {
        let r = &mut Reader::new(bytes);
        self.run.tables(r)?;
        let nodes = self.run.learn_nodes(r, told)?;
        let waits: Vec<bool> = nodes.iter().map(|_| r.u32() != 0).collect();
        let mut w = Message::answer(told);
        for (node, waits) in nodes.into_iter().zip(waits) {
            let (mut words, mut reads) = (Writer::default(), Reads::default());
            let settled = self.settled(node);
            words.u8(u8::from(settled));
            if !self.run.summarizes() || waits {
                words.u8(0);
            } else if let Some(known) =
                opt(self.told_of(node, Kind::Memory, &mut reads), &mut words)
            {
                words.blob(&known);
            }
            if settled {
                for kind in [Kind::Exclusive, Kind::Fields, Kind::Lent] {
                    words.blob(&self.told_of(node, kind, &mut reads).unwrap_or_default());
                }
            }
            w.blob(reads.rows());
            w.bytes.extend(words.bytes);
        }
        r.ok().then(|| w.stated())
    }
}
