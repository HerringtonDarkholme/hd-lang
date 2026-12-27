//! Reads what collection gave: the program's file, which later jobs read what
//! they need of (`selfhost/src/mono/file.hd`), then what the driver itself
//! reads of the program (`selfhost/src/mono/told.hd` has the order), and the
//! bodies it made.
//!
//! Cost: the output's size.

use std::sync::Arc;

use hd_base::wire::Reader;
use hd_base::{DefId, InstId, NodeIdx};
use hd_intern::{PathTable, ShardedInterner};
use hd_tir::{Body, NONE, SourceAt};
use hd_types::wire::{Tables, Told};
use hd_types::{InternPool, Ty, TyList};

use crate::layout::Sub;
use crate::{Collected, Providers};

/// The stores the words name things in.
#[derive(Clone, Copy)]
pub struct Stores<'a> {
    pub pool: &'a InternPool,
    pub paths: &'a PathTable,
    pub syms: &'a ShardedInterner,
}

struct Words<'a, 'r, B> {
    r: &'a mut Reader<'r>,
    t: Tables,
    /// The bodies the driver gave, by number, and how many collection made
    /// itself, whose words come last.
    held: &'a [Arc<B>],
    made: usize,
}

/// The bodies that the words name: those written for an item at a
/// type, and an instance's own.
struct Named<B> {
    supplied: Vec<((DefId, Ty), At<B>)>,
    bodies: Vec<(InstId, At<B>)>,
}

/// Where a body named in the words is.
enum At<B> {
    Held(Arc<B>),
    Made(usize),
}

impl<B> At<B> {
    fn body(self, made: &[Arc<B>]) -> Option<Arc<B>> {
        match self {
            At::Held(body) => Some(body),
            At::Made(at) => made.get(at).cloned(),
        }
    }
}

impl<B> Words<'_, '_, B> {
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

    fn body(&mut self) -> Option<At<B>> {
        Some(match self.r.u32() {
            NONE => {
                self.made += 1;
                At::Made(self.made - 1)
            }
            held => At::Held(self.held.get(held as usize)?.clone()),
        })
    }

    fn instance(&mut self, out: &mut Collected<B>) -> Option<()> {
        let key = self.r.hash();
        let item = self.def()?;
        let sub = match self.r.u32() {
            NONE => Sub::Adapter,
            k => Sub::Body(u16::try_from(k).ok()?),
        };
        let args = self.list()?;
        let origin = SourceAt {
            item: self.t.def_or_none(self.r.u32())?,
            derived: self.flag(),
            node: NodeIdx::from_raw(self.r.u32()),
        };
        let t = &mut out.table;
        if self.flag() {
            let id = InstId::from_raw(hd_tir::u32_of(t.len()));
            t.plain.insert((item, sub, args), id);
        }
        t.key.push(key);
        t.item.push(item);
        t.sub.push(sub);
        t.args.push(args);
        t.origin.push(origin);
        Some(())
    }

    /// The program, but the bodies it names, which come later.
    fn program(&mut self, out: &mut Collected<B>) -> Option<Named<B>> {
        self.all(|w| w.instance(out))?;
        out.inits = self.all(|w| Some(w.r.hash()))?;
        out.providers = match self.r.u8() {
            0 => Providers::None,
            1 => Providers::Libraries,
            _ => Providers::Other,
        };
        let supplied = self.all(|w| Some(((w.def()?, w.ty()?), w.body()?)))?;
        let bodies = self.all(|w| Some((w.row(), w.body()?)))?;
        Some(Named { supplied, bodies })
    }
}

/// The program `r` holds, whose bodies the driver gave are `held`'s by
/// number, and how many bodies collection made and owned itself; `None` when the words do not read.
#[must_use]
pub fn read_collected<B: From<Body>>(
    r: &mut Reader<'_>,
    stores: Stores<'_>,
    told: &mut Told,
    held: &[Arc<B>],
) -> Option<(Collected<B>, usize)> {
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
    let made: Vec<Arc<B>> = (0..w.made)
        .map(|_| Body::read_told(r, (pool, paths, syms), told).map(|body| Arc::new(body.into())))
        .collect::<Option<_>>()?;
    for (at, body) in named.supplied {
        out.supplied.insert(at, body.body(&made)?);
    }
    for (id, body) in named.bodies {
        out.instance_bodies.insert(id, body.body(&made)?);
    }
    Some((out, made.len()))
}
