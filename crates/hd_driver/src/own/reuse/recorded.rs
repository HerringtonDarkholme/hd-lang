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

use std::sync::Mutex;

use hd_base::{Hash128, HashMap, StableHasher};
use hd_tir::own::ParamFields;
use hd_tir::own::memory_effects::Writes;

use super::{Kind, lends, memory_answer, optional, record};
use crate::own::{Exclusive, Node};
use crate::{Run, lock};

/// The recorded summary maps ([`crate::own::Summaries`]).
#[derive(Default)]
pub(in crate::own) struct Recorded {
    /// Complete external/parameter write effects, known before the passes
    /// run over the component. Calls map the parameter mask through their
    /// actual reference roots; unknown external effects remain conservative.
    memory: Mutex<HashMap<Node, Writes>>,
    /// Per instance outside a recursive component, the fields of each
    /// reference parameter's referent it may touch
    /// (`param_fields` of the job's answer).
    fields: Mutex<HashMap<Node, ParamFields>>,
    /// Per instance whose passes would borrow through a `&T` or `&mut T`
    /// parameter across a call that may write (#1118): the parameters
    /// that relies on, and the body after the passes in exclusive mode
    /// (`sub_flags::EXCLUSIVE`). Collection gives it to the calls whose
    /// arguments stage 7 keeps exclusive (`hd_tir::own::exclusive_call`).
    exclusive: Mutex<HashMap<Node, Exclusive>>,
    /// Per summarized instance, the value parameters its summary lends
    /// (`Env::lent_mask`), once recorded; a recursive component's
    /// member's are its fixed point. Fixed once its component finishes.
    lent: Mutex<HashMap<Node, u64>>,
    /// After collection, what each instance of `lent` receives lent as
    /// the whole-program pass leaves it (`Env::own_program`).
    program: Mutex<HashMap<Node, u64>>,
    /// Per instance, by its [`Run::stable_id`], and parameter, the answer
    /// the passes first read (`Env::summary_lends`), which stays: a body
    /// and its emission read the same one, and a bit read as kept before
    /// the record stays kept. Keyed by identity across runs, so a stored
    /// component replays its readers' inserts.
    read: Mutex<HashMap<(Hash128, u32), bool>>,
}

/// A parameter row of [`Recorded::fields`]: absent, unknown, or the fields.
type FieldsRow = Option<Option<Vec<u32>>>;

fn fields_answer(row: &FieldsRow) -> Hash128 {
    let mut h = StableHasher::new("summary-fields");
    match row {
        None => h.u8(0),
        Some(None) => h.u8(1),
        Some(Some(fields)) => {
            h.u8(2);
            h.len(fields.len());
            for &f in fields {
                h.u32(f);
            }
        }
    }
    h.finish()
}

impl Recorded {
    /// `node`'s memory effects ([`Kind::Memory`]).
    pub(in crate::own) fn memory(&self, run: &Run<'_>, node: Node) -> Option<Writes> {
        let w = lock(&self.memory).get(&node).copied();
        record(Kind::Memory, node, run.stable_id(node), 0, || {
            memory_answer(w)
        });
        w
    }

    /// The fields of `node`'s reference parameter `k`'s referent it may
    /// touch, when known ([`Kind::Fields`]).
    pub(in crate::own) fn fields(&self, run: &Run<'_>, node: Node, k: u32) -> Option<Vec<u32>> {
        let row = self.fields_row(node, k);
        record(Kind::Fields, node, run.stable_id(node), k, || {
            fields_answer(&row)
        });
        row.flatten()
    }

    /// `node`'s exclusive copy and the parameters it relies on
    /// ([`Kind::Exclusive`]).
    pub(in crate::own) fn exclusive(&self, run: &Run<'_>, node: Node) -> Option<Exclusive> {
        let e = lock(&self.exclusive).get(&node).cloned();
        let relies = e.as_ref().map(|e| e.0);
        record(Kind::Exclusive, node, run.stable_id(node), 0, || {
            optional(relies)
        });
        e
    }

    /// The value parameters `node`'s summary lends ([`Kind::Lent`]).
    pub(in crate::own) fn lent(&self, run: &Run<'_>, node: Node) -> Option<u64> {
        let m = lock(&self.lent).get(&node).copied();
        record(Kind::Lent, node, run.stable_id(node), 0, || optional(m));
        m
    }

    /// Whether a reader first read `node`'s parameter `k` as lent
    /// ([`Kind::Read`]).
    pub(in crate::own) fn read(&self, run: &Run<'_>, node: Node, k: u32) -> Option<bool> {
        let id = run.stable_id(node);
        let b = lock(&self.read).get(&(id, k)).copied();
        record(Kind::Read, node, id, k, || optional(b.map(u64::from)));
        b
    }

    /// Whether every caller passes `node`'s parameter `k` with no count:
    /// the first reader's answer, else its `lent` bit, which then stays
    /// ([`Kind::Lends`]).
    pub(in crate::own) fn lends(&self, run: &Run<'_>, node: Node, k: u32) -> bool {
        let id = run.stable_id(node);
        let answer = *lock(&self.read)
            .entry((id, k))
            .or_insert_with(|| lock(&self.lent).get(&node).is_some_and(|&m| lends(m, k)));
        record(Kind::Lends, node, id, k, || {
            optional(Some(u64::from(answer)))
        });
        answer
    }

    /// Records `node`'s memory effects.
    pub(in crate::own) fn set_memory(&self, node: Node, w: Writes) {
        lock(&self.memory).insert(node, w);
    }

    /// Records `node`'s parameter fields.
    pub(in crate::own) fn set_fields(&self, node: Node, fields: ParamFields) {
        lock(&self.fields).insert(node, fields);
    }

    /// Records `node`'s exclusive copy.
    pub(in crate::own) fn set_exclusive(&self, node: Node, e: Exclusive) {
        lock(&self.exclusive).insert(node, e);
    }

    /// Records the parameters `node`'s summary lends.
    pub(in crate::own) fn set_lent(&self, node: Node, m: u64) {
        lock(&self.lent).insert(node, m);
    }

    /// Runs `f` on a copy of each instance's `lent` mask, once collection
    /// is done, and keeps the result as what it receives lent in the
    /// program ([`Recorded::program_lent`]); `lent` stays as its component
    /// left it. No component is recording then, so nothing reads the
    /// masks for a stored answer.
    pub(in crate::own) fn lent_after_collection(&self, mut f: impl FnMut(&Node, &mut u64)) {
        debug_assert!(!super::recording_now(), "a recording reads lent masks");
        let program = lock(&self.lent)
            .iter()
            .map(|(n, &m)| {
                let mut m = m;
                f(n, &mut m);
                (*n, m)
            })
            .collect();
        *lock(&self.program) = program;
    }

    /// What `node` receives lent once the whole-program pass ran, else
    /// what its summary lends. Read after collection, outside every
    /// recording.
    pub(in crate::own) fn program_lent(&self, node: Node) -> Option<u64> {
        debug_assert!(
            !super::recording_now(),
            "a recording reads program lent masks"
        );
        lock(&self.program)
            .get(&node)
            .copied()
            .or_else(|| lock(&self.lent).get(&node).copied())
    }

    /// What `node`'s summary lends, as its component left it, read
    /// after collection with no record (a checked build's comparison).
    pub(in crate::own) fn summary_lent(&self, node: Node) -> Option<u64> {
        debug_assert!(!super::recording_now(), "a recording reads lent masks");
        lock(&self.lent).get(&node).copied()
    }

    /// Of the parameters in `of`, those a first reader read as owned
    /// ([`Recorded::lends`]), read after collection with no record.
    pub(in crate::own) fn read_owned(&self, run: &Run<'_>, node: Node, of: u64) -> u64 {
        debug_assert!(!super::recording_now(), "a recording reads first answers");
        let id = run.stable_id(node);
        let read = lock(&self.read);
        (0..64)
            .filter(|&k| of & (1 << k) != 0 && read.get(&(id, k)) == Some(&false))
            .fold(0, |m, k| m | 1 << k)
    }

    /// The parameters `node`'s exclusive copy relies on, for the `own`
    /// view, which no recording reads.
    pub(in crate::own) fn view_relies(&self, node: Node) -> Option<u64> {
        debug_assert!(!super::recording_now(), "a recording reads the own view");
        lock(&self.exclusive).get(&node).map(|e| e.0)
    }

    fn fields_row(&self, node: Node, k: u32) -> FieldsRow {
        let rows = lock(&self.fields);
        let row = rows.get(&node)?.iter().find(|r| r.0 == k)?;
        Some(row.1.clone())
    }

    /// What member `m`'s passes wrote: its fields, exclusive copy and
    /// lent mask, which the component's entry stores. Unrecorded: the
    /// component's own work.
    pub(super) fn wrote(&self, m: Node) -> (Option<ParamFields>, Option<Exclusive>, Option<u64>) {
        (
            lock(&self.fields).get(&m).cloned(),
            lock(&self.exclusive).get(&m).cloned(),
            lock(&self.lent).get(&m).copied(),
        )
    }

    /// Inserts the first answers a stored component's readers read.
    pub(super) fn replay_read(&self, id: Hash128, k: u32, lent: bool) {
        lock(&self.read).entry((id, k)).or_insert(lent);
    }

    /// The answer of query `kind` of `node` (`id`) and parameter `k`, as
    /// the maps hold it now, inserting nothing: what a stored ask is
    /// compared with.
    pub(super) fn answer(&self, kind: Kind, node: Option<Node>, id: Hash128, k: u32) -> Hash128 {
        match kind {
            Kind::Memory => memory_answer(node.and_then(|n| lock(&self.memory).get(&n).copied())),
            Kind::Fields => fields_answer(&node.and_then(|n| self.fields_row(n, k))),
            Kind::Exclusive => {
                optional(node.and_then(|n| lock(&self.exclusive).get(&n).map(|e| e.0)))
            }
            Kind::Lent => optional(node.and_then(|n| lock(&self.lent).get(&n).copied())),
            Kind::Read => optional(lock(&self.read).get(&(id, k)).map(|&b| u64::from(b))),
            Kind::Lends => {
                let read = lock(&self.read).get(&(id, k)).copied();
                let lent = || node.and_then(|n| lock(&self.lent).get(&n).copied());
                optional(Some(u64::from(
                    read.unwrap_or_else(|| lent().is_some_and(|m| lends(m, k))),
                )))
            }
            // Asked of the environment and the program (`unchanged`).
            Kind::ReturnLoan
            | Kind::Body
            | Kind::Constants
            | Kind::Caller
            | Kind::Decl
            | Kind::ThreadGuard
            | Kind::LoanGuard
            | Kind::BodyDecls => Hash128::default(),
        }
    }
}
