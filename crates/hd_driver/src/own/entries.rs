//! The owned bodies that a build keeps for the next one (#2826): rustc's
//! red-green marking with recorded reads (`own/reads.rs`). An entry holds what
//! one job of a stage made of some bodies: their wire forms, what the job
//! tells of them beside those, and what it read of the program, each query
//! with its answer. A later build takes the entry while every query has that
//! answer. The keys are `pkg.program.stored`'s.
//!
//! What has an entry:
//!
//! - in a dev build an instance's owned form, whose passes read nothing of its
//!   callees', and what the scans of it ask for ([`Env::own_alone`]);
//! - in a release build an instance's inlined body ([`Env::inline_recorded`]),
//!   and the owned forms of a component of the calls, almost always one body
//!   ([`Env::own_whole`]), whose passes read the summaries of what they call,
//!   each with its exclusive copy and what the scans of both ask for;
//! - in a dev build the owned form of a body that the compiler writes and no
//!   item has (`pkg.program.fact_folds`): one for an intrinsic at one type
//!   (`is_copy`, a `dbg` body), or that collection builds (a function
//!   reference's call body, a dispatcher), and what its scans ask for. A
//!   release build keeps none;
//! - in a release build what a call of an instance does, as the inliner reads
//!   it ([`Env::kept_effects`]), under a kind of its own. The stage compares
//!   the callees' part itself (`pkg.program.summaries`).
//!
//! Where rustc differs: its queries record reads of other queries' results
//! and mark them green bottom-up before reading. Here the walk runs callees
//! first in every build, so each callee's summary is final before a caller's
//! entry is compared: no forcing, and the early cutoff is per answer, as
//! rustc's on a query's result hash. Equal answers give an equal summary state
//! at each component, by induction over the walk's order, which no hit
//! changes. So a warm build writes what a cold build of the program writes.
//!
//! A body of an entry stays in its bytes. The walk reads what an inlined one
//! calls beside it, and only a component whose passes run decodes it; an owned
//! one is decoded where the link or collection reads its code
//! (`own/kept.rs`). rustc's `try_mark_green` walks a query's edges without
//! loading its result so.
//!
//! A build that rechecks its cache hits makes each entry again and compares
//! (rustc's `-Z incremental-verify-ich`): a read that its record misses fails
//! it (#3303).
//!
//! Cost: linear in the bodies, with one store probe for each entry.

use crate::opt::steps::Step;
use crate::tir::Body;
use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, StableHasher, StageResult};
use hd_cache::EntryKind;
use hd_types::wire::Tables;
use hd_types::{Ty, TyList};

use super::super::opt_answers::opt;
use super::super::own_answers::Decided;
use super::super::{CacheSection, ProgramTables, Run, lock};
use super::recorded::Summary;
use super::walk::{Facts, Form};
use super::{Env, Expanded, Inlined, KeptBody, Named, Node, Owned, Reads};

/// What the store holds of some bodies.
struct Entry {
    /// What their job tells of them, in its own form for each kind of entry.
    told: CacheSection,
    bodies: Vec<CacheSection>,
}

/// An entry to write.
struct Keeping<'a> {
    key: Hash128,
    /// The instances that `bodies` are of.
    nodes: &'a [Node],
    told: &'a [u8],
    bodies: &'a [&'a Body],
    /// The types that the key supplies.
    known: &'a [Ty],
    reads: Reads,
    /// The paths that the bodies which these were made from name.
    names: Vec<Hash128>,
}

/// What the job of a dev build gives of a body ([`Env::alone_job`]): its owned
/// form or why it has none; the inlined body's hash, what the walk reads of
/// that, and what the job read.
type Alone = (StageResult<Decided>, Hash128, Facts, Reads);

/// What an entry holds of one body of a dev build.
struct KeptAlone {
    owned: Owned,
    facts: Facts,
    /// Where they start in what the entry tells.
    scans: usize,
}

/// What the passes made of one member of a component, or an entry holds of it.
struct Passed {
    body: KeptBody,
    /// Of its owned form.
    hash: Hash128,
    summary: Summary,
    scans: Vec<u8>,
    exclusive: Option<KeptBody>,
}

/// What `scans`, of a body and then of its exclusive copy, ask for, without the
/// syntax nodes after each, which a body that only moved in its file has others
/// of.
fn asks(scans: &[u8]) -> Vec<Vec<u8>> {
    let mut r = Reader::new(scans);
    let mut out = Vec::new();
    while r.ok() && !r.at_end() {
        out.push(r.blob().to_vec());
        r.blob();
    }
    out
}

/// Where the owned form of a body that the compiler wrote is kept.
pub(crate) struct Place {
    node: Node,
    key: Hash128,
    /// The paths that the body names.
    names: Vec<Hash128>,
    /// The form that an earlier build kept and its scans, where this one makes
    /// each form again to compare the two.
    kept: Option<[CacheSection; 2]>,
}

impl Run<'_> {
    /// Writes an entry, whose reads are those of its job and the declarations
    /// that the bodies and `names` name. `None` where a body or a read has no
    /// wire form (an instance whose types hold a variable), and nothing is
    /// kept: its passes run in every build.
    fn keep(&self, p: &ProgramTables, made: Keeping<'_>) -> Option<Vec<Vec<u8>>> {
        let bodies = (made.bodies.iter())
            .map(|body| body.stored(self.tables(), made.known).ok())
            .collect::<Option<Vec<_>>>()?;
        let mut names = made.names;
        for (_, paths) in &bodies {
            names.extend(self.path_hashes(paths));
        }
        let reads = self.reads_with_decls(p, made.nodes, made.reads, &names)?;
        let mut sections: Vec<&[u8]> = vec![made.told, &reads];
        sections.extend(bodies.iter().map(|(wire, _)| wire.as_slice()));
        self.put(EntryKind::Owned, made.key, &sections);
        Some(bodies.into_iter().map(|(wire, _)| wire).collect())
    }

    /// What an entry tells of one inlined body, or of the owned form that was
    /// made with it: its hash, and what the walk reads of it.
    fn tell_inlined(&self, hash: Hash128, facts: &Facts) -> Option<Vec<u8>> {
        let mut told = hash.0.to_le_bytes().to_vec();
        told.extend(self.write_facts(facts)?);
        Some(told)
    }

    /// What an entry of a dev build tells of one body: beside what one of an
    /// inlined body does, what the scans of its owned form ask for.
    fn tell_alone(&self, hash: Hash128, facts: &Facts, scans: &[u8]) -> Option<Vec<u8>> {
        let mut told = Writer::default();
        told.blob(&self.tell_inlined(hash, facts)?);
        told.bytes.extend_from_slice(scans);
        Some(told.bytes)
    }

    fn told_inlined(&self, told: &[u8]) -> Option<(Hash128, Facts)> {
        let (hash, facts) = told.split_first_chunk()?;
        let hash = Hash128(u128::from_le_bytes(*hash));
        Some((hash, self.read_facts(facts)?))
    }

    /// Notes, for `Collect` to fail with, that the stored `what` of node
    /// `n` differs from making it again.
    pub(super) fn stale(&self, p: &ProgramTables, what: &str, n: Node) {
        let text = format!(
            "the stored {what} of `{}` differs from making it again: a read it made is not in its record",
            self.names().path(n.0)
        );
        lock(&p.bodies.own_error).get_or_insert(text);
    }

    /// The key of the owned form of `wire`, a body written for `n`: the body
    /// itself, and what the passes are told of its item.
    fn written_key(&self, env: &Env<'_>, n: Node, wire: &[u8]) -> Option<Hash128> {
        let mut k = StableHasher::new("owned-written-body-v4");
        self.hash_run_settings(&mut k);
        k.u8(u8::from(env.entry_root(n.0)));
        let source = self.lazy_body(env.p, n.0);
        let package = (source.and_then(|b| b.wire.as_ref()))
            .map(|(m, ..)| usize::from(self.table.modules[*m].package));
        k.u8(u8::from(package.is_some_and(|at| self.fetched[at])));
        k.len(wire.len());
        k.bytes(wire);
        let args = if n.1 == TyList::EMPTY {
            &[]
        } else {
            self.pool.list_items(n.1)
        };
        k.len(args.len());
        for &ty in args {
            k.hash(self.type_content(ty)?);
        }
        Some(k.finish())
    }
}

/// What calls do.
impl Env<'_> {
    /// Answers with the entry at each key that `r` holds, where all that the
    /// entry read of the program is unchanged: what its instance calls, and
    /// what a call of it does. A build that rechecks its cache hits is given
    /// none, and compares what it makes ([`Self::keep_effects`]).
    pub(crate) fn kept_effects(&self, r: &mut Reader<'_>, w: &mut Writer) {
        let keys: Vec<_> = (0..r.count()).map(|_| r.hash()).collect();
        let run = self.run;
        let entries = crate::sched::par_map(&keys, |&key| {
            let sections = run.lookup(EntryKind::Effects, key)?;
            let entry = run.with_env(self.p, |env| env.entry(sections))?;
            (!run.verifies_cache_hits()).then_some(entry)
        });
        for kept in entries {
            if let Some(kept) = opt(kept, w) {
                w.bytes.extend_from_slice(&kept.told);
                kept.bodies
                    .iter()
                    .for_each(|b| w.bytes.extend_from_slice(b));
            }
        }
    }

    /// Keeps what a stage found of some instances, each with what that read.
    pub(crate) fn keep_effects(&self, r: &mut Reader<'_>, t: &Tables) -> Option<()> {
        let run = self.run;
        for _ in 0..r.count() {
            let node = (t.def(r.u32())?, t.list(r.u32())?);
            let (key, calls, does) = (r.hash(), r.blob(), r.blob());
            let reads = run.reads_with_decls(self.p, &[node], self.p.copies.reads(r.blob()), &[]);
            let Some(reads) = reads.filter(|_| r.ok()) else {
                continue;
            };
            if run.verifies_cache_hits()
                && let Some(kept) = (run.fetch(EntryKind::Effects, key)).and_then(|s| self.entry(s))
                && *kept.told == *calls
                && kept.bodies.iter().any(|was| **was != *does)
            {
                run.stale(self.p, "effects", node);
            }
            run.put(EntryKind::Effects, key, &[calls, &reads, does]);
        }
        Some(())
    }
}

impl Env<'_> {
    /// The entry that `sections` are, while what it was made from is
    /// unchanged.
    fn entry(&self, sections: Vec<CacheSection>) -> Option<Entry> {
        let mut sections = sections.into_iter();
        let (told, reads) = (sections.next()?, sections.next()?);
        self.unchanged_reads(&reads).then(|| Entry {
            told,
            bodies: sections.collect(),
        })
    }

    /// Takes the owned form that an earlier build kept of node `n` in this dev
    /// build, and gives what the walk reads of its inlined body. `None` where
    /// there is none, which counts as a lookup only where the walk is `sure`
    /// that it reaches the body.
    pub(super) fn take_alone(&self, n: Node, sure: bool) -> Option<Facts> {
        let run = self.run;
        lock(&run.counters).owned_probes += 1;
        let key = self.name(n).key?;
        let sections = run.fetch(EntryKind::Owned, key);
        let found = sections.is_some();
        let kept = sections
            .and_then(|sections| self.entry(sections))
            .and_then(|entry| Some((self.alone_of(n, &entry)?, entry.told)));
        if sure || kept.is_some() {
            run.count_lookup(EntryKind::Owned, found);
        }
        let (kept, told) = kept?;
        if run.verifies_cache_hits() {
            self.recheck_alone(n, &kept, &told);
        }
        let KeptAlone {
            owned,
            facts,
            scans,
        } = kept;
        self.p.keep_scans(n, &told[scans..]);
        if let Ok(body) = &owned.made {
            run.verify_taken(self.p, body);
        }
        run.keep_owned(self.p, owned);
        Some(facts)
    }

    fn alone_of(&self, n: Node, entry: &Entry) -> Option<KeptAlone> {
        let run = self.run;
        let r = &mut Reader::new(&entry.told);
        let (_, facts) = run.told_inlined(r.blob())?;
        let scans = r.ok().then(|| r.pos())?;
        let [wire] = &entry.bodies[..] else {
            return None;
        };
        let owned = Owned {
            node: n,
            made: Ok(KeptBody::stored(wire, n.1)?),
        };
        Some(KeptAlone {
            owned,
            facts,
            scans,
        })
    }

    /// Makes node `n`'s owned form again and compares it with the store's,
    /// `kept` of an entry that tells `told`: its bytes, its hash, what the walk
    /// reads of it and its scans. A body that only moved in its file keeps its
    /// form, whose syntax nodes are then others.
    fn recheck_alone(&self, n: Node, kept: &KeptAlone, told: &[u8]) {
        let run = self.run;
        let same = || {
            let (made, hash, facts, _) = self.alone_job(n).ok()??;
            let made = made.ok()?;
            let (wire, _) = (made.body)
                .stored(run.tables(), run.pool.list_items(n.1))
                .ok()?;
            let same = crate::tir::body::tir_hash(&wire)
                == kept.owned.made.as_ref().ok()?.named.as_ref()?.hash
                && run.tell_inlined(hash, &facts)? == Reader::new(told).blob()
                && asks(&made.scans) == asks(&told[kept.scans..]);
            same.then_some(())
        };
        if same().is_none() {
            run.stale(self.p, "owned form", n);
        }
    }

    /// The job of [`Env::own_alone`]: what the passes made of node `n`.
    fn alone_job(&self, n: Node) -> StageResult<Option<Alone>> {
        self.instance_job(n, true, |r, told| self.read_owned(r, told))
    }

    /// Inlines and owns node `n` in one job, as a dev build does, whose passes
    /// read no callee's summary, scans it for collection (`pkg.mono.scanning`),
    /// and keeps it at `key` with what the job read. With it, what the walk
    /// reads of the inlined body. `None` for a node with no body.
    pub(super) fn own_alone(
        &self,
        n: Node,
        key: Option<Hash128>,
    ) -> StageResult<Option<(Owned, Facts)>> {
        let _span = super::super::phase("collect: own passes");
        let run = self.run;
        #[cfg(feature = "testing")]
        super::test_hooks::observe_instance(self, n)?;
        let Some((made, hash, facts, reads)) = self.alone_job(n)? else {
            return Ok(None);
        };
        run.count_owned(n);
        {
            let mut counters = lock(&run.counters);
            counters.instances_built += usize::from(n.1 != TyList::EMPTY);
            if run.gates.runs(Step::VerifyElaborated) {
                counters.elaborated_verified += usize::from(made.is_ok());
            }
        }
        if let Ok(made) = &made {
            self.p.keep_scans(n, &made.scans);
        }
        let named = (made.as_ref().ok()).and_then(|made| {
            let key = key?;
            let told = run.tell_alone(hash, &facts, &made.scans)?;
            let made = Keeping {
                key,
                nodes: &[n],
                told: &told,
                bodies: &[&made.body],
                known: run.pool.list_items(n.1),
                reads,
                names: Vec::new(),
            };
            Named::of(run.keep(self.p, made)?.first()?, n.1)
        });
        let made = made.map(|made| KeptBody::made(made.body, named));
        Ok(Some((Owned { node: n, made }, facts)))
    }

    /// Node `n`'s inlined body in a release build, with its hash and what the
    /// walk reads of it: the stored one while everything its inlining read is
    /// unchanged, else the inliner's, kept with those reads. `None` for one
    /// with no body to inline.
    ///
    /// The inliner's memo answers a copy, a cycle or a flag once per run, for
    /// whichever body asks first, so each answer keeps what making it read and
    /// every body that takes it reads that too (`selfhost/src/inline/memo.hd`),
    /// as a link unit takes in a shared fact's reads. A memo answer is a
    /// function of what it read, as the concurrent walks of a cold build
    /// already need, so a hit, which leaves the memo without its copies,
    /// changes no later body's inlining.
    pub(super) fn inline_recorded(&self, n: Node) -> StageResult<Option<(Form, Hash128, Facts)>> {
        let (run, p) = (self.run, self.p);
        let key = self.name(n).inlined;
        let kept = key
            .and_then(|key| run.lookup(EntryKind::Owned, key))
            .and_then(|sections| self.entry(sections));
        if let Some(Entry { told, bodies, .. }) = kept
            && let [wire] = &bodies[..]
            && let Some((hash, facts)) = run.told_inlined(&told)
        {
            if run.verifies_cache_hits()
                && let Ok(Some(again)) = self.inlined_instance(n)
                && again.hash != hash
            {
                run.stale(p, "inlined form", n);
            }
            return Ok(Some((Form::Stored(wire.clone()), hash, facts)));
        }
        let Some(made) = self.inlined_instance(n)? else {
            return Ok(None);
        };
        let Expanded {
            body,
            hash,
            facts,
            reads,
        } = made;
        if let Some(key) = key {
            (lock(&run.counters).bodies_inlined).push(run.names().path(n.0));
            if let Some(told) = run.tell_inlined(hash, &facts) {
                let made = Keeping {
                    key,
                    nodes: &[n],
                    told: &told,
                    bodies: &[&body],
                    known: &[],
                    reads,
                    names: Vec::new(),
                };
                run.keep(p, made);
            }
        }
        Ok(Some((Form::Body(Box::new(body)), hash, facts)))
    }

    /// Owns release component `members`, whose inlined bodies are `bodies`:
    /// from the store at `key` while every query its passes made has its
    /// answer, else with the passes, all members in one job.
    pub(super) fn own_whole(
        &self,
        members: &[Node],
        recursive: bool,
        key: Option<Hash128>,
        bodies: Inlined,
    ) -> Vec<Owned> {
        let (run, p) = (self.run, self.p);
        let kept = key
            .and_then(|key| run.lookup(EntryKind::Owned, key))
            .and_then(|sections| self.entry(sections))
            .and_then(|entry| Self::component_of(members, &entry));
        let kept = match kept {
            Some(kept) if !run.verifies_cache_hits() => {
                return (members.iter().zip(kept))
                    .map(|(&n, made)| self.passed(n, Ok(made)))
                    .collect();
            }
            kept => kept,
        };
        // What the inlined bodies name, for the record.
        let names = (bodies.values()).map(|(form, _)| run.inlined_paths(form));
        let names: Option<Vec<_>> = names.collect();
        let mut reads = Reads::default();
        let made = self.own_members(members, recursive, bodies, kept.is_none(), &mut reads);
        let made = made.unwrap_or_else(|e| members.iter().map(|_| Err(e.clone())).collect());
        if let Some(kept) = &kept {
            for ((&n, stored), again) in members.iter().zip(kept).zip(&made) {
                let same = |(made, hash): &(Decided, Hash128)| {
                    *hash == stored.hash
                        && made.summary == stored.summary
                        && asks(&made.scans) == asks(&stored.scans)
                };
                if !again.as_ref().is_ok_and(same) {
                    run.stale(p, "owned form", n);
                }
            }
        }
        let mut wires = Vec::new();
        if let (Some(key), Some(names), None) = (key, names, &kept) {
            // One that a pass refused is the build's error.
            let made: Option<Vec<_>> = made.iter().map(|m| m.as_ref().ok()).collect();
            let kept = made
                .and_then(|made| self.keep_component(key, members, &made, reads, names.concat()));
            wires = kept.unwrap_or_default();
        }
        let mut wires = wires.iter();
        let mut kept_form = |body| {
            let of_bytes = (wires.next()).and_then(|wire| Named::of(wire, TyList::EMPTY));
            KeptBody::made(body, of_bytes)
        };
        let mut passed = |(made, hash): (Decided, Hash128)| Passed {
            body: kept_form(made.body),
            hash,
            summary: made.summary,
            scans: made.scans,
            exclusive: made.exclusive.map(&mut kept_form),
        };
        (members.iter().zip(made))
            .map(|(&n, made)| self.passed(n, made.map(&mut passed)))
            .collect()
    }

    /// Records what the passes tell of member `n`.
    fn passed(&self, n: Node, made: StageResult<Passed>) -> Owned {
        let made = made.map(|made| {
            self.p.keep_scans(n, &made.scans);
            if let Some(all) = &self.run.summaries {
                all.keep(n, made.summary, made.exclusive);
            }
            made.body
        });
        Owned { node: n, made }
    }

    /// Keeps component `members`, which the passes made `made` of: of each, its
    /// hash, its summary and what its scans ask for, its body, and its exclusive
    /// copy where the summary relies on parameters. Gives the bytes of each,
    /// or `None` where nothing is kept.
    fn keep_component(
        &self,
        key: Hash128,
        members: &[Node],
        made: &[&(Decided, Hash128)],
        reads: Reads,
        names: Vec<Hash128>,
    ) -> Option<Vec<Vec<u8>>> {
        let mut told = Writer::default();
        told.len_of(made);
        let mut bodies = Vec::with_capacity(made.len());
        for (made, hash) in made {
            told.hash(*hash);
            made.summary.write(&mut told);
            told.blob(&made.scans);
            bodies.push(&made.body);
            bodies.extend(&made.exclusive);
        }
        let made = Keeping {
            key,
            nodes: members,
            told: &told.bytes,
            bodies: &bodies,
            known: &[],
            reads,
            names,
        };
        self.run.keep(self.p, made)
    }

    /// What [`Env::keep_component`] kept.
    fn component_of(members: &[Node], entry: &Entry) -> Option<Vec<Passed>> {
        let mut r = Reader::new(&entry.told);
        if r.count() != members.len() {
            return None;
        }
        let mut wires = entry.bodies.iter();
        let mut body = || KeptBody::stored(wires.next()?, TyList::EMPTY);
        let mut out = Vec::with_capacity(members.len());
        for _ in members {
            let (hash, summary) = (r.hash(), Summary::read(&mut r));
            let scans = r.blob().to_vec();
            let owned = body()?;
            let exclusive = if summary.has_copy() {
                Some(body()?)
            } else {
                None
            };
            out.push(Passed {
                body: owned,
                hash,
                summary,
                scans,
                exclusive,
            });
        }
        (r.ok() && r.at_end()).then_some(out)
    }

    /// Node `n`'s inlined body: one the store has the bytes of is decoded,
    /// and counted unless a recheck decodes it, or made again.
    pub(super) fn inlined_body(&self, n: Node, form: Form, count: bool) -> Option<Body> {
        let wire = match form {
            Form::Body(body) => return Some(*body),
            Form::Stored(wire) => wire,
        };
        if count {
            let path = self.run.names().path(n.0);
            lock(&self.run.counters).inlined_decoded.push(path);
        }
        let read = Body::read(&wire, self.tables(), &[]).map(|(body, _)| body);
        read.or_else(|| Some(self.inlined_instance(n).ok()??.body))
    }

    /// The owned form that an earlier build kept of `wire`, a body written
    /// for `node`, while what its passes read is unchanged, or else where to
    /// keep it. `None` for bytes that do not read.
    pub(crate) fn kept_written(&self, node: Node, wire: &[u8]) -> Option<Result<KeptBody, Place>> {
        let (run, p) = (self.run, self.p);
        let key = run.written_key(self, node, wire)?;
        let kept = run.fetch(EntryKind::Owned, key).and_then(|sections| {
            let Entry { told, bodies, .. } = self.entry(sections)?;
            let [owned] = <[_; 1]>::try_from(bodies).ok()?;
            Some((KeptBody::stored(&owned, TyList::EMPTY)?, [owned, told]))
        });
        run.count_lookup(EntryKind::Owned, kept.is_some());
        if let Some((body, _)) = &kept {
            run.verify_taken(p, body);
        }
        let kept = match kept {
            Some((body, [_, scans])) if !run.verifies_cache_hits() => {
                p.keep_scans(node, &scans);
                return Some(Ok(body));
            }
            kept => kept.map(|(_, kept)| kept),
        };
        Some(Err(Place {
            node,
            key,
            names: crate::tir::body::path_hashes(wire)?,
            kept,
        }))
    }

    /// Keeps `wire`, the owned form of the body that `at` is the place of,
    /// and `scans`, what the scans of it ask for, with the bodies its passes
    /// read and the declarations that they, the body and the form name; gives
    /// it as it reads.
    pub(crate) fn store_written(
        &self,
        at: &Place,
        reads: Reads,
        wire: &[u8],
        scans: &[u8],
    ) -> Option<KeptBody> {
        let (run, p) = (self.run, self.p);
        p.keep_scans(at.node, scans);
        let (body, _) = Body::read(wire, run.tables(), &[])?;
        if let Some(kept) = &at.kept {
            // A form made again to be compared is no work the build needed,
            // so it is not counted.
            let [owned, asked] = kept;
            if **owned != *body.stored(run.tables(), &[]).ok()?.0 || **asked != *scans {
                run.stale(p, "owned form", at.node);
            }
            let named = Named::of(owned, TyList::EMPTY);
            return Some(KeptBody::made(body, named));
        }
        if run.gates.runs(Step::VerifyElaborated) {
            lock(&run.counters).elaborated_verified += 1;
        }
        let made = Keeping {
            key: at.key,
            nodes: &[at.node],
            told: scans,
            bodies: &[&body],
            known: &[],
            reads,
            names: at.names.clone(),
        };
        let kept = run.keep(p, made);
        let named = kept.and_then(|kept| Named::of(kept.first()?, TyList::EMPTY));
        Some(KeptBody::made(body, named))
    }
}
