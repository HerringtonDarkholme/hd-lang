//! Reads what collection gave: the program's file, which later jobs read what
//! they need of (`selfhost/src/mono/file.hd`), then what the driver itself
//! reads of the program (`selfhost/src/mono/told.hd` has the order), what its
//! scans asked for, and the bodies it made.
//!
//! Cost: the output's size.

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, InstId, NodeIdx};
use hd_intern::{PathTable, ShardedInterner};
use hd_tir::ir::{Body, NONE, SourceAt};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{InternPool, Ty, TyList};

use crate::layout::Sub;
use crate::{CallTarget, Collected, Unit, VTable};

/// The stores the words name things in.
#[derive(Clone, Copy)]
pub struct Stores<'a> {
    pub pool: &'a InternPool,
    pub paths: &'a PathTable,
    pub syms: &'a ShardedInterner,
}

struct Words<'a, 'r> {
    r: &'a mut Reader<'r>,
    t: Tables,
    /// The bodies the driver gave, by number, and how many collection made
    /// itself, whose words come last.
    held: &'a [Arc<Body>],
    made: usize,
}

/// The bodies that the words name: those written for an item at a
/// type, and an instance's own.
struct Named {
    supplied: Vec<((DefId, Ty), At)>,
    bodies: Vec<(InstId, At)>,
}

/// Where a body named in the words is.
enum At {
    Held(Arc<Body>),
    Made(usize),
}

impl At {
    fn body(self, made: &[Arc<Body>]) -> Option<Arc<Body>> {
        match self {
            At::Held(body) => Some(body),
            At::Made(at) => made.get(at).cloned(),
        }
    }
}

impl Words<'_, '_> {
    fn def(&mut self) -> Option<DefId> {
        self.t.def(self.r.u32())
    }

    fn ty(&mut self) -> Option<Ty> {
        self.t.ty(self.r.u32())
    }

    fn list(&mut self) -> Option<TyList> {
        self.t.list(self.r.u32())
    }

    fn flag(&mut self) -> bool {
        self.r.u8() != 0
    }

    fn all<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.r.count();
        (0..n).map(|_| one(self)).collect()
    }

    fn row(&mut self) -> InstId {
        InstId::from_raw(self.r.u32())
    }

    fn target(&mut self) -> Option<CallTarget> {
        let callee = self.row();
        let lends = self.r.u64();
        Some(CallTarget {
            callee,
            item: self.def()?,
            args: self.list()?,
            ret: self.ty()?,
            self_ty: match self.r.u32() {
                NONE => None,
                row => Some(self.t.ty(row)?),
            },
            lends,
        })
    }

    /// Reads into `to` what `read` does, when the words say it is there.
    fn maybe<T>(
        &mut self,
        to: &mut Option<T>,
        read: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<()> {
        if self.flag() {
            *to = Some(read(self)?);
        }
        Some(())
    }

    fn body(&mut self) -> Option<At> {
        Some(match self.r.u32() {
            NONE => {
                self.made += 1;
                At::Made(self.made - 1)
            }
            held => At::Held(self.held.get(held as usize)?.clone()),
        })
    }

    fn instance(&mut self, out: &mut Collected) -> Option<()> {
        let key = self.r.hash();
        let item = self.def()?;
        let sub = match self.r.u32() {
            NONE => Sub::Adapter,
            k => Sub::Body(u16::try_from(k).ok()?),
        };
        let args = self.list()?;
        let parent = self.row();
        let lent = self.r.u64();
        let origin = SourceAt {
            item: self.t.def_or_none(self.r.u32())?,
            derived: self.flag(),
            node: NodeIdx::from_raw(self.r.u32()),
        };
        let t = &mut out.table;
        if self.flag() {
            let id = InstId::from_raw(hd_tir::ir::u32_of(t.len()));
            t.plain.insert((item, sub, args), id);
        }
        t.key.push(key);
        t.item.push(item);
        t.sub.push(sub);
        t.args.push(args);
        t.lent.push(lent);
        t.parent.push(parent);
        t.origin.push(origin);
        out.units.push(Unit {
            reached: self.all(Self::ty)?,
            ..Unit::default()
        });
        out.addressed.push(self.all(|w| Some((w.def()?, w.ty()?)))?);
        Some(())
    }

    /// The program, but the bodies it names, which come later.
    fn program(&mut self, out: &mut Collected) -> Option<Named> {
        out.targets = self.all(Self::target)?;
        self.all(|w| w.instance(out))?;
        let mut units = Reader::new(self.r.blob());
        for unit in &mut out.units {
            unit.digest = units.hash();
            unit.targets = column(&mut units, Some)?;
            unit.closures = column(&mut units, |row| Some(InstId::from_raw(row)))?;
            let places = column(&mut units, Some)?;
            unit.vtables = places
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&p| p.into())
                .collect();
        }
        if !units.ok() || !units.at_end() {
            return None;
        }
        out.all_slots = self.flag();
        out.threads = self.flag();
        out.link = self.r.hash();
        out.ready = self.all(|w| Some(w.row()))?;
        out.inits = self.all(|w| Some(w.r.hash()))?;
        out.extra = self.all(|w| Some(w.r.hash()))?;
        out.vtables = self.all(|w| {
            Some(VTable {
                parents: w.all(|w| Some(w.r.u32()))?,
                slots: w.all(|w| Some(w.row()))?,
            })
        })?;
        out.written = self.all(Self::def)?.into_iter().collect();
        let supplied = self.all(|w| Some(((w.def()?, w.ty()?), w.body()?)))?;
        let bodies = self.all(|w| Some((w.row(), w.body()?)))?;
        self.maybe(&mut out.worker, Self::root)?;
        self.maybe(&mut out.step, Self::root)?;
        Some(Named { supplied, bodies })
    }

    fn root(&mut self) -> Option<(DefId, Hash128)> {
        Some((self.def()?, self.r.hash()))
    }
}

/// What collection's scan of one instance's sub-body asked for, in order,
/// which the scan of a later build asks for in its place
/// (`selfhost/src/mono/trace.hd`): only the stage reads the words.
#[derive(Clone, Debug)]
pub struct Trace {
    closed: u32,
    derived: bool,
    /// The items whose own bodies the scan read.
    pub reads: Vec<DefId>,
    defs: Vec<DefId>,
    types: Vec<Ty>,
    lists: Vec<TyList>,
    words: Vec<u32>,
    /// The syntax nodes a report names the requests by, as the scanned
    /// body has them.
    nodes: Vec<u32>,
}

impl Trace {
    /// Whether both ask for the same. A body moved in its file has other
    /// nodes, and its stored owned form keeps the old ones too, so they do
    /// not count.
    #[must_use]
    pub fn asks_as(&self, other: &Self) -> bool {
        (self.closed, self.derived) == (other.closed, other.derived)
            && (&self.reads, &self.defs) == (&other.reads, &other.defs)
            && (&self.types, &self.lists) == (&other.types, &other.lists)
            && self.words == other.words
    }

    /// The one [`Trace::write`] wrote with `t`'s rows; `None` when it does
    /// not read.
    pub fn read(r: &mut Reader<'_>, t: &Tables) -> Option<Self> {
        Some(Self {
            closed: r.u32(),
            derived: r.u8() != 0,
            reads: column(r, |row| t.def(row))?,
            defs: column(r, |row| t.def(row))?,
            types: column(r, |row| t.ty(row))?,
            lists: column(r, |row| t.list(row))?,
            words: column(r, Some)?,
            nodes: column(r, Some)?,
        })
    }

    /// `None` when a type has no wire form.
    pub fn write(&self, t: &mut TableWriter<'_>, w: &mut Writer) -> Option<()> {
        w.u32(self.closed);
        w.u8(u8::from(self.derived));
        for defs in [&self.reads, &self.defs] {
            w.len_of(defs);
            for &def in defs {
                w.u32(t.def(def));
            }
        }
        w.len_of(&self.types);
        for &ty in &self.types {
            w.u32(t.ty(ty).ok()?);
        }
        w.len_of(&self.lists);
        for &list in &self.lists {
            w.u32(t.list(list).ok()?);
        }
        for words in [&self.words, &self.nodes] {
            w.len_of(words);
            for &word in words {
                w.u32(word);
            }
        }
        Some(())
    }
}

fn column<T>(r: &mut Reader<'_>, one: impl Fn(u32) -> Option<T>) -> Option<Vec<T>> {
    (0..r.count()).map(|_| one(r.u32())).collect()
}

/// What a collection gave.
pub struct Given {
    pub program: Collected,
    /// How many bodies it made and owned itself.
    pub made: usize,
    /// What its scans asked for, for those a later build can ask for again.
    pub traces: Vec<(InstId, Trace)>,
}

/// The program `r` holds, whose bodies the driver gave are `held`'s by
/// number; `None` when the words do not read.
#[must_use]
pub fn read_collected(
    r: &mut Reader<'_>,
    stores: Stores<'_>,
    told: &mut Told,
    held: &[Arc<Body>],
) -> Option<Given> {
    let Stores { pool, paths, syms } = stores;
    let mut out = Collected {
        file: r.blob().to_vec(),
        ..Collected::default()
    };
    let t = Tables::read_told(r, pool, paths, syms, told)?;
    let mut w = Words {
        r,
        t,
        held,
        made: 0,
    };
    let named = w.program(&mut out)?;
    let Words { t, made, .. } = w;
    let traces = (0..r.count())
        .map(|_| Some((InstId::from_raw(r.u32()), Trace::read(r, &t)?)))
        .collect::<Option<_>>()?;
    let made: Vec<Arc<Body>> = (0..made)
        .map(|_| hd_tir::wire::read_told_body(r, pool, paths, syms, told).map(Arc::new))
        .collect::<Option<_>>()?;
    for (at, body) in named.supplied {
        out.supplied.insert(at, body.body(&made)?);
    }
    for (id, body) in named.bodies {
        out.instance_bodies.insert(id, body.body(&made)?);
    }
    Some(Given {
        program: out,
        made: made.len(),
        traces,
    })
}
