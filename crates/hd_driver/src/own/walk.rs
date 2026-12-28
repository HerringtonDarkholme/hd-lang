//! What a walk reads of each inlined body: whom it calls, and in release its
//! memory equation (`pkg.program.walk`). Both are functions of the body and
//! the declarations that it names, so an entry keeps them beside it
//! ([`super::entries`]).

use crate::tir::Body;
use hd_base::wire::{Reader, Writer};
use hd_types::wire::Told;

use super::super::{CacheSection, Run};
use super::Node;

/// A walked node's inlined body: made in this walk, or the store's bytes,
/// decoded when its component's passes run ([`super::Env::inlined_body`]).
pub(crate) enum Form {
    Body(Box<Body>),
    Stored(CacheSection),
}

/// What the walk reads of an inlined body, as the stage says it.
#[derive(Default)]
pub(crate) struct Facts {
    /// The nodes whose bodies its calls run, once each in call order, which
    /// are all whose summaries its passes read, but for those past
    /// collection's depth limit (`pkg.program.reached`).
    pub(crate) callees: Vec<Node>,
    /// What else it reaches, whose summaries no pass reads: the lists of
    /// `Reached` in `pkg.program.reached`, whose trait methods are nodes of
    /// no arguments.
    pub(crate) others: [Vec<Node>; 3],
    /// In release, the nodes it calls that `equation` names, by place, and
    /// what it writes itself and through them, which only the stage reads
    /// (`pkg.program.memory`).
    pub(crate) calls: Vec<Node>,
    pub(crate) equation: Vec<u8>,
}

impl Facts {
    /// The lists of it, in the order that a job (`Effects.tell_walk` in
    /// `pkg.program.effects`) writes them.
    fn lists(&self) -> [&Vec<Node>; 5] {
        let [reached, dynamic, slots] = &self.others;
        [&self.callees, reached, dynamic, slots, &self.calls]
    }
}

impl Run<'_> {
    /// The ones that a job or [`Run::write_facts`] wrote.
    pub(crate) fn learn_facts(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Facts> {
        let mut all = self.learn_nodes(r, told)?.into_iter();
        let mut list = || {
            // No bound of the bytes left: the nodes came before.
            let n = r.u32() as usize;
            let nodes: Vec<_> = all.by_ref().take(n).collect();
            (nodes.len() == n).then_some(nodes)
        };
        Some(Facts {
            callees: list()?,
            others: [list()?, list()?, list()?],
            calls: list()?,
            equation: r.blob().to_vec(),
        })
    }

    /// `facts`' stored form: its nodes, the length of each list of them, and
    /// the equation.
    pub(super) fn write_facts(&self, facts: &Facts) -> Vec<u8> {
        let mut w = Writer::default();
        self.store_nodes(&facts.lists().map(Vec::as_slice).concat(), &mut w);
        for nodes in facts.lists() {
            w.len_of(nodes);
        }
        w.blob(&facts.equation);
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
