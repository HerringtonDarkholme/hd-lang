//! The driver's answers to the optimizer's stage ([`crate::opt_stage`]):
//! what the build knows of a type, an item and a callee, one answer for all
//! of each, and the checked bodies the inliner copies
//! (`selfhost/src/program/items.hd` and `build.hd` read them).
//!
//! Every answer is a function of the program alone, never of a summary the
//! walk is still making, so an instance may keep it. Only whether another
//! instance made a copy yet ([`super::copies`]) is of the moment, and no
//! result depends on that. It states what it read
//! ([`super::own::reads`]), by which a later build knows when to build
//! what used it again.

use super::own::reads::Reads;

use crate::tir::NONE;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, SliceSort as _};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{Ty, TyList};

use super::Env;
use super::opt_stage::Message;

/// One word, a bit for each of `bits` in order.
pub(super) fn flags(bits: &[bool]) -> u32 {
    (bits.iter().enumerate()).fold(0, |all, (k, &on)| all | (u32::from(on) << k))
}

/// Writes whether there is a `value`, and gives it back.
pub(super) fn opt<T>(value: Option<T>, w: &mut Writer) -> Option<T> {
    w.u8(u8::from(value.is_some()));
    value
}

/// A question of a stage (`pkg.program.asker`).
#[derive(Clone, Copy)]
pub(super) struct Question<'a> {
    pub(super) kind: &'a str,
    /// Its tables and words.
    pub(super) bytes: &'a [u8],
}

impl<'a> Question<'a> {
    /// The question that `request` is: its kind, a space and its bytes.
    pub(super) fn read(request: &'a [u8]) -> Option<Self> {
        let at = request.iter().position(|&b| b == b' ')?;
        Some(Self {
            kind: str::from_utf8(&request[..at]).ok()?,
            bytes: &request[at + 1..],
        })
    }
}

impl Env<'_> {
    /// Tables, then item `def`'s row.
    pub(super) fn write_def(&self, def: DefId, w: &mut Message<'_>) {
        let mut tables = self.blank(w);
        let row = tables.def(def);
        w.tell(tables.finish());
        w.u32(row);
    }

    /// Tables, then `ty`'s row.
    pub(super) fn write_ty(&self, ty: Ty, w: &mut Message<'_>) {
        let mut tables = self.blank(w);
        let row = tables.ty(ty);
        w.tell(tables.finish());
        w.u32(row);
    }

    /// Tables, then `args`' row.
    pub(super) fn write_list(&self, args: TyList, w: &mut Message<'_>) {
        let mut tables = self.blank(w);
        let row = tables.list(args);
        w.tell(tables.finish());
        w.u32(row);
    }

    /// Tables, then an instance's item and arguments.
    pub(super) fn write_node(&self, (def, args): (DefId, TyList), w: &mut Message<'_>) {
        let mut tables = self.blank(w);
        let row = tables.def(def);
        let list = tables.list(args);
        w.tell(tables.finish());
        w.u32(row);
        w.u32(list);
    }

    /// Whether `def` has a checked body, then its key, what its reader changes in
    /// it (`pkg.tir.edits`), and its bytes as the store has them.
    fn write_code(&self, def: DefId, w: &mut Message<'_>) {
        let run = self.run;
        let found = run.lazy_body(self.p, def).and_then(|b| {
            let (m, bytes) = b.code()?;
            Some((b, m, bytes, run.code_key(def, b)?))
        });
        let Some((b, m, bytes, key)) = opt(found, w) else {
            return;
        };
        run.count_read(b);
        w.hash(key);
        let instead = run.checked_room_call(def);
        w.u8(u8::from(run.foreign(m))
            | u8::from(instead.is_some()) << 1
            | u8::from(b.step.is_some()) << 2);
        if let Some((from, to)) = instead {
            self.write_def(from, w);
            self.write_def(to, w);
        }
        if let Some(step) = &b.step {
            self.write_def(step.item, w);
            w.u32(step.insts.start);
            w.u32(step.insts.end);
        }
        w.blob(bytes);
    }

    /// The answer to a question of the stage; `None` for one that does not
    /// read, which the stage takes as an answer that does not.
    ///
    /// Cost: the answer's own query and the wire form of what it names. A
    /// kept answer is asked for once in an instance's life.
    pub(super) fn opt_answer(&self, asked: Question<'_>, told: &mut Told) -> Option<Vec<u8>> {
        let r = &mut Reader::new(asked.bytes);
        let t = self.read_told(r, told)?;
        let had = told.types().len();
        let mut w = Message::new(told);
        if self.answer(asked.kind, r, &t, &mut w).is_none() || !r.ok() {
            // The stage reads none of it.
            told.forget(had);
            return None;
        }
        Some(w.stated())
    }

    /// Writes [`Self::opt_answer`]'s words.
    fn answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "start" => self.rows(w, |rows| self.start(rows)),
            // The stored declarations of a module or a unit, by number.
            "section" => w.blob(self.p.items.section(r.u32())?),
            "docs" => self.item_docs(t.def(r.u32())?, w),
            "guards" => {
                let guards = self.returns_guard(t.def(r.u32())?, &mut w.reads);
                w.u8(u8::from(guards));
            }
            // The parameter that every result of the item's checked body is.
            "loan" => {
                let param = self.returned_param(t.def(r.u32())?, &mut w.reads);
                w.u32(param.unwrap_or(NONE));
            }
            "summaries" | "summarized" => self.effect_answer(kind, r, t, w)?,
            "kept_effects" => self.kept_effects(r, w),
            "keep_effects" => self.keep_effects(r, t)?,
            "impls" => self.impls_of(r, t, w)?,
            "plans" => self.plans_of(r, t, w)?,
            "copy" => self.copy_answer(r, t, w)?,
            "copied" => self.copied_answer(r, t, w)?,
            "cycle" => self.cycle_answer(r, t, w)?,
            "body" | "sole_caller" | "constant" => self.body_answer(kind, r, t, w)?,
            _ => return None,
        }
        Some(())
    }

    /// The items that a question names, over one set of tables
    /// (`pkg.program.items.read_raws`), each after what it read,
    /// as [`Self::summaries_answer`] gives them: a stage asks for the
    /// items of many bodies at once, and each body reads its own alone.
    /// `None`, before the answer names a type, for a question that does not
    /// read.
    pub(super) fn items_answer(&self, bytes: &[u8], told: &mut Told) -> Option<Vec<u8>> {
        let r = &mut Reader::new(bytes);
        let t = self.read_told(r, told)?;
        let defs = (0..r.count()).map(|_| t.def(r.u32()));
        let defs = defs.collect::<Option<Vec<_>>>()?;
        if !r.ok() {
            return None;
        }
        let mut w = Message::new(told);
        let mut tables = self.blank(&w);
        let mut out = Writer::default();
        for def in defs {
            let mut reads = Reads::default();
            let mut item = Writer::default();
            self.raw_item(def, &mut tables, &mut item, &mut reads)?;
            out.blob(reads.rows());
            out.bytes.extend(item.bytes);
        }
        w.tell(tables.finish());
        w.bytes.extend(out.bytes);
        Some(w.stated())
    }

    /// One item: a byte of what no declaration says, then the number of the
    /// section that holds its declaration, or for a body with none the item whose parameters its types
    /// use and what it gives where the compiler supplied it; and for want of a
    /// signature, its body's result and parameters.
    fn raw_item(
        &self,
        def: DefId,
        tables: &mut TableWriter<'_>,
        w: &mut Writer,
        reads: &mut Reads,
    ) -> Option<()> {
        use crate::tir::BodyKind;
        let item = self.p.items.get(def);
        let unsigned = item.is_none_or(|row| !row.has_sig());
        let body = unsigned.then(|| self.checked_body(def, reads)).flatten();
        // A declared item's own body is an init, whatever its kind says of
        // the default it may be.
        let typed = body.filter(|body| match body.kind {
            BodyKind::Init => true,
            BodyKind::Default | BodyKind::Fact => item.is_none(),
            _ => false,
        });
        let held = self.run.scenario_hold_target();
        w.u8(u8::try_from(flags(&[
            item.is_some(),
            self.has_body(def),
            unsigned && self.init_suspends(def),
            typed.is_some(),
            held.is_some_and(|(held, _)| held == def),
            typed.is_some_and(|body| body.kind == BodyKind::Default),
        ]))
        .ok()?);
        if item.is_some() {
            w.u32(self.p.items.section_of(def)?);
        }
        let Some(body) = typed else {
            return Some(());
        };
        w.u32(body.ret().map_or(NONE, |t| tables.ty(t)));
        let params: Vec<_> = body.params().collect();
        w.len_of(&params);
        for (_, ty) in params {
            w.u32(tables.ty(ty));
        }
        Some(())
    }

    /// The documentation of `def` and its members
    /// (`pkg.program.build.Build.record`): a count, then each one's path and
    /// its text.
    fn item_docs(&self, def: DefId, w: &mut Message<'_>) {
        w.bytes.extend_from_slice(self.p.items.docs(def));
    }

    /// What the stages found of the instances' effects, which one stage
    /// tells the others (`pkg.program.effects`): the driver reads none of it.
    /// Of an instance with none, where its body is from, for its key.
    fn effect_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let all = self.run.summaries.as_ref()?;
        let node = |r: &mut Reader<'_>| Some((t.def(r.u32())?, t.list(r.u32())?));
        if kind == "summarized" {
            let found = (0..r.count()).map(|_| Some((node(r)?, r.blob().into())));
            all.effects_found(found.collect::<Option<_>>()?);
            return Some(());
        }
        let nodes: Vec<_> = (0..r.count()).map(|_| node(r)).collect::<Option<_>>()?;
        for (node, told) in nodes.iter().zip(all.effects_of(&nodes)) {
            if let Some(told) = opt(told, w) {
                w.blob(&told);
            } else {
                self.write_source(node.0, w);
            }
        }
        Some(())
    }

    /// Tables, then each unit that declares one of the words' definitions
    /// (`pkg.program.choosing.Choosing.read_impls`): its number, the path of
    /// each of its modules, and the numbers of the sections that hold its
    /// declarations. For no words, each unit with an implementation that no
    /// goal's trait or type leads to. Cost: a step for each of their modules,
    /// and for no words, for each module of the program.
    fn impls_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        let mut units = Vec::new();
        let start = r.at_end();
        while !r.at_end() {
            let owner = self.run.owners().owner(&self.run.paths, t.def(r.u32())?);
            units.extend(owner);
        }
        let table = &self.run.table;
        let sections =
            |id: hd_base::UnitId| self.p.items.sections_of(id, &table.units[id.idx()].modules);
        if start {
            let reaches = |id| {
                let mut all = sections(id).into_iter();
                all.any(|number| self.p.items.reaches_out(number))
            };
            units.extend((table.units.iter()).map(|u| u.id).filter(|&id| reaches(id)));
        }
        units.sort_stable_by_key(|u| u.idx());
        units.dedup();
        let names = self.run.names();
        self.rows(w, |rows| {
            rows.count(units.len());
            for id in units {
                rows.count(id.idx());
                let modules = &table.units[id.idx()].modules;
                rows.count(modules.len());
                for module in modules {
                    let path = names.module(&table.modules[module.idx()].path);
                    rows.def(DefId::from_raw(path.raw()));
                }
                rows.column(&sections(id));
            }
            Some(())
        })
    }

    /// Tables, then the plan of each tuple template of the words.
    fn plans_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        let mut plans = Vec::new();
        while !r.at_end() {
            plans.push(self.run.tuple_plan(t.def(r.u32())?));
        }
        self.rows(w, |rows| {
            for plan in &plans {
                rows.plan(plan.as_deref());
            }
        });
        Some(())
    }

    /// The answers an item's checked body gives, from which the stage makes
    /// every other (`pkg.program.made`).
    fn body_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let def = t.def(r.u32())?;
        if kind == "sole_caller" {
            let caller = self.sole_caller(def, &mut w.reads);
            self.write_def(caller.unwrap_or(DefId::NONE), w);
            return Some(());
        }
        if kind == "body" {
            self.read_body(def, &mut w.reads);
            self.write_code(def, w);
            return Some(());
        }
        let init = self.constant_init(def, &mut w.reads);
        self.write_def(init.unwrap_or(DefId::NONE), w);
        Some(())
    }
}
