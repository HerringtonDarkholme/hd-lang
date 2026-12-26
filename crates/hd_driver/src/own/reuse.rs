//! Release reuse of owned bodies across builds (#2826): rustc's red-green
//! marking with recorded reads (`own/reads.rs`), over the release summaries.
//!
//! The unit is a strongly connected component of [`Run::owned_bottom_up`]
//! (almost always one body). Its passes read its members' inlined bodies,
//! the program's declarations and some checked bodies, as a dev body's do
//! (`pkg.program.stored`), and besides those, the summaries of the
//! bodies it calls (`Summaries`). A stored component is keyed by the first
//! group, each member's inlined hash among them, which covers every body
//! the folds and the inliner copied in. Its entry holds what the passes
//! read, each query with its answer, and what they wrote of each member. A
//! later build takes it while every answer is the same, and replays the
//! writes. A query of a member's own summary is not stated: the passes
//! write it, a function of the key. Its `memory` entry, which the walk
//! solves before the passes run and they read, is.
//!
//! Where rustc differs: its queries record reads of other queries' results
//! and mark them green bottom-up before reading. Here the walk still runs
//! callees first in every build, inlining each body to find its callees, and
//! every callee's summary is final before its callers' components run, so
//! each recorded answer is compared with the live one: no forcing, and the
//! early cutoff is per answer, as rustc's on a query's result hash.
//!
//! Equal answers give an equal summary state at each component, by
//! induction over the walk's order, which no hit changes. So a warm build
//! writes what a cold build of the same program writes.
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

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, StableHasher, StageResult};
use hd_tir::Body;

use super::super::{CacheSection, ProgramTables, Run, lock};
use super::recorded::Summary;
use super::{Env, Expanded, Inlined, Node, Owned, Reads, named, no_body, walk};

/// A stored component whose recorded reads are unchanged
/// ([`Env::fresh_component`]): what the passes wrote of each member, its
/// owned form and its exclusive copy.
struct Hit {
    wrote: Vec<Wrote>,
    bodies: Vec<((Body, super::Named), Option<Body>)>,
}

/// What the passes over a component wrote of one member, besides its
/// owned body: the entries a hit replays.
#[derive(PartialEq)]
struct Wrote {
    hash: Hash128,
    /// Its exclusive copy, where the summary relies on parameters, is a
    /// section.
    summary: Summary,
}

impl Run<'_> {
    /// Takes a component's stored entry `hit`: each member's summary is
    /// replayed, and its owned form given back for the caller to keep.
    fn reuse_component(&self, members: &[Node], hit: Hit) -> Vec<Owned> {
        let mut out = Vec::with_capacity(members.len());
        for ((&node, wrote), (body, exclusive)) in members.iter().zip(hit.wrote).zip(hit.bodies) {
            if let Some(all) = self.summaries.as_ref() {
                all.recorded.keep(node, wrote.summary, exclusive);
            }
            let (body, named) = body;
            out.push(Owned {
                node,
                made: Ok((body, wrote.hash)),
                named: Some(named),
            });
        }
        out
    }

    /// In a build that rechecks its cache hits, compares what the passes
    /// just wrote of each member of a component, `made`, with what its stored
    /// entry `hit` holds. A difference means the passes read something their
    /// record does not hold, so a later build would reuse a stale form:
    /// `Collect` fails, as it does on a stored body the verifier refuses.
    fn recheck_component(&self, p: &ProgramTables, hit: &Hit, made: &[Owned]) {
        let Some(all) = self.summaries.as_ref() else {
            return;
        };
        for (owned, stored) in made.iter().zip(&hit.wrote) {
            let again = Wrote {
                hash: owned.made.as_ref().map_or_default(|(_, hash)| *hash),
                summary: all.recorded.wrote(owned.node).0,
            };
            if again != *stored {
                self.stale(p, "owned form", owned.node);
            }
        }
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

    /// The store key of release node `n`'s inlined body: its key
    /// (`pkg.program.stored`: the settings, what it is called and its own
    /// body), and the digest of the effects of what it calls, which the inliner reads
    /// ([`Env::effects_digest`]). `None` in dev, or when `n` has no key.
    pub(super) fn inline_key(&self, env: &Env<'_>, n: Node) -> StageResult<Option<Hash128>> {
        if self.summaries.is_none() {
            return Ok(None);
        }
        let Some(unit) = env.name(n).key else {
            return Ok(None);
        };
        let mut k = StableHasher::new("inlined-release-v7");
        k.hash(unit);
        // What the inliner reads of every call below `n`.
        k.hash(env.effects_digest(n)?);
        Ok(Some(k.finish()))
    }

    /// Stores the component whose members the passes made `made` of, under
    /// `key`, with what they read: the checked bodies and summaries of
    /// `reads`, and the declarations that the members' inlined bodies, whose
    /// paths are `named`, and the owned ones name. `None` when it is not
    /// stored.
    fn store_component(
        &self,
        p: &ProgramTables,
        key: Hash128,
        made: &[Owned],
        reads: Reads,
        mut named: Vec<Hash128>,
    ) -> Option<()> {
        let all = self.summaries.as_ref()?;
        let mut meta = Writer::default();
        meta.len_of(made);
        let mut wires = Vec::new();
        for owned in made {
            // A member the passes refused is owned again by its readers.
            let (body, hash) = owned.made.as_ref().ok()?;
            // A body the wire form refuses (an instance whose types hold
            // a variable) is not stored: its component runs the passes in
            // every build.
            let (wire, out) = body.stored(self.tables(), &[]).ok()?;
            named.extend(self.path_hashes(&out));
            wires.push(wire);
            let (summary, copy) = all.recorded.wrote(owned.node);
            meta.hash(*hash);
            summary.write(&mut meta);
            if let Some(copy) = copy {
                wires.push(copy.stored(self.tables(), &[]).ok()?.0);
            }
        }
        let members: Vec<Node> = made.iter().map(|owned| owned.node).collect();
        let reads = self.reads_with_decls(p, &members, reads, &named)?;
        let mut sections: Vec<&[u8]> = vec![&meta.bytes, &reads];
        sections.extend(wires.iter().map(Vec::as_slice));
        self.put(hd_cache::EntryKind::Owned, key, &sections);
        Some(())
    }
}

impl Env<'_> {
    /// The store key of release component `members`, recursive or not,
    /// whose inlined bodies are `bodies`: each member's key
    /// (`pkg.program.stored`) and inlined hash. `None` when a member has no
    /// inlined body or no key.
    fn component_key(
        &self,
        members: &[Node],
        recursive: bool,
        bodies: &Inlined,
    ) -> Option<Hash128> {
        let mut k = StableHasher::new("owned-release-component-v4");
        k.u8(u8::from(recursive));
        k.len(members.len());
        for &m in members {
            let (_, inlined, _) = bodies.get(&m)?;
            k.hash(self.name(m).key?);
            k.hash(*inlined);
        }
        Some(k.finish())
    }

    /// Component `members`' entry `sections`, while every query it
    /// recorded has its answer.
    fn fresh_component(&self, sections: &[CacheSection], members: &[Node]) -> Option<Hit> {
        let [meta, reads, wires @ ..] = sections else {
            return None;
        };
        let mut r = Reader::new(meta);
        if r.count() != members.len() {
            return None;
        }
        let wrote: Vec<Wrote> = (members.iter())
            .map(|_| Wrote {
                hash: r.hash(),
                summary: Summary::read(&mut r),
            })
            .collect();
        if !r.ok() || !r.at_end() || !self.unchanged_reads(reads) {
            return None;
        }
        let mut wires = wires.iter();
        let decode = |wire: &CacheSection| {
            let (body, names) = Body::read(wire, self.tables(), &[])?;
            Some((body, named(wire, &names, hd_types::TyList::EMPTY)))
        };
        let mut bodies = Vec::with_capacity(members.len());
        for w in &wrote {
            let owned = decode(wires.next()?)?;
            let exclusive = if w.summary.relies == 0 {
                None
            } else {
                Some(decode(wires.next()?)?.0)
            };
            bodies.push((owned, exclusive));
        }
        Some(Hit { wrote, bodies })
    }

    /// Owns release component `members`, whose inlined bodies are `bodies`:
    /// from the store while every query its passes made has its answer, else
    /// with the passes, all members in one job.
    pub(super) fn own_whole(
        &self,
        members: &[Node],
        recursive: bool,
        mut bodies: Inlined,
    ) -> Vec<Owned> {
        let (run, p) = (self.run, self.p);
        let key = self.component_key(members, recursive, &bodies);
        let stored = key.and_then(|key| run.lookup(hd_cache::EntryKind::Owned, key));
        let hit = stored.and_then(|sections| self.fresh_component(&sections, members));
        // A build that rechecks its cache hits runs the passes on a hit
        // too, uncounted, and compares what they write with the entry
        // (rustc's `-Z incremental-verify-ich`): a read the passes made
        // that the record misses fails it (#3303).
        let hit = match hit {
            Some(hit) if !run.verifies_cache_hits() => return run.reuse_component(members, hit),
            hit => hit,
        };
        // What the inlined bodies name, for the record.
        let paths = (bodies.values()).map(|(form, ..)| run.inlined_paths(form));
        let named: Option<Vec<_>> = paths.collect();
        let mut made: HashMap<Node, _> = HashMap::default();
        let mut taken = Vec::new();
        let mut inputs = Vec::new();
        for &m in members {
            // The passes run: each stored inlined body is decoded now.
            if let Some((form, hash, _)) = bodies.remove(&m)
                && let Some(body) = self.inlined_body(m, form, hit.is_none())
            {
                taken.push(m);
                inputs.push((body, hash, m.1));
            }
        }
        let mut reads = Reads::default();
        match self.own_members(inputs, recursive, hit.is_none(), &mut reads) {
            Ok(owned) => made.extend(taken.into_iter().zip(owned)),
            Err(e) => made.extend(taken.into_iter().map(|m| (m, Err(e.clone())))),
        }
        let made: Vec<Owned> = (members.iter())
            .map(|&node| Owned {
                node,
                made: made.remove(&node).unwrap_or_else(|| Err(no_body())),
                named: None,
            })
            .collect();
        if let Some(hit) = &hit {
            run.recheck_component(p, hit, &made);
        } else if let (Some(key), Some(named)) = (key, named) {
            run.store_component(p, key, &made, reads, named.concat());
        }
        made
    }

    /// Node `n`'s inlined body: one the store has the bytes of is decoded,
    /// and counted unless a recheck decodes it, or made again.
    fn inlined_body(&self, n: Node, form: walk::Form, count: bool) -> Option<Body> {
        match form {
            walk::Form::Body(body) => Some(*body),
            walk::Form::Stored(wire) => (self.run.decoded(n, &wire, count)).or_else(|| {
                self.inlined_instance(n)
                    .ok()
                    .flatten()
                    .map(|made| made.body)
            }),
        }
    }

    /// Node `n`'s inlined body and hash in a release build: the stored
    /// one under its key while everything its inlining read is unchanged
    /// (the checked bodies and summaries it and the memo's copies it took
    /// read, `selfhost/src/inline/memo.hd`), else the inliner's, stored with
    /// those reads. A hit runs no inliner, so the memo holds none of `n`'s
    /// copies: a later caller makes its own, as a concurrent walk's would.
    pub(super) fn inline_recorded(&self, n: Node) -> super::Walked {
        let (run, p) = (self.run, self.p);
        let Some(key) = run.inline_key(self, n)? else {
            return Ok(self.inlined_instance(n)?.map(Expanded::walked));
        };
        // The body stays in its stored bytes: the walk reads its facts.
        if let Some(stored) = run.lookup(hd_cache::EntryKind::Owned, key)
            && let [hash, reads, wire, facts] = &stored[..]
            && self.unchanged_reads(reads)
            && let Ok(hash) = <[u8; 16]>::try_from(&hash[..])
            && let Some(facts) = run.read_facts(facts)
        {
            let hash = Hash128(u128::from_le_bytes(hash));
            // A build that rechecks its cache hits inlines again and
            // compares, as it owns a component again on a hit.
            if run.verifies_cache_hits()
                && let Ok(Some(again)) = self.inlined_instance(n)
                && again.hash != hash
            {
                run.stale(p, "inlined form", n);
            }
            return Ok(Some((walk::Form::Stored(wire.clone()), hash, facts)));
        }
        // A body with none to inline (an intrinsic's) costs nothing.
        let Some(mut made) = self.inlined_instance(n)? else {
            return Ok(None);
        };
        (lock(&run.counters).bodies_inlined).push(run.names().path(n.0));
        let reads = std::mem::take(&mut made.reads);
        if let Ok((wire, out)) = made.body.stored(run.tables(), &[])
            && let Some(reads) = run.reads_with_decls(p, &[n], reads, &run.path_hashes(&out))
            && let Some(facts) = run.write_facts(&made.facts)
        {
            let hash = made.hash.0.to_le_bytes();
            let sections: [&[u8]; 4] = [&hash, &reads, &wire, &facts];
            run.put(hd_cache::EntryKind::Owned, key, &sections);
        }
        Ok(Some(made.walked()))
    }
}
