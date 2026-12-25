//! Release reuse of owned bodies across builds (#2826): rustc's red-green
//! marking with recorded reads, over the release summaries.
//!
//! The unit is a strongly connected component of [`Run::owned_bottom_up`]
//! (almost always one body). Its passes read its members' inlined bodies,
//! the program's declarations and some checked bodies, as a dev body's do
//! (`Run::package_owned_key`), and besides those, the summaries of the
//! bodies it calls (`Summaries`). A stored component is keyed by the first
//! group, each member's inlined hash among them, which covers every body
//! the folds and the inliner copied in. It records the checked bodies the
//! passes read, by TIR hash, and each summary query they made, with its
//! answer ([`Ask`]); and what the passes wrote of each member. A later
//! build takes it while every recorded answer is the same, and replays the
//! writes. An entry the passes write of a member is the component's own
//! work, a function of the key, so a query of it is not recorded; the
//! entries other components or the walk write of a member are: its `read`
//! entries, and its `memory` entry, which the walk solves before the
//! passes run and its own passes read.
//!
//! Where rustc differs: its queries record reads of other queries' results
//! and mark them green bottom-up before reading. Here the walk still runs
//! bottom-up in every build, inlining each body to find its callees, and
//! every callee's summary is final before its callers' components run, so
//! each recorded answer is compared with the live one: no forcing, and the
//! early cutoff is per answer, as rustc's on a query's result hash.
//!
//! Equal answers give an equal summary state at each component, by
//! induction over the walk's order, which no hit changes. So a warm build
//! writes what a cold build of the same program writes.
//!
//! A read is recorded by construction (#3303): the summary maps are
//! private to [`Recorded`], whose accessors record a read and give its
//! answer in one call, so code that reads one without recording does not
//! compile. The open records are a stack on the thread, as rustc keeps
//! the running task's reads in its implicit context: the link runs its
//! steps on any thread through one shared `Env`. A build that rechecks
//! its cache hits, a debug or checked one, makes each reused component
//! and inlined body again and compares (rustc's
//! `-Z incremental-verify-ich`), so a read missing from a record fails
//! it rather than leaving a stale form.
//!
//! The walk's inlined bodies are stored the same way ([`Run::inline_recorded`]):
//! a node's entry holds its inlined body and what inlining it read, the
//! checked bodies and summaries. The inliner's memo answers a copy, a
//! cycle or a flag once per run, for whichever body asks first, so each
//! answer keeps what making it read and every body that takes it reads
//! that too (`selfhost/src/inline/memo.hd`), as a link unit takes in a shared
//! fact's reads. A memo answer is a function of what it read, as the
//! concurrent walks of a cold build already need, so a hit, which leaves
//! the memo without its copies, changes no later body's inlining.

use std::cell::RefCell;

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, HashSet, SliceSort as _, StableHasher, StageResult};
use hd_tir::ir::Body;
use hd_tir::own::Writes;
use hd_tir::own::{ParamFields, Summary};
use hd_types::TyList;

use super::super::{CacheSection, LazyBody, ProgramTables, Run, lock};
use super::{Env, Expanded, Inlined, Node, Summaries, keep_wire, named, walk};

mod recorded;
pub(super) use recorded::Recorded;

/// What a recorded summary query asked: one map's entry of a node, by
/// [`Run::stable_id`], and a parameter where the answer is per parameter.
/// Public for the test that leaves each kind out of the records
/// (`testing::forget_reads`); the crate does not export it otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// `call_writes`'s `memory` entry.
    Memory,
    /// `param_fields`'s row of parameter `k`.
    Fields,
    /// `forwarded_relies`'s exclusive-copy mask.
    Exclusive,
    /// `lent_mask`'s `lent` entry.
    Lent,
    /// A `read` entry, as `own_inlined` and `component_borrows` look one up.
    Read,
    /// `summary_lends`: the `read` entry, else the `lent` bit, which the
    /// ask then inserts.
    Lends,
    /// `return_loan_layout`'s answer, a function of the declarations and
    /// the callee's checked body, read once per run behind its memos.
    /// An item's own body is named by its path ([`OWN_BODY`]): a caller is
    /// inlined before the walk names its callees.
    ReturnLoan,
    /// A non-std checked body a link step read, by path hash, answered by
    /// its TIR hash ([`Run::record_link`]).
    Body,
    /// Which top-level bindings of a non-std module only their statement
    /// stores, by its init body's path hash, answered by the set's digest
    /// ([`Run::module_constants`]): a fold through a binding reads it, and
    /// an edit to any body of the module may change it.
    Constants,
    /// Sole direct caller of a private function, keyed by callee path.
    Caller,
    /// A non-std declaration the passes could read, by path hash,
    /// answered by its deep hash (`unit_decls::Decls::rows`, #3342): a
    /// declaration the output names or a type argument reaches.
    Decl,
    /// The declarations a non-std checked body the passes started from
    /// or read names, by the body's path hash, answered by their digest
    /// ([`Run::body_decls`], #3342).
    BodyDecls,
    /// A direct call's `threads_reachable` intrinsic flag (reach pack only).
    ThreadGuard,
    /// Whether a non-std checked body passes a loan it holds to its caller
    /// ([`Env::returns_guard`]), by path hash. A body that calls it asks,
    /// and any other edit to the callee leaves the answer.
    LoanGuard,
}

impl Kind {
    /// Every kind, in its wire order.
    pub const ALL: [Kind; 14] = [
        Kind::Memory,
        Kind::Fields,
        Kind::Exclusive,
        Kind::Lent,
        Kind::Read,
        Kind::Lends,
        Kind::ReturnLoan,
        Kind::Body,
        Kind::Constants,
        Kind::Caller,
        Kind::Decl,
        Kind::BodyDecls,
        Kind::ThreadGuard,
        Kind::LoanGuard,
    ];

    /// Whether the passes over a component write this entry of a member:
    /// then a query of a member is the component's own work.
    fn written_by_members(self) -> bool {
        matches!(
            self,
            Kind::Fields | Kind::Exclusive | Kind::Lent | Kind::ReturnLoan
        )
    }
}

/// One recorded query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Ask {
    kind: Kind,
    id: Hash128,
    k: u32,
}

/// The queries one component's passes made, each with its first answer.
struct Log {
    members: HashSet<Node>,
    asks: HashMap<Ask, Hash128>,
    /// A query answered two ways: the component is not stored.
    unstable: bool,
}

thread_local! {
    /// The logs of the components this thread is owning, innermost last.
    static LOGS: RefCell<Vec<Log>> = const { RefCell::new(Vec::new()) };
}

/// Records query `kind` of `node` (`id`), which the summaries do not
/// hold, with its `answer`.
fn note_answer(kind: Kind, node: Node, id: Hash128, answer: Hash128) {
    record(kind, node, id, 0, || answer);
}

/// Records query `kind` of the program, not of a node's summary
/// ([`Kind::Constants`]), with its `answer`.
fn note_program(kind: Kind, id: Hash128, answer: Hash128) {
    record_in(kind, None, id, 0, || answer);
}

/// Records query `kind` of `node` (`id`) and parameter `k` for the
/// innermost component being recorded, with `answer`, computed only when
/// one is ([`Recorded`]'s accessors).
fn record(kind: Kind, node: Node, id: Hash128, k: u32, answer: impl FnOnce() -> Hash128) {
    record_in(kind, Some(node), id, k, answer);
}

/// Records the declarations `rows` ([`Run::decl_rows`]) for the
/// innermost recording, each with its deep hash or digest; `None`, a
/// declaration with no wire form, keeps it from being stored.
fn note_decls(rows: Option<super::DeclRows>) {
    let Some(rows) = rows else {
        LOGS.with_borrow_mut(|logs| {
            if let Some(log) = logs.last_mut() {
                log.unstable = true;
            }
        });
        return;
    };
    for (path, deep) in rows.decls {
        note_program(Kind::Decl, path, deep);
    }
    for (path, digest) in rows.bodies {
        note_program(Kind::BodyDecls, path, digest);
    }
}

/// Whether a recording is open on this thread.
fn recording_now() -> bool {
    LOGS.with_borrow(|logs| !logs.is_empty())
}

fn record_in(
    kind: Kind,
    node: Option<Node>,
    id: Hash128,
    k: u32,
    answer: impl FnOnce() -> Hash128,
) {
    LOGS.with_borrow_mut(|logs| {
        let Some(log) = logs.last_mut() else {
            return;
        };
        if kind.written_by_members() && node.is_some_and(|n| log.members.contains(&n)) {
            return;
        }
        let answer = answer();
        let first = *log.asks.entry(Ask { kind, id, k }).or_insert(answer);
        log.unstable |= first != answer;
    });
}

/// Adds `reads`, which [`Run::record_link`] gave, to the innermost
/// recording running on this thread, as if its own work had asked them;
/// `None`, reads that could not be recorded, keeps it from being stored.
pub(crate) fn absorb(reads: Option<&[u8]>) {
    LOGS.with_borrow_mut(|logs| {
        let Some(log) = logs.last_mut() else {
            return;
        };
        let Some(asks) = reads.and_then(|r| read_asks(&mut Reader::new(r))) else {
            log.unstable = true;
            return;
        };
        for (ask, answer) in asks {
            let first = *log.asks.entry(ask).or_insert(answer);
            log.unstable |= first != answer;
        }
    });
}

/// Runs `f` in a frame of its own, whose reads are dropped: a recheck's,
/// which the hit it rechecks recorded already.
fn unrecorded<T>(f: impl FnOnce() -> T) -> T {
    open_frame();
    let out = f();
    LOGS.with_borrow_mut(Vec::pop);
    super::close_reading();
    out
}

/// Opens a frame of what a step reads ([`Run::close_frame`]), within the
/// frame open on this thread, whose members it keeps.
pub(crate) fn open_frame() {
    LOGS.with_borrow_mut(|logs| {
        let members = logs
            .last()
            .map_or_else(HashSet::default, |l| l.members.clone());
        logs.push(Log {
            members,
            asks: HashMap::default(),
            unstable: false,
        });
    });
    super::open_reading();
}

fn write_asks(run: &Run<'_>, w: &mut Writer, asks: &[(Ask, Hash128)]) {
    #[cfg(feature = "testing")]
    let asks: &[_] = &(asks.iter())
        .filter(|(ask, _)| !super::test_hooks::forgets(run, ask.kind))
        .copied()
        .collect::<Vec<_>>();
    #[cfg(not(feature = "testing"))]
    let _ = run;
    w.len_of(asks);
    for (ask, answer) in asks {
        w.u8(ask.kind as u8);
        w.hash(ask.id);
        w.u32(ask.k);
        w.hash(*answer);
    }
}

fn read_asks(r: &mut Reader<'_>) -> Option<Vec<(Ask, Hash128)>> {
    let asks = (0..r.count())
        .map(|_| {
            let kind = *Kind::ALL.get(usize::from(r.u8()))?;
            let ask = Ask {
                kind,
                id: r.hash(),
                k: r.u32(),
            };
            Some((ask, r.hash()))
        })
        .collect::<Option<Vec<_>>>()?;
    r.ok().then_some(asks)
}

/// The program-wide answers the passes and the walk read besides the
/// summaries, each recorded with its answer in the call that gives it.
impl Env<'_> {
    /// [`Env::sole_caller`], noted in the run's reads.
    pub(super) fn noted_sole_caller(&self, def: hd_base::DefId) -> Option<hd_base::DefId> {
        let id = self.run.names().path_hash(def);
        let (caller, answer) = self.caller_answer(id);
        note_program(Kind::Caller, id, answer);
        caller
    }

    /// The top-level bindings of module `m`, whose init body is `init`,
    /// that only their statement stores ([`Run::module_constants`]).
    /// Whether a binding is constant depends on every body of its module,
    /// which may reassign it, so each asker records the set's digest,
    /// whatever its answer, and a release build reuses a fold through one
    /// only while it holds ([`Kind::Constants`]). A std module changes
    /// only with the toolchain, which keys the store.
    pub(super) fn module_constants(
        &self,
        m: usize,
        init: hd_base::DefId,
    ) -> Option<&HashSet<hd_base::DefId>> {
        let run = self.run;
        let (constants, digest) = run.module_constants(m)?;
        if usize::from(run.table.modules[m].package) + 1 != run.table.packages.len() {
            note_program(Kind::Constants, run.names().path_hash(init), *digest);
        }
        Some(constants)
    }

    /// The selected signature's concrete layout, not the generic source
    /// signature, decides Copy/Drop eligibility.
    pub(crate) fn return_loan_layout(&self, item: hd_base::DefId, args: TyList) -> Option<u8> {
        let node = self.node(item, args);
        // The memos below read `item`'s checked body once per run, for
        // whichever body asks first, so a recording reads the answer where a
        // later build can ask again ([`Kind::ReturnLoan`]): of an item's own
        // body, which its path names, and of an instance the walk has named;
        // it reads the body of any other instance.
        let (answer, _) = super::reading(|| self.memo_return_loan(node, args));
        if self.run.summaries.is_some() && node.1 == TyList::EMPTY {
            if !self.run.is_std_def(node.0) {
                let id = self.run.names().path_hash(node.0);
                record_in(Kind::ReturnLoan, None, id, OWN_BODY, || loan_answer(answer));
            }
        } else if let Some(all) = &self.run.summaries {
            let id = self.run.stable_id(node);
            if lock(&all.nodes).contains_key(&id) {
                note_answer(Kind::ReturnLoan, node, id, loan_answer(answer));
            } else {
                super::note_reads(&[item]);
            }
        }
        answer
    }
}

impl Env<'_> {
    /// Whether item `def`'s body passes a loan it holds to its caller, whose
    /// call must keep it; true for one with no body here. Noted by its
    /// answer, not by the body it reads: a caller asks of each callee, and
    /// an edit there that leaves the answer leaves the caller's form.
    pub(crate) fn returns_guard(&self, def: hd_base::DefId) -> bool {
        let (body, _) = super::reading(|| self.run.lazy_body(self.p, def));
        let Some(body) = body else {
            super::note_reads(&[def]);
            return true;
        };
        if !self.run.is_std_def(def) {
            let id = self.run.names().path_hash(def);
            note_program(Kind::LoanGuard, id, guard_answer(self.run, body));
        }
        passes_loan(self.run, body)
    }

    fn caller_answer(&self, id: Hash128) -> (Option<hd_base::DefId>, Hash128) {
        let caller = self.unique_caller(id);
        (
            caller,
            caller.map_or_default(|c| self.run.names().path_hash(c)),
        )
    }

    fn unique_caller(&self, id: Hash128) -> Option<hd_base::DefId> {
        use hd_base::DefId;
        use hd_iface::ItemData;
        use hd_tir::ir::{Callee, Tag};
        let bodies = &self.p.bodies.all;
        let m = bodies.get(&id)?.wire.as_ref()?.0;
        // Std's private entry points may also be used by runtime glue.
        if usize::from(self.run.table.modules[m].package) + 1 == self.run.table.packages.len() {
            return None;
        }
        // cost: index body keys once per release run. Module privacy
        // (module.vis.private-default) bounds the use scan to one pass
        // over each queried module, with no caller-by-callee search.
        let modules = self.run.summaries.as_ref()?.module_uses.get_or_init(|| {
            let mut index = HashMap::<usize, hd_opt::inline::ModuleUses>::default();
            for (&key, b) in bodies {
                if let Some((m, ..)) = &b.wire {
                    index.entry(*m).or_default().bodies.push(key);
                }
            }
            index
        });
        let module = modules.get(&m)?;
        let callers = module.callers.get_or_init(|| {
            let mut uses = HashMap::<DefId, Option<DefId>>::default();
            for key in &module.bodies {
                let Some((b, _)) = self.run.decode(&bodies[key]) else {
                    return HashMap::default();
                };
                let topo = std::cell::OnceCell::new();
                for (i, &tag) in b.tags.iter().enumerate() {
                    let (def, caller) = match tag {
                        Tag::ItemRef | Tag::DefaultCall => {
                            let Some(&d) = b.record(b.data[i][0]).first() else {
                                continue;
                            };
                            (DefId::from_raw(d), None)
                        }
                        t if t.is_call() => {
                            let Some(Callee::Item { def, targs }) = b.callee(i) else {
                                continue;
                            };
                            let direct = tag == Tag::Call
                                && targs == TyList::EMPTY
                                && def != b.item
                                && topo.get_or_init(|| hd_tir::ir::Topology::new(b)).loop_of[i]
                                    != hd_tir::ir::NONE;
                            (def, direct.then_some(b.item))
                        }
                        _ => continue,
                    };
                    uses.entry(def).and_modify(|v| *v = None).or_insert(caller);
                }
            }
            uses.into_iter()
                .filter_map(|(def, caller)| {
                    let item = self.p.items.get(def)?;
                    let sig = match &item.data {
                        ItemData::Fn(sig, _) => sig,
                        ItemData::Method { owner, sig, .. } => {
                            let parent = self.p.items.get(*owner)?;
                            if !parent.generics.is_empty()
                                || !matches!(
                                    parent.data,
                                    ItemData::Impl {
                                        trait_: DefId::NONE,
                                        ..
                                    }
                                )
                            {
                                return None;
                            }
                            sig
                        }
                        _ => return None,
                    };
                    if item.public || !sig.generics.is_empty() {
                        return None;
                    }
                    Some((self.run.names().path_hash(def), caller?))
                })
                .collect()
        });
        callers.get(&id).copied()
    }
}

/// Whether query `ask` still has answer `then`: a summary's, a
/// return-loan layout's, a checked body's TIR hash, or a module's
/// constant bindings' digest.
fn unchanged(
    p: &ProgramTables,
    env: &Env<'_>,
    all: Option<&Summaries>,
    ask: Ask,
    then: Hash128,
) -> bool {
    let now = match ask.kind {
        Kind::ThreadGuard => None,
        Kind::Body => p.bodies.all.get(&ask.id).and_then(LazyBody::tir_hash),
        Kind::Caller => Some(env.caller_answer(ask.id).1),
        Kind::Decl => env.run.decls(p).deep_at(ask.id),
        Kind::LoanGuard => (p.bodies.all.get(&ask.id)).map(|b| guard_answer(env.run, b)),
        Kind::BodyDecls => (p.bodies.all.get(&ask.id)).and_then(|b| env.run.body_decls(p, b)),
        Kind::Constants => (p.bodies.all.get(&ask.id))
            .and_then(|b| b.wire.as_ref())
            .and_then(|(m, ..)| env.run.module_constants(*m))
            .map(|(_, digest)| *digest),
        Kind::ReturnLoan if ask.k == OWN_BODY => (p.bodies.all.get(&ask.id))
            .and_then(|b| env.run.decode(b))
            .map(|(b, _)| loan_answer(env.return_loan_layout(b.item, TyList::EMPTY))),
        // The node is a walked callee, named before its summaries.
        Kind::ReturnLoan => all.and_then(|all| {
            let n = lock(&all.nodes).get(&ask.id).copied()?;
            Some(loan_answer(env.return_loan_layout(n.0, n.1)))
        }),
        kind => all.map(|all| all.answer(kind, None, ask.id, ask.k)),
    };
    now == Some(then)
}

/// Whether checked body `b` passes a loan it holds to its caller.
fn passes_loan(run: &Run<'_>, b: &LazyBody) -> bool {
    use hd_tir::ir::{Tag, loan_word};
    *b.returns_guard.get_or_init(|| {
        run.decode(b).is_none_or(|(b, _)| {
            (b.tags.iter().zip(&b.data))
                .any(|(&t, d)| t == Tag::LoanClose && d[1] == loan_word::TRANSFER)
        })
    })
}

fn guard_answer(run: &Run<'_>, b: &LazyBody) -> Hash128 {
    optional(Some(u64::from(passes_loan(run, b))))
}

/// The parameter word of a [`Kind::ReturnLoan`] of an item's own body, whose
/// id is the item's path.
const OWN_BODY: u32 = 1;

/// A `return_loan_layout` answer.
fn loan_answer(p: Option<u8>) -> Hash128 {
    optional(p.map(u64::from))
}

/// Runs `f`, recording the summary queries it makes when `members` is
/// given; the log, sorted, unless a query was answered two ways.
fn recording<T>(
    members: Option<&[Node]>,
    f: impl FnOnce() -> T,
) -> (T, Option<Vec<(Ask, Hash128)>>) {
    let Some(members) = members else {
        return (f(), None);
    };
    LOGS.with_borrow_mut(|logs| {
        logs.push(Log {
            members: members.iter().copied().collect(),
            asks: HashMap::default(),
            unstable: false,
        });
    });
    let out = f();
    let log = LOGS.with_borrow_mut(Vec::pop);
    let asks = log.filter(|l| !l.unstable).map(|l| {
        let mut asks: Vec<_> = l.asks.into_iter().collect();
        asks.sort_stable_by_key(|&(ask, _)| (ask.kind, ask.id.0, ask.k));
        asks
    });
    (out, asks)
}

/// `Some(v)` and `None` as distinct answers.
fn optional(v: Option<u64>) -> Hash128 {
    Hash128(v.map_or(0, |v| 1 << 64 | u128::from(v)))
}

pub(super) fn memory_answer(w: Option<Writes>) -> Hash128 {
    let Some(w) = w else {
        return Hash128::default();
    };
    let mut h = StableHasher::new("summary-memory");
    h.u8(u8::from(w.external));
    h.u64(w.parameters);
    h.u64(w.handles);
    h.finish()
}

/// Whether mask `m` lends parameter `k`, as `Env::summary_lends` reads it.
fn lends(m: u64, k: u32) -> bool {
    hd_tir::own::ParameterMode::Owned.with_lends(m, k as usize) == hd_tir::own::ParameterMode::Lent
}

impl Summaries {
    /// The answer of query `kind` of the node `id` names, `node` when
    /// known, and parameter `k`, as the maps hold it now, inserting nothing.
    fn answer(&self, kind: Kind, node: Option<Node>, id: Hash128, k: u32) -> Hash128 {
        // A node no map holds an entry of answers as absent.
        let node = node.or_else(|| lock(&self.nodes).get(&id).copied());
        self.recorded.answer(kind, node, id, k)
    }
}

/// A stored component whose recorded reads are unchanged
/// ([`Run::fresh_component`]): each member's writes, its owned form and its
/// exclusive copy, and the recorded asks, whose `read` inserts a hit
/// replays.
struct Fresh {
    wrote: Vec<Wrote>,
    bodies: Vec<((Body, Named), Option<Body>)>,
    asks: Vec<(Ask, Hash128)>,
}

/// A release component's stored entry whose recorded reads all answer
/// the same ([`Run::stored_component`]).
pub(super) struct Hit(Fresh);

/// What the passes over a component wrote of one member, besides its
/// owned body: the entries a hit replays.
#[derive(PartialEq)]
struct Wrote {
    hash: Hash128,
    summary: Option<Summary>,
    fields: Option<ParamFields>,
    /// The exclusive copy's relied-on parameters; its body is a section.
    exclusive: Option<u64>,
    lent: Option<u64>,
}

fn write_opt_u64(w: &mut Writer, v: Option<u64>) {
    w.u8(u8::from(v.is_some()));
    w.u64(v.unwrap_or(0));
}

fn read_opt_u64(r: &mut Reader<'_>) -> Option<u64> {
    let some = r.u8() != 0;
    let v = r.u64();
    some.then_some(v)
}

impl Wrote {
    fn write(&self, w: &mut Writer) {
        w.hash(self.hash);
        w.u8(u8::from(self.summary.is_some()));
        let s = self.summary.unwrap_or(Summary {
            kept: 0,
            borrows: 0,
            returns: None,
            writes: false,
        });
        w.u64(s.kept);
        w.u64(s.borrows);
        w.u8(s.returns.map_or(0, |r| r.saturating_add(1)));
        w.u8(u8::from(s.writes));
        w.u8(u8::from(self.fields.is_some()));
        let rows = self.fields.as_deref().unwrap_or_default();
        w.len_of(rows);
        for (k, fields) in rows {
            w.u32(*k);
            w.u8(u8::from(fields.is_some()));
            let fields = fields.as_deref().unwrap_or_default();
            w.len_of(fields);
            for &f in fields {
                w.u32(f);
            }
        }
        write_opt_u64(w, self.exclusive);
        write_opt_u64(w, self.lent);
    }

    fn read(r: &mut Reader<'_>) -> Self {
        let hash = r.hash();
        let has_summary = r.u8() != 0;
        let s = Summary {
            kept: r.u64(),
            borrows: r.u64(),
            returns: r.u8().checked_sub(1),
            writes: r.u8() != 0,
        };
        let has_fields = r.u8() != 0;
        let rows = (0..r.count())
            .map(|_| {
                let k = r.u32();
                let some = r.u8() != 0;
                let fields: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
                (k, some.then_some(fields))
            })
            .collect();
        Self {
            hash,
            summary: has_summary.then_some(s),
            fields: has_fields.then_some(rows),
            exclusive: read_opt_u64(r),
            lent: read_opt_u64(r),
        }
    }
}

impl Run<'_> {
    /// Node `n`'s identity across builds: its item's path and its type
    /// arguments' canonical digests (`hd_mono::layout::instance_key`), as
    /// the link keys its instance. Once per node and run.
    pub(super) fn stable_id(&self, n: Node) -> Hash128 {
        let Some(all) = &self.summaries else {
            return Hash128::default();
        };
        if let Some(&id) = lock(&all.ids).get(&n) {
            return id;
        }
        let names = self.names();
        let args: Vec<_> = (self.pool.list_items(n.1).iter())
            .map(|&t| hd_mono::layout::KeyArg::Canon(t))
            .collect();
        let id = hd_mono::layout::instance_key(
            &self.pool,
            &|d| names.path_hash(d),
            &mut lock(&self.own_canons),
            n.0,
            hd_mono::layout::Sub::Body(0),
            &args,
        );
        lock(&all.ids).insert(n, id);
        id
    }

    /// Names node `n` by its [`Run::stable_id`] before a summary map
    /// holds an entry of it.
    pub(super) fn register(&self, n: Node) {
        if let Some(all) = &self.summaries {
            let id = self.stable_id(n);
            lock(&all.nodes).insert(id, n);
        }
    }

    /// The store key of release component `members`, recursive or not,
    /// whose inlined bodies are `bodies`: each member's identity, its
    /// key apart from the build's sharing ([`Run::unit_key`]) and its
    /// inlined hash. `None` when a member has no inlined body or no key.
    pub(super) fn component_key(
        &self,
        env: &Env<'_>,
        members: &[Node],
        recursive: bool,
        bodies: &Inlined,
    ) -> Option<Hash128> {
        let mut k = StableHasher::new("owned-release-component-v1");
        k.u8(u8::from(recursive));
        k.len(members.len());
        for &m in members {
            let (_, inlined, _) = bodies.get(&m)?;
            k.hash(self.stable_id(m));
            k.hash(self.unit_key(env, m)?);
            k.hash(*inlined);
        }
        Some(k.finish())
    }

    /// Release component `members`' stored entry under `key`, while its
    /// recorded reads and answers are unchanged.
    pub(super) fn stored_component(
        &self,
        p: &ProgramTables,
        env: &Env<'_>,
        key: Hash128,
        members: &[Node],
    ) -> Option<Hit> {
        let all = self.summaries.as_ref()?;
        let sections = self.lookup(hd_cache::EntryKind::Owned, key)?;
        self.fresh_component(p, env, all, &sections, members)
            .map(Hit)
    }

    /// Release component `members` from its stored entry `hit`: each
    /// member's summary entries and its readers' `read` inserts are
    /// replayed, and each member's owned form and hash given back for the
    /// caller to keep.
    pub(super) fn reuse_component(
        &self,
        members: &[Node],
        Hit(fresh): Hit,
    ) -> Vec<(Node, Body, Hash128, Named)> {
        let Some(all) = self.summaries.as_ref() else {
            return Vec::new();
        };
        let Fresh {
            wrote,
            bodies,
            asks,
        } = fresh;
        let mut out = Vec::with_capacity(members.len());
        for ((&m, wrote), (body, exclusive)) in members.iter().zip(wrote).zip(bodies) {
            self.register(m);
            if let Some(s) = wrote.summary {
                lock(&all.by_item).insert(m, s);
            }
            if let Some(fields) = wrote.fields {
                all.recorded.set_fields(m, fields);
            }
            if let (Some(relies), Some(copy)) = (wrote.exclusive, exclusive) {
                all.recorded
                    .set_exclusive(m, (relies, std::sync::Arc::new(copy)));
            }
            if let Some(lent) = wrote.lent {
                all.recorded.set_lent(m, lent);
            }
            let (body, named) = body;
            out.push((m, body, wrote.hash, named));
        }
        // The readers' first answers, as the passes inserted them.
        for (ask, answer) in asks {
            if ask.kind == Kind::Lends {
                all.recorded.replay_read(ask.id, ask.k, answer.0 & 1 != 0);
            }
        }
        out
    }

    /// In a build that rechecks its cache hits, compares what the passes
    /// just wrote of each member of a component whose stored entry `hit`
    /// was unchanged, its owned hash in `owned`, with what the entry holds.
    /// A difference means the passes read something their record does
    /// not hold, so a later build would reuse a stale form: `Collect`
    /// fails, as it does on a stored body the verifier refuses.
    pub(super) fn recheck_component(
        &self,
        p: &ProgramTables,
        members: &[Node],
        Hit(fresh): &Hit,
        owned: &HashMap<Node, Hash128>,
    ) {
        let Some(all) = self.summaries.as_ref() else {
            return;
        };
        for (m, stored) in members.iter().zip(&fresh.wrote) {
            let (fields, exclusive, lent) = all.recorded.wrote(*m);
            let again = Wrote {
                hash: owned.get(m).copied().unwrap_or_default(),
                summary: lock(&all.by_item).get(m).copied(),
                fields,
                exclusive: exclusive.as_ref().map(|e| e.0),
                lent,
            };
            if again != *stored {
                self.stale(p, "owned form", *m);
            }
        }
    }

    /// Notes, for `Collect` to fail with, that the stored `what` of node
    /// `n` differs from making it again.
    fn stale(&self, p: &ProgramTables, what: &str, n: Node) {
        let text = format!(
            "the stored {what} of `{}` differs from making it again: a read it made is not in its record",
            self.names().path(n.0)
        );
        lock(&p.bodies.own_error).get_or_insert(text);
    }

    /// Component `members`' entry `sections`, while every read it
    /// recorded is unchanged: each checked body's TIR hash and each
    /// summary query's answer.
    fn fresh_component(
        &self,
        p: &ProgramTables,
        env: &Env<'_>,
        all: &Summaries,
        sections: &[CacheSection],
        members: &[Node],
    ) -> Option<Fresh> {
        let (meta, wires) = sections.split_first()?;
        let mut r = Reader::new(meta);
        if r.count() != members.len() {
            return None;
        }
        let wrote: Vec<Wrote> = members.iter().map(|_| Wrote::read(&mut r)).collect();
        for _ in 0..r.count() {
            let (path, then) = (r.hash(), r.hash());
            if p.bodies.all.get(&path)?.tir_hash()? != then {
                return None;
            }
        }
        let asks = read_asks(&mut r)?;
        if !r.ok()
            || !r.at_end()
            || !(asks.iter()).all(|&(ask, then)| unchanged(p, env, Some(all), ask, then))
        {
            return None;
        }
        let mut wires = wires.iter();
        let decode = |wire: &CacheSection| {
            let (body, names) =
                hd_tir::wire::read_body_named(wire, &self.pool, &self.paths, &self.syms)?;
            Some((body, named(wire, &names, hd_types::TyList::EMPTY)))
        };
        let mut bodies = Vec::with_capacity(members.len());
        for w in &wrote {
            let owned = decode(wires.next()?)?;
            let exclusive = match w.exclusive {
                Some(_) => Some(decode(wires.next()?)?.0),
                None => None,
            };
            bodies.push((owned, exclusive));
        }
        Some(Fresh {
            wrote,
            bodies,
            asks,
        })
    }

    /// Runs `f`, a step of the link, recording what it read of other
    /// bodies (#2826): [`Run::close_frame`]'s reads of a frame around it.
    pub(crate) fn record_link(&self, p: &ProgramTables, f: &mut dyn FnMut()) -> Option<Vec<u8>> {
        open_frame();
        f();
        self.close_frame(p)
    }

    /// Closes the innermost frame [`open_frame`] opened: what was read in
    /// it, each summary query with its answer, as a component's passes
    /// record theirs, and each non-std checked body by its TIR hash,
    /// encoded for [`Run::unchanged_link`]; `None` when a query was
    /// answered two ways. The enclosing frame, if any, reads all of it.
    pub(crate) fn close_frame(&self, p: &ProgramTables) -> Option<Vec<u8>> {
        let defs = super::close_reading();
        let log = LOGS.with_borrow_mut(Vec::pop).filter(|l| !l.unstable);
        super::note_reads(&defs);
        let encoded = log.map(|log| {
            let mut asks: Vec<_> = log.asks.into_iter().collect();
            let bodies = self.recorded_reads(p, &[], defs).into_iter();
            asks.extend(bodies.map(|(id, then)| {
                let ask = Ask {
                    kind: Kind::Body,
                    id,
                    k: 0,
                };
                (ask, then)
            }));
            asks.sort_stable_by_key(|&(ask, _)| (ask.kind, ask.id.0, ask.k));
            asks.dedup_by_key(|&mut (ask, _)| ask);
            let mut w = Writer::default();
            write_asks(self, &mut w, &asks);
            w.bytes
        });
        absorb(encoded.as_deref());
        encoded
    }

    /// The store key of release node `n`'s inlined body: its identity,
    /// its key apart from the build's sharing ([`Run::unit_key`]: the
    /// settings, the declarations and its own body), and the digest of
    /// the effects of what it calls, which the inliner reads
    /// ([`Env::effects_digest`]). `None` in dev, or when `n` has no key.
    pub(super) fn inline_key(&self, env: &Env<'_>, n: Node) -> StageResult<Option<Hash128>> {
        if self.summaries.is_none() {
            return Ok(None);
        }
        let Some(unit) = self.unit_key(env, n) else {
            return Ok(None);
        };
        let mut k = StableHasher::new("inlined-release-v4");
        k.hash(self.stable_id(n));
        k.hash(unit);
        // What the inliner reads of every call below `n`.
        k.hash(env.effects_digest(n)?);
        Ok(Some(k.finish()))
    }

    /// Node `n`'s inlined body and hash in a release build: the stored
    /// one under `key` while everything its inlining read is unchanged
    /// (the checked bodies and summaries it and the memo's copies it took
    /// read, `selfhost/src/inline/memo.hd`), else `inline`'s, stored with those
    /// reads. A hit runs no inliner, so the memo holds none of `n`'s
    /// copies: a later caller makes its own, as a concurrent walk's would.
    pub(super) fn inline_recorded(
        &self,
        p: &ProgramTables,
        env: &Env<'_>,
        n: Node,
        inline: impl FnOnce() -> StageResult<Option<Expanded>>,
        facts_of: impl FnOnce(&Body, Option<walk::Equation>) -> walk::Facts,
    ) -> super::Walked {
        let walked = |made: StageResult<Option<Expanded>>| {
            made.map(|made| {
                made.map(|made| {
                    let facts = facts_of(&made.body, made.equation);
                    (walk::Form::Body(Box::new(made.body)), made.hash, facts)
                })
            })
        };
        let Some(key) = self.inline_key(env, n)? else {
            return walked(inline());
        };
        // The body stays in its stored bytes: the walk reads its facts.
        if let Some(stored) = self.lookup(hd_cache::EntryKind::Owned, key)
            && let [hash, reads, wire, facts] = &stored[..]
            && self.unchanged_link(p, env, reads)
            && let Ok(hash) = <[u8; 16]>::try_from(&hash[..])
            && let Some(facts) = self.read_facts(facts)
        {
            let hash = Hash128(u128::from_le_bytes(hash));
            // A build that rechecks its cache hits inlines again and
            // compares, as it owns a component again on a hit.
            if self.verifies_cache_hits()
                && let Ok(Some(again)) = unrecorded(inline)
                && again.hash != hash
            {
                self.stale(p, "inlined form", n);
            }
            return Ok(Some((walk::Form::Stored(wire.clone()), hash, facts)));
        }
        open_frame();
        let made = inline();
        // The declarations the inliner could read: those the body, its
        // copies and its output name (`Kind::Decl`).
        let wire =
            match &made {
                Ok(Some(Expanded { body, .. })) => {
                    let wire =
                        hd_tir::wire::write_body_named(body, &self.pool, &self.paths, &self.syms);
                    let read = super::peek_reads();
                    note_decls((wire.as_ref().ok()).and_then(|(_, out)| {
                        self.decl_rows(p, &[n], &read, &self.path_hashes(out))
                    }));
                    wire.ok().map(|(wire, _)| wire)
                }
                _ => None,
            };
        let reads = self.close_frame(p);
        // A body with none to inline (an intrinsic's) costs nothing.
        if let Ok(Some(_)) = &made {
            lock(&self.counters)
                .bodies_inlined
                .push(self.names().path(n.0));
        }
        let made = walked(made);
        if let (Some(reads), Some(wire), Ok(Some((walk::Form::Body(_), hash, facts)))) =
            (reads, wire, &made)
            && let Some(facts) = self.write_facts(facts)
        {
            let hash = hash.0.to_le_bytes();
            self.put(
                hd_cache::EntryKind::Owned,
                key,
                &[&hash, &reads, &wire, &facts],
            );
        }
        made
    }

    /// Whether every read [`Run::record_link`] encoded in `reads` still
    /// has its answer.
    pub(crate) fn unchanged_link(&self, p: &ProgramTables, env: &Env<'_>, reads: &[u8]) -> bool {
        let mut r = Reader::new(reads);
        let all = self.summaries.as_deref();
        read_asks(&mut r).is_some_and(|asks| {
            r.at_end() && (asks.into_iter()).all(|(ask, then)| unchanged(p, env, all, ask, then))
        })
    }

    /// Keeps member `n`'s owned form: an instance's for collection, an
    /// item's own in its lazy body ([`Run::take_stored`]).
    pub(super) fn keep_owned(
        &self,
        p: &ProgramTables,
        n: Node,
        body: Body,
        hash: Hash128,
        named: Named,
    ) {
        if n.1 != TyList::EMPTY {
            let body = std::sync::Arc::new(body);
            keep_wire(p, &body, Some(&body), named);
            lock(&self.instances).insert(n, Some(body));
        } else if let Some(lazy) = self.lazy_body(p, n.0)
            && lazy.owned.set(Some((body, hash))).is_ok()
            && let Some(Some((body, _))) = lazy.owned.get()
        {
            keep_wire(p, body, None, named);
        }
    }

    /// Owns release component `members` with the passes, `own` running
    /// them and giving each member's owned body and hash; stores the
    /// component under `key`, with the checked bodies and summaries the
    /// passes read, when it has one.
    /// `inputs` gives the paths the members' inlined bodies name, asked
    /// only when the component is recorded: with the paths the passes'
    /// reads and outputs name, the declarations recorded (`Kind::Decl`).
    pub(super) fn own_recorded(
        &self,
        p: &ProgramTables,
        key: Option<Hash128>,
        members: &[Node],
        inputs: impl FnOnce() -> Option<Vec<Hash128>>,
        own: impl FnOnce(&mut dyn FnMut(Node, &Body, Hash128)),
    ) {
        let Some(all) = self.summaries.as_ref().filter(|_| key.is_some()) else {
            own(&mut |_, _, _| {});
            return;
        };
        let mut wires: HashMap<Node, (Hash128, Vec<u8>)> = HashMap::default();
        let named = RefCell::new(inputs());
        let mut keep = |m: Node, body: &Body, hash: Hash128| {
            // A body the wire form refuses (an instance whose types hold
            // a variable) is not stored: its component runs the passes in
            // every build.
            if let Ok((wire, out)) =
                hd_tir::wire::write_body_named(body, &self.pool, &self.paths, &self.syms)
            {
                if let Some(named) = named.borrow_mut().as_mut() {
                    named.extend(self.path_hashes(&out));
                }
                wires.insert(m, (hash, wire));
            }
        };
        let (((), reads), asks) = recording(Some(members), || {
            let ((), reads) = super::reading(|| own(&mut keep));
            let named = named.take();
            note_decls(named.and_then(|named| self.decl_rows(p, members, &reads, &named)));
            ((), reads)
        });
        let (Some(key), Some(asks)) = (key, asks) else {
            return;
        };
        let mut meta = Writer::default();
        meta.len_of(members);
        let mut sections: Vec<Vec<u8>> = Vec::new();
        for m in members {
            // A member the passes refused is owned again by its readers.
            let Some((hash, wire)) = wires.remove(m) else {
                return;
            };
            let (fields, exclusive, lent) = all.recorded.wrote(*m);
            let wrote = Wrote {
                hash,
                summary: lock(&all.by_item).get(m).copied(),
                fields,
                exclusive: exclusive.as_ref().map(|e| e.0),
                lent,
            };
            wrote.write(&mut meta);
            sections.push(wire);
            if let Some((_, copy)) = exclusive {
                let Ok((wire, _)) =
                    hd_tir::wire::write_body_named(&copy, &self.pool, &self.paths, &self.syms)
                else {
                    return;
                };
                sections.push(wire);
            }
        }
        let reads = self.recorded_reads(p, members, reads);
        meta.len_of(&reads);
        for (path, then) in reads {
            meta.hash(path);
            meta.hash(then);
        }
        write_asks(self, &mut meta, &asks);
        let mut all_sections: Vec<&[u8]> = vec![&meta.bytes];
        all_sections.extend(sections.iter().map(Vec::as_slice));
        self.put(hd_cache::EntryKind::Owned, key, &all_sections);
    }

    /// The checked bodies `reads` names, by path and TIR hash, in path
    /// order, other than std's, which the toolchain hash covers, and the
    /// members' own, which the key holds ([`Run::store_owned`]).
    fn recorded_reads(
        &self,
        p: &ProgramTables,
        members: &[Node],
        mut reads: Vec<hd_base::DefId>,
    ) -> Vec<(Hash128, Hash128)> {
        #[cfg(feature = "testing")]
        if super::test_hooks::forgets(self, Kind::Body) {
            reads.clear();
        }
        let std = self.table.packages.len() - 1;
        reads.sort_stable_by_key(|d| d.raw());
        reads.dedup();
        let mut out = Vec::with_capacity(reads.len());
        for read in reads {
            let Some(lazy) =
                p.body_entry(self.paths.hash(hd_base::PathId::from_raw(read.raw())), read)
            else {
                continue;
            };
            let wire = lazy.wire.as_ref();
            if members.iter().any(|m| m.0 == read && m.1 == TyList::EMPTY)
                || wire.is_some_and(|(m, ..)| usize::from(self.table.modules[*m].package) == std)
            {
                continue;
            }
            let then = lazy.tir_hash().unwrap_or_default();
            out.push((self.paths.hash(hd_base::PathId::from_raw(read.raw())), then));
        }
        out.sort_stable_by_key(|&(path, _)| path.0);
        out
    }
}

use super::Named;
