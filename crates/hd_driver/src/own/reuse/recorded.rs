//! The summary entries a component's passes read of the components below
//! it, behind accessors that record each read with its answer in one call
//! (#3303). The maps are private to this module: code in `own` reads an
//! entry only through an accessor here, so a read that is not recorded
//! does not compile. Only [`super`], which stores and replays a
//! component's own entries, reads them unrecorded ([`Recorded::wrote`]),
//! and the program's last pass reads `lent` outside every recording
//! ([`Recorded::lent_after_collection`]).
//!
//! An accessor hashes the answer from the value it returns, so a recorded
//! answer is the one the passes used, never a second lookup's.

use std::sync::{Arc, Mutex};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, StableHasher};
use hd_tir::ir::Body;

use super::{Kind, record};
use crate::own::{Exclusive, Node};
use crate::{Run, lock};

/// A fact as the stage wrote it (`pkg.program.memory`): bytes that the
/// driver stores, compares and gives a later job, and does not read. None
/// where the fact is the one a body that does nothing has.
pub(crate) type Section = Arc<[u8]>;

/// What the passes over an instance tell of it.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Summary {
    /// The fields of each reference parameter's referent that it may touch;
    /// none of a member of a recursive component.
    pub(crate) fields: Section,
    /// What the `own` view alone says of it ([`crate::own::summary_line`]).
    pub(crate) view: Section,
    /// The value parameters its callers pass with no count, a bit each
    /// (`Env::lent_mask`); a recursive component's member's are its fixed
    /// point.
    pub(crate) lends: u64,
    /// The reference parameters its exclusive copy relies on: 0 where it
    /// has none.
    pub(crate) relies: u64,
}

impl Summary {
    pub(crate) fn write(&self, w: &mut Writer) {
        w.blob(&self.fields);
        w.blob(&self.view);
        w.u64(self.lends);
        w.u64(self.relies);
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Self {
        Self {
            fields: r.blob().into(),
            view: r.blob().into(),
            lends: r.u64(),
            relies: r.u64(),
        }
    }
}

/// What the build knows of one instance.
#[derive(Clone, Default)]
struct Entry {
    /// What a call of it writes, once a walk solved that, before the passes
    /// run over its component.
    memory: Option<Section>,
    /// Fixed once its component is owned.
    summary: Summary,
    /// The body after the passes in exclusive mode (`sub_flags::EXCLUSIVE`),
    /// where they would borrow through a `&T` or `&mut T` parameter across a
    /// call that may write (#1118). Collection gives it to the calls whose
    /// arguments stage 7 keeps exclusive (`pkg.mono.exclusive.exclusive_call`).
    copy: Option<Arc<Body>>,
}

impl Entry {
    /// The answer of query `kind`: a function of what its accessor gives.
    fn answer(&self, kind: Kind) -> Hash128 {
        let section = |s: &Section| {
            let mut h = StableHasher::new("summary-section");
            h.bytes(s);
            h.finish()
        };
        match kind {
            Kind::Memory => self.memory.as_ref().map_or_default(section),
            Kind::Fields => section(&self.summary.fields),
            Kind::Exclusive => Hash128(self.summary.relies.into()),
            Kind::Lent => Hash128(self.summary.lends.into()),
            // Asked of the environment and the program (`unchanged`).
            Kind::ReturnLoan
            | Kind::Body
            | Kind::Constants
            | Kind::Caller
            | Kind::Decl
            | Kind::LoanGuard
            | Kind::BodyDecls => Hash128::default(),
        }
    }
}

/// The recorded summaries ([`crate::own::Summaries`]). One with no entry
/// answers as an empty one.
#[derive(Default)]
pub(in crate::own) struct Recorded {
    entries: Mutex<HashMap<Node, Entry>>,
    /// After collection, what each instance that lends receives lent as
    /// the whole-program pass leaves it (`Env::own_program`).
    program: Mutex<HashMap<Node, u64>>,
}

impl Recorded {
    fn entry(&self, node: Node) -> Entry {
        lock(&self.entries).get(&node).cloned().unwrap_or_default()
    }

    /// `node`'s entry, for the one fact `kind` is of, which this records.
    fn read(&self, kind: Kind, run: &Run<'_>, node: Node) -> Entry {
        let e = self.entry(node);
        record(kind, node, run.stable_id(node), || e.answer(kind));
        e
    }

    /// What a call of `node` writes, where a walk found it
    /// ([`Kind::Memory`]).
    pub(in crate::own) fn memory(&self, run: &Run<'_>, node: Node) -> Option<Section> {
        self.read(Kind::Memory, run, node).memory
    }

    /// The fields of each reference parameter's referent that `node` may
    /// touch ([`Kind::Fields`]).
    pub(in crate::own) fn fields(&self, run: &Run<'_>, node: Node) -> Section {
        self.read(Kind::Fields, run, node).summary.fields
    }

    /// The parameters `node`'s exclusive copy relies on
    /// ([`Kind::Exclusive`]).
    pub(in crate::own) fn relies(&self, run: &Run<'_>, node: Node) -> u64 {
        self.read(Kind::Exclusive, run, node).summary.relies
    }

    /// `node`'s exclusive copy and the parameters it relies on
    /// ([`Kind::Exclusive`]).
    pub(in crate::own) fn exclusive(&self, run: &Run<'_>, node: Node) -> Option<Exclusive> {
        let e = self.read(Kind::Exclusive, run, node);
        Some((e.summary.relies, e.copy?))
    }

    /// The value parameters `node`'s summary lends ([`Kind::Lent`]).
    pub(in crate::own) fn lent(&self, run: &Run<'_>, node: Node) -> u64 {
        self.read(Kind::Lent, run, node).summary.lends
    }

    /// Records what a call of `node` writes.
    pub(in crate::own) fn set_memory(&self, node: Node, w: Section) {
        lock(&self.entries).entry(node).or_default().memory = Some(w);
    }

    /// Records what the passes made of `node`: its summary and its
    /// exclusive copy.
    pub(in crate::own) fn keep(&self, node: Node, summary: Summary, copy: Option<Body>) {
        let mut entries = lock(&self.entries);
        let e = entries.entry(node).or_default();
        e.summary = summary;
        e.copy = copy.map(Arc::new);
    }

    /// Runs `f` on a copy of what each instance lends, once collection is
    /// done, and keeps the result as what it receives lent in the program
    /// ([`Recorded::program_lent`]); its summary stays as its component left
    /// it. No component is recording then, so nothing reads the masks for a
    /// stored answer.
    pub(in crate::own) fn lent_after_collection(&self, mut f: impl FnMut(&Node, &mut u64)) {
        debug_assert!(!super::recording_now(), "a recording reads lent masks");
        let program = lock(&self.entries)
            .iter()
            .filter(|(_, e)| e.summary.lends != 0)
            .map(|(n, e)| {
                let mut m = e.summary.lends;
                f(n, &mut m);
                (*n, m)
            })
            .collect();
        *lock(&self.program) = program;
    }

    /// What `node` receives lent once the whole-program pass ran, else
    /// what its summary lends. Read after collection, outside every
    /// recording.
    pub(in crate::own) fn program_lent(&self, node: Node) -> u64 {
        let known = lock(&self.program).get(&node).copied();
        known.unwrap_or_else(|| self.after_collection(node).0.lends)
    }

    /// `node`'s summary, as its component left it, and whether a call of it
    /// may write, read with no record: by the `own` view and by a checked
    /// build's comparison, which no recording reads.
    pub(in crate::own) fn after_collection(&self, node: Node) -> (Summary, bool) {
        debug_assert!(!super::recording_now(), "a recording reads a summary");
        let e = self.entry(node);
        (e.summary, e.memory.is_none_or(|w| !w.is_empty()))
    }

    /// What member `m`'s passes wrote, which the component's entry stores.
    /// Unrecorded: the component's own work.
    pub(super) fn wrote(&self, m: Node) -> (Summary, Option<Arc<Body>>) {
        let e = self.entry(m);
        (e.summary, e.copy)
    }

    /// The answer of query `kind` of `node`, as the entries hold it now:
    /// what a stored ask is compared with.
    pub(super) fn answer(&self, kind: Kind, node: Option<Node>) -> Hash128 {
        node.map_or_default(|n| self.entry(n)).answer(kind)
    }
}
