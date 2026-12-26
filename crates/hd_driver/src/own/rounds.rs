//! What a walk's job asks of the driver (`pkg.program.walk`), which works
//! each round on the task's threads. The stage names a body by a number
//! that is its walk's alone, and decides which bodies a round takes.
//!
//! The job reads no type and no name, so its questions have no tables, and
//! no answer of it is kept.

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, HashSet, NotImplemented, Stage, StageResult};

use super::super::opt_answers::opt;
use super::super::opt_stage::{Made, WALK};
use super::super::{Env, lock};
use super::walk::{Facts, Form};
use super::{Expanded, Inlined, Node, Owned, Reads};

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
pub(super) enum Reached {
    Elsewhere,
    /// Taken from the store.
    Stored(Facts),
    Made(Form, Hash128, Facts),
    /// Made and owned, in a dev build.
    Owned(Facts),
}

/// A component to own: its members, whether they are recursive, the key of its
/// entry, and the members' inlined bodies, for the thread that owns it.
type Component = std::sync::Mutex<Option<(Vec<Node>, bool, Option<Hash128>, Inlined)>>;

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
                walking.reached(&self.probe_round(&nodes), w);
            }
            "w_own" => {
                for n in walking.named(r)? {
                    let all = self.run.summaries.as_ref()?;
                    all.recorded.set_memory(n, r.blob().into());
                }
                let mut components = Vec::new();
                for _ in 0..r.count() {
                    let recursive = r.u8() != 0;
                    let key = (r.u8() != 0).then(|| r.hash());
                    let members = walking.named(r)?;
                    let bodies: Inlined = (members.iter())
                        .filter_map(|m| walking.made.remove_entry(m))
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
    fn reach_round(&self, nodes: &[Node], walking: &mut Walking, w: &mut Writer) {
        let (run, p) = (self.run, self.p);
        let whole = run.summaries.is_some();
        run.name_all(p, nodes, whole);
        let found = if let &[n] = nodes {
            if !whole {
                lock(&run.counters).owned_serial_probes += 1;
            }
            vec![self.reach(n)]
        } else {
            hd_sched::par_map(nodes, |&n| run.with_env(p, |env| env.reach(n)))
        };
        if !whole {
            // What this walk takes itself is not probed for a later one.
            let mut probed = lock(&p.probed);
            probed.extend(nodes);
            let owned = found.iter().filter_map(|f| match f {
                Reached::Owned(facts) => Some(facts),
                _ => None,
            });
            let mut made = 0;
            for facts in owned {
                let [beside, ..] = &facts.others;
                probed.extend(facts.callees.iter().chain(beside));
                made += 1;
            }
            if nodes.len() > 1 {
                lock(&run.counters).batched_inlines += made;
            }
        }
        for (&n, found) in nodes.iter().zip(found) {
            match found {
                Reached::Elsewhere => {
                    w.u8(ELSEWHERE);
                    if whole {
                        self.write_memory(n, w, &mut Reads::default());
                    }
                }
                Reached::Stored(facts) => {
                    w.u8(STORED);
                    walking.reached(&facts, w);
                }
                Reached::Made(form, hash, facts) => {
                    w.u8(MADE);
                    walking.reached(&facts, w);
                    // Its order among them, and what the key of its
                    // component's entry holds of it.
                    let name = self.name(n);
                    w.hash(name.id);
                    if let Some(key) = opt(name.key, w) {
                        w.hash(key);
                    }
                    w.hash(hash);
                    walking.made.insert(n, (form, hash));
                    walking.put(&facts.calls, w);
                    w.blob(&facts.equation);
                }
                Reached::Owned(facts) => {
                    w.u8(OWNED);
                    walking.reached(&facts, w);
                }
            }
        }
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
            hd_sched::par_map(components, |c| run.with_env(p, |env| own(env, c)));
        }
    }

    /// Makes node `n`'s inlined body, or takes it from the store: in a dev
    /// build its owned form, while the bodies that was made from are
    /// unchanged.
    fn reach(&self, n: Node) -> Reached {
        let run = self.run;
        if run.is_owned(self.p, n) {
            return Reached::Elsewhere;
        }
        let made = if run.summaries.is_some() {
            // The inliner reads no summary the walk records, so a body is made
            // when it is found.
            self.inline_recorded(n)
                .map(|made| made.map(|(form, hash, facts)| Reached::Made(form, hash, facts)))
        } else if let Some(facts) = self.take_alone(n, true) {
            return Reached::Stored(facts);
        } else {
            return self.make_alone(n, self.name(n).key);
        };
        self.reached(n, made)
    }

    /// Makes and owns node `n`'s body with no walk: in a dev build, kept at
    /// `key`, or one that no walk reaches.
    pub(super) fn make_alone(&self, n: Node, key: Option<Hash128>) -> Reached {
        if self.collection_writes(n.0) {
            return Reached::Elsewhere;
        }
        let made = if self.run.summaries.is_some() {
            self.inlined_instance(n).map(|made| {
                made.map(
                    |Expanded {
                         body, hash, facts, ..
                     }| {
                        let body = (Form::Body(Box::new(body)), hash);
                        let owned =
                            self.own_whole(&[n], false, None, Inlined::from_iter([(n, body)]));
                        (owned, facts)
                    },
                )
            })
        } else {
            let made = self.own_alone(n, key);
            made.map(|made| made.map(|(owned, facts)| (vec![owned], facts)))
        };
        let made = made.map(|made| {
            made.map(|(owned, facts)| {
                for owned in owned {
                    self.run.keep_owned(self.p, owned);
                }
                Reached::Owned(facts)
            })
        });
        self.reached(n, made)
    }

    /// Notes of node `n` that it has no body, or why it has none.
    fn reached(&self, n: Node, made: StageResult<Option<Reached>>) -> Reached {
        let run = self.run;
        match made {
            Ok(Some(made)) => made,
            Ok(None) => {
                run.keep_bodiless(n);
                Reached::Elsewhere
            }
            // Whoever asks for the body reports it.
            Err(error) => {
                run.keep_owned(
                    self.p,
                    Owned {
                        node: n,
                        made: Err(error),
                        named: None,
                    },
                );
                Reached::Elsewhere
            }
        }
    }

    /// Probes the store for each of `nodes` that no walk has probed or
    /// reached, and gives what those found there reach. A probe that finds
    /// the stored owned form finishes that body's walk here; another waits
    /// for the walk that reaches its body, which probes again.
    ///
    /// Collection asks for each body by its own call, and a body taken from
    /// the store ends its walk at once, so without this it walked a stored
    /// body's callees one after another (#2637): the probes are the walks'
    /// serial cost, as a level of rustc's parallel query prefetch.
    fn probe_round(&self, nodes: &[Node]) -> Facts {
        let (run, p) = (self.run, self.p);
        let fresh: Vec<Node> = {
            let mut probed = lock(&p.probed);
            let mut named = HashSet::default();
            let fresh: Vec<Node> = (nodes.iter().copied())
                .filter(|n| !probed.contains(n) && named.insert(*n))
                .collect();
            if fresh.len() < PROBE_BATCH {
                return Facts::default();
            }
            probed.extend(&fresh);
            fresh
        };
        run.name_all(p, &fresh, false);
        let found = hd_sched::par_map(&fresh, |&n| {
            let taken = |env: &Env<'_>| (!run.is_owned(p, n)).then(|| env.take_alone(n, false));
            run.with_env(p, taken).flatten()
        });
        let mut next = Facts::default();
        for facts in found.into_iter().flatten() {
            next.callees.extend(facts.callees);
            for (all, nodes) in next.others.iter_mut().zip(facts.others) {
                all.extend(nodes);
            }
        }
        next
    }
}
