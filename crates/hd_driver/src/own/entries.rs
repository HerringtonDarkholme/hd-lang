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

use crate::tables::Told;
use crate::tir::Body;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, NotImplemented, StableHasher, Stage, StageResult};
use hd_cache::EntryKind;

use super::super::collect_stage::DONE;
use super::super::opt_answers::opt;
use super::super::opt_stage::{self, Made, Message};
use super::super::{CacheSection, ProgramTables, Run, lock};
use super::reads::Kind;
use super::recorded::Summary;
use super::{Env, Facts, Form, Inlined, KeptBody, Named, Node, Owned, Reads, no_body};

/// The body the stage's passes made, or an entry holds, and what they tell of it.
pub(super) struct Decided<B = Body> {
    body: B,
    summary: Summary,
    exclusive: Option<B>,
}

impl<B> Decided<B> {
    fn read<'r>(
        r: &mut Reader<'r>,
        mut next: impl FnMut(&mut Reader<'r>) -> Option<B>,
    ) -> Option<Self> {
        let body = next(r)?;
        let summary = Summary::read(r);
        let exclusive = if summary.has_copy() {
            Some(next(r)?)
        } else {
            None
        };
        Some(Self {
            body,
            summary,
            exclusive,
        })
    }
}

/// What `"o_get"` kept in Rust for a cache hit inside a `REACH` chunk so body
/// bytes and `Facts` never cross the pipe on warm hits.
pub(super) enum ReachHit {
    Dev(Facts),
    Rel(Form, Hash128, Facts),
}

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
    reads: Reads,
    /// The paths that the bodies which these were made from name.
    names: Vec<Hash128>,
}

/// `made`, each body carrying what its wire bytes say to the keys of its units.
fn kept_forms(made: Vec<StageResult<Decided>>) -> Vec<StageResult<Decided<KeptBody>>> {
    let kept = |body: Body| {
        let named = Named::of(body.bytes());
        KeptBody::made(body, named)
    };
    let form = |made: Decided| Decided {
        body: kept(made.body),
        summary: made.summary,
        exclusive: made.exclusive.map(kept),
    };
    made.into_iter().map(|made| made.map(form)).collect()
}

/// Adds what [`asks`] gives to `h`.
pub(crate) fn hash_asks(h: &mut StableHasher, scans: &[u8]) {
    let mut r = Reader::new(scans);
    h.len(scans.len());
    while r.ok() && !r.at_end() {
        h.bytes(r.blob());
        r.blob();
    }
}

impl Run<'_> {
    /// Writes an entry, whose reads are those of its job and the declarations
    /// that the bodies and `names` name. `None` where a body or a read has no
    /// wire form (an instance whose types hold a variable), and nothing is
    /// kept: its passes run in every build.
    fn keep(&self, p: &ProgramTables, made: Keeping<'_>) -> Option<()> {
        let mut names = made.names;
        for body in made.bodies {
            names.extend(crate::tir::body::path_hashes(body.bytes())?);
        }
        let reads = self.reads_with_decls(p, made.nodes, made.reads, &names)?;
        let mut sections: Vec<&[u8]> = vec![made.told, &reads];
        sections.extend(made.bodies.iter().map(|body| body.bytes()));
        self.put(EntryKind::Owned, made.key, &sections);
        Some(())
    }

    /// Notes, for `Collect` to fail with, that the stored `what` of node
    /// `n` differs from making it again.
    pub(super) fn stale(&self, p: &ProgramTables, what: &str, n: Node) {
        let text = format!(
            "the stored {what} of `{}` differs from making it again: a read it made is not in its record",
            self.paths.path(n.def)
        );
        p.note_own_error(text);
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
    pub(crate) fn keep_effects(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<()> {
        let run = self.run;
        for node in run.learn_nodes(r, told)? {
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
        let bodies: Vec<_> = sections.collect();
        let whole = self.unchanged_reads(&reads) && bodies.iter().all(|b| self.run.has_deep(b));
        whole.then_some(Entry { told, bodies })
    }

    /// Probes one node inside a `REACH` chunk's `"o_get"` call (`mode`:
    /// `0` = dev, `1` = probe, `2` = release), writing its status to `w` and
    /// keeping hit data in Rust so body bytes stay off the pipe on warm hits.
    pub(super) fn o_get_one(
        &self,
        kind: u8,
        n: Node,
        key: Option<Hash128>,
        w: &mut super::super::opt_stage::Message<'_>,
    ) -> Option<ReachHit> {
        let (run, p) = (self.run, self.p);
        if run.is_owned(p, n) {
            w.u8(1);
            return None;
        }
        let Some(key) = key else {
            w.u8(0);
            return None;
        };
        let sure = kind != 1;
        let release = kind == 2;
        let sections = run.fetch(EntryKind::Owned, key);
        let found = sections.is_some();
        let entry = sections.and_then(|s| self.entry(s));
        if release {
            let decoded = entry.and_then(|Entry { told, bodies }| {
                let [wire] = <[_; 1]>::try_from(bodies).ok()?;
                let (hash, facts) = told.split_first_chunk()?;
                let hash = Hash128(u128::from_le_bytes(*hash));
                Some((wire, hash, run.read_facts(facts)?))
            });
            run.count_lookup(EntryKind::Owned, found);
            let Some((wire, hash, facts)) = decoded else {
                w.u8(0);
                return None;
            };
            w.u8(2);
            w.u8(0);
            let audit = run.verifies_cache_hits();
            w.u8(u8::from(audit));
            if audit {
                w.hash(hash);
            }
            return Some(ReachHit::Rel(Form::Stored(wire), hash, facts));
        }
        let decoded = entry.and_then(|e| {
            let r = &mut Reader::new(&e.told);
            let facts = run.read_facts(r.blob())?;
            let mut wires = e.bodies.iter();
            let made = Decided::read(r, |_| KeptBody::stored(n.def, wires.next()?))?;
            (r.ok() && r.at_end()).then_some((facts, made))
        });
        if sure || decoded.is_some() {
            run.count_lookup(EntryKind::Owned, found);
        }
        let Some((facts, kept)) = decoded else {
            w.u8(0);
            return None;
        };
        w.u8(2);
        let verify = run.needs_stored_verify(p, &kept.body);
        let verify_body = verify.then(|| run.kept_body(p, &kept.body)).flatten();
        w.u8(u8::from(verify_body.is_some()));
        if let Some(body) = verify_body {
            w.body(run, body);
        }
        let audit = sure && run.verifies_cache_hits();
        w.u8(u8::from(audit));
        if audit {
            let hash = kept.body.named.as_ref().map_or_default(|named| named.hash);
            w.hash(hash);
            kept.summary.write(w);
        }
        run.keep_owned(p, self.passed(n, Ok(kept)));
        Some(ReachHit::Dev(facts))
    }

    /// Records and stores a freshly owned dev body from `REACH` or `make_alone`.
    pub(super) fn finish_dev_made(
        &self,
        n: Node,
        key: Option<Hash128>,
        reads: Reads,
        made: StageResult<Decided>,
        facts: &Facts,
    ) -> Owned {
        let run = self.run;
        run.count_owned(n);
        if run.gates.verify && made.is_ok() {
            lock(&run.counters).elaborated_verified += 1;
        }
        if let (Ok(made), Some(key)) = (&made, key) {
            let mut told = Writer::default();
            told.blob(&run.write_facts(facts));
            let _ = self.keep_made(key, &[n], &[made], told, reads, Vec::new());
        }
        let made = kept_forms(vec![made])
            .pop()
            .unwrap_or_else(|| Err(super::no_body()));
        self.passed(n, made)
    }

    /// Stores a freshly inlined release body from `REACH`.
    pub(super) fn finish_release_made(
        &self,
        n: Node,
        inlined_key: Option<Hash128>,
        reads: Reads,
        hash: Hash128,
        body: &Body,
        facts: &Facts,
    ) {
        let (run, p) = (self.run, self.p);
        let Some(key) = inlined_key else {
            return;
        };
        lock(&run.counters)
            .bodies_inlined
            .push(run.paths.path(n.def));
        let mut told = hash.0.to_le_bytes().to_vec();
        told.extend(run.write_facts(facts));
        run.keep(
            p,
            Keeping {
                key,
                nodes: &[n],
                told: &told,
                bodies: &[body],
                reads,
                names: Vec::new(),
            },
        );
    }

    /// What a job made of one owned body, or why no instance has it.
    pub(super) fn read_owned(
        &self,
        item: DefId,
        r: &mut Reader<'_>,
        told: &mut Told,
    ) -> Option<StageResult<Decided>> {
        let status = r.u8();
        if status != DONE {
            return Some(Err(self.read_stop(status, r, &[])?));
        }
        Decided::read(r, |r| self.run.told_body(item, r, told)).map(Ok)
    }

    /// Owns release component `members`, whose inlined bodies are `bodies`:
    /// from the store at `key` while every query its passes made has its
    /// answer, else with the passes, all members in one job.
    pub(super) fn own_whole(
        &self,
        members: &[Node],
        recursive: bool,
        key: Option<Hash128>,
        mut bodies: Inlined,
    ) -> Vec<Owned> {
        let run = self.run;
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
        let names: Option<Vec<_>> = bodies.values().map(Run::inlined_paths).collect();
        let counted = kept.is_none();
        let mut reads = Reads::default();
        let made = self.run_own_component(
            members,
            recursive,
            &mut bodies,
            kept.as_deref(),
            counted,
            &mut reads,
        );
        let made = made.unwrap_or_else(|e| members.iter().map(|_| Err(e.clone())).collect());
        if let (Some(key), Some(names), None) = (key, names, &kept) {
            let made: Option<Vec<_>> = made.iter().map(|m| m.as_ref().ok()).collect();
            if let Some(made) = made {
                let _ = self.keep_made(
                    key,
                    members,
                    &made,
                    Writer::default(),
                    reads,
                    names.concat(),
                );
            }
        }
        (members.iter().zip(kept_forms(made)))
            .map(|(&n, made)| self.passed(n, made))
            .collect()
    }

    fn run_own_component(
        &self,
        members: &[Node],
        recursive: bool,
        bodies: &mut Inlined,
        audit: Option<&[Decided<KeptBody>]>,
        counted: bool,
        reads: &mut Reads,
    ) -> StageResult<Vec<StageResult<Decided>>> {
        let _span = super::super::phase("collect: own passes");
        let run = self.run;
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let mut given = Vec::with_capacity(members.len());
        for &n in members {
            let form = bodies.remove(&n).ok_or_else(no_body)?;
            let body = self.inlined_body(n, form, counted).ok_or_else(no_body)?;
            if counted {
                run.count_owned(n);
            }
            let writes = self
                .told_of(n, Kind::Memory, reads)
                .is_none_or(|w| !w.is_empty());
            given.push((n, run.summarizes() && !writes, body));
        }
        let write = |w: &mut Message<'_>| {
            w.u8(opt_stage::OWN);
            w.u8(u8::from(recursive));
            w.nodes(run, members);
            for (_, silent, body) in &given {
                w.u8(u8::from(self.entry_root(body.item)));
                w.u8(u8::from(*silent));
                w.body(run, body);
            }
            w.u8(u8::from(audit.is_some()));
            if let Some(kept) = audit {
                for k in kept {
                    w.hash(k.body.named.as_ref().map_or_default(|n| n.hash));
                    k.summary.write(w);
                    w.u8(u8::from(k.exclusive.is_some()));
                    if let Some(ex) = &k.exclusive {
                        w.hash(ex.named.as_ref().map_or_default(|n| n.hash));
                    }
                }
            }
        };
        let read = |r: &mut Reader<'_>, told: &mut Told, read| {
            reads.extend(&read);
            let owned: Option<Vec<_>> = given
                .iter()
                .map(|(_, _, b)| self.read_owned(b.item, r, told))
                .collect();
            let owned = owned?;
            if audit.is_some() {
                let stale = r.str();
                if !stale.is_empty() {
                    self.p.note_own_error(stale.to_owned());
                }
            }
            Some(owned)
        };
        let first = given[0].2.item;
        let made = match self
            .run_job(write, read)
            .map_err(|why| self.failed(first, &why))?
        {
            Made::Done(made) => made,
            Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
        };
        let owned = made.iter().filter_map(|d| d.as_ref().ok());
        let copied = owned.clone().filter(|d| d.exclusive.is_some()).count();
        let mut counters = lock(&run.counters);
        if counted {
            counters.uncached_owned += copied;
        }
        if run.gates.verify {
            counters.elaborated_verified += copied + owned.count();
        }
        Ok(made)
    }

    /// Records what the passes tell of member `n`.
    fn passed(&self, n: Node, made: StageResult<Decided<KeptBody>>) -> Owned {
        let made = made.map(|made| {
            self.p.keep_scans(n, made.summary.scans());
            if let Some(all) = &self.run.summaries {
                all.keep(n, &made.summary, made.exclusive);
            }
            made.body
        });
        Owned { node: n, made }
    }

    /// Keeps what the passes `made` of `members`: after `told`, what they tell of
    /// each; and of each its body, and its exclusive copy where it has one.
    fn keep_made(
        &self,
        key: Hash128,
        members: &[Node],
        made: &[&Decided],
        mut told: Writer,
        reads: Reads,
        names: Vec<Hash128>,
    ) -> Option<()> {
        let mut bodies = Vec::with_capacity(made.len());
        for made in made {
            made.summary.write(&mut told);
            bodies.push(&made.body);
            bodies.extend(&made.exclusive);
        }
        let made = Keeping {
            key,
            nodes: members,
            told: &told.bytes,
            bodies: &bodies,
            reads,
            names,
        };
        self.run.keep(self.p, made)
    }

    /// What [`Env::own_whole`] kept.
    fn component_of(members: &[Node], entry: &Entry) -> Option<Vec<Decided<KeptBody>>> {
        let r = &mut Reader::new(&entry.told);
        let mut wires = entry.bodies.iter();
        let made = members
            .iter()
            .map(|n| Decided::read(r, |_| KeptBody::stored(n.def, wires.next()?)));
        let made = made.collect::<Option<Vec<_>>>()?;
        (r.ok() && r.at_end()).then_some(made)
    }

    /// Node `n`'s inlined body: one the store has the bytes of is decoded,
    /// and counted unless a recheck decodes it, or made again.
    pub(super) fn inlined_body(&self, n: Node, form: Form, count: bool) -> Option<Body> {
        let wire = match form {
            Form::Body(body) => return Some(*body),
            Form::Stored(wire) => wire,
        };
        if count {
            let path = self.run.paths.path(n.def);
            lock(&self.run.counters).inlined_decoded.push(path);
        }
        Body::of(n.def, &wire).or_else(|| self.inlined_instance(n).ok()?)
    }

    /// Fetches the stored owned form of a written body keyed by `key`, counting
    /// the lookup. Verification happens in `pkg.program.fact_folds` on the stage.
    pub(crate) fn fetch_written(
        &self,
        node: Node,
        key: Hash128,
    ) -> Option<(KeptBody, CacheSection, CacheSection)> {
        let run = self.run;
        let kept = run.fetch(EntryKind::Owned, key).and_then(|sections| {
            let Entry { told, bodies, .. } = self.entry(sections)?;
            let [owned] = <[_; 1]>::try_from(bodies).ok()?;
            Some((KeptBody::stored(node.def, &owned)?, owned, told))
        });
        run.count_lookup(EntryKind::Owned, kept.is_some());
        kept
    }

    /// Stores `wire` and `scans` under `key` (unless `audit`, which only holds
    /// the recomputed body after the stage compared it against the cache hit).
    pub(crate) fn store_written(
        &self,
        node: Node,
        key: Hash128,
        audit: bool,
        reads: Reads,
        wire: &[u8],
        scans: &[u8],
        tables: &[u8],
    ) -> Option<KeptBody> {
        let (run, p) = (self.run, self.p);
        p.keep_scans(node, scans);
        let body = Body::of(node.def, wire)?;
        if audit {
            let named = Named::of(body.bytes());
            return Some(KeptBody::made(body, named));
        }
        if run.gates.verify {
            lock(&run.counters).elaborated_verified += 1;
        }
        let made = Keeping {
            key,
            nodes: &[node],
            told: scans,
            bodies: &[&body],
            reads,
            names: crate::tir::body::path_hashes(tables)?,
        };
        let named = run.keep(p, made).and_then(|()| Named::of(body.bytes()));
        Some(KeptBody::made(body, named))
    }
}
