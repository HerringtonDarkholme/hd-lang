//! What a walk's job asks of the driver (`pkg.program.walk`), which works
//! each round on the task's threads. The stage names a body by a number
//! that is its walk's alone, and decides which bodies a round takes.
//!
//! The job reads no type and no name, so its questions have no tables, and
//! no answer of it is kept.

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, HashSet, NotImplemented, Stage, StageResult};
use hd_tir::ir::NONE;
use hd_tir::own::Writes;

use super::super::opt_stage::{Made, WALK};
use super::super::{Env, ProgramTables, Run, lock};
use super::walk::{Equation, Facts, Form, get_writes, put_writes};
use super::{
    Component, Expanded, Inlined, Node, OwnWork, OwnedProbe, Store, Stored, deep, reading,
};

/// What a round finds of a body, as `pkg.program.walk` reads it.
const ELSEWHERE: u8 = 0;
const STORED: u8 = 1;
const MADE: u8 = 2;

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
            hd_tir::ir::u32_of(self.nodes.len() - 1)
        })
    }

    fn put(&mut self, nodes: &[Node], w: &mut Writer) {
        w.len_of(nodes);
        for &n in nodes {
            w.u32(self.number(n));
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
    Made(Option<(Form, Hash128, Option<Store>)>, Facts),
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
            &mut |request, _, _| {
                crate::work::stage_ask();
                let mut w = Writer::default();
                w.u32(NONE);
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
                walking.put(&self.run.probe_round(self.p, &nodes), w);
            }
            "w_own" => {
                for n in walking.named(r)? {
                    self.run.register(n);
                    let all = self.run.summaries.as_ref()?;
                    all.recorded.set_memory(n, get_writes(r));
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
        let found = if let &[n] = nodes {
            vec![run.reach(self, n, true)]
        } else {
            hd_sched::par_map(nodes, |&n| {
                let _work = OwnWork::enter();
                run.with_env(p, |env| run.reach(env, n, false))
            })
        };
        let made = found.iter().filter(|f| matches!(f, Reached::Made(..)));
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
                        put_writes(w, self.memory_of(n));
                    }
                }
                Reached::Stored(mut stored) => {
                    w.u8(STORED);
                    walking.put(&std::mem::take(&mut stored.callees), w);
                    run.take_stored(p, n, *stored);
                }
                Reached::Made(form, Facts { callees, equation }) => {
                    w.u8(MADE);
                    walking.put(&callees, w);
                    walking.made.extend(form.map(|form| (n, form)));
                    if !whole {
                        seen.extend(callees);
                        continue;
                    }
                    // Its order among them.
                    w.hash(run.stable_id(n));
                    let none = Equation {
                        direct: Writes::EXTERNAL,
                        calls: Vec::new(),
                    };
                    let Equation { direct, calls } = equation.unwrap_or(none);
                    put_writes(w, direct);
                    w.len_of(&calls);
                    for (callee, transfer) in calls {
                        w.u32(walking.number(callee));
                        w.len_of(&transfer);
                        for word in transfer {
                            w.u32(word);
                        }
                    }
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
        if let Some(all) = &run.summaries {
            let mut cycle = lock(&all.cycle);
            for (members, recursive, _) in &components {
                if *recursive {
                    cycle.extend(members.iter().map(|&m| (m, members[0])));
                }
            }
        }
        let components: Vec<Component> = (components.into_iter())
            .map(|c| std::sync::Mutex::new(Some(c)))
            .collect();
        if let [c] = &components[..] {
            run.own_component(p, self, c);
        } else {
            hd_sched::par_map(&components, |c| {
                run.with_env(p, |env| run.own_component(p, env, c));
            });
        }
    }
}

impl Run<'_> {
    /// Makes node `n`'s inlined body, or takes it from the store: in a dev
    /// build its owned form, while the bodies that was made from are
    /// unchanged. `serial` when its round is of this node alone.
    fn reach(&self, env: &Env<'_>, n: Node, serial: bool) -> Reached {
        let p = env.p;
        // What the walk reads of a body that could not be made.
        let nothing = Facts {
            callees: Vec::new(),
            equation: None,
        };
        if self.summaries.is_some() {
            if self.is_owned(p, n) || deep(&self.pool, &mut lock(&p.probes).depths, n) {
                return Reached::Elsewhere;
            }
            // The inliner reads no summary the walk records
            // (`Env::effects_digest`), so a body is made when it is found.
            return match self.inline_recorded(p, env, n, || env.inlined_instance(n)) {
                Ok(Some((form, hash, facts))) => Reached::Made(Some((form, hash, None)), facts),
                Ok(None) | Err(_) => Reached::Made(None, nothing),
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
        let (made, reads) = reading(|| env.inlined_instance(n));
        // Its error is reported by the task that emits it.
        let Ok(Some(Expanded { body, hash, facts })) = made else {
            return Reached::Elsewhere;
        };
        let store = key.map(|key| Store {
            key,
            reads,
            callees: facts.callees.clone(),
        });
        Reached::Made(Some((Form::Body(Box::new(body)), hash, store)), facts)
    }

    /// Probes the store for each of `nodes` that no walk has probed or
    /// reached, and gives what those found there call. A probe that finds
    /// the stored owned form finishes that body's walk here; another waits
    /// for the walk that reaches its body ([`super::Probes`]).
    ///
    /// Collection asks for each body by its own call, and a body taken from
    /// the store ends its walk at once, so without this it walked a stored
    /// body's callees one after another (#2637): the probes are the walks'
    /// serial cost, as a level of rustc's parallel query prefetch.
    fn probe_round(&self, p: &ProgramTables, nodes: &[Node]) -> Vec<Node> {
        let fresh: Vec<Node> = {
            let seen: &mut HashSet<Node> = &mut lock(&p.probes).seen;
            (nodes.iter().copied())
                .filter(|&n| seen.insert(n))
                .collect()
        };
        if fresh.len() < PROBE_BATCH {
            return Vec::new();
        }
        let found = hd_sched::par_map(&fresh, |&n| {
            let _work = OwnWork::enter();
            self.with_env(p, |env| self.probe_owned(env, n))
        });
        let mut next = Vec::new();
        for (n, probe) in fresh.into_iter().zip(found) {
            match probe {
                Some(OwnedProbe {
                    hit: Some(hit),
                    stored: Some(stored),
                    ..
                }) => {
                    self.count_lookup(hd_cache::EntryKind::Owned, hit);
                    next.extend(stored.callees.iter().copied());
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
