//! `Body(m)` (`crates/hd_tir/DESIGN.md` §4.13.1 "The Check Stage Frame"): what
//! the driver keeps of a module is read from the frame that the check stage
//! gave of it.

use crate::check::init::InputBinding;
use crate::check::ported::{Hosts, Ported, Written};
use hd_base::{FileId, Span, StageResult};
use hd_diag::DiagBuf;
use hd_iface::{Lookup, ModOut};

use crate::{BodyOut, Run, lock, tir_view};

impl Run<'_> {
    /// [`Self::body`] of module `m`, of which the stage gave `given`. Cost: one
    /// decode of each body and of what the module's summary says.
    ///
    /// # Errors
    /// As [`Ported::module`]'s, once the module's errors are reported.
    pub(crate) fn body_given(
        &self,
        m: usize,
        given: &Ported,
        lowered: &ModOut,
    ) -> StageResult<BodyOut> {
        let module = &self.table.modules[m];
        let names = self.names();
        let src = self.src(m);
        let mut diags = DiagBuf::default();
        // The errors of its `tests:` block's uses and headers, which no unit
        // interface reports.
        diags.append(&lowered.test_diags);
        let found = given.module(&names, (&module.path, &src), self.verify_tir, &mut diags);
        self.host_findings(src.file, given.hosts(), &mut diags);
        if self.probing(m)
            && let Some(facts) = given.noted()
        {
            let _ = self.probed.set(facts.members.clone());
            let _ = self.bindings.set(facts.bindings.clone());
        }
        if let Some(facts) = given.noted() {
            self.keep_written(m, facts, lowered);
        }
        let whole = match found {
            Ok(whole) => whole,
            Err(e) => {
                // The module's errors stand beside the stop.
                lock(&self.diags).append(&diags);
                return Err(e);
            }
        };
        let mut bodies = whole.bodies;
        bodies.extend(whole.derived.bodies);
        self.report_lock().body_ok += bodies.len();
        if !whole.regs.is_empty() {
            let _ = self.tests[m].set((whole.cases, whole.regs));
        }
        let renders = bodies.iter().any(|b| self.renders_tir(&names.path(b.item)));
        let lints = !diags.has_errors() && self.lint_runs(m);
        if renders || lints {
            self.with_lookup(m, lowered, |lookup| {
                if renders {
                    self.note_tir(lookup, &bodies);
                }
                if lints {
                    let of = crate::analysis::Linted {
                        src,
                        names,
                        scope: &lowered.scope,
                        lookup,
                        facts: given.noted(),
                        blocks: &lowered.blocks,
                        uses: &lowered.uses,
                    };
                    self.lint_module(m, &of);
                }
            });
        }
        let summary = given.summary();
        // A later REPL input may assign a binding of this one, or of
        // `src/lib.hd` (`cli.repl.package.lib`).
        let shared = self.repl_number(m).is_some() || self.lib_module() == Some(m);
        let span = |(lo, hi): (u32, u32)| Span {
            file: module.file,
            lo,
            hi,
        };
        Ok(BodyOut {
            bodies,
            configured: whole.configured,
            diags,
            derived: whole.derived.items,
            inferred: summary.inferred.clone(),
            constants: (summary.bindings.iter())
                .filter(|b| !b.mutable() && (b.short() || (!shared && !b.written())))
                .map(|b| b.def)
                .collect(),
            passed: summary.passed.clone(),
            flow: summary.flow.clone(),
            dbg: (summary.dbg.iter())
                .map(|&(at, call)| crate::check::DbgRef {
                    span: span(at),
                    call,
                })
                .collect(),
            bindings: if shared {
                (summary.bindings.iter())
                    .map(|b| InputBinding {
                        def: b.def,
                        ty: b.ty,
                        short: b.short(),
                        mutable: b.mutable(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            joint: given.joint().clone(),
            c_tables: given.hosts().c_tables.clone(),
        })
    }

    /// What the stage's check of the module's host capability traits found
    /// beside the module's own errors: reports what is wrong with another
    /// module's traits.
    fn host_findings(&self, file: FileId, hosts: &Hosts, diags: &mut DiagBuf) {
        let span = |at: Option<(u32, u32)>, item, slot| match at {
            Some((lo, hi)) => Span { file, lo, hi },
            None => self.item_span(item, slot),
        };
        for e in &hosts.elsewhere {
            diags.error(e.code, span(e.at, e.item, e.slot), &e.message);
            if let Some((other, at)) = e.beside {
                diags.add_label(span(at, other, 0), "conflicting implementation");
            }
        }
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

    /// Keeps the rendered text of each of `bodies` that the run asks for.
    fn note_tir(&self, lookup: &Lookup<'_>, bodies: &[Written]) {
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
        for b in bodies {
            let path = names.path(b.item);
            // A body with an error has none.
            if self.renders_tir(&path) && !b.bytes.is_empty() {
                let text = tir_view::text(&names, &b.bytes, &[], &field_names);
                lock(&self.tir_text).insert(path, text);
            }
        }
    }
}
