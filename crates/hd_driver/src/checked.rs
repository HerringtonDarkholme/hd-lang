//! `Body(m)` (`crates/hd_tir/DESIGN.md` §4.13.1 "The Check Stage Frame"): what
//! hd's checker gave of a module, whose entry it made, and what the run reads
//! of it beside that entry: the facts of a query and of the linter, and the
//! text of the bodies that it prints.

use hd_base::wire::Reader;
use hd_base::work::{Counter, add};
use hd_base::{FileId, NotImplemented, Span, Stage, stage_log};
use hd_diag::DiagBuf;
use hd_iface::{Lookup, ModOut};

use crate::unit_stage::CheckedModule;
use crate::{Run, lock, positions, tir_view, u32_of};

impl Run<'_> {
    /// What the check of module `m` gave, or `None` where it stopped, which is
    /// reported. A query, the linter and a view of the bodies read the module's
    /// own names, one more job.
    pub(crate) fn check_module(&self, m: usize) -> Option<CheckedModule> {
        let given = match self.given(m).and_then(|given| self.settled(m, given)) {
            Err(e) if !e.bug && !e.out_of_fuel && e.limit.is_none() => {
                lock(&self.unsupported).insert(m, e);
                self.blocked(Stage::Body);
                return None;
            }
            given => self.stage(Stage::Body, given)?,
        };
        self.report_lock().body_ok += given.bodies as usize;
        add(Counter::StageBodies, u64::from(given.bodies));
        stage_log::made(u64::from(given.bodies));
        if self.probing(m)
            && let Some(facts) = &given.facts
        {
            let _ = self.probed.set(facts.members.clone());
            let _ = self.bindings.set(facts.bindings.clone());
        }
        let renders = self.renders_module(m);
        let lints = !given.has_errors && self.lint_runs(m);
        let queried = self.records_uses(m) || self.rechecks_queried(m);
        if (renders || lints || queried)
            && let Some(lowered) = self.lower_module(m, &mut DiagBuf::default())
        {
            if let Some(facts) = &given.facts {
                self.keep_written(m, facts, &lowered);
            }
            self.with_lookup(m, &lowered, |lookup| {
                if renders {
                    self.note_tir(lookup, &given);
                }
                if lints {
                    let of = crate::analysis::Linted {
                        src: self.src(m),
                        names: self.names(),
                        scope: &lowered.scope,
                        lookup,
                        facts: given.facts.as_ref(),
                        blocks: &lowered.blocks,
                        uses: &lowered.uses,
                    };
                    self.lint_module(m, &of);
                }
            });
        }
        Some(given)
    }

    /// `given`, unless the check of module `m` left a question open or found a
    /// bug of itself.
    fn settled(&self, m: usize, given: CheckedModule) -> Result<CheckedModule, NotImplemented> {
        for open in &given.open {
            stage_log::left("check", || open.of.clone(), &open.why);
        }
        // A question of a module with an error may owe itself to that.
        let e = if let Some(open) = given.open.first().filter(|_| !given.has_errors) {
            let (lo, hi) = open.at;
            let file = FileId::from_raw(u32_of(m));
            let what = format!("{}, in `{}`", open.why, open.of);
            NotImplemented::new(Stage::Body, what).at(Span { file, lo, hi })
        } else if let Some(why) = &given.broken {
            let what = format!("the ported `check` stage failed on {why}");
            NotImplemented::bug(Stage::Body, what)
        } else {
            return Ok(given);
        };
        // The module's errors stand beside the stop.
        if let Some(rows) = given.sections.first()
            && let Some(rows) = self.check_rows(m, rows)
        {
            lock(&self.diags).append(&rows);
        }
        Err(e)
    }

    /// Calls `with` with the names that the code of module `m` sees.
    fn with_lookup(&self, m: usize, lowered: &ModOut, with: impl FnOnce(&Lookup<'_>)) {
        // ruled out: the module's units were there when its bodies were
        // asked for.
        let Some(context) = self.check_view(self.module_units(m)) else {
            return;
        };
        let lib = self.with_lib(m).then(|| self.lib_scope()).flatten();
        let own: Vec<_> = (lowered.items.iter())
            .chain(lib.iter().flat_map(|lib| &lib.private))
            .cloned()
            .collect();
        with(&Lookup::new(&own, &context, &self.iface_index));
    }

    /// Keeps the rendered text of each body of the module `given` that the run
    /// asks for.
    fn note_tir(&self, lookup: &Lookup<'_>, given: &CheckedModule) {
        let names = self.names();
        let field_names = |t: hd_types::Ty, k: u32| -> Option<(String, hd_types::Ty)> {
            let (def, types) = names.pool.adt(t)?;
            let hd_iface::ItemData::Struct(fields, _) = &lookup.item(def)?.data else {
                return None;
            };
            let field = fields.get(k as usize)?;
            let args = names.pool.list_items(types);
            let ty = names.pool.subst_owner(field.ty, def, args);
            Some((names.text(field.name).to_owned(), ty))
        };
        let (bodies, frames) = match &given.whole {
            Some([bodies, frames]) => (bodies, frames),
            None => (&given.sections[3], &given.sections[7]),
        };
        let Some((rows, _)) = positions::read_frames(frames) else {
            return;
        };
        let mut r = Reader::new(bodies);
        for row in rows.into_iter().take(r.count()) {
            r.hash();
            let bytes = r.blob();
            // A body with an error has none.
            if let Some((path, ..)) = row
                && !bytes.is_empty()
                && self.renders_tir(&path)
            {
                let text = tir_view::text(&names, bytes, &[], &field_names);
                lock(&self.tir_text).insert(path, text);
            }
        }
    }
}
