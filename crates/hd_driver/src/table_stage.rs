//! What a program's link and its emitter ask of the driver beside what its
//! declarations say (#3384): the bodies of the callees (`pkg.emit.asking`),
//! and what the packages say of their hosts (`pkg.tables.cx`).
//!
//! Cost: one answer per distinct question.

use std::cell::RefCell;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, HashMap};
use hd_host_abi::c::Table;
use hd_host_abi::schema::Identity;
use hd_types::wire::{Tables, Told};
use hd_types::{Ty, TyList};

use super::Env;
use super::collect_stage::Given;
use super::opt_answers::unhex;
use super::opt_stage::Message;

/// What a callee's own body says to the emitter: whether it is a function's,
/// its parameters as its locals have them, which is what it counts by, and
/// what it does with those it may take by address ([`hd_tir::Body::taken`]).
pub(super) struct CalleeBody {
    pub(super) function: bool,
    pub(super) params: Vec<Ty>,
    pub(super) taken: Vec<u32>,
}

/// What a job about a link may ask of it.
pub(super) struct OfLink<'a> {
    /// What the body of an instance says to its callers, by its row, where
    /// the job makes units.
    pub(super) callee: Option<&'a dyn Fn(u32) -> Option<CalleeBody>>,
    /// The table of each host trait whose provider is a C library's.
    pub(super) c: &'a HashMap<DefId, Table>,
    pub(super) given: RefCell<Given>,
}

impl Env<'_> {
    /// The answer to `request`, a question of a job about `link`: its
    /// tables, or its units (`pkg.emit.asking`).
    pub(super) fn link_answer(&self, request: &str, told: &mut Told, link: &OfLink<'_>) -> Vec<u8> {
        let of_link = request.starts_with("t_") || request.starts_with("e_");
        if !of_link && !request.starts_with("c_") {
            return self.stated_answer(request, told);
        }
        crate::work::stage_ask();
        // What it says of the link is no read: no kept result holds it.
        let answer = if of_link {
            self.table_answer(request, told, link)
        } else {
            self.collect_answer(request, told, &mut link.given.borrow_mut())
        };
        answer.unwrap_or_default()
    }

    /// The answer to `request`, a question that only a job about a link asks;
    /// `None` for one that does not read.
    fn table_answer(&self, request: &str, told: &mut Told, link: &OfLink<'_>) -> Option<Vec<u8>> {
        let (kind, words) = request.split_once(' ')?;
        let bytes = unhex(words)?;
        let r = &mut Reader::new(&bytes);
        let t = self.read_told(r, told)?;
        let mut w = Message::new(told);
        match kind {
            "e_callees" => {
                let of = link.callee?;
                let mut bodies = Vec::new();
                while !r.at_end() {
                    bodies.push(of(r.u32()));
                }
                self.rows(&mut w, |rows| {
                    for body in &bodies {
                        let Some(body) = body else {
                            rows.words.u8(0);
                            continue;
                        };
                        rows.words.u8(1 + u8::from(body.function));
                        rows.count(body.params.len());
                        body.params.iter().try_for_each(|&t| rows.ty(t))?;
                        rows.count(body.taken.len());
                        body.taken.iter().for_each(|&word| rows.words.u32(word));
                    }
                    Some(())
                })?;
            }
            "t_package" => self.package_of(t.def(r.u32())?, link.c, &mut w),
            "t_lent" => {
                while !r.at_end() {
                    let (item, args) = target(r, &t)?;
                    w.u64(self.program_lent(self.node(item, args)));
                }
            }
            _ => return None,
        }
        r.ok().then(|| w.stated())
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
