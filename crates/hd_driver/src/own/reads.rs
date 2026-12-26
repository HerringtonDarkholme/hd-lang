//! What a stored result was made from (#2826): the queries of the program
//! that made it, each with its answer. A later build takes the result while
//! every query still has that answer ([`Env::unchanged_reads`]), and makes
//! it again when one does not: rustc's red-green check of a query's recorded
//! reads, with the early cutoff per answer.
//!
//! An answer to a stage states what it read of the program, and the stage
//! gives that back, unread, with each job that used the answer
//! (`selfhost/src/program/reads.hd`). A read is stated by construction
//! (#3303): a function that answers from a checked body or from a summary
//! takes the [`Reads`] it adds its query to, so code that reads one without
//! saying so does not compile. A build that rechecks its cache hits makes
//! each stored result again and compares (rustc's
//! `-Z incremental-verify-ich`), so a query missing here fails it rather
//! than leaving a stale form.
//!
//! What std's bodies and declarations say has no query: the toolchain's hash
//! covers them.

use hd_base::{DefId, Hash128, HashSet, PathId, SliceSort as _};

use super::super::{LazyBody, ProgramTables, Run, lock};
use super::{Env, Node};

/// What a query asks.
/// Public for the test that leaves each kind out of the records
/// (`testing::forget_reads`); the crate does not export it otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What a call of an instance writes, by its name
    /// ([`Env::name`]).
    Memory,
    /// The parameter fields of its summary, every row.
    Fields,
    /// The parameters that its exclusive copy relies on.
    Exclusive,
    /// The value parameters that its summary lends.
    Lent,
    /// The parameter that every result of a checked body is
    /// ([`Env::returned_param`]), by path hash. A body that calls it asks, and
    /// any other edit to the callee leaves the answer.
    ReturnLoan,
    /// A checked body, by path hash, answered by its TIR hash.
    Body,
    /// Which top-level bindings of a module only their statement stores, by
    /// its init body's path hash, answered by the set's digest
    /// ([`Run::body_facts`]): a fold through a binding reads it, and
    /// an edit to any body of the module may change it.
    Constants,
    /// Sole direct caller of a private function, keyed by callee path.
    Caller,
    /// A declaration that what made the result could read, by path hash,
    /// answered by its deep hash (`unit_decls::Decls::rows`, #3342): one that
    /// the result names or that a type argument reaches.
    Decl,
    /// The declarations that a checked body it was made from names, by the
    /// body's path hash, answered by their digest ([`Run::body_decls`],
    /// #3342).
    BodyDecls,
    /// Whether a checked body passes a loan it holds to its caller
    /// ([`Env::returns_guard`]), by path hash. A body that calls it asks,
    /// and any other edit to the callee leaves the answer.
    LoanGuard,
}

impl Kind {
    /// Every kind, in its wire order.
    pub const ALL: [Kind; 11] = [
        Kind::Memory,
        Kind::Fields,
        Kind::Exclusive,
        Kind::Lent,
        Kind::ReturnLoan,
        Kind::Body,
        Kind::Constants,
        Kind::Caller,
        Kind::Decl,
        Kind::BodyDecls,
        Kind::LoanGuard,
    ];
}

/// A query and its answer: the kind's byte, whom it asks of, and what that
/// said.
type Row = [u8; ROW];

const ROW: usize = 33;

/// The kind of a row that is no query, but names the place of a shared copy's
/// reads. None is stored: [`Reads::whole`] leaves none.
const SHARED: u8 = u8::MAX;

fn row(kind: Kind, id: Hash128, answer: Hash128) -> Row {
    let mut out = [0; ROW];
    out[0] = kind as u8;
    out[1..17].copy_from_slice(&id.0.to_le_bytes());
    out[17..].copy_from_slice(&answer.0.to_le_bytes());
    out
}

/// The query of `row`.
fn asked(row: &Row) -> &[u8] {
    &row[..17]
}

fn hash_at(row: &Row, at: usize) -> Hash128 {
    let bytes = row[at..].first_chunk().copied().unwrap_or_default();
    Hash128(u128::from_le_bytes(bytes))
}

/// Queries with their answers, in the order they were made: one may be here
/// more than once.
#[derive(Clone, Default)]
pub(crate) struct Reads(Vec<u8>);

impl Reads {
    pub(super) fn note(&mut self, kind: Kind, id: Hash128, answer: Hash128) {
        self.0.extend_from_slice(&row(kind, id, answer));
    }

    /// Adds that a shared copy was taken, whose reads are at `place` of the
    /// run's ([`crate::copies`]).
    pub(crate) fn take(&mut self, place: u32) {
        let mut row = [0; ROW];
        row[0] = SHARED;
        row[1..5].copy_from_slice(&place.to_le_bytes());
        self.0.extend_from_slice(&row);
    }

    /// The reads that `rows` name, with those of each shared copy that they
    /// say was taken, once, which `reads_of` gives by place.
    ///
    /// Cost: the rows of `rows` and of each copy below it, once.
    pub(crate) fn whole<'a>(rows: &'a [u8], reads_of: impl Fn(u32) -> Option<&'a [u8]>) -> Self {
        let mut out = Vec::with_capacity(rows.len());
        let mut seen = HashSet::default();
        let mut left = vec![rows];
        while let Some(rows) = left.pop() {
            for row in rows.as_chunks::<ROW>().0 {
                if row[0] != SHARED {
                    out.extend_from_slice(row);
                    continue;
                }
                let place = u32::from_le_bytes([row[1], row[2], row[3], row[4]]);
                if seen.insert(place) {
                    left.extend(reads_of(place));
                }
            }
        }
        Self(out)
    }

    pub(crate) fn of(rows: &[u8]) -> Self {
        Self(rows.to_vec())
    }

    pub(crate) fn rows(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn extend(&mut self, other: &Self) {
        self.0.extend_from_slice(&other.0);
    }

    /// The checked bodies among them, by path hash.
    fn bodies(&self) -> impl Iterator<Item = Hash128> + '_ {
        (self.0.as_chunks().0.iter())
            .filter(|row| row[0] == Kind::Body as u8)
            .map(|row| hash_at(row, 1))
    }
}

impl Run<'_> {
    /// `reads` as an entry holds them: in one order, each once. `None` for a
    /// query that was answered two ways, whose result is not stored.
    pub(crate) fn kept_reads(&self, reads: &Reads) -> Option<Vec<u8>> {
        let mut rows: Vec<Row> = reads.0.as_chunks().0.to_vec();
        #[cfg(feature = "testing")]
        rows.retain(|row| !super::test_hooks::forgets(self, row[0]));
        rows.sort_stable();
        rows.dedup();
        let twice = |pair: &[Row]| asked(&pair[0]) == asked(&pair[1]);
        (!rows.windows(2).any(twice)).then(|| rows.concat())
    }

    /// [`Run::kept_reads`] with the declarations that the passes that made
    /// `nodes`' stored forms could read (#3342), in two parts. Each
    /// declaration the forms themselves name (`out`, their paths) or the type
    /// arguments reach, by its deep hash ([`unit_decls::Decls::rows`]); and
    /// each checked body the forms were made from, their nodes' and those of
    /// `reads`, by [`Run::body_decls`], the digest of the declarations its
    /// tables name. A declaration's deep hash covers what it reaches: its
    /// signature's types, their fields, and each impl that names it or them,
    /// so impl selection, `has_drop`, layouts and inferred rows read nothing
    /// outside them. `None` when a declaration has no wire form.
    ///
    /// A body read stands as one row, not as one per path its tables
    /// hold: either goes stale on the same edits, and a lifted generic
    /// local function's instance, whose node is its item's, would
    /// otherwise copy the item's every path into each instance's record,
    /// quadratic in a body of n instances (the scale check's
    /// `generic-local-fns`). rustc's dependency graph does the same: a
    /// query's record holds the fingerprint of each query it read, not
    /// that query's own inputs. Cost: one probe per path `out` names and
    /// per ancestor of a type argument's declaration, and one row per
    /// body, whose digest is made once per run.
    ///
    /// [`unit_decls::Decls::rows`]: super::super::unit_decls::Decls::rows
    pub(super) fn reads_with_decls(
        &self,
        p: &ProgramTables,
        nodes: &[Node],
        mut reads: Reads,
        out: &[Hash128],
    ) -> Option<Vec<u8>> {
        let mut tys = Vec::new();
        for &(_, args) in nodes {
            tys.extend_from_slice(self.pool.list_items(args));
        }
        let outside = |def: &DefId| self.package == "std" || !self.is_std_def(*def);
        let own = nodes.iter().map(|&(def, _)| def).filter(outside);
        let mut bodies: Vec<_> = own.map(|def| self.path_of(def)).collect();
        bodies.extend(reads.bodies());
        bodies.sort_stable_by_key(|path| path.0);
        bodies.dedup();
        for (path, deep) in (self.decls(p)).rows(&self.names(), out.iter().copied(), &tys) {
            reads.note(Kind::Decl, path, deep);
        }
        for path in bodies {
            // A bodyless callee is a declaration, and a body built in this
            // run has no bytes for a later build to find.
            if let Some(lazy) = p.bodies.all.get(&path).filter(|b| b.wire.is_some()) {
                reads.note(Kind::BodyDecls, path, self.body_decls(p, lazy)?);
            }
        }
        self.kept_reads(&reads)
    }

    fn path_of(&self, def: DefId) -> Hash128 {
        self.paths.hash(PathId::from_raw(def.raw()))
    }

    /// Whether checked body `b`, that of item `id`, passes a loan it holds
    /// to its caller; true for one built in this run.
    fn passes_loan(&self, b: &LazyBody, id: Hash128) -> bool {
        (b.wire.as_ref())
            .and_then(|(m, ..)| self.body_facts(*m))
            .is_none_or(|facts| facts.guards.contains(&id))
    }
}

/// The answers that read checked bodies, each stated with what it read.
impl Env<'_> {
    /// Adds item `def`'s checked body, as it is, to `reads`. One with no body
    /// is a declaration ([`Run::reads_with_decls`]).
    pub(crate) fn read_body(&self, def: DefId, reads: &mut Reads) {
        if self.run.is_std_def(def) {
            return;
        }
        let id = self.run.path_of(def);
        if let Some(body) = self.p.body_entry(id, def) {
            // A body built in this run has no bytes, and no later build
            // finds its zero hash.
            reads.note(Kind::Body, id, body.tir_hash().unwrap_or_default());
        }
    }

    pub(crate) fn checked_body(
        &self,
        def: DefId,
        reads: &mut Reads,
    ) -> Option<&(hd_tir::Body, Hash128)> {
        self.read_body(def, reads);
        self.run.decode(self.run.lazy_body(self.p, def)?)
    }

    pub(crate) fn sole_caller(&self, def: DefId, reads: &mut Reads) -> Option<DefId> {
        let id = self.run.path_of(def);
        let (caller, answer) = self.caller_answer(id);
        reads.note(Kind::Caller, id, answer);
        caller
    }

    /// The init body of the module of top-level binding `def`, whose one
    /// store gives its value; `None` when the binding is no constant.
    pub(crate) fn constant_init(&self, def: DefId, reads: &mut Reads) -> Option<DefId> {
        let run = self.run;
        let m = run.item_module(def)?.idx();
        let names = run.names();
        let path = &run.table.modules[m].path;
        let init = crate::check::init::default_body_def(&names, names.item(path, "init"), "init");
        if !self.module_constants(m, init, reads)?.contains(&def) {
            return None;
        }
        self.read_body(init, reads);
        Some(init)
    }

    /// The top-level bindings of module `m`, whose init body is `init`,
    /// that only their statement stores ([`Run::body_facts`]).
    /// Whether a binding is constant depends on every body of its module,
    /// which may reassign it, so each asker reads the set's digest,
    /// whatever its answer, and a build reuses a fold through one
    /// only while it holds ([`Kind::Constants`]). A std module changes
    /// only with the toolchain, which keys the store.
    fn module_constants(
        &self,
        m: usize,
        init: DefId,
        reads: &mut Reads,
    ) -> Option<&HashSet<DefId>> {
        let run = self.run;
        let (constants, digest) = &run.body_facts(m)?.constants;
        if usize::from(run.table.modules[m].package) + 1 != run.table.packages.len() {
            reads.note(Kind::Constants, run.path_of(init), *digest);
        }
        Some(constants)
    }

    /// The parameter that every result of `item`'s checked body is
    /// ([`Env::forwards`]), read by its answer, as a caller asks of each callee.
    pub(crate) fn returned_param(&self, item: DefId, reads: &mut Reads) -> Option<u32> {
        let body = self.run.lazy_body(self.p, item)?;
        let id = self.run.path_of(item);
        let answer = self.forwards(body, id);
        if !self.run.is_std_def(item) {
            reads.note(Kind::ReturnLoan, id, loan_answer(answer));
        }
        answer
    }

    /// The parameter that every return of `body`, the checked body of the
    /// item with path hash `id`, forwards. It reads the checked body, never
    /// what a pass made of it, so recursive callers see the same contract.
    fn forwards(&self, body: &LazyBody, id: Hash128) -> Option<u32> {
        let (m, ..) = body.wire.as_ref()?;
        self.run.body_facts(*m)?.returned.get(&id).copied()
    }

    /// Whether item `def`'s body passes a loan it holds to its caller, whose
    /// call must keep it; true for one with no body here. Read by its
    /// answer, not by the body: a caller asks of each callee, and
    /// an edit there that leaves the answer leaves the caller's form.
    pub(crate) fn returns_guard(&self, def: DefId, reads: &mut Reads) -> bool {
        let Some(body) = self.run.lazy_body(self.p, def) else {
            return true;
        };
        let id = self.run.path_of(def);
        let passes = self.run.passes_loan(body, id);
        if !self.run.is_std_def(def) {
            reads.note(Kind::LoanGuard, id, guard_answer(passes));
        }
        passes
    }

    fn caller_answer(&self, id: Hash128) -> (Option<DefId>, Hash128) {
        let caller = self.unique_caller(id);
        (caller, caller.map_or_default(|c| self.run.path_of(c)))
    }

    fn unique_caller(&self, id: Hash128) -> Option<DefId> {
        let m = self.p.bodies.all.get(&id)?.wire.as_ref()?.0;
        // Std's private entry points may also be used by runtime glue.
        if usize::from(self.run.table.modules[m].package) + 1 == self.run.table.packages.len() {
            return None;
        }
        self.run.body_facts(m)?.callers.get(&id).copied()
    }

    /// Whether every query of `reads`, as an entry holds them, still has its
    /// answer.
    pub(crate) fn unchanged_reads(&self, reads: &[u8]) -> bool {
        let (rows, rest) = reads.as_chunks::<33>();
        rest.is_empty() && rows.iter().all(|row| self.unchanged(row).is_some())
    }

    /// `Some` while the query of `row` has its answer: a summary's, a
    /// return-loan layout's, a checked body's TIR hash, or a module's
    /// constant bindings' digest.
    fn unchanged(&self, row: &Row) -> Option<()> {
        let kind = *Kind::ALL.get(usize::from(row[0]))?;
        let id = hash_at(row, 1);
        let body = || self.p.bodies.all.get(&id);
        let now = match kind {
            Kind::Body => body()?.tir_hash()?,
            Kind::Caller => self.caller_answer(id).1,
            Kind::Decl => self.run.decls(self.p).deep_at(id)?,
            Kind::LoanGuard => guard_answer(self.run.passes_loan(body()?, id)),
            Kind::BodyDecls => self.run.body_decls(self.p, body()?)?,
            Kind::Constants => {
                let (m, ..) = body()?.wire.as_ref()?;
                self.run.body_facts(*m)?.constants.1
            }
            Kind::ReturnLoan => loan_answer(self.forwards(body()?, id)),
            Kind::Memory | Kind::Fields | Kind::Exclusive | Kind::Lent => {
                let all = self.run.summaries.as_ref()?;
                // A node no map holds an entry of answers as absent.
                let node = lock(&all.nodes).get(&id).copied();
                all.recorded.answer(kind, node)
            }
        };
        (now == hash_at(row, 17)).then_some(())
    }
}

fn guard_answer(passes: bool) -> Hash128 {
    optional(Some(u64::from(passes)))
}

/// A [`Env::returned_param`] answer.
fn loan_answer(p: Option<u32>) -> Hash128 {
    optional(p.map(u64::from))
}

/// `Some(v)` and `None` as distinct answers.
fn optional(v: Option<u64>) -> Hash128 {
    Hash128(v.map_or(0, |v| 1 << 64 | u128::from(v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy that many took, and one inside it that others took too, are
    /// read once each.
    #[test]
    fn a_job_reads_each_shared_copy_below_it_once() {
        let note = |reads: &mut Reads, n: u128| reads.note(Kind::Body, Hash128(n), Hash128(n));
        let mut inner = Reads::default();
        note(&mut inner, 1);
        let mut outer = Reads::default();
        outer.take(0);
        note(&mut outer, 2);
        let copies = [inner, outer];
        let mut job = Reads::default();
        for _ in 0..3 {
            job.take(1);
            job.take(0);
        }
        note(&mut job, 3);
        let whole = Reads::whole(job.rows(), |place| Some(copies.get(place as usize)?.rows()));
        let mut read: Vec<u128> = whole.bodies().map(|path| path.0).collect();
        read.sort_stable();
        assert_eq!(read, [1, 2, 3]);
        assert_eq!(whole.rows().len(), 3 * ROW);
    }
}
