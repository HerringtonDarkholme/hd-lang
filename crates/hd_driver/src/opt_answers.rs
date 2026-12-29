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

use crate::tables::{Tables, Told};
use crate::tir::NONE;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, SliceSort as _};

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
        let mut tables = self.run.blank();
        let row = tables.def(def);
        tables.write(w);
        w.u32(row);
    }

    /// Whether `def` has a checked body, then the hash of its bytes, what its
    /// reader changes in it (`pkg.tir.edits`), and the bytes as the store has them.
    fn write_code(&self, def: DefId, w: &mut Message<'_>) {
        let run = self.run;
        let found = run.lazy_body(self.p, def).and_then(|b| {
            let (m, bytes) = b.code()?;
            Some((b, m, bytes))
        });
        let Some((b, m, bytes)) = opt(found, w) else {
            return;
        };
        run.count_read(b);
        w.hash(
            b.tir_hash()
                .unwrap_or_else(|| crate::tir::body::tir_hash(bytes)),
        );
        w.u8(u8::from(run.foreign(m))
            | u8::from(run.checked()) << 1
            | u8::from(b.step.is_some()) << 2);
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
        let t = self.run.tables(r)?;
        let mut w = Message::answer(told);
        self.answer(asked.kind, r, &t, &mut w)?;
        r.ok().then(|| w.stated())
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
            "docs" => w.blob(self.p.items.docs(r.u32())?),
            "guards" => {
                let guards = self.returns_guard(t.def(r.u32())?, &mut w.reads);
                w.u8(u8::from(guards));
            }
            // The parameter that every result of the item's checked body is.
            "loan" => {
                let param = self.returned_param(t.def(r.u32())?, &mut w.reads);
                w.u32(param.unwrap_or(NONE));
            }
            "summaries" | "summarized" => self.effect_answer(kind, r, w)?,
            "kept_effects" => self.kept_effects(r, w),
            "keep_effects" => self.keep_effects(r, w.told)?,
            "impls" => self.impls_of(r, t, w)?,
            "plans" => self.plans_of(r, t, w)?,
            "copy" => self.copy_answer(r, w)?,
            "copied" => self.copied_answer(r, w)?,
            "cycle" => self.cycle_answer(r, w)?,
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
    pub(super) fn items_answer(
        &self,
        kind: &str,
        bytes: &[u8],
        told: &mut Told,
    ) -> Option<Vec<u8>> {
        let r = &mut Reader::new(bytes);
        let t = self.run.tables(r)?;
        let defs = (0..r.count()).map(|_| t.def(r.u32()));
        let defs = defs.collect::<Option<Vec<_>>>()?;
        if !r.ok() {
            return None;
        }
        let mut w = Message::answer(told);
        let mut out = Writer::default();
        for def in defs {
            let mut reads = Reads::default();
            let mut item = Writer::default();
            match kind {
                "item" => self.raw_item(def, &mut item)?,
                _ => self.untyped_item(def, &mut item, &mut reads)?,
            }
            out.blob(reads.rows());
            out.bytes.extend(item.bytes);
        }
        w.bytes.extend(out.bytes);
        Some(w.stated())
    }

    /// One item (`pkg.program.items.read_raws`): a byte of what no declaration
    /// says, then the number of its module's section.
    fn raw_item(&self, def: DefId, w: &mut Writer) -> Option<()> {
        let section = self.p.items.module_section(def);
        let held = self.run.scenario_hold_target();
        let held = held.is_some_and(|(held, _)| held == def);
        let fetched = (self.run.lazy_body(self.p, def))
            .and_then(|b| b.wire.as_ref())
            .is_some_and(|(m, ..)| {
                self.run.fetched[usize::from(self.run.table.modules[*m].package)]
            });
        let bits = [
            section.is_some(),
            self.has_body(def),
            false,
            false,
            held,
            self.entry_root(def),
            fetched,
        ];
        w.u8(u8::try_from(flags(&bits)).ok()?);
        if let Some(number) = section {
            w.u32(number);
        }
        Some(())
    }

    /// One item with no signature: whether it is an init that suspends, and its
    /// body, whose types say what it takes and gives.
    fn untyped_item(&self, def: DefId, w: &mut Writer, reads: &mut Reads) -> Option<()> {
        let body = self.run.lazy_body(self.p, def);
        let code = body.and_then(|body| Some((body, body.code()?.1)));
        let bits = [false, false, self.init_suspends(def), code.is_some()];
        w.u8(u8::try_from(flags(&bits)).ok()?);
        if let Some((body, bytes)) = code {
            self.read_body(def, reads);
            self.run.count_read(body);
            w.blob(bytes);
        }
        Some(())
    }

    /// What the stages found of the instances' effects, which one stage
    /// tells the others (`pkg.program.effects`): the driver reads none of it.
    /// Of an instance with none, where its body is from, for its key.
    fn effect_answer(&self, kind: &str, r: &mut Reader<'_>, w: &mut Message<'_>) -> Option<()> {
        let all = self.run.summaries.as_ref()?;
        let nodes = self.run.learn_nodes(r, w.told)?;
        if kind == "summarized" {
            let found: Vec<_> = nodes.iter().map(|&n| (n, r.blob().into())).collect();
            if r.ok() {
                all.effects_found(found);
            }
            return Some(());
        }
        for (node, told) in nodes.iter().zip(all.effects_of(&nodes)) {
            if let Some(told) = opt(told, w) {
                w.blob(&told);
            } else {
                self.write_source(node.def, w);
            }
        }
        Some(())
    }

    /// Tables, then each unit that declares one of the words' definitions
    /// (`pkg.program.choosing.Choosing.read_units`): its number, the path of
    /// each of its modules, and the numbers of the sections that hold its
    /// declarations. For no words, each unit with an implementation that no
    /// goal's trait or type leads to. Cost: a step for each of their modules,
    /// and for no words, for each module of the program.
    fn impls_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        let mut units = Vec::new();
        let start = r.at_end();
        while !r.at_end() {
            let module = self.run.item_module(t.def(r.u32())?);
            units.extend(module.map(|m| self.run.table.modules[m.idx()].unit));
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
        let names = &self.run.paths;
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

    /// The plan of each tuple template of the words, where it has one, as the
    /// front stage wrote it (`pkg.types.impl_rows`).
    fn plans_of(&self, r: &mut Reader<'_>, t: &Tables, w: &mut Message<'_>) -> Option<()> {
        while !r.at_end() {
            if let Some(plan) = opt(self.run.tuple_plan(t.def(r.u32())?), w) {
                w.blob(&plan);
            }
        }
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

    /// Where item `def`'s checked body is from (`pkg.program.stored.read_source_entry`):
    /// a hash and flags (including `entry_root` even when bodiless).
    pub(crate) fn write_source(&self, def: DefId, w: &mut Writer) {
        let run = self.run;
        let entry = self.entry_root(def);
        let body = run.lazy_body(self.p, def);
        let source = body.and_then(|b| Some((b.wire.as_ref()?, b.tir_hash()?)));
        let Some(((module, entry_bytes, at), hash)) = source else {
            w.u8(u8::from(entry) << 2);
            return;
        };
        let package = usize::from(run.table.modules[*module].package);
        let views = !run.host.render_tir.is_empty();
        let std = package + 1 == run.table.packages.len();
        let bits = [true, std, entry, run.fetched[package], views];
        w.u8(u8::try_from(flags(&bits)).unwrap_or_default());
        w.hash(hash);
        if views {
            let mut shown = hd_base::StableHasher::new("shown-body");
            shown.bytes(entry_bytes.get(at.clone()).unwrap_or_default());
            w.hash(shown.finish());
        }
    }
}
