//! Reads what collection gave: the words `pkg.mono.told` writes
//! (`selfhost/src/mono/told.hd` has the order), and the bodies it made.
//!
//! Cost: the output's size.

use std::sync::Arc;

use hd_base::wire::Reader;
use hd_base::{BuiltinOp, DefId, Hash128, HashMap, InstId, NodeIdx, PathId};
use hd_intern::{PathTable, ShardedInterner};
use hd_tir::ir::{Body, NONE, SourceAt};
use hd_types::wire::{Tables, Told};
use hd_types::{InternPool, Ty, TyList};

use crate::defaults::Value;
use crate::layout::{InstanceTable, Sub};
use crate::{
    BoundaryCodecs, CallTarget, Collected, DefIdOrd, SeqCodec, SlotRecv, TableCodec, Target,
    TargetKind, VTable, VTableId,
};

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
    targets: Vec<CallTarget>,
    /// The bodies the driver gave, by number, and how many collection made
    /// itself, whose words come last.
    held: &'a [Arc<Body>],
    made: usize,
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

    fn key(&mut self) -> Option<Hash128> {
        self.flag().then(|| self.r.hash())
    }

    fn target_row(&mut self) -> Option<CallTarget> {
        let key = self.r.hash();
        let item = self.def()?;
        let args = self.list()?;
        let ret = self.ty()?;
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
            lends: 0,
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

    /// No target, or `N`.
    fn group<const N: usize>(&mut self) -> Option<Option<[CallTarget; N]>> {
        if !self.flag() {
            return Some(None);
        }
        let all: Vec<_> = (0..N).map(|_| self.call()).collect::<Option<_>>()?;
        Some(Some(all.try_into().ok()?))
    }

    fn codecs(&mut self) -> Option<BoundaryCodecs> {
        let mut out = BoundaryCodecs {
            package_encode: self.key(),
            package_decode: self.key(),
            encode: self.key(),
            decode: self.key(),
            handle_ref: self.key(),
            ..BoundaryCodecs::default()
        };
        if self.flag() {
            out.seq = Some(SeqCodec {
                elem: self.ty()?,
                span: self.group()?,
                build: self.group()?,
            });
        }
        if self.flag() {
            let (key, value) = (self.ty()?, self.ty()?);
            let walk = match self.group()? {
                Some(calls) => Some((self.ty()?, self.ty()?, calls)),
                None => None,
            };
            out.table = Some(TableCodec {
                key,
                value,
                walk,
                build: self.group()?,
            });
        }
        Some(out)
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
        let depths = [(); 5].map(|()| self.r.u32());
        let origin = SourceAt {
            item: self.t.def_or_none(self.r.u32())?,
            derived: self.flag(),
            node: NodeIdx::from_raw(self.r.u32()),
        };
        let known = self.all(|w| Some((w.r.u32(), w.r.hash())))?;
        let defaults = self.all(|w| {
            let p = w.r.u32();
            let value = match w.r.u8() {
                0 => Value::Scalar(w.r.u64()),
                _ => Value::Variant(w.r.u32()),
            };
            Some((p, value))
        })?;
        (out.table).take(key, (item, sub, args), depths, origin, known, defaults);
        out.callee_reps.push(self.r.hash());
        let calls = self.all(|w| Some((w.r.u32(), w.target()?)))?;
        out.calls.push(calls.into_iter().collect());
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
        let recv = self.all(|w| {
            Some(if w.flag() {
                SlotRecv::ReadThrough
            } else {
                SlotRecv::Payload
            })
        })?;
        Some(VTable {
            trait_,
            slots,
            recv,
            parents,
            digest,
        })
    }

    fn root(&mut self) -> Option<Option<(DefId, Hash128)>> {
        if !self.flag() {
            return Some(None);
        }
        Some(Some((self.def()?, self.r.hash())))
    }
}

/// The program `r` holds, whose bodies the driver gave are `held`'s by
/// number; `None` when the words do not read.
#[must_use]
pub fn read_collected(
    r: &mut Reader<'_>,
    stores: Stores<'_>,
    told: &mut Told,
    held: &[Arc<Body>],
    all_slots: bool,
) -> Option<Collected> {
    let Stores { pool, paths, syms } = stores;
    let t = Tables::read_told(r, pool, paths, syms, told)?;
    let mut w = Words {
        r,
        t,
        targets: Vec::new(),
        held,
        made: 0,
    };
    w.targets = w.all(Words::target_row)?;
    let mut out = Collected {
        all_slots,
        ..Collected::default()
    };
    for _ in 0..w.r.count() {
        w.instance(&mut out)?;
    }
    out.vtables = w.all(Words::vtable)?;
    out.host_traits = w.all(Words::def)?.into_iter().collect();
    let order = |d: DefId| DefIdOrd(paths.hash(PathId::from_raw(d.raw())), d.raw());
    out.data = w.all(Words::def)?.into_iter().map(order).collect();
    out.dyn_methods = w.all(Words::def)?.into_iter().collect();
    out.host_defaults = (w
        .all(|w| Some(((w.def()?, w.ty()?), w.call()?)))?
        .into_iter())
    .collect();
    out.inits = w.all(|w| Some(w.r.hash()))?;
    out.extra = w.all(|w| Some(w.r.hash()))?;
    out.slot_facts = w.all(|w| Some(w.r.hash()))?;
    let supplied = w.all(|w| Some(((w.def()?, w.ty()?), w.body()?)))?;
    let bodies = w.all(|w| Some((InstId::from_raw(w.r.u32()), w.body()?)))?;
    out.boundary = (w.all(|w| Some((w.ty()?, w.codecs()?)))?.into_iter()).collect();
    out.drop_glue = (w.all(|w| Some((w.ty()?, w.r.hash())))?.into_iter()).collect();
    out.worker = w.root()?;
    out.step = w.root()?;
    out.threads = w.flag();
    let made: Vec<Arc<Body>> = (0..w.made)
        .map(|_| hd_tir::wire::read_told_body(w.r, pool, paths, syms, told).map(Arc::new))
        .collect::<Option<_>>()?;
    let mut bound = HashMap::default();
    for (at, body) in supplied {
        bound.insert(at, body.body(&made)?);
    }
    out.supplied = bound;
    for (id, body) in bodies {
        out.instance_bodies.insert(id, body.body(&made)?);
    }
    Some(out)
}

impl InstanceTable {
    /// Adds the next instance, whose request the collector has checked:
    /// `depths` are its base, its arguments' depth, its item's deepest
    /// closed type, its parent and its chain's length.
    fn take(
        &mut self,
        key: Hash128,
        (item, sub, args): (DefId, Sub, TyList),
        [base, arg_depth, closed, parent, chain]: [u32; 5],
        origin: SourceAt,
        known: Vec<(u32, Hash128)>,
        defaults: Vec<(u32, Value)>,
    ) {
        let id = InstId::from_raw(hd_tir::ir::u32_of(self.item.len()));
        let digest = crate::defaults::digest(&known, &defaults);
        self.index.insert((item, sub, args, digest), id);
        self.item.push(item);
        self.sub.push(sub);
        self.args.push(args);
        self.known.push(known.into());
        self.defaults.push(defaults.into());
        self.base.push(base);
        self.arg_depth.push(arg_depth);
        self.closed_depth.push(closed);
        self.parent.push(InstId::from_raw(parent));
        self.origin.push(origin);
        self.chain.push(chain);
        self.key.push(key);
    }
}
