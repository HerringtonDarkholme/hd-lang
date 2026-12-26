//! What a walk reads of each inlined body: whom it calls, and in release its
//! memory equation (`pkg.program.walk`). Both are functions of the body and
//! the declarations that it names, so an entry keeps them beside it
//! ([`super::entries`]).

use hd_base::wire::{Reader, Writer};
use hd_tir::Body;
use hd_types::wire::{TableWriter, Tables};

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
    /// In release, what else it reaches, whose summaries no pass reads: the
    /// lists of `Reached` in `pkg.program.reached`, whose trait methods are
    /// nodes of no arguments. A dev build has the first among `callees`.
    pub(crate) others: [Vec<Node>; 3],
    /// In release, the nodes it calls that `equation` names, by place, and
    /// what it writes itself and through them, which only the stage reads
    /// (`pkg.program.memory`).
    pub(crate) calls: Vec<Node>,
    pub(crate) equation: Vec<u8>,
}

impl Facts {
    /// The ones after their tables `t`, as a job (`Effects.tell_walk` in
    /// `pkg.program.effects`) and [`Run::write_facts`] write them.
    pub(crate) fn read(r: &mut Reader<'_>, t: &Tables) -> Option<Self> {
        let nodes = |r: &mut Reader<'_>| -> Option<Vec<Node>> {
            (0..r.count())
                .map(|_| Some((t.def(r.u32())?, t.list(r.u32())?)))
                .collect()
        };
        Some(Self {
            callees: nodes(r)?,
            others: [nodes(r)?, nodes(r)?, nodes(r)?],
            calls: nodes(r)?,
            equation: r.blob().to_vec(),
        })
    }
}

impl Run<'_> {
    /// `facts`' stored form: the tables of the IDs it names, then the rows
    /// of its nodes and the equation. `None` when a type has no wire form.
    pub(super) fn write_facts(&self, facts: &Facts) -> Option<Vec<u8>> {
        let mut t = TableWriter::new(&self.pool, &self.paths, &self.syms);
        let mut w = Writer::default();
        let [reached, dynamic, slots] = &facts.others;
        for nodes in [&facts.callees, reached, dynamic, slots, &facts.calls] {
            w.len_of(nodes);
            for &(def, args) in nodes {
                w.u32(t.def(def));
                w.u32(t.list(args).ok()?);
            }
        }
        w.blob(&facts.equation);
        let mut out = Writer::default();
        t.write(&mut out);
        out.bytes.extend_from_slice(&w.bytes);
        Some(out.bytes)
    }

    /// The [`Facts`] [`Run::write_facts`] stored as `bytes`, or `None`
    /// when they do not read back.
    pub(super) fn read_facts(&self, bytes: &[u8]) -> Option<Facts> {
        let r = &mut Reader::new(bytes);
        let t = Tables::read(r, &self.pool, &self.paths, &self.syms)?;
        let facts = Facts::read(r, &t)?;
        (r.ok() && r.at_end()).then_some(facts)
    }
}
