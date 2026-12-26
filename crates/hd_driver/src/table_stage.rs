//! A program's tables in the optimizer's stage (#3384): the vtables its
//! code names, its host's providers and what its packages say of their
//! hosts, made in hd (`selfhost/src/tables/program.hd`). This is the
//! driver's side: the job, the answers `pkg.tables.cx` reads, and the
//! tables, which only the linker written in hd reads.
//!
//! Cost: one answer per distinct question of the job.

use std::cell::RefCell;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, HashMap, Limit, NotImplemented, Stage, StageResult};
use hd_host_abi::c::Table;
use hd_host_abi::schema::Identity;
use hd_mono::ProgramEnv as _;
use hd_types::TyList;
use hd_types::wire::{Tables, Told};
use hd_wasm::ported::{Program, TableAsks};

use super::Env;
use super::collect_stage::Given;
use super::opt_answers::unhex;
use super::opt_stage::{Made, Message, TABLES};

/// What a job's result says after its status (`pkg.tables.program`).
const MADE: u8 = 0;
const BUG: u8 = 1;
const VECTOR: u8 = 2;
const TOO_LARGE: u8 = 3;

impl Env<'_> {
    /// The tables that `asks` asks for, or the one host leaf. `c` holds the
    /// table of each host trait whose provider is a C library's.
    ///
    /// # Errors
    /// A type with no form at a host's boundary or no layout, or a failed
    /// internal check.
    pub(super) fn program_tables(
        &self,
        asks: &TableAsks<'_>,
        c: &HashMap<DefId, Table>,
    ) -> StageResult<Program> {
        let given = RefCell::new(Given::default());
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Emit,
                format!("the `opt` stage did not make a program's tables: {why}"),
            )
        };
        let made = self.talk(
            |w| {
                self.ask_tables(asks, w)
                    .ok_or("a type has no wire form".to_owned())
            },
            &mut |request, notes, told| {
                let of_link = request.starts_with("t_");
                if !of_link && !request.starts_with("c_") {
                    return self.noted_answer(request, notes, told);
                }
                crate::work::stage_ask();
                let mut w = Writer::default();
                // No kept answer is the link's.
                w.u32(hd_tir::ir::NONE);
                let answer = if of_link {
                    self.table_answer(request, told, c)
                } else {
                    self.collect_answer(request, told, &mut given.borrow_mut())
                };
                w.bytes.extend(answer.unwrap_or_default());
                w.bytes
            },
            |r, told| self.read_tables(r, told),
        );
        match made {
            Ok(Made::Done(done)) => done,
            Ok(Made::Refused(why)) | Err(why) => Err(bug(&why)),
        }
    }

    /// Writes the job (`pkg.tables.program.read_asks`); `None` for a type
    /// with no wire form.
    fn ask_tables(&self, asks: &TableAsks<'_>, w: &mut Message<'_>) -> Option<()> {
        w.u8(TABLES);
        self.rows(w, |rows| {
            rows.count(asks.coercions.len());
            for &(table, from) in &asks.coercions {
                rows.count(table.0);
                rows.ty(from)?;
            }
            rows.defs(&asks.roots);
            rows.words.u8(u8::from(asks.step.is_some()));
            if let Some((bytes, answer)) = asks.step {
                rows.ty(bytes)?;
                rows.ty(answer)?;
            }
            rows.count(asks.refs.len());
            for &(key, wrap) in asks.refs {
                rows.ty(key)?;
                rows.words.hash(wrap);
            }
            for set in asks.driven {
                rows.count(set.len());
                for &def in set {
                    rows.def(def);
                }
            }
            rows.count(asks.ready.len());
            for &key in asks.ready {
                rows.words.hash(key);
            }
            rows.def(asks.result);
            rows.words.u8(u8::from(asks.open));
            rows.words.u8(u8::from(asks.steps));
            rows.words.blob(asks.collected);
            Some(())
        })
    }

    /// What a job's result holds (`pkg.tables.program.run`), or why there is
    /// none.
    fn read_tables(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<StageResult<Program>> {
        Some(Err(match r.u8() {
            MADE => {
                let t = self.read_told(r, told)?;
                let types = (0..r.count())
                    .map(|_| t.ty(r.u32()))
                    .collect::<Option<Vec<_>>>()?;
                let bytes = r.blob().to_vec();
                return Program::read(bytes, r.blob(), &types).map(Ok);
            }
            BUG => NotImplemented::bug(Stage::Emit, r.str().to_owned()),
            VECTOR => NotImplemented::new(Stage::Emit, "a `std.simd` vector at the host boundary"),
            TOO_LARGE => NotImplemented::limit(
                Stage::Emit,
                Limit::ValueSize,
                format!(
                    "values of `{}` are too big for the target: one value may take at most {} bytes",
                    r.str(),
                    hd_base::limits::VALUE_SIZE,
                ),
            ),
            _ => return None,
        }))
    }

    /// The answer to `request`, a question that only a table job asks;
    /// `None` for one that does not read.
    fn table_answer(
        &self,
        request: &str,
        told: &mut Told,
        c: &HashMap<DefId, Table>,
    ) -> Option<Vec<u8>> {
        let (kind, words) = request.split_once(' ')?;
        let bytes = unhex(words)?;
        let r = &mut Reader::new(&bytes);
        let t = self.read_told(r, told)?;
        let mut w = Writer::default();
        match kind {
            "t_package" => self.package_of(t.def(r.u32())?, c, &mut w),
            "t_names" => self.names_of(t.def(r.u32())?, &mut w),
            "t_cycle" => {
                let ty = t.ty(r.u32())?;
                let (holding, recursive) = hd_wasm::ported::cycles(&self.run.pool, self, ty);
                w.u8(u8::from(holding));
                w.u8(u8::from(recursive));
            }
            "t_lent" => {
                while !r.at_end() {
                    let (item, args) = target(r, &t)?;
                    w.u64(self.decided_lent_mask(self.node(item, args)));
                }
            }
            _ => return None,
        }
        r.ok().then_some(w.bytes)
    }

    /// What the program's packages say of trait `def`: its identity when it
    /// is a declared host, its identity as any host's supertrait, how a run
    /// selects it, and its C table.
    fn package_of(&self, def: DefId, c: &HashMap<DefId, Table>, w: &mut Writer) {
        let mut identity = |id: Option<Identity>| {
            w.u8(u8::from(id.is_some()));
            if let Some(id) = id {
                w.str(&id.package);
                w.str(&id.version);
                w.str(&id.trait_path);
            }
        };
        identity(self.run.package_host_identity(def));
        identity(self.run.package_trait_identity(def).map(|(_, id)| id));
        texts(&self.run.package_host_selectors(def), w);
        w.blob(&c.get(&def).map_or_else(Vec::new, |table| {
            hd_host_abi::c::encode(std::slice::from_ref(table))
        }));
    }

    /// The names a host's contract gives `def` and its parts.
    fn names_of(&self, def: DefId, w: &mut Writer) {
        w.str(&self.source_type_name(def));
        texts(&self.parameter_names(def).unwrap_or_default(), w);
        texts(&self.data_field_names(def).unwrap_or_default(), w);
        let variants = self.enum_variant_names(def).unwrap_or_default();
        w.len_of(&variants);
        for (name, fields) in &variants {
            w.str(name);
            texts(fields, w);
        }
    }
}

fn target(r: &mut Reader<'_>, t: &Tables) -> Option<(DefId, TyList)> {
    Some((t.def(r.u32())?, t.list(r.u32())?))
}

fn texts(all: &[String], w: &mut Writer) {
    w.len_of(all);
    for text in all {
        w.str(text);
    }
}
