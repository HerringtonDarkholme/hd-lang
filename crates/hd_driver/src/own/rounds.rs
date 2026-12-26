//! What a walk's job asks of the driver (`pkg.program.walk`), which works
//! each round on the task's threads. The stage names a body by a number
//! that is its walk's alone, and decides which bodies a round takes.
//!
//! The job reads no type and no name, so its questions have no tables, and
//! no answer of it is kept.

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, HashSet, NotImplemented, Stage, StageResult};

use super::super::opt_stage::{Made, WALK};
use super::super::{Env, ProgramTables, Run, lock};
use super::walk::{Facts, Form};
use super::{Component, Inlined, Node, Owned, OwnedProbe, Reads, Stored};

/// What a round finds of a body, as `pkg.program.walk` reads it.
const ELSEWHERE: u8 = 0;
const STORED: u8 = 1;
const MADE: u8 = 2;
const OWNED: u8 = 3;

/// The fewest bodies a walk probes on the task's threads. A probe is a
/// store read and a body decode, about 10 µs; a map's round trip through
/// the pool costs about one probe, so the rounds take fewer in order.
const PROBE_BATCH: usize = 4;

/// The bodies one walk names, and what it made of them.
#[derive(Default)]
struct Walking {
    nodes: Vec<Node>,
    numbers: HashMap<Node, u32>,
    /// Those made and not owned yet.
    made: Inlined,
}

impl Walking {
    fn number(&mut self, n: Node) -> u32 {
        *self.numbers.entry(n).or_insert_with(|| {
            self.nodes.push(n);
            hd_tir::u32_of(self.nodes.len() - 1)
        })
    }

    fn put(&mut self, nodes: &[Node], w: &mut Writer) {
        w.len_of(nodes);
        for &n in nodes {
            w.u32(self.number(n));
        }
    }

    /// What a body calls, and what else it reaches.
    fn reached(&mut self, facts: &Facts, w: &mut Writer) {
        self.put(&facts.callees, w);
        for nodes in &facts.others {
            self.put(nodes, w);
        }
    }

    /// The bodies a question starts with.
    fn named(&self, r: &mut Reader<'_>) -> Option<Vec<Node>> {
        (0..r.count())
            .map(|_| self.nodes.get(r.u32() as usize).copied())
            .collect()
    }
}

/// What a round finds of a body.
enum Reached {
    Elsewhere,
    Stored(Box<Stored>),
    /// Its form is `None` where it could not be made: the passes' refusal is
    /// reported where its body is asked for.
    Made(Option<(Form, Hash128)>, Facts),
    /// Made and owned, in a dev build.
    Owned(Owned, Facts),
}

impl Env<'_> {
    /// Owns the bodies `roots` and all they reach (`pkg.program.walk`).
    pub(super) fn own_walk(&self, roots: &[Node]) -> StageResult<()> {
        let mut walking = Walking::default();
        let mut words = Writer::default();
        words.u8(WALK);
        words.u8(u8::from(self.run.summaries.is_some()));
        walking.put(roots, &mut words);
        let made = self.talk_among(
            &self.run.opt.walkers,
            |w| {
                w.bytes.extend(words.bytes);
                Ok(())
            },
            &mut |request, _| {
                crate::work::stage_ask();
                let mut w = Writer::default();
                // Nothing that it read is kept.
                w.blob(&[]);
                // An empty answer does not read, which fails the job.
                (self.work_round(request, &mut walking, &mut w)).map_or_default(|()| w.bytes)
            },
            |_, _, _| Some(()),
        );
        match made {
            Ok(Made::Done(())) => Ok(()),
            Ok(Made::Refused(why)) | Err(why) => Err(NotImplemented::bug(
                Stage::Collect,
                format!("the `opt` stage did not walk the bodies: {why}"),
            )),
        }
    }

    /// Works the round `request` asks for, and writes what it found.
    fn work_round(&self, request: &str, walking: &mut Walking, w: &mut Writer) -> Option<()> {
        let (kind, words) = request.split_once(' ')?;
        let bytes = super::super::opt_answers::unhex(words)?;
        let r = &mut Reader::new(&bytes);
        match kind {
            "w_reach" => {
                let nodes = walking.named(r)?;
                self.reach_round(&nodes, walking, w);
            }
            "w_probe" => {
                let nodes = walking.named(r)?;
                walking.reached(&self.run.probe_round(self.p, &nodes), w);
            }
            "w_own" => {
                for n in walking.named(r)? {
                    let all = self.run.summaries.as_ref()?;
                    all.recorded.set_memory(n, r.blob().into());
                }
                let mut components = Vec::new();
                for _ in 0..r.count() {
                    let recursive = r.u8() != 0;
                    let members = walking.named(r)?;
                    let bodies: Inlined = (members.iter())
                        .filter_map(|m| walking.made.remove_entry(m))
                        .collect();
                    components.push((members, recursive, bodies));
                }
                self.own_round(components);
            }
            _ => return None,
        }
        (r.ok() && r.at_end()).then_some(())
    }

    /// Finds the bodies `nodes`, and writes what the walk reads of each.
    fn reach_round(&self, nodes: &[Node], walking: &mut Walking, w: &mut Writer) {
        let (run, p) = (self.run, self.p);
        let whole = run.summaries.is_some();
        run.name_all(p, nodes);
        let found = if let &[n] = nodes {
            vec![run.reach(self, n, true)]
        } else {
            hd_sched::par_map(nodes, |&n| run.with_env(p, |env| run.reach(env, n, false)))
        };
        let made = found.iter().filter(|f| matches!(f, Reached::Owned(..)));
        if !whole && nodes.len() > 1 {
            lock(&run.counters).batched_inlines += made.count();
        }
        // What this walk takes itself is not probed for a later one.
        let mut seen: Vec<Node> = nodes.to_vec();
        for (&n, found) in nodes.iter().zip(found) {
            match found {
                Reached::Elsewhere => {
                    w.u8(ELSEWHERE);
                    if whole {
                        self.write_memory(n, w, &mut Reads::default());
                    }
                }
                Reached::Stored(stored) => {
                    w.u8(STORED);
                    walking.reached(&stored.facts, w);
                    run.take_stored(p, n, *stored);
                }
                Reached::Made(form, facts) => {
                    w.u8(MADE);
                    walking.reached(&facts, w);
                    walking.made.extend(form.map(|form| (n, form)));
                    // Its order among them.
                    w.hash(self.name(n).id);
                    walking.put(&facts.calls, w);
                    w.blob(&facts.equation);
                }
                Reached::Owned(Owned { node, made, named }, facts) => {
                    w.u8(OWNED);
                    walking.reached(&facts, w);
                    let [beside, ..] = facts.others;
                    seen.extend(facts.callees.into_iter().chain(beside));
                    // What the passes refused is owned again by its readers.
                    run.keep_owned(p, node, made.ok(), named);
                }
            }
        }
        if !whole {
            lock(&p.probes).seen.extend(seen);
        }
    }

    /// Owns components that read nothing of each other. Each writes only its
    /// members' entries, so the result is the same at any thread count.
    fn own_round(&self, components: Vec<(Vec<Node>, bool, Inlined)>) {
        let (run, p) = (self.run, self.p);
        let own = |env: &Env<'_>, c: &Component| {
            let Some((members, recursive, bodies)) = lock(c).take() else {
                return;
            };
            for Owned { node, made, named } in env.own_whole(&members, recursive, bodies) {
                // What the passes refused is owned again by its readers.
                run.keep_owned(p, node, made.ok(), named);
            }
        };
        let components: Vec<Component> = (components.into_iter())
            .map(|c| std::sync::Mutex::new(Some(c)))
            .collect();
        if let [c] = &components[..] {
            own(self, c);
        } else {
            hd_sched::par_map(&components, |c| run.with_env(p, |env| own(env, c)));
        }
    }
}

impl Run<'_> {
    /// Makes node `n`'s inlined body, or takes it from the store: in a dev
    /// build its owned form, while the bodies that was made from are
    /// unchanged. `serial` when its round is of this node alone.
    fn reach(&self, env: &Env<'_>, n: Node, serial: bool) -> Reached {
        let p = env.p;
        if self.summaries.is_some() {
            if self.is_owned(p, n) {
                return Reached::Elsewhere;
            }
            // The inliner reads no summary the walk records
            // (`Env::effects_digest`), so a body is made when it is found.
            return match env.inline_recorded(n) {
                Ok(Some((form, hash, facts))) => Reached::Made(Some((form, hash)), facts),
                // Nothing is known of a body that could not be made.
                Ok(None) | Err(_) => Reached::Made(None, Facts::default()),
            };
        }
        let probed = lock(&p.probes).made.remove(&n);
        let probed = probed.or_else(|| {
            if serial {
                lock(&self.counters).owned_serial_probes += 1;
            }
            self.probe_owned(env, n)
        });
        let Some(OwnedProbe { key, hit, stored }) = probed else {
            return Reached::Elsewhere;
        };
        if let Some(hit) = hit {
            self.count_lookup(hd_cache::EntryKind::Owned, hit);
        }
        if let Some(stored) = stored {
            return Reached::Stored(Box::new(stored));
        }
        if env.collection_writes(n.0) {
            return Reached::Elsewhere;
        }
        // Its error is reported by the task that emits it.
        match env.own_alone(n, key) {
            Ok(Some((owned, facts))) => Reached::Owned(owned, facts),
            Ok(None) | Err(_) => Reached::Elsewhere,
        }
    }

    /// Probes the store for each of `nodes` that no walk has probed or
    /// reached, and gives what those found there reach. A probe that finds
    /// the stored owned form finishes that body's walk here; another waits
    /// for the walk that reaches its body ([`super::Probes`]).
    ///
    /// Collection asks for each body by its own call, and a body taken from
    /// the store ends its walk at once, so without this it walked a stored
    /// body's callees one after another (#2637): the probes are the walks'
    /// serial cost, as a level of rustc's parallel query prefetch.
    fn probe_round(&self, p: &ProgramTables, nodes: &[Node]) -> Facts {
        let fresh: Vec<Node> = {
            let seen: &mut HashSet<Node> = &mut lock(&p.probes).seen;
            (nodes.iter().copied())
                .filter(|&n| seen.insert(n))
                .collect()
        };
        if fresh.len() < PROBE_BATCH {
            return Facts::default();
        }
        self.name_all(p, &fresh);
        let found = hd_sched::par_map(&fresh, |&n| {
            self.with_env(p, |env| self.probe_owned(env, n))
        });
        let mut next = Facts::default();
        for (n, probe) in fresh.into_iter().zip(found) {
            match probe {
                Some(OwnedProbe {
                    hit: Some(hit),
                    stored: Some(stored),
                    ..
                }) => {
                    self.count_lookup(hd_cache::EntryKind::Owned, hit);
                    next.callees.extend(&stored.facts.callees);
                    for (all, nodes) in next.others.iter_mut().zip(&stored.facts.others) {
                        all.extend(nodes);
                    }
                    self.take_stored(p, n, stored);
                }
                Some(probe) => {
                    lock(&p.probes).made.insert(n, probe);
                }
                None => {}
            }
        }
        next
    }
}
