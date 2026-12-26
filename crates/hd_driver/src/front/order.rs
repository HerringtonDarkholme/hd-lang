//! `HeaderCheck(F)`, `InitOrder(F)` and `Coherence`, and the package's `graph`
//! entry.

use super::*;

impl Run<'_> {
    /// `HeaderCheck(F)`: stage B (§4.10.1) over F's interface, its goals
    /// asked through the solver with the impls of `closure(F)` and its
    /// impl universe, taken when the task starts (`docs/compiler/type-checking.md` (trait solver) §3.2).
    pub(crate) fn header_check(&self, fi: usize) {
        let fid = self.table.units[fi].id;
        // The digest is `None` while a unit of the closure has no interface.
        let (Some(own), Some(digest)) = (self.iface_of(fid), self.digest(fid)) else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        let unit = &self.table.units[fi];
        let Some(language_key) = self.language_key() else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        // What the unit reads of its closure's interfaces, as a module
        // check reads it ([`Self::check_reads`]): a signature edit two
        // uses away stops at the unchanged interface between (#2986).
        let Some(reads) = self.check_reads(fid) else {
            self.blocked(Stage::HeaderCheck);
            return;
        };
        let reach: Vec<(&str, Hash128)> = std::iter::once(("$reads", reads))
            .chain(std::iter::once(("$language", language_key)))
            .collect();
        // Its uses' diagnostics read its own uses, which a body-only use
        // edit changes and no interface hash sees (`reads_key`), and the
        // private names of the units they reach.
        let identity = self.reads_key(fi);
        let own_hash = {
            let mut k = hd_base::StableHasher::new("hdr-own");
            k.hash(own.deep_hash);
            k.hash(own.heads_hash);
            k.hash(identity);
            k.hash(digest.names);
            k.finish()
        };
        let key = hdr_key(
            self.toolchain,
            self.package_key_of(unit.package),
            &unit.path,
            own_hash,
            &reach,
        );
        // A unit with a module that does not parse is checked every
        // run and never stored (`unit_iface`, #310).
        let parses = self.unit_parses(fi);
        // A different root or test role can have no disk row yet. Replay
        // only under the full header key, with the current item's anchors.
        if parses
            && let Some(kept) = self.reused.and_then(|r| r.get(&identity))
            && Arc::ptr_eq(&own, &kept.iface)
            && let Some((saved, uses)) = &kept.header
            && *saved == key
            && self.header_hit(fi, uses)
        {
            self.rows.record_header(fi, key, uses);
            return;
        }
        if parses
            && let Some(uses) = self.rows.header(&self.table, fi, key)
            && self.header_hit(fi, uses.as_ref())
        {
            self.leave_header(identity, key, uses.as_ref());
            return;
        }
        self.computed(Stage::HeaderCheck);
        if (self.check_view([fid])).is_none_or(|c| c.metadata.missing) {
            self.blocked(Stage::HeaderCheck);
            return;
        }
        // The uses' diagnostics (#248): the interface build's when it ran this run, else built here.
        let found = lock(&self.use_found[fi]).take();
        let found_uses =
            match found.map_or_else(|| self.unit_use_diags(fi, unit_stage::UnitGoal::Uses), Ok) {
                Ok(found) => found,
                Err(e) => {
                    self.stage::<()>(Stage::HeaderCheck, Err(e));
                    return;
                }
            };
        let uses = encode_iface_diags(&self.anchored_diags(fi, &found_uses));
        lock(&self.diags).append(&found_uses);
        self.report_lock().ok(Stage::HeaderCheck);
        if parses {
            self.rows.record_header(fi, key, &uses);
            self.leave_header(identity, key, &uses);
        }
        self.keep_input(unit.modules[0].idx(), |e| &mut e.header, || vec![uses]);
    }

    /// Only the first run fills the snapshot. Copies the validated bytes,
    /// without pinning their entire source-set record.
    fn leave_header(&self, identity: Hash128, key: Hash128, uses: &[u8]) {
        if let Some(left) = &self.reusing
            && let Some(kept) = lock(left).get_mut(&identity)
        {
            kept.header = Some((key, uses.to_vec()));
        }
    }

    /// Replays what the uses of unit `fi` reported, stored in its `graph`
    /// entry or its row. Whether it decoded.
    fn header_hit(&self, fi: usize, bytes: &[u8]) -> bool {
        let Some(uses) = decode_iface_diags(bytes) else {
            return false;
        };
        self.report_lock().ok(Stage::HeaderCheck);
        self.emit_iface_diags(fi, &uses);
        self.keep_input(
            self.table.units[fi].modules[0].idx(),
            |e| &mut e.header,
            || vec![bytes.to_vec()],
        );
        true
    }

    /// The init summaries `InitOrder(F)` reads: one list per module cycle
    /// of unit `fi` whose statements sit in several modules, and their
    /// part key, `init_key` over the summaries. `None` until every module
    /// of a cycle is checked.
    fn init_inputs(&self, fi: usize) -> Option<InitInputs<'_>> {
        let unit = &self.table.units[fi];
        let mut cycles: Vec<Vec<(usize, &[u8])>> = Vec::new();
        for cycle in self.unit_cycles(fi) {
            let mut sums = Vec::new();
            for m in cycle {
                let Some(Some(c)) = self.check[m].get() else {
                    return None;
                };
                // A module with errors stops the build before collection.
                if c.has_errors {
                    sums.clear();
                    break;
                }
                sums.push((m, &*c.summary));
            }
            if !sums.is_empty() {
                cycles.push(sums);
            }
        }
        let summaries: Vec<(&str, Hash128)> = cycles
            .iter()
            .flatten()
            .map(|(m, b)| {
                let mut k = hd_base::StableHasher::new("init-summary");
                k.bytes(b);
                (self.table.modules[*m].path.as_str(), k.finish())
            })
            .collect();
        let key = init_key(self.toolchain, &unit.path, &summaries);
        Some((cycles, key))
    }

    /// `InitOrder(F)` (§4.13.10; spec 10 "Order Inside A Cycle"): the
    /// statement order of each module cycle of the unit whose statements
    /// sit in several modules, from the modules' init summaries, or
    /// `top-level-read-before-initialization` where the statements wait on
    /// each other (`module.init.cycle.stuck`). The order is a part of the
    /// package's `graph` entry (`crates/hd_cache/DESIGN.md`, "Graph parts").
    pub(crate) fn init_order(&self, fi: usize) {
        let part = self.init_order_part(fi);
        self.part_done(1 + self.graph_slot(fi), part);
    }

    /// [`Self::init_order`]'s runs as the part's bytes; `None` when it is
    /// blocked or reports a cycle, which every run reports again.
    fn init_order_part(&self, fi: usize) -> Option<Vec<u8>> {
        let Some((cycles, _)) = self.init_inputs(fi) else {
            self.blocked(Stage::InitOrder);
            return None;
        };
        self.computed(Stage::InitOrder);
        let mut out = Vec::new();
        let mut stuck = false;
        for cycle in &cycles {
            match self.cycle_runs(cycle) {
                Ok(runs) => out.push(runs),
                Err(true) => stuck = true,
                Err(false) => return None,
            }
        }
        let bytes = if out.is_empty() {
            Vec::new()
        } else {
            encode_runs(&out)
        };
        let _ = self.init_runs[fi].set(out);
        self.report_lock().ok(Stage::InitOrder);
        // An initialization cycle is reported again by every run.
        (!stuck).then_some(bytes)
    }

    /// The modules module `m` depends on, by index, itself left out: the
    /// module graph's dependency edges, which order initialization
    /// (`module.init.use-graph`).
    pub(crate) fn use_edges(&self, m: usize) -> Vec<usize> {
        self.graph.deps[m].iter().map(|d| d.idx()).collect()
    }

    /// The module cycles of unit `fi` of several modules, any of which has
    /// statements, each in module identity order (`module.init.cycle`): a
    /// statement may read its own module's binding through another
    /// module's function (`module.init.cycle.dependency`). A cycle never
    /// leaves its unit (`module.init.use-graph`), and only a checked
    /// module's summary counts its statements.
    fn unit_cycles(&self, fi: usize) -> Vec<Vec<usize>> {
        let unit = UnitId::from_raw(u32_of(fi));
        let mods = &self.table.units[fi].modules;
        if mods.len() < 2 {
            return Vec::new();
        }
        let mut edges: Vec<Vec<usize>> = vec![Vec::new(); self.table.modules.len()];
        for m in mods {
            edges[m.idx()] = self
                .use_edges(m.idx())
                .into_iter()
                .filter(|w| self.table.modules[*w].unit == unit)
                .collect();
        }
        let starts: Vec<usize> = mods.iter().map(|m| m.idx()).collect();
        let (groups, _) = strongly_connected(&edges, &starts);
        let initializes = |m: usize| match self.check[m].get() {
            Some(Some(c)) => summary_statements(&c.summary) > 0,
            _ => false,
        };
        groups
            .into_iter()
            .filter(|g| g.len() > 1 && g.iter().any(|m| initializes(*m)))
            .map(|mut g| {
                g.sort_stable_by(|a, b| {
                    self.table.modules[*a]
                        .path
                        .cmp(&self.table.modules[*b].path)
                });
                g
            })
            .collect()
    }

    /// Counts a `graph` part this run computed instead of reading.
    fn computed(&self, s: Stage) {
        *lock(&self.counters)
            .parts_computed
            .entry(s.name())
            .or_default() += 1;
    }

    /// The units `Coherence` compares, every one the run builds (a REPL
    /// input's program is its closure, [`Run::builds`]).
    fn coherence_units(&self) -> Vec<UnitId> {
        // A failed REPL input adds no implementation to the session
        // (`cli.repl.panic.declarations`): a later one may repeat it.
        let repl = self.repl_inputs();
        let failed = |f: UnitId| {
            repl.sorted.iter().any(|&(n, m)| {
                self.table.modules[m].unit == f && !repl.visible.iter().any(|(v, _)| *v == n)
            })
        };
        (0..self.table.units.len())
            .map(|f| UnitId::from_raw(u32_of(f)))
            .filter(|f| self.builds(*f) && !failed(*f))
            .collect()
    }

    /// The interfaces of [`Self::coherence_units`] and the key of
    /// `Coherence`'s part of the `graph` entry; `None` while one is not built.
    fn coherence_inputs(&self) -> Option<(Vec<Arc<UnitIface>>, Hash128)> {
        let mut all = Vec::new();
        let mut k = hd_base::StableHasher::new("coh");
        k.hash(self.toolchain);
        for f in self.coherence_units() {
            let i = self.iface_of(f)?;
            k.str(&self.table.units[f.idx()].path);
            k.hash(i.deep_hash);
            k.hash(i.heads_hash);
            all.push(i);
        }
        Some((all, k.finish()))
    }

    /// `Coherence`: the overlaps that no unit's own check finds
    /// (`module.interface.coherence`, `apart` of
    /// `selfhost/src/check/coherence.hd`), a part of the package's `graph`
    /// entry.
    #[inline(never)]
    pub(crate) fn coherence(&self) {
        let part = self.coherence_part();
        self.part_done(0, part);
    }

    /// [`Self::coherence`]'s findings as the part's bytes; `None` when it
    /// is blocked or its findings cannot be cached.
    fn coherence_part(&self) -> Option<Vec<u8>> {
        let inputs = self.coherence_inputs().zip(self.apart_units());
        let Some(((all, _), units)) = inputs else {
            self.blocked(Stage::Coherence);
            return None;
        };
        self.computed(Stage::Coherence);
        let found = self.stage(Stage::Coherence, self.apart(&units))?;
        let by_unit: HashMap<&str, &UnitIface> =
            all.iter().map(|i| (i.unit.as_str(), i.as_ref())).collect();
        let names = self.names();
        // Cost: one scan of the implementations of a unit per finding, each
        // an error.
        let def = |(unit, path): &(String, String)| {
            let mut impls = by_unit.get(unit.as_str())?.items.impls();
            impls.find(|i| names.path(i.def) == *path).map(|i| i.def)
        };
        let found: Option<Vec<_>> = (found.into_iter())
            .map(|o| Some((def(&o.item)?, def(&o.beside)?, o.message)))
            .collect();
        let Some(found) = found else {
            let what = "the overlap check named an implementation that no interface holds";
            let bug = NotImplemented::bug(Stage::Coherence, what);
            self.stage::<()>(Stage::Coherence, Err(bug));
            return None;
        };
        self.say_overlaps(&found);
        if found.is_empty() {
            Some(Vec::new())
        } else {
            encode_overlaps(&found, &all)
        }
    }

    /// The units whose implementations no check of a unit compares with
    /// every other, each with whether the check stage judges its modules
    /// ([`Self::apart`]); `None` while one has no interface. Those are the
    /// units with a row that neither its trait nor its target leads to
    /// (`UnitImpls::arg_impls`, `unowned`) of a trait that another unit has
    /// one of too, and the units of a dependency that this run does not
    /// check. std's own units are judged when std is checked. In order: std,
    /// the packages' units by path, and a session's inputs by number, since a
    /// later implementation is the one at fault.
    fn apart_units(&self) -> Option<Vec<(UnitId, bool)>> {
        let std = self.table.packages.len() - 1;
        let prepared = self.prepared.get();
        let module = |u: UnitId| self.table.units[u.idx()].modules.first();
        let of_std = |u: UnitId| {
            let package = module(u).map(|m| usize::from(self.table.modules[m.idx()].package));
            std > 0 && package == Some(std)
        };
        let kept = self.kept.get();
        let judged = |u: UnitId| {
            let modules = &self.table.units[u.idx()].modules;
            of_std(u)
                || kept.is_some_and(|k| k[u.idx()])
                || prepared.is_some_and(|p| modules.iter().any(|m| p[m.idx()]))
        };
        let mut wanted: HashSet<UnitId> = HashSet::default();
        // By trait: the units with such a row, each once.
        let mut loose: HashMap<DefId, Vec<UnitId>> = HashMap::default();
        for u in self.coherence_units() {
            let impls = self.unit_impls(u)?;
            if !judged(u) && !impls.table.def.is_empty() {
                wanted.insert(u);
            }
            for &row in impls.arg_impls.iter().chain(&impls.unowned) {
                let units = loose.entry(impls.table.trait_[row as usize]).or_default();
                if units.last() != Some(&u) {
                    units.push(u);
                }
            }
        }
        for units in loose.into_values() {
            if units.len() > 1 && !units.iter().all(|u| of_std(*u)) {
                wanted.extend(units);
            }
        }
        let inputs: HashMap<UnitId, u32> = (self.repl_inputs().sorted.iter())
            .map(|&(n, m)| (self.table.modules[m].unit, n))
            .collect();
        let mut units: Vec<_> = wanted.into_iter().map(|u| (u, judged(u))).collect();
        units.sort_stable_by_key(|&(u, _)| {
            let path = self.table.units[u.idx()].path.clone();
            (!of_std(u), inputs.get(&u).copied(), path)
        });
        Some(units)
    }

    /// What the front stage finds in `units`.
    fn apart(&self, units: &[(UnitId, bool)]) -> Result<Vec<selfhost::Overlap>, NotImplemented> {
        let Some(&(first, _)) = units.first() else {
            return Ok(Vec::new());
        };
        let mut instance = self.files.stages.hold(None, None)?;
        let reads = (first.idx(), Reads::Every);
        self.answering(reads, &mut instance, &mut |_, _| {}, |instance, serve| {
            let path = |u: UnitId| self.table.units[u.idx()].path.as_str();
            instance.apart(units.iter().map(|&(u, judged)| (path(u), judged)), serve)
        })
    }

    /// Reports the overlaps `found`: the implementation at fault, the one it
    /// conflicts with, and the message.
    fn say_overlaps(&self, found: &[(DefId, DefId, String)]) {
        let mut d = lock(&self.diags);
        for (item, other, msg) in found {
            d.error(Code::OverlappingImpl, self.item_span(*item, 0), msg);
            d.add_label(self.item_span(*other, 0), "conflicting implementation");
        }
    }

    /// The slot of unit `fi`'s init order among the graph parts after
    /// coherence's.
    fn graph_slot(&self, fi: usize) -> usize {
        self.graph_parts
            .get()
            .and_then(|g| g.units.iter().position(|f| *f == fi))
            .unwrap_or(usize::MAX - 1)
    }

    /// Records graph part `slot`'s bytes; the last part to finish writes
    /// the package's `graph` entry, unless a part has none.
    fn part_done(&self, slot: usize, part: Option<Vec<u8>>) {
        let Some(g) = self.graph_parts.get() else {
            return;
        };
        if let Some(s) = g.slots.get(slot) {
            let _ = s.set(part);
        }
        if g.left.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) != 1 {
            return;
        }
        let _owed = g
            .claimed
            .swap(false, std::sync::atomic::Ordering::AcqRel)
            .then(|| Owed {
                store: self.host.store,
                kind: EntryKind::Graph,
                key: g.key,
            });
        let Some(parts) = g
            .slots
            .iter()
            .map(|s| s.get().cloned().flatten())
            .collect::<Option<Vec<Vec<u8>>>>()
        else {
            return;
        };
        let sections = encode_graph(&parts);
        let sections: Vec<&[u8]> = sections.iter().map(Vec::as_slice).collect();
        self.put(EntryKind::Graph, g.key, &sections);
    }

    /// The package's `graph` entry (`crates/hd_cache/DESIGN.md`, "Graph
    /// parts"), keyed by its parts' keys: coherence's, then each built
    /// unit's init order's. On a hit, applies every part and returns
    /// `true`; on a miss, starts the entry the part tasks fill.
    pub(crate) fn graph_hit(&self, units: &[usize]) -> bool {
        let Some((all, coh)) = self.coherence_inputs() else {
            return false;
        };
        let mut keys = vec![coh];
        for &f in units {
            let Some((_, k)) = self.init_inputs(f) else {
                return false;
            };
            keys.push(k);
        }
        let mut k = hd_base::StableHasher::new("graph");
        k.hash(self.toolchain);
        k.u32(u32_of(keys.len()));
        for x in &keys {
            k.hash(*x);
        }
        let key = k.finish();
        let mut owed = None;
        let hit = self
            .lookup_owed(EntryKind::Graph, key)
            .map_err(|o| owed = Some(o))
            .ok()
            .and_then(|s| {
                let parts = decode_graph(&s, keys.len())?;
                let found = if parts[0].is_empty() {
                    Vec::new()
                } else {
                    decode_overlaps(&parts[0], &all)?
                };
                let runs = parts[1..]
                    .iter()
                    .map(|b| {
                        if b.is_empty() {
                            Some(Vec::new())
                        } else {
                            decode_runs(b)
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((found, runs))
            });
        let Some((found, runs)) = hit else {
            let _ = self.graph_parts.set(GraphParts {
                key,
                units: units.to_vec(),
                slots: (0..keys.len()).map(|_| OnceLock::new()).collect(),
                left: std::sync::atomic::AtomicUsize::new(keys.len()),
                claimed: std::sync::atomic::AtomicBool::new(owed.map(std::mem::forget).is_some()),
            });
            return false;
        };
        self.report_lock().ok(Stage::Coherence);
        self.say_overlaps(&found);
        for (&f, r) in units.iter().zip(runs) {
            let _ = self.init_runs[f].set(r);
            self.report_lock().ok(Stage::InitOrder);
        }
        true
    }
}
