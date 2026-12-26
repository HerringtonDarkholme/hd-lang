//! What a release walk reads of each inlined body, stored with it (#2826).
//!
//! [`Run::owned_bottom_up`] inlines each node to find what it calls and
//! to build its memory equation, then owns its component, from the
//! store while the component's recorded answers hold. A warm walk took
//! each inlined body from the store, decoded it, and scanned it again for
//! those two facts, though they are functions of the body and the
//! declarations its key holds. So the store keeps them beside the body
//! ([`Facts`]), and a warm walk keeps the body's stored bytes
//! ([`Form::Stored`]), decoding them only when the component's passes run.
//!
//! Precedent: rustc's incremental queries keep a query's result and its
//! dependency edges apart, and `try_mark_green` walks the edges without
//! loading the result, which it decodes only when a red query reads it.
//! Here the edges are the summarized callees, and the equation is the
//! one other fact the walk reads before the component's key decides.

use hd_base::wire::{Reader, Writer};
use hd_tir::ir::Body;
use hd_tir::own::Writes;
use hd_types::wire::{TableWriter, Tables};

use super::super::{CacheSection, Run, lock};
use super::Node;

/// A walked node's inlined body: made in this walk, or the store's bytes,
/// decoded when its component's passes run ([`Run::decoded`]).
pub(crate) enum Form {
    Body(Box<Body>),
    Stored(CacheSection),
}

/// What the walk reads of an inlined body, as the stage says it: the nodes
/// whose bodies its calls run, once each in call order, which are all whose
/// summaries its passes read (`Calls.runs` in `pkg.program.calls`), and in
/// release what it writes.
pub(crate) struct Facts {
    pub(crate) callees: Vec<Node>,
    pub(crate) equation: Option<Equation>,
}

impl Facts {
    /// The ones after their tables `t`, as a job (`Effects.tell_walk` in
    /// `pkg.program.effects`) and [`Run::write_facts`] write them.
    pub(crate) fn read(r: &mut Reader<'_>, t: &Tables) -> Option<Self> {
        let callees = (0..r.count())
            .map(|_| Some((t.def(r.u32())?, t.list(r.u32())?)))
            .collect::<Option<_>>()?;
        let equation = if r.u8() != 0 {
            Some(Equation::read(r, t)?)
        } else {
            None
        };
        Some(Self { callees, equation })
    }
}

/// What an inlined body writes itself, and its calls of others the walk
/// owns, each with the words of its transfer, which only the stage reads
/// (`pkg.program.memory`).
pub(crate) struct Equation {
    pub(crate) direct: Writes,
    pub(crate) calls: Vec<(Node, Vec<u32>)>,
}

pub(crate) fn put_writes(w: &mut Writer, v: Writes) {
    w.u8(u8::from(v.external));
    w.u64(v.parameters);
    w.u64(v.handles);
}

pub(crate) fn get_writes(r: &mut Reader<'_>) -> Writes {
    Writes {
        external: r.u8() != 0,
        parameters: r.u64(),
        handles: r.u64(),
    }
}

impl Equation {
    fn read(r: &mut Reader<'_>, t: &Tables) -> Option<Self> {
        let direct = get_writes(r);
        let calls = (0..r.count())
            .map(|_| {
                let callee = (t.def(r.u32())?, t.list(r.u32())?);
                Some((callee, (0..r.count()).map(|_| r.u32()).collect()))
            })
            .collect::<Option<_>>()?;
        Some(Self { direct, calls })
    }

    fn write(&self, t: &mut TableWriter<'_>, w: &mut Writer) -> Option<()> {
        put_writes(w, self.direct);
        w.len_of(&self.calls);
        for ((def, args), transfer) in &self.calls {
            w.u32(t.def(*def));
            w.u32(t.list(*args).ok()?);
            w.len_of(transfer);
            for &word in transfer {
                w.u32(word);
            }
        }
        Some(())
    }
}

/// How a release walk owns its bodies, each named by its place in the walk.
pub(crate) struct Order {
    /// What each writes.
    pub(crate) writes: Vec<Writes>,
    /// The components of each level, callees first: their members, and
    /// whether these call each other or one calls itself.
    pub(crate) levels: Vec<Vec<(Vec<usize>, bool)>>,
}

impl Order {
    /// The one of `n` bodies, as `walked` in `pkg.program.walk` writes it;
    /// `None` unless it names each body once.
    pub(crate) fn read(r: &mut Reader<'_>, n: usize) -> Option<Self> {
        let writes = (0..n).map(|_| get_writes(r)).collect();
        let mut left = vec![true; n];
        let mut levels = Vec::new();
        for _ in 0..r.count() {
            let mut level = Vec::new();
            for _ in 0..r.count() {
                let recursive = r.u8() != 0;
                let mut members = Vec::new();
                for _ in 0..r.count() {
                    let k = r.u32() as usize;
                    if !std::mem::replace(left.get_mut(k)?, false) {
                        return None;
                    }
                    members.push(k);
                }
                level.push((members, recursive));
            }
            levels.push(level);
        }
        (!left.contains(&true)).then_some(Self { writes, levels })
    }
}

impl Run<'_> {
    /// `facts`' stored form: the tables of the IDs it names, then the
    /// callees and the equation by row. `None` when a type has no wire form.
    pub(super) fn write_facts(&self, facts: &Facts) -> Option<Vec<u8>> {
        let mut t = TableWriter::new(&self.pool, &self.paths, &self.syms);
        let mut w = Writer::default();
        w.len_of(&facts.callees);
        for &(def, args) in &facts.callees {
            w.u32(t.def(def));
            w.u32(t.list(args).ok()?);
        }
        w.u8(u8::from(facts.equation.is_some()));
        if let Some(e) = &facts.equation {
            e.write(&mut t, &mut w)?;
        }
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

    /// Node `n`'s inlined body from its stored bytes `wire`, counted
    /// ([`crate::report::Counters::inlined_decoded`]) unless a recheck
    /// decodes it.
    pub(super) fn decoded(&self, n: Node, wire: &CacheSection, count: bool) -> Option<Body> {
        if count {
            lock(&self.counters)
                .inlined_decoded
                .push(self.names().path(n.0));
        }
        hd_tir::wire::read_body_named(wire, &self.pool, &self.paths, &self.syms).map(|(b, _)| b)
    }
}
