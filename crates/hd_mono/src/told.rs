//! Reads what collection gave: the program's file, which `pkg.mono.told`
//! writes (`selfhost/src/mono/told.hd` has the order) and later jobs read
//! what they need of, what its scans asked for, and the bodies it made.
//!
//! Cost: the output's size.

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{BuiltinOp, DefId, Hash128, InstId, NodeIdx, PathId};
use hd_intern::{PathTable, ShardedInterner};
use hd_tir::ir::{Body, NONE, SourceAt};
use hd_types::wire::{TableWriter, Tables, Told};
use hd_types::{InternPool, Ty, TyList};

use crate::layout::Sub;
use crate::marks::Value;
use crate::{CallTarget, Collected, DefIdOrd, Reached, Target, TargetKind, VTable, VTableId};

/// The stores the words name things in.
#[derive(Clone, Copy)]
pub struct Stores<'a> {
    pub pool: &'a InternPool,
    pub paths: &'a PathTable,
    pub syms: &'a ShardedInterner,
}

struct Words<'a, 'r> {
    pool: &'a InternPool,
    paths: &'a PathTable,
    r: &'a mut Reader<'r>,
    t: Tables,
    targets: Vec<CallTarget>,
    /// The bodies the driver gave, by number, and how many collection made
    /// itself, whose words come last.
    held: &'a [Arc<Body>],
    made: usize,
}

/// The bodies that the program's file names: those written for an item at a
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

    /// Every row of one kind, which stand in their order: where each starts
    /// is for a reader of some of them.
    fn rows(&mut self, mut one: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        let n = self.r.count();
        self.r.skip(4 * (n + 1));
        (0..n).try_for_each(|_| one(self))
    }

    /// The next of the file's parts after its rows, which `read` reads.
    fn part<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.r.skip(4);
        read(self)
    }

    fn target_row(&mut self) -> Option<CallTarget> {
        let key = self.r.hash();
        // Its instance's row, which the key gives.
        self.r.skip(4);
        let item = self.def()?;
        let args = self.list()?;
        let ret = self.ty()?;
        let lends = self.r.u64();
        let kind = match self.r.u8() {
            0 => TargetKind::Instance,
            1 => TargetKind::Intrinsic(self.r.str().to_owned()),
            2 => TargetKind::Builtin {
                self_ty: self.ty()?,
                op: match self.r.u32() {
                    NONE => None,
                    op => Some(BuiltinOp::from_byte(u8::try_from(op).ok()?)?),
                },
            },
            _ => return None,
        };
        Some(CallTarget {
            key,
            item,
            args,
            ret,
            kind,
            lends,
        })
    }

    fn call(&mut self) -> Option<CallTarget> {
        self.targets.get(self.r.u32() as usize).cloned()
    }

    fn target(&mut self) -> Option<Target> {
        Some(match self.r.u8() {
            0 => Target::Call(self.call()?),
            1 => Target::CrossingNumber {
                call: self.call()?,
                number: self.r.u64(),
            },
            2 => Target::Default {
                call: self.call()?,
                bracket: self.flag(),
                owned: self.flag(),
            },
            3 => Target::ConstDefault(self.r.u64()),
            4 => Target::VTable(VTableId(self.r.u32() as usize)),
            5 => Target::Dyn,
            6 => Target::Closure(self.r.hash()),
            7 => Target::KnownClosure(self.r.hash()),
            8 => Target::Dead,
            _ => return None,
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
        let parent = InstId::from_raw(self.r.u32());
        let lent = self.r.u64();
        let origin = SourceAt {
            item: self.t.def_or_none(self.r.u32())?,
            derived: self.flag(),
            node: NodeIdx::from_raw(self.r.u32()),
        };
        let defaults = self.all(|w| {
            let p = w.r.u32();
            let value = match w.r.u8() {
                0 => Value::Scalar(w.r.u64()),
                _ => Value::Variant(w.r.u32()),
            };
            Some((p, value))
        })?;
        let known = self.all(|w| Some((w.r.u32(), w.r.hash())))?;
        let t = &mut out.table;
        if known.is_empty() && defaults.is_empty() {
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
        t.known.push(known.into());
        t.defaults.push(defaults.into());
        out.callee_reps.push(self.r.hash());
        out.slot_facts.push(self.r.hash());
        let calls = self.all(|w| Some((w.r.u32(), w.target()?)))?;
        out.calls.push(calls.into_iter().collect());
        let kept = self.all(|w| Some((w.r.u32(), w.r.u32())))?;
        if !kept.is_empty() {
            let id = InstId::from_raw(hd_tir::ir::u32_of(out.calls.len() - 1));
            out.loans.kept.insert(id, kept);
        }
        out.loans.reached.push(self.all(|w| {
            Some(Reached {
                ty: w.ty()?,
                exclusive: w.flag(),
                dynamic: w.flag(),
            })
        })?);
        let addressed = self.all(|w| Some((w.def()?, w.ty()?)))?;
        out.loans.addressed.push(addressed);
        Some(())
    }

    fn vtable(&mut self) -> Option<VTable> {
        let trait_ = self.def()?;
        let digest = self.r.hash();
        let parents = self.all(|w| Some(VTableId(w.r.u32() as usize)))?;
        let slots = self.all(|w| match w.r.u32() {
            NONE => Some(None),
            row => Some(Some(w.targets.get(row as usize)?.clone())),
        })?;
        // How each slot receives its value is for the tables' stage.
        self.all(|w| Some(w.flag()))?;
        Some(VTable {
            trait_,
            slots,
            parents,
            digest,
        })
    }

    /// What the link reads of the whole program.
    fn link(&mut self, out: &mut Collected) -> Option<()> {
        let pool = self.pool;
        out.all_slots = self.flag();
        out.threads = self.flag();
        out.loans.returned = self.flag();
        // A type is looked up as the backend reads one: with no function
        // type's dependency map.
        for (ty, exclusive) in self.all(|w| Some((w.ty()?, w.flag())))? {
            out.loans.types.insert(ty, exclusive);
            out.loans.types.insert(pool.erase_fn_deps(ty), exclusive);
        }
        if self.flag() {
            let types = self.all(Self::ty)?;
            let read = types.into_iter().flat_map(|t| [t, pool.erase_fn_deps(t)]);
            out.whole.written = Some(Arc::new(read.collect()));
        }
        let mut methods = || Some(self.all(Self::def)?.into_iter().collect());
        out.whole.ready_slots = methods()?;
        out.whole.driven = methods()?;
        out.whole.blocking_driven = methods()?;
        out.whole.drive_only = methods()?;
        // The methods called through a trait value, which the stages read.
        self.all(Self::def)?;
        let table = &out.table;
        let mut keys = || {
            let rows = self.all(|w| table.key.get(w.r.u32() as usize).copied())?;
            Some(rows.into_iter().collect())
        };
        out.whole.cyclic = keys()?;
        out.whole.ready = keys()?;
        // So are the adapters that count a loan and the `Drop` hooks.
        self.all(|w| Some(w.r.u32()))?;
        self.all(|w| {
            w.r.skip(4 + 16 + 4);
            Some(())
        })?;
        out.inits = self.all(|w| Some(w.r.hash()))?;
        out.extra = self.all(|w| Some(w.r.hash()))?;
        Some(())
    }

    /// What the driver alone reads, but the bodies, which come later.
    fn rest(&mut self, out: &mut Collected) -> Option<Named> {
        let paths = self.paths;
        let order = |d: DefId| DefIdOrd(paths.hash(PathId::from_raw(d.raw())), d.raw());
        out.data = self.all(Self::def)?.into_iter().map(order).collect();
        out.loans.written = self.all(Self::def)?.into_iter().collect();
        let supplied = self.all(|w| Some(((w.def()?, w.ty()?), w.body()?)))?;
        let bodies = self.all(|w| Some((InstId::from_raw(w.r.u32()), w.body()?)))?;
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
    reps: Hash128,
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
        self.reps == other.reps
            && (self.closed, self.derived) == (other.closed, other.derived)
            && (&self.reads, &self.defs) == (&other.reads, &other.defs)
            && (&self.types, &self.lists) == (&other.types, &other.lists)
            && self.words == other.words
    }

    /// The one [`Trace::write`] wrote with `t`'s rows; `None` when it does
    /// not read.
    pub fn read(r: &mut Reader<'_>, t: &Tables) -> Option<Self> {
        Some(Self {
            reps: r.hash(),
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
        w.hash(self.reps);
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

/// The program whose file `bytes` are.
fn read_program(
    bytes: &[u8],
    stores: Stores<'_>,
    held: &[Arc<Body>],
) -> Option<(Collected, Named, usize)> {
    let Stores { pool, paths, syms } = stores;
    let r = &mut Reader::new(bytes);
    let t = Tables::read(r, pool, paths, syms)?;
    let mut w = Words {
        pool,
        paths,
        r,
        t,
        targets: Vec::new(),
        held,
        made: 0,
    };
    w.rows(|w| {
        let target = w.target_row()?;
        w.targets.push(target);
        Some(())
    })?;
    let mut out = Collected::default();
    w.rows(|w| w.instance(&mut out))?;
    w.part(|w| w.link(&mut out))?;
    out.vtables = w.part(|w| w.all(Words::vtable))?;
    // What the program's host may call is for the tables' stage.
    w.r.blob();
    let named = w.part(|w| w.rest(&mut out))?;
    let made = w.made;
    (r.ok() && r.at_end()).then_some((out, named, made))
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
    let file = r.blob();
    let (mut out, named, made) = read_program(file, stores, held)?;
    out.file = file.to_vec();
    let t = Tables::read_told(r, pool, paths, syms, told)?;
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
