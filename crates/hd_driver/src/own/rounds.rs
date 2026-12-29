//! What a walk's job asks of the driver (`pkg.program.walk`), which works
//! each round on the task's threads. The stage names a body by its
//! instance, and decides which bodies a round takes.
//!
//! Each reach/probe round dispatches chunks directly to `REACH` jobs in the
//! optimizer stage (`pkg.program.job.Stage.reach`), which compute store keys,
//! probe `EntryKind::Owned` in one batched `o_get` call, and inline/own misses
//! in the same warm stage instance.

use std::cell::RefCell;

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashSet, NotImplemented, StableHasher, Stage, StageResult};

use super::super::opt_answers::{Question, opt};
use super::super::opt_stage::{Made, Message, REACH, WALK};
use super::super::{Env, lock};
use super::entries::ReachHit;
use super::nodes::write_names;
use super::reads::Kind;
use super::recorded::Fact;
use super::{Facts, Form, Inlined, Node, Reads};

/// What a round finds of a body, as `pkg.program.walk` reads it.
const ELSEWHERE: u8 = 0;
const STORED: u8 = 1;
const MADE: u8 = 2;
const OWNED: u8 = 3;

/// Modes of a `REACH` job (`pkg.program.job`).
const REACH_DEV: u8 = 0;
const REACH_PROBE: u8 = 1;
const REACH_RELEASE: u8 = 2;
const REACH_ALONE_DEV: u8 = 4;
const REACH_ALONE_REL: u8 = 6;

/// Per-node outcomes written by `Stage.reach`.
const R_ELSEWHERE: u8 = 0;
const R_HIT: u8 = 1;
const R_HIT_AUDITED: u8 = 2;
const R_PROBE_MISS: u8 = 3;
const R_MADE_DEV: u8 = 4;
const R_MADE_RELEASE: u8 = 5;
const R_STALE: u8 = 6;
const R_BODILESS: u8 = 7;

/// The most instances one `REACH` chunk takes.
const AT_ONCE: usize = 256;

/// The fewest bodies a walk probes on the task's threads.
const PROBE_BATCH: usize = 4;

/// What a round finds of a body.
pub(super) enum Reached {
    Elsewhere,
    /// Taken from the store.
    Stored(Facts),
    Made(Form, Hash128, Facts, Option<Hash128>),
    /// Made and owned, in a dev build.
    Owned(Facts),
    /// Missed in `REACH_PROBE`; `true` when the node has no store key.
    ProbeMiss(bool),
}

/// A component to own: its members, whether they are recursive, the key of its
/// entry, and the members' inlined bodies, for the thread that owns it.
type Component = std::sync::Mutex<Option<(Vec<Node>, bool, Option<Hash128>, Inlined)>>;

impl Env<'_> {
    /// Owns the bodies `roots` and all they reach (`pkg.program.walk`).
    pub(super) fn own_walk(&self, roots: &[Node]) -> StageResult<()> {
        let mut made = Inlined::default();
        let mut words = Writer::default();
        words.u8(WALK);
        words.u8(u8::from(self.run.summaries.is_some()));
        write_names(roots, &mut words);
        let done = self.talk_among(
            &self.run.opt.walkers,
            |w| w.bytes.extend(words.bytes),
            &mut |asked, _| {
                let mut w = Writer::default();
                w.blob(&[]);
                (self.work_round(asked, &mut made, &mut w)).map_or_default(|()| w.bytes)
            },
            |_, _, _| Some(()),
        );
        match done {
            Ok(Made::Done(())) => Ok(()),
            Ok(Made::Refused(why)) | Err(why) => Err(NotImplemented::bug(
                Stage::Collect,
                format!("the `opt` stage did not walk the bodies: {why}"),
            )),
        }
    }

    /// Works the round `asked` is for, and writes what it found.
    fn work_round(&self, asked: Question<'_>, made: &mut Inlined, w: &mut Writer) -> Option<()> {
        let r = &mut Reader::new(asked.bytes);
        let nodes = self.run.named_nodes(r)?;
        match asked.kind {
            "w_reach" => self.reach_round(&nodes, made, w),
            "w_probe" => {
                let (found, _) = self.probe_batch(&nodes, PROBE_BATCH);
                w.len_of(&found);
                for facts in &found {
                    facts.tell(w);
                }
            }
            "w_own" => {
                for n in nodes {
                    let all = self.run.summaries.as_ref()?;
                    all.tell(n, Fact::Read(Kind::Memory), r.blob().into());
                }
                let mut components = Vec::new();
                for _ in 0..r.count() {
                    let recursive = r.u8() != 0;
                    let key = (r.u8() != 0).then(|| r.hash());
                    let members = self.run.named_nodes(r)?;
                    let bodies: Inlined = (members.iter())
                        .filter_map(|m| made.remove_entry(m))
                        .collect();
                    components.push(std::sync::Mutex::new(Some((
                        members, recursive, key, bodies,
                    ))));
                }
                self.own_round(&components);
            }
            _ => return None,
        }
        (r.ok() && r.at_end()).then_some(())
    }

    /// Finds the bodies `nodes`, and writes what the walk reads of each.
    fn reach_round(&self, nodes: &[Node], bodies: &mut Inlined, w: &mut Writer) {
        let (run, p) = (self.run, self.p);
        let whole = run.summaries.is_some();
        if !whole && nodes.len() == 1 {
            lock(&run.counters).owned_serial_probes += 1;
        }
        let kind = if whole { REACH_RELEASE } else { REACH_DEV };
        let found = self.reach_nodes(nodes, kind);
        if !whole {
            let mut probed = lock(&p.probed);
            probed.extend(nodes);
            let mut made = 0;
            for f in &found {
                if let Reached::Owned(facts) = f {
                    probed.extend(facts.near());
                    made += 1;
                }
            }
            if nodes.len() > 1 {
                lock(&run.counters).batched_inlines += made;
            }
        }
        for (&n, found) in nodes.iter().zip(found) {
            match found {
                Reached::Elsewhere | Reached::ProbeMiss(_) => {
                    w.u8(ELSEWHERE);
                    if whole
                        && let Some(k) =
                            opt(self.told_of(n, Kind::Memory, &mut Reads::default()), w)
                    {
                        w.blob(&k);
                    }
                }
                Reached::Stored(facts) => {
                    w.u8(STORED);
                    facts.tell(w);
                }
                Reached::Made(form, hash, facts, own_key) => {
                    w.u8(MADE);
                    facts.tell(w);
                    if let Some(key) = opt(own_key, w) {
                        w.hash(key);
                    }
                    w.hash(hash);
                    bodies.insert(n, form);
                }
                Reached::Owned(facts) => {
                    w.u8(OWNED);
                    facts.tell(w);
                }
            }
        }
    }

    /// Runs `REACH` in parallel chunks over unowned entries of `nodes`.
    fn reach_nodes(&self, nodes: &[Node], mode: u8) -> Vec<Reached> {
        let (run, p) = (self.run, self.p);
        let mut out: Vec<Option<Reached>> = (0..nodes.len()).map(|_| None).collect();
        let mut todo: Vec<(usize, Node)> = Vec::new();
        for (i, &n) in nodes.iter().enumerate() {
            if run.is_owned(p, n) {
                out[i] = Some(Reached::Elsewhere);
            } else {
                todo.push((i, n));
            }
        }
        if todo.is_empty() {
            return out.into_iter().flatten().collect();
        }
        let width = crate::sched::map_width();
        // A lookup costs the same for each. Bodies to make differ in size, so
        // their chunks are small, for an idle thread to take the next. One
        // thread has none, and takes a round in as few jobs as it can.
        let each = if mode == REACH_PROBE || width == 1 {
            1
        } else {
            8
        };
        let cap = todo.len().div_ceil(each * width).clamp(1, AT_ONCE);
        let chunks: Vec<&[(usize, Node)]> = todo.chunks(cap).collect();
        let work = |chunk: &&[(usize, Node)]| {
            let ns: Vec<Node> = chunk.iter().map(|&(_, n)| n).collect();
            run.with_env(p, |env| env.reach_chunk(&ns, mode))
        };
        let results: Vec<Vec<Reached>> = if let [chunk] = &chunks[..] {
            vec![work(chunk)]
        } else {
            crate::sched::par_map(&chunks, work)
        };
        for (chunk, res) in chunks.into_iter().zip(results) {
            for (&(i, _), r) in chunk.iter().zip(res) {
                out[i] = Some(r);
            }
        }
        out.into_iter().map(Option::unwrap).collect()
    }

    /// Runs one `REACH` job over `chunk`.
    fn reach_chunk(&self, chunk: &[Node], kind: u8) -> Vec<Reached> {
        let (run, p) = (self.run, self.p);
        let hits: RefCell<Vec<Option<ReachHit>>> =
            RefCell::new((0..chunk.len()).map(|_| None).collect());
        // What the job gave of the first of `chunk`.
        let found = RefCell::new(Vec::with_capacity(chunk.len()));
        let write = |w: &mut Message<'_>| {
            w.u8(REACH);
            w.u8(kind);
            w.u8(u8::from(run.package != "std"));
            if run.package != "std" {
                let mut shared = StableHasher::new("stored-toolchain-v1");
                shared.hash(run.toolchain);
                shared.hash(run.gates.steps);
                w.hash(shared.finish());
            }
            w.nodes(run, chunk);
            for n in chunk {
                self.write_source(n.def, w);
            }
        };
        let mut answer = |asked: Question<'_>, told: &mut crate::tables::Told| {
            if asked.kind == "o_made" {
                let r = &mut Reader::new(asked.bytes);
                let (mut hits, mut found) = (hits.borrow_mut(), found.borrow_mut());
                if self
                    .read_reached(chunk, &mut hits, &mut found, r, told)
                    .is_none()
                {
                    // Too many, which the end of the job refuses.
                    found.resize_with(chunk.len() + 1, || Reached::Elsewhere);
                }
                return Vec::new();
            }
            if asked.kind != "o_get" {
                return self.stated_answer(asked, told);
            }
            let mut r = Reader::new(asked.bytes);
            let m = r.u8();
            let count = r.count();
            if count != chunk.len() || !r.ok() {
                return Vec::new();
            }
            let mut w = Message::new(told);
            let mut hits = hits.borrow_mut();
            for (i, &n) in chunk.iter().enumerate() {
                let key = (r.u8() != 0).then(|| r.hash());
                hits[i] = self.o_get_one(m, n, key, &mut w);
            }
            if r.ok() { w.finish() } else { Vec::new() }
        };
        let read = |r: &mut Reader<'_>, told: &mut crate::tables::Told, _| {
            self.read_reached(
                chunk,
                &mut hits.borrow_mut(),
                &mut found.borrow_mut(),
                r,
                told,
            )?;
            (found.borrow().len() == chunk.len()).then_some(())
        };
        match self.run_with(write, &mut answer, read) {
            Ok(Made::Done(())) => found.into_inner(),
            Ok(Made::Refused(why)) | Err(why) => {
                p.note_own_error(format!("the `opt` stage failed while reaching: {why}"));
                chunk.iter().map(|_| Reached::Elsewhere).collect()
            }
        }
    }

    /// Reads what a `REACH` job gave of the next of `chunk`, after those that
    /// `found` has: all that `r` holds. `hits` are the stored ones it was given.
    fn read_reached(
        &self,
        chunk: &[Node],
        hits: &mut [Option<ReachHit>],
        found: &mut Vec<Reached>,
        r: &mut Reader<'_>,
        told: &mut crate::tables::Told,
    ) -> Option<()> {
        while r.ok() && !r.at_end() {
            let at = found.len();
            found.push(self.read_one(*chunk.get(at)?, &mut hits[at], r, told)?);
        }
        r.ok().then_some(())
    }

    /// Reads what a `REACH` job gave of `n`, and keeps its body.
    fn read_one(
        &self,
        n: Node,
        hit: &mut Option<ReachHit>,
        r: &mut Reader<'_>,
        told: &mut crate::tables::Told,
    ) -> Option<Reached> {
        let (run, p) = (self.run, self.p);
        let outcome = r.u8();
        Some(match outcome {
            R_ELSEWHERE => Reached::Elsewhere,
            R_BODILESS => {
                run.keep_bodiless(n);
                Reached::Elsewhere
            }
            R_PROBE_MISS => Reached::ProbeMiss(r.u8() != 0),
            R_STALE => {
                run.learn_deep(r, told)?;
                p.note_own_error(r.str().to_owned());
                match hit.take() {
                    Some(ReachHit::Dev(facts)) => Reached::Stored(facts),
                    Some(ReachHit::Rel(form, hash, facts)) => {
                        Reached::Made(form, hash, facts, None)
                    }
                    None => Reached::Elsewhere,
                }
            }
            R_HIT | R_HIT_AUDITED => {
                let audited = outcome == R_HIT_AUDITED;
                match hit.take()? {
                    ReachHit::Dev(stored_facts) => {
                        if audited {
                            run.learn_deep(r, told)?;
                            let again_facts = run.learn_facts(r, told)?;
                            if run.write_facts(&again_facts) != run.write_facts(&stored_facts) {
                                run.stale(p, "owned form", n);
                            }
                        }
                        Reached::Stored(stored_facts)
                    }
                    ReachHit::Rel(form, hash, facts) => {
                        let own_key = (r.u8() != 0).then(|| r.hash());
                        if audited {
                            run.learn_deep(r, told)?;
                            let _ = run.learn_facts(r, told)?;
                        }
                        Reached::Made(form, hash, facts, own_key)
                    }
                }
            }
            R_MADE_DEV | R_MADE_RELEASE => {
                let release = outcome == R_MADE_RELEASE;
                let own_key = (r.u8() != 0).then(|| r.hash());
                let inlined_key = release.then(|| (r.u8() != 0).then(|| r.hash())).flatten();
                let reads = p.copies.reads(r.blob());
                let hash = r.hash();
                let dev_made = (!release).then(|| self.read_owned(n.def, r, told));
                let rel_body = release.then(|| run.told_body(n.def, r, told));
                let lifted: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
                let facts = run.learn_facts(r, told)?;
                if !lifted.is_empty() && !run.host.render_tir.is_empty() {
                    lock(&run.lifted).insert(n, lifted);
                }
                if let Some(body) = rel_body {
                    let body = body?;
                    self.finish_release_made(n, inlined_key, reads, hash, &body, &facts);
                    Reached::Made(Form::Body(Box::new(body)), hash, facts, own_key)
                } else {
                    let made = dev_made??;
                    let ok = made.is_ok();
                    let owned = self.finish_dev_made(n, own_key, reads, made, &facts);
                    run.keep_owned(p, owned);
                    if ok {
                        Reached::Owned(facts)
                    } else {
                        Reached::Elsewhere
                    }
                }
            }
            _ => return None,
        })
    }

    /// Owns components that read nothing of each other. Each writes only its
    /// members' entries, so the result is the same at any thread count.
    fn own_round(&self, components: &[Component]) {
        let (run, p) = (self.run, self.p);
        let own = |env: &Env<'_>, c: &Component| {
            let Some((members, recursive, key, bodies)) = lock(c).take() else {
                return;
            };
            for owned in env.own_whole(&members, recursive, key, bodies) {
                run.keep_owned(p, owned);
            }
        };
        if let [c] = components {
            own(self, c);
        } else {
            crate::sched::par_map(components, |c| run.with_env(p, |env| own(env, c)));
        }
    }

    /// Makes and owns those of `nodes` that no walk enters, being past the
    /// depth limit, as a round does. A release body may read what one made
    /// before it was found to do, so there each is made when it is asked for
    /// ([`Self::make_alone`]).
    ///
    /// cost: a job for each chunk of the round, not one for each body.
    pub(crate) fn make_far(&self, nodes: &[Node]) {
        if self.run.summaries.is_none() && !nodes.is_empty() {
            self.reach_nodes(nodes, REACH_ALONE_DEV);
        }
    }

    /// Makes and owns node `n`'s body with no walk (depth-limit fallback).
    pub(super) fn make_alone(&self, n: Node) {
        if self.run.summaries.is_none() {
            let _ = self.reach_chunk(&[n], REACH_ALONE_DEV);
            return;
        }
        if let Some(Reached::Made(form, ..)) =
            self.reach_chunk(&[n], REACH_ALONE_REL).into_iter().next()
        {
            for owned in self.own_whole(&[n], false, None, Inlined::from_iter([(n, form)])) {
                self.run.keep_owned(self.p, owned);
            }
        }
    }

    /// Inlines node `n` alone without storing (fallback if stored bytes fail to decode).
    pub(super) fn inline_alone(&self, n: Node) -> Option<crate::tir::Body> {
        match self.reach_chunk(&[n], REACH_ALONE_REL).into_iter().next()? {
            Reached::Made(Form::Body(body), ..) => Some(*body),
            _ => None,
        }
    }

    /// Probes the store for each of `nodes` that no walk has probed or reached,
    /// returning the `Facts` of hits and the unkeyed misses (for `recollect`).
    pub(crate) fn probe_batch(&self, nodes: &[Node], min_batch: usize) -> (Vec<Facts>, Vec<Node>) {
        let fresh: Vec<Node> = {
            let mut probed = lock(&self.p.probed);
            let mut named = HashSet::default();
            let fresh: Vec<Node> = (nodes.iter().copied())
                .filter(|n| !probed.contains(n) && named.insert(*n))
                .collect();
            if fresh.len() < min_batch {
                return (Vec::new(), Vec::new());
            }
            probed.extend(&fresh);
            fresh
        };
        let found = self.reach_nodes(&fresh, REACH_PROBE);
        let mut facts = Vec::new();
        let mut unkeyed = Vec::new();
        for (n, r) in fresh.into_iter().zip(found) {
            match r {
                Reached::Stored(f) => facts.push(f),
                Reached::ProbeMiss(true) => unkeyed.push(n),
                _ => {}
            }
        }
        (facts, unkeyed)
    }
}
