//! What a walk reads of each inlined body: whom it calls, and in release its
//! memory equation (`pkg.program.walk`). Both are functions of the body and
//! the declarations that it names, so an entry keeps them beside it
//! ([`super::entries`]).

use crate::tables::Told;
use crate::tir::Body;
use hd_base::wire::{Reader, Writer};

use super::super::{CacheSection, Run};
use super::Node;
use super::nodes::write_names;

/// A walked node's inlined body: made in this walk, or the store's bytes,
/// decoded when its component's passes run ([`super::Env::inlined_body`]).
pub(crate) enum Form {
    Body(Box<Body>),
    Stored(CacheSection),
}

/// What the walk reads of an inlined body, which the driver takes from the job
/// that made it, or from the body's entry, to the walk (`Effects.tell_walk` of
/// `pkg.program.effects`).
pub(crate) struct Facts {
    /// The nodes it names, each list of them after the last.
    nodes: Vec<Node>,
    /// The length of each list, then what the body writes, which only the stage
    /// reads.
    lists: Vec<u8>,
}

impl Facts {
    /// The nodes whose bodies its calls run and what its glue reaches, which are
    /// the first two lists: a walk that makes the body finds these itself.
    pub(super) fn near(&self) -> &[Node] {
        let r = &mut Reader::new(&self.lists);
        let count = r.u32() as usize + r.u32() as usize;
        self.nodes.get(..count).unwrap_or(&self.nodes)
    }

    /// Writes it for the walk, by the nodes' names.
    pub(super) fn tell(&self, w: &mut Writer) {
        write_names(&self.nodes, w);
        w.bytes.extend_from_slice(&self.lists);
    }
}

impl Run<'_> {
    /// The ones that a job or [`Run::write_facts`] wrote.
    pub(crate) fn learn_facts(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Facts> {
        Some(Facts {
            nodes: self.learn_nodes(r, told)?,
            lists: r.blob().to_vec(),
        })
    }

    /// `facts`' stored form.
    pub(super) fn write_facts(&self, facts: &Facts) -> Vec<u8> {
        let mut w = Writer::default();
        self.store_nodes(&facts.nodes, &mut w);
        w.blob(&facts.lists);
        w.bytes
    }

    /// The [`Facts`] [`Run::write_facts`] stored as `bytes`, or `None`
    /// when they do not read back.
    pub(super) fn read_facts(&self, bytes: &[u8]) -> Option<Facts> {
        let r = &mut Reader::new(bytes);
        let facts = self.learn_facts(r, &mut Told::default())?;
        (r.ok() && r.at_end()).then_some(facts)
    }
}
