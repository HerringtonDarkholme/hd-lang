//! The link of a program: one linear-memory module from collection's output
//! and the owned bodies of its instances, the store of emitted units it reads
//! and fills, and what a REPL session keeps of it.

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, Stage, StageResult};
use hd_cache::EntryKind;
use hd_types::{Ty, TyList};

use super::{
    CacheSection, CollectOut, Env, Goal, HostTargets, ProgramTables, Run, Session, lock, own,
    selfhost, work,
};

impl<'a> Run<'a> {
    /// `link`: one linear-memory module
    /// from collection's output and every instance's TIR body.
    pub(super) fn link(&self) {
        let Some(p) = self.program.get() else {
            return;
        };
        // A link of a session, a mapped build or a fixture is not stored.
        let stored = !self.map_instructions
            && self.session.is_none()
            && !matches!(self.goal, Goal::Fixture { .. });
        if let Some(chunks) = self.chunk_collects.get() {
            // Each chunk links its own copy of the code its cases share, from
            // the owned bodies the run holds once; the chunks link at once.
            let built = hd_sched::par_map(chunks, |c| self.link_program(p, c));
            let Some(wasm) = built.into_iter().collect::<Option<Vec<Vec<u8>>>>() else {
                return;
            };
            let cases = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
            let manifest: Vec<u8> = cases.iter().flat_map(|n| n.to_le_bytes()).collect();
            let mut sections: Vec<&[u8]> = vec![&manifest];
            sections.extend(wasm.iter().map(Vec::as_slice));
            if let Some(c) = chunks.first() {
                self.put(EntryKind::Link, c.prog_key, &sections);
            }
            let _ = self.chunk_wasm.set(wasm);
            return;
        }
        let Some(c) = self.collect.get() else {
            return;
        };
        let Some(wasm) = self.link_program(p, c) else {
            return;
        };
        if stored {
            // A test program that may split leads with its chunks' case
            // counts: none for one program.
            let sections: &[&[u8]] = if self.test_chunks.is_some() {
                &[&[], &wasm]
            } else {
                &[&wasm]
            };
            self.put(EntryKind::Link, c.prog_key, sections);
        }
        let _ = self.wasm.set(wasm);
    }

    /// A stored link `sections` ([`Self::link`]) as this run's program or
    /// chunks; false when they do not decode, and the program is linked.
    pub(super) fn linked(&self, sections: &[CacheSection]) -> bool {
        if self.test_chunks.is_none() {
            let Some(w) = sections.first() else {
                return false;
            };
            let _ = self.wasm.set(w.to_vec());
            return true;
        }
        let Some((manifest, wasm)) = sections.split_first() else {
            return false;
        };
        let (counts, rest) = manifest.as_chunks::<4>();
        if !rest.is_empty() || (counts.is_empty() && wasm.len() != 1) {
            return false;
        }
        if counts.is_empty() {
            let _ = self.wasm.set(wasm[0].to_vec());
            return true;
        }
        if counts.len() != wasm.len() {
            return false;
        }
        let _ = self
            .chunk_cases
            .set(counts.iter().map(|c| u32::from_le_bytes(*c)).collect());
        let _ = self
            .chunk_wasm
            .set(wasm.iter().map(|w| w.to_vec()).collect());
        true
    }

    /// The program `c` links to, or `None` once a stop is reported. `whole`
    /// runs the whole-program ownership pass over its instances first; a
    /// chunk's ran over the whole test program's ([`Self::split_tests`]).
    fn link_program(&self, p: &ProgramTables, c: &CollectOut) -> Option<Vec<u8>> {
        self.with_env(p, |env| {
            let names = self.names();
            let path = |d: DefId| names.path(d);
            let body = |id| self.collected_body(p, &c.collected, id);
            let c_tables = self.c_link_tables();
            // The contract of the engine is that of the values which the host
            // gives the entry. A returned handle and an unused declaration are
            // none. No work for fixed targets or host-free packages.
            let features = if self.host_contract_key.is_some()
                && self.features != HostTargets::fixed(self.features.default)
            {
                self.features
                    .for_module(c.collected.traits.iter().filter_map(|&def| {
                        self.host_index.get(&self.package_trait_path(def)?)?;
                        Some(c_tables.contains_key(&def))
                    }))
            } else {
                self.features.default
            };
            let link_units = self.link_units(p, env, &body);
            let link_syms = self.paths.symbols();
            let ported = selfhost::Emit {
                env,
                c_tables: &c_tables,
                pool: &self.pool,
                paths: &self.paths,
                syms: &link_syms,
            };
            let input = hd_wasm::Input {
                pool: &self.pool,
                span: &|at| env.source_span(at),
                shim_items: (self.known.retain_value, self.known.release_value),
                path: &path,
                collected: &c.collected,
                order: &c.order,
                body: &body,
                result: self.known.result,
                roots: c.starts.roots(),
                held: self.scenario_hold(p),
                runs: !matches!(self.goal, Goal::Fixture { .. }),
                inputs: self.repl_inputs.joined,
                gates: self.gates,
                checked: self.checked(),
                report: self.report(),
                features,
                units: link_units.as_ref().map(|u| u as &dyn hd_wasm::UnitStore),
                ported: &ported,
            };
            #[cfg(feature = "testing")]
            {
                let t = &c.collected.table;
                let bodies = || {
                    c.order
                        .iter()
                        .filter_map(|&id| match t.sub[id.idx()] {
                            hd_mono::Sub::Body(sub) => {
                                Some((format!("{}#{sub}", path(t.item[id.idx()])), body(id)?))
                            }
                            hd_mono::Sub::Adapter => None,
                        })
                        .collect()
                };
                own::test_hooks::observe_prices(env, bodies);
            }
            // A session's build always links: a REPL input over earlier
            // modules imports them.
            let base = hd_wasm::Session::default();
            let linked = self.session.map(|s| s.linked.as_ref().unwrap_or(&base));
            work::emission();
            let built = if let Some(previous) = linked {
                let built = if previous.is_empty() {
                    hd_wasm::build_session_base(&input, self.map_instructions)
                } else {
                    hd_wasm::build_session_extension(&input, previous, self.map_instructions)
                };
                built.map(|(mapped, linked)| {
                    // With the entries of the inputs it built, so the next
                    // input's build reads them instead of building them
                    // again (`Run::read_kept`).
                    let mut inputs = std::mem::take(&mut *lock(&self.input_entries));
                    let (names, impls) = self.session_names(&mut inputs);
                    let _ = self.session_added.set(Session {
                        linked: Some(linked),
                        inputs,
                        names,
                        impls,
                    });
                    if self.map_instructions {
                        let _ = self.instruction_origins.set(mapped.functions);
                    }
                    mapped.wasm
                })
            } else if self.map_instructions {
                hd_wasm::build_with_origins(&input).map(|mapped| {
                    let _ = self.instruction_origins.set(mapped.functions);
                    mapped.wasm
                })
            } else {
                hd_wasm::build(&input)
            };
            self.stage(Stage::Link, built)
        })
    }

    /// The unit store a link of this run reads and fills. A release
    /// unit's emission reads callee summaries (what each lends, the
    /// return-loan layouts, `call_writes`), which it records with their
    /// answers (#2826). None for a REPL session, a fixture, and a build of
    /// std itself, whose std is not the toolchain's.
    fn link_units<'r, 'b>(
        &'r self,
        p: &'r ProgramTables,
        env: &'r Env<'r>,
        body: &'b (dyn Fn(hd_base::InstId) -> Option<&'b hd_tir::Body> + Sync),
    ) -> Option<LinkUnits<'r, 'a, 'b>> {
        if self.session.is_some()
            || self.package == "std"
            || matches!(self.goal, Goal::Fixture { .. })
        {
            return None;
        }
        let mut k = hd_base::StableHasher::new("emit-unit-run-v3");
        self.hash_run_settings(&mut k);
        Some(LinkUnits {
            run: self,
            p,
            env,
            body,
            fingerprint: k.finish(),
        })
    }
}

/// The store of emitted units (#2423, `crates/hd_wasm/DESIGN.md` §23.41),
/// over this run's store: entry kind `unit`, sections the reads, the
/// types (`hd_types::wire` tables, as a TIR body's), the unit and what it
/// read of other bodies (`own::reads`).
struct LinkUnits<'r, 'a, 'b> {
    run: &'r Run<'a>,
    p: &'r ProgramTables,
    env: &'r Env<'r>,
    body: &'b (dyn Fn(hd_base::InstId) -> Option<&'b hd_tir::Body> + Sync),
    fingerprint: Hash128,
}

impl LinkUnits<'_, '_, '_> {
    /// The types a stored section names, as `hd_types::wire` tables then
    /// a row per type; `known` are those the key pins
    /// ([`hd_wasm::UnitStore::get`]).
    fn read_tys(&self, section: &[u8], known: &[Ty]) -> Option<Vec<Ty>> {
        let r = self.run;
        let mut rd = Reader::new(section);
        let tables =
            hd_types::wire::Tables::read_knowing(&mut rd, &r.pool, &r.paths, &r.syms, known)?;
        let n = rd.count();
        let tys = (0..n)
            .map(|_| tables.ty(rd.u32()))
            .collect::<Option<Vec<_>>>()?;
        (rd.ok() && rd.at_end()).then_some(tys)
    }

    /// [`LinkUnits::read_tys`]'s section of `tys`; `None` when one has no
    /// wire form.
    fn write_tys(&self, tys: &[Ty], known: &[Ty]) -> Option<Vec<u8>> {
        let r = self.run;
        let mut t = hd_types::wire::TableWriter::new(&r.pool, &r.paths, &r.syms).knowing(known);
        // ruled out: a refusal. A unit's types are its shim requests',
        // laid out already, and a loan fact's are its body's layouts, so
        // each has a wire form, as a body's do.
        let rows = tys
            .iter()
            .map(|&ty| t.ty(ty))
            .collect::<StageResult<Vec<u32>>>()
            .ok()?;
        let mut w = Writer::default();
        t.write(&mut w);
        w.len_of(&rows);
        for &row in &rows {
            w.u32(row);
        }
        Some(w.bytes)
    }
}

impl hd_wasm::UnitStore for LinkUnits<'_, '_, '_> {
    fn fingerprint(&self) -> Hash128 {
        self.fingerprint
    }
    /// An owned form's comes with the bytes the store holds or was given
    /// (`own::Named`); a body the link changed or generated is encoded.
    fn body_hash(
        &self,
        id: hd_base::InstId,
        instance_args: TyList,
    ) -> Option<(Hash128, Vec<DefId>)> {
        let r = self.run;
        let body = (self.body)(id)?;
        let encoded = |args| {
            let (bytes, paths) = body.stored(r.tables(), r.pool.list_items(args)).ok()?;
            let defs = paths.iter().map(|p| DefId::from_raw(p.raw())).collect();
            Some((hd_tir::body::tir_hash(&bytes), defs))
        };
        let at = std::ptr::from_ref(body).addr();
        let wired = (self.p.wires.read(at as u64))
            .get(&at)
            .map(|w| ((w.named.0, w.named.1.to_vec()), w.named.2));
        let Some((wired, args)) = wired else {
            return encoded(r.fingerprint_args(instance_args));
        };
        debug_assert!(
            encoded(args).as_ref() == Some(&wired),
            "an owned form's stored hash is not its encoding's"
        );
        Some(wired)
    }
    fn type_content(&self, t: Ty) -> Option<Hash128> {
        self.run.type_content(t)
    }
    fn decls(&self, defs: &[DefId], tys: &[Ty]) -> Hash128 {
        self.run.decls(self.p).of(&self.run.names(), defs, tys)
    }
    fn get(&self, key: Hash128, known: &[Ty]) -> Option<hd_wasm::StoredUnit> {
        let sections = self.run.lookup(EntryKind::Unit, key)?;
        let [reads, tys, bytes, summaries] = &sections[..] else {
            return None;
        };
        let reads = reads
            .as_chunks::<32>()
            .0
            .iter()
            .map(|row| {
                let k = u128::from_le_bytes(row[..16].try_into().ok()?);
                let c = u128::from_le_bytes(row[16..].try_into().ok()?);
                Some((Hash128(k), Hash128(c)))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(hd_wasm::StoredUnit {
            reads,
            tys: self.read_tys(tys, known)?,
            bytes: bytes.to_vec(),
            summaries: summaries.to_vec(),
        })
    }
    fn put(&self, key: Hash128, unit: &hd_wasm::StoredUnit, known: &[Ty]) {
        let Some(tys) = self.write_tys(&unit.tys, known) else {
            return;
        };
        let reads: Vec<u8> = unit
            .reads
            .iter()
            .flat_map(|(k, c)| [k.0.to_le_bytes(), c.0.to_le_bytes()])
            .flatten()
            .collect();
        let sections: [&[u8]; 4] = [&reads, &tys, &unit.bytes, &unit.summaries];
        self.run.put(EntryKind::Unit, key, &sections);
    }
    fn reads(&self, stated: &[u8], bodies: &[DefId]) -> Option<Vec<u8>> {
        let mut reads = own::reads::Reads::of(stated);
        for &def in bodies {
            self.env.read_body(def, &mut reads);
        }
        self.run.kept_reads(&reads)
    }
    fn unchanged(&self, reads: &[u8]) -> bool {
        self.env.unchanged_reads(reads)
    }
    fn verify(&self) -> bool {
        self.run.verifies_cache_hits()
    }
    fn report(&self, emitted: Vec<String>, reused: usize) {
        // A split test program's chunks each report theirs.
        let mut c = lock(&self.run.counters);
        c.units_emitted.extend(emitted);
        c.units_reused += reused;
        c.decl_rows = c.decl_rows.max(self.p.decls.get().map_or(0, |d| d.rows));
    }
}
