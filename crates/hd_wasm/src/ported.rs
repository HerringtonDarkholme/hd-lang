//! The emitter's side of a ported emit stage (#3384, `hd_driver::selfhost`):
//! what a link gives an emitter written in hd, and the stored units
//! ([`crate::module::wire`]) that come back.
//!
//! A link asks once, for all its instances ([`Link`]): their settled TIR
//! bodies (`hd_tir::wire`), what the program answers about their types
//! (`hd_layout::rows`), each call's target, and the link's facts. The
//! answer is one unit per instance, in the form the unit store keeps, or a
//! refusal; the Rust emitter makes each unit the ported one refused, so
//! the port can start with one kind of function. Both cross as one blob
//! ([`Link::encode`], [`read_units`]), so no call crosses per function.
//!
//! Prior art: rustc's codegen units cross to a separate `lto` or Cranelift
//! worker as serialized work products, and a distributed `ThinLTO` backend
//! gets one bitcode module plus the summary index of what it imports. As
//! there, the request holds each instance's body and only facts about its
//! callees. hd differs in one way: the facts of every callee are in one
//! table of the link, not repeated per unit.
//!
//! cost: O(the distinct bodies' TIR, the types they name, and one row per
//! call); decoding the answer is O(the units' bytes).

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, InstId, NotImplemented, Stage, StageResult};
use hd_intern::{PathTable, ShardedInterner};
use hd_layout::rows::Row;
use hd_mono::{Sub, Target, TargetKind};
use hd_tir::ir::{Body, PlaceRoot, Proj, Tag};
use hd_tir::own::boundary::{Boundary, Entry};
use hd_types::wire::{TableWriter, Tables};
use hd_types::{AdtId, InternPool, Ty, TyData};

use crate::module::wire::{Out, Wire};
use crate::module::{Address, Module};
use crate::{Input, Reads as _};

/// The version of [`Link::encode`]'s form, which the port checks.
pub const VERSION: u32 = 4;

/// The bits of a link's options word.
pub mod options {
    pub const WASM64: u32 = 1;
    pub const RELEASE: u32 = 1 << 1;
    pub const OPTIMIZED: u32 = 1 << 2;
    pub const CHECKED: u32 = 1 << 3;
    pub const THREADS: u32 = 1 << 4;
    pub const PROMOTE_ARGS: u32 = 1 << 5;
    pub const MUL_DIVIDE: u32 = 1 << 6;
    pub const OPEN_WORLD: u32 = 1 << 7;
    pub const WIDE_ARITHMETIC: u32 = 1 << 8;
}

/// The bits of an instance's or a callee's flags word.
pub mod flags {
    /// A function value's adapter: it has no body.
    pub const ADAPTER: u32 = 1;
    pub const SUSPENDS: u32 = 1 << 1;
    /// An entry root, and one a scenario holds.
    pub const ROOT: u32 = 1 << 2;
    pub const HELD: u32 = 1 << 3;
    /// A flag method on a call cycle.
    pub const COINDUCTIVE: u32 = 1 << 4;
    /// A suspending instance that completes at once.
    pub const READY: u32 = 1 << 5;
    /// It takes a context for its open row.
    pub const ROW_PARAMS: u32 = 1 << 6;
    /// It takes or gives a value by address.
    pub const INDIRECT: u32 = 1 << 7;
    /// It keeps a pointer loan or checks an access.
    pub const LOANS: u32 = 1 << 8;
    /// A module initializer.
    pub const INIT: u32 = 1 << 9;
    pub const COLD: u32 = 1 << 10;
}

/// A callee instance, once per link.
struct Callee {
    key: Hash128,
    item: DefId,
    flags: u32,
    /// The parameters its promoted copy takes by value.
    promoted: u64,
    args: Vec<Ty>,
    params: Vec<Ty>,
    /// The keys whose providers it takes, in order.
    row: Vec<Ty>,
    by_address: ByAddress,
}

/// What an instance's worker takes and gives by address
/// (`emit/indirect.rs`): each parameter, then the result. Empty when it
/// has the leaf ABI alone.
#[derive(Default)]
struct ByAddress(Vec<bool>);

impl ByAddress {
    fn of(m: &Module, id: Option<InstId>) -> Self {
        let abi = id.and_then(|id| m.indirect_params[id.idx()].as_ref());
        Self(abi.map_or_default(|abi| {
            (abi.params.iter().map(Option::is_some))
                .chain([abi.ret.is_some()])
                .collect()
        }))
    }
}

/// One instance to emit.
struct Inst {
    key: Hash128,
    /// Its function's name.
    name: String,
    /// Its body among [`Link::bodies`] and its sub-body.
    body: Option<u32>,
    sub: u32,
    flags: u32,
    /// The parameters it receives lent.
    lends: u64,
    /// Its ownership boundary among [`Link::boundaries`].
    boundary: Option<u32>,
    ret: Ty,
    args: Vec<Ty>,
    row: Vec<Ty>,
    by_address: ByAddress,
    /// Its calls by instruction, in order.
    calls: Vec<(u32, Target)>,
}

/// What one link asks of a ported emitter.
pub struct Link<'a> {
    options: u32,
    /// The instances floating power and remainder call.
    float_ops: crate::FloatOps,
    /// The runtime's retain of any address.
    retain: Hash128,
    rows: Vec<Row>,
    bodies: Vec<&'a Body>,
    boundaries: Vec<std::sync::Arc<Boundary>>,
    callees: Vec<Callee>,
    callee_at: HashMap<Hash128, u32>,
    /// The operands each builtin declaration takes by reference, by bit.
    reads: HashMap<DefId, u64>,
    /// The top-level bindings a reference refers to, by path hash, and
    /// where each lies.
    addressed: Vec<(Hash128, Address)>,
    insts: Vec<Inst>,
}

/// One unit's stored bytes and the types they name.
pub type Unit = (Vec<u8>, Vec<Ty>);

/// An emitter outside this crate: the driver's, which has the program's
/// tables to write a [`Link`] with.
pub trait Emitter: Sync {
    /// The units of `link`'s instances, in order; `None` for one it
    /// refuses. Not called unless [`Emitter::emits`].
    fn emit(&self, link: &Link<'_>) -> StageResult<Vec<Option<Unit>>>;
    /// Whether this link takes its units from [`Emitter::emit`].
    fn emits(&self) -> bool;
    /// Whether [`Emitter::record`] keeps this link: the self-host harness
    /// (`testing` only).
    fn records(&self) -> bool {
        false
    }
    /// Keeps `link` and the Rust emitter's units, before the dev build's
    /// local sharing, for a comparison.
    fn record(&self, _link: &Link<'_>, _units: &[Option<Unit>]) {}
}

impl<'a> Link<'a> {
    /// What the link of `input`, prepared in `m`, asks. `groups` numbers
    /// its distinct bodies.
    pub(crate) fn new(input: &Input<'a>, m: &Module, groups: &crate::emit::BodyGroups<'a>) -> Self {
        let t = &input.collected.table;
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        let options = bit(m.target.memory64(), options::WASM64)
            | bit(input.release(), options::RELEASE)
            | bit(input.optimized(), options::OPTIMIZED)
            | bit(input.runtime.checked.is_some(), options::CHECKED)
            | bit(m.threads, options::THREADS)
            | bit(input.promote_args(), options::PROMOTE_ARGS)
            | bit(input.mul_divide(), options::MUL_DIVIDE)
            | bit(m.open_world, options::OPEN_WORLD)
            | bit(input.features.wide_arithmetic, options::WIDE_ARITHMETIC);
        let loans: hd_base::HashSet<InstId> = (m.kept_sites.iter().map(|s| s.0))
            .chain(m.crossed.keys().map(|k| k.0))
            .collect();
        let mut addressed: Vec<(Hash128, Address)> =
            m.addressed.iter().map(|(&h, &at)| (h, at)).collect();
        addressed.sort_stable_by_key(|a| a.0);
        let mut link = Link {
            options,
            float_ops: input.float_ops,
            retain: input.runtime.retain,
            rows: Vec::new(),
            bodies: groups.distinct.clone(),
            boundaries: Vec::new(),
            callees: Vec::new(),
            callee_at: HashMap::default(),
            reads: HashMap::default(),
            addressed,
            insts: Vec::with_capacity(input.order.len()),
        };
        let mut boundary_at = HashMap::default();
        for &id in input.order {
            let (item, args) = (t.item[id.idx()], t.args[id.idx()]);
            let key = t.key[id.idx()];
            let sub = match t.sub[id.idx()] {
                Sub::Body(sub) => Some(sub),
                Sub::Adapter => None,
            };
            let body = groups.index(id);
            let boundary = body.and_then(|b| {
                let b = groups.distinct[b];
                let plan = (input.boundary)(id)?.boundary(input, b);
                let at = std::sync::Arc::as_ptr(&plan);
                Some(*boundary_at.entry(at).or_insert_with(|| {
                    link.boundaries.push(plan);
                    hd_tir::ir::u32_of(link.boundaries.len() - 1)
                }))
            });
            let mut calls: Vec<(u32, Target)> = input.collected.calls[id.idx()]
                .iter()
                .map(|(&i, target)| (i, target.clone()))
                .collect();
            calls.sort_stable_by_key(|c| c.0);
            for (_, target) in &calls {
                if let Target::Call(ct)
                | Target::CrossingNumber { call: ct, .. }
                | Target::Default { call: ct, .. } = target
                {
                    match ct.kind {
                        TargetKind::Instance => link.callee(input, m, ct),
                        TargetKind::Builtin { .. } => {
                            let reads = || input.env.builtin_reads(ct.item).unwrap_or(0);
                            link.reads.entry(ct.item).or_insert_with(reads);
                        }
                        TargetKind::Intrinsic(_) => {}
                    }
                }
            }
            link.insts.push(Inst {
                key,
                name: format!("{}#{}", (input.path)(item), sub.unwrap_or(0)),
                body: body.map(hd_tir::ir::u32_of),
                sub: sub.map_or(0, u32::from),
                flags: item_flags(input, m, id, key, item)
                    | bit(sub.is_none(), flags::ADAPTER)
                    | bit(loans.contains(&id), flags::LOANS),
                lends: t.lent(id) | hd_mono::defaults::promoted_mask(&t.defaults[id.idx()]),
                boundary,
                ret: hd_mono::subst(
                    input.pool,
                    input.env,
                    item,
                    args,
                    input.env.ret(item).unwrap_or(Ty::VOID),
                ),
                args: input.pool.list_items(args).to_vec(),
                row: hd_mono::declared_row_keys(input.pool, input.env, item, args),
                by_address: ByAddress::of(m, Some(id)),
                calls,
            });
        }
        let named: Vec<Ty> = (link.bodies.iter())
            .flat_map(|b| {
                (b.ty.iter().chain(&b.local_ty).copied()).chain(b.consts.iter().map(|c| c.0))
            })
            .chain(link.callees.iter().flat_map(|c| c.params.iter().copied()))
            .chain(link.insts.iter().map(|i| i.ret))
            .chain((link.insts.iter()).flat_map(|i| {
                i.calls.iter().flat_map(|(_, target)| match target {
                    Target::Call(ct) => asked(input.pool, ct),
                    _ => Vec::new(),
                })
            }))
            .chain(link.bodies.iter().flat_map(|b| referents(input, b)))
            .filter(|t| !matches!(input.pool.get(*t), hd_types::TyData::Poison))
            .collect();
        link.rows = hd_layout::rows::rows(input.pool, input.env, named.into_iter());
        // cost: each type's cycle facts are memoized for the link.
        for row in &mut link.rows {
            use hd_layout::rows::flags as shape;
            if row.flags & shape::SHALLOW != 0 {
                continue;
            }
            let (pool, env, t) = (input.pool, input.env, row.ty);
            row.flags |= bit(crate::cycle::object(pool, env, t), shape::CYCLE_OBJECT)
                | bit(crate::cycle::holding(pool, env, &[t]), shape::CYCLE_VALUE)
                | bit(
                    crate::cycle::recursive_object(pool, env, t),
                    shape::RECURSIVE,
                );
        }
        link
    }

    /// Adds `ct`'s callee to the link's table.
    fn callee(&mut self, input: &Input<'_>, m: &Module, ct: &hd_mono::CallTarget) {
        let next = hd_tir::ir::u32_of(self.callees.len());
        if *self.callee_at.entry(ct.key).or_insert(next) != next {
            return;
        }
        let id = m.inst(ct.key);
        let t = &input.collected.table;
        self.callees.push(Callee {
            key: ct.key,
            item: ct.item,
            flags: id.map_or(0, |id| item_flags(input, m, id, ct.key, ct.item)),
            promoted: id.map_or(0, |id| {
                hd_mono::defaults::promoted_mask(&t.defaults[id.idx()])
            }),
            args: input.pool.list_items(ct.args).to_vec(),
            params: crate::emit::params_of(input, id, ct.item, ct.args),
            row: hd_mono::declared_row_keys(input.pool, input.env, ct.item, ct.args),
            by_address: ByAddress::of(m, id),
        });
    }

    /// How many instances it asks for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.insts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.insts.is_empty()
    }

    /// The request's bytes: the version, the type tables, the types and
    /// declarations it names by row, then the options, layout rows,
    /// bodies, boundaries, callees, addressed bindings and instances, each
    /// type and declaration by its position in those lists.
    ///
    /// # Errors
    /// A type or a body that no cache entry can hold.
    pub fn encode(
        &self,
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
    ) -> StageResult<Vec<u8>> {
        let mut o = Out::default();
        let mut defs = Vec::<DefId>::new();
        let mut def_at = HashMap::<DefId, u32>::default();
        let mut def = |o: &mut Out, d: DefId| {
            let at = *def_at.entry(d).or_insert_with(|| {
                defs.push(d);
                hd_tir::ir::u32_of(defs.len() - 1)
            });
            o.w.u32(at);
        };
        o.w.u32(self.options);
        for key in [
            self.float_ops.pow,
            self.float_ops.rem,
            self.float_ops.pow_f32,
        ] {
            key.put(&mut o);
        }
        self.retain.put(&mut o);
        let mut rows = Writer::default();
        hd_layout::rows::write(&self.rows, &mut rows, &mut |t| Some(o.ty(t)));
        o.w.bytes.extend_from_slice(&rows.bytes);
        o.w.len_of(&self.bodies);
        for b in &self.bodies {
            o.w.blob(&hd_tir::wire::write_body(b, pool, paths, syms)?);
        }
        o.w.len_of(&self.boundaries);
        for b in &self.boundaries {
            put_boundary(b, &mut o);
        }
        o.w.len_of(&self.callees);
        for c in &self.callees {
            c.key.put(&mut o);
            def(&mut o, c.item);
            c.flags.put(&mut o);
            c.promoted.put(&mut o);
            c.args.put(&mut o);
            c.params.put(&mut o);
            c.row.put(&mut o);
            c.by_address.0.put(&mut o);
        }
        o.w.len_of(&self.addressed);
        for (h, at) in &self.addressed {
            h.put(&mut o);
            at.put(&mut o);
        }
        o.w.len_of(&self.insts);
        for i in &self.insts {
            i.key.put(&mut o);
            i.name.put(&mut o);
            i.body.put(&mut o);
            i.sub.put(&mut o);
            i.flags.put(&mut o);
            i.lends.put(&mut o);
            i.boundary.put(&mut o);
            i.ret.put(&mut o);
            i.args.put(&mut o);
            i.row.put(&mut o);
            i.by_address.0.put(&mut o);
            o.w.len_of(&i.calls);
            for (at, target) in &i.calls {
                o.w.u32(*at);
                self.put_target(target, &mut o, pool, &mut def);
            }
        }
        let mut w = Writer::default();
        w.u32(VERSION);
        let mut tw = TableWriter::new(pool, paths, syms);
        let tys = (o.tys.iter().map(|&t| tw.ty(t))).collect::<StageResult<Vec<u32>>>()?;
        let defs: Vec<u32> = defs.iter().map(|&d| tw.def(d)).collect();
        tw.write(&mut w);
        for list in [&tys, &defs] {
            w.len_of(list);
            for &row in list {
                w.u32(row);
            }
        }
        w.bytes.extend_from_slice(&o.w.bytes);
        Ok(w.bytes)
    }

    fn put_target(
        &self,
        target: &Target,
        o: &mut Out,
        pool: &InternPool,
        def: &mut dyn FnMut(&mut Out, DefId),
    ) {
        match target {
            Target::Call(ct) => {
                o.w.u8(0);
                self.put_call(ct, o, pool, def);
            }
            Target::CrossingNumber { call, number } => {
                o.w.u8(1);
                self.put_call(call, o, pool, def);
                number.put(o);
            }
            Target::Default {
                call,
                bracket,
                owned,
            } => {
                o.w.u8(2);
                self.put_call(call, o, pool, def);
                bracket.put(o);
                owned.put(o);
            }
            Target::ConstDefault(bits) => {
                o.w.u8(3);
                bits.put(o);
            }
            Target::VTable(id) => {
                o.w.u8(4);
                id.0.put(o);
            }
            Target::Dyn => o.w.u8(5),
            Target::Closure(key) => {
                o.w.u8(6);
                key.put(o);
            }
            Target::KnownClosure(key) => {
                o.w.u8(7);
                key.put(o);
            }
            Target::Dead => o.w.u8(8),
        }
    }

    /// A call's target: an instance by its row in the callee table, an
    /// intrinsic by its key, or a builtin operation at a type.
    fn put_call(
        &self,
        ct: &hd_mono::CallTarget,
        o: &mut Out,
        pool: &InternPool,
        def: &mut dyn FnMut(&mut Out, DefId),
    ) {
        ct.ret.put(o);
        ct.lends.put(o);
        match &ct.kind {
            TargetKind::Instance => {
                o.w.u8(0);
                o.w.u32(self.callee_at[&ct.key]);
            }
            TargetKind::Intrinsic(key) => {
                o.w.u8(1);
                key.put(o);
                pool.list_items(ct.args).to_vec().put(o);
            }
            TargetKind::Builtin { self_ty, op } => {
                o.w.u8(2);
                self_ty.put(o);
                op.map(|op| op as u8).put(o);
                self.reads.get(&ct.item).copied().unwrap_or(0).put(o);
                def(o, ct.item);
            }
        }
    }
}

/// The types that the places of `b` reach through a reference. A layout
/// only strips a reference's target, so its row says no more; a walk
/// through the reference reads the target's own parts. Cost: O(steps) a
/// distinct place.
fn referents(input: &Input<'_>, b: &Body) -> Vec<Ty> {
    let (pool, env) = (input.pool, input.env);
    let mut seen = hd_base::HashSet::default();
    let mut found = Vec::new();
    for (i, &tag) in b.tags.iter().enumerate() {
        if !matches!(tag, Tag::Read | Tag::Store | Tag::Ref | Tag::Drop) {
            continue;
        }
        let word = b.data[i][0];
        if word & hd_tir::ir::place::BARE_LOCAL != 0 || !seen.insert(word) {
            continue;
        }
        let Some(p) = b.decode_place(word) else {
            continue;
        };
        if !p.proj.contains(&Proj::Deref) {
            continue;
        }
        let root = match p.root {
            PlaceRoot::Local(l) => Some(b.local_ty[l.idx()]),
            PlaceRoot::Value(r) => b.value_ty(r.0),
            PlaceRoot::Global(_, t) => Some(t),
            PlaceRoot::Ptr(_) => None,
        };
        let mut at = root;
        let mut steps = p.proj.iter();
        while let (Some(t), Some(step)) = (at, steps.next()) {
            at = match *step {
                Proj::Deref => match pool.get(hd_layout::strip_newtype(pool, env, t)) {
                    TyData::Ref { inner, .. } => {
                        found.push(inner);
                        Some(inner)
                    }
                    _ => None,
                },
                Proj::Variant(v) => match steps.next() {
                    Some(Proj::Field(f)) => hd_layout::variants(pool, env, t)
                        .and_then(|vs| vs.get(v as usize)?.get(*f as usize).copied()),
                    _ => None,
                },
                Proj::Field(f) => match pool.get(t) {
                    TyData::Adt(AdtId::Declared(def), args) if env.newtype_base(def).is_some() => {
                        (env.newtype_base(def))
                            .map(|base| hd_mono::subst(pool, env, def, args, base))
                    }
                    _ => hd_layout::members(pool, env, t)
                        .ok()
                        .and_then(|m| m.tys.get(f as usize).copied()),
                },
            };
        }
    }
    found
}

/// The types an intrinsic's or a builtin operation's lowering asks about
/// beyond its operands'.
fn asked(pool: &InternPool, ct: &hd_mono::CallTarget) -> Vec<Ty> {
    match &ct.kind {
        TargetKind::Instance => Vec::new(),
        TargetKind::Intrinsic(_) => pool.list_items(ct.args).to_vec(),
        TargetKind::Builtin { self_ty, .. } => vec![*self_ty],
    }
}

/// The flags of instance `id` of `item`.
fn item_flags(input: &Input<'_>, m: &Module, id: InstId, key: Hash128, item: DefId) -> u32 {
    [
        (input.env.suspends(item), flags::SUSPENDS),
        (input.entry.root(item), flags::ROOT),
        (input.entry.held(item).is_some(), flags::HELD),
        (input.coinductive_flags.contains(&key), flags::COINDUCTIVE),
        (input.ready.contains(&key), flags::READY),
        (hd_mono::has_row_params(input.env, item), flags::ROW_PARAMS),
        (m.indirect_params[id.idx()].is_some(), flags::INDIRECT),
        (m.init_insts.contains(&key), flags::INIT),
        (m.cold_insts.contains(&key), flags::COLD),
    ]
    .into_iter()
    .filter(|f| f.0)
    .fold(0, |all, f| all | f.1)
}

/// A body's boundary: who consumes each value, then what each sub-body
/// borrows, lends and does at its entry. A short loan's record is its
/// number only, until the port emits one.
fn put_boundary(b: &Boundary, o: &mut Out) {
    b.consumers.put(o);
    o.w.len_of(&b.subs);
    for s in &b.subs {
        s.borrowed.put(o);
        s.loans.put(o);
        s.promoted.put(o);
        s.short.len().put(o);
        o.w.len_of(&s.entry);
        for (l, entry) in &s.entry {
            l.put(o);
            match entry {
                Entry::Lent => o.w.u8(0),
                Entry::Retain(reason) => {
                    o.w.u8(1);
                    reason.put(o);
                }
                Entry::Transfer(reason) => {
                    o.w.u8(2);
                    reason.put(o);
                }
            }
        }
    }
}

/// Writes units: the type tables, the types the units name, then each
/// unit with its types by position, or a refusal and why. Every recording
/// and every answer has this form. `None` when a type has no wire form.
#[must_use]
pub fn write_units(
    units: &[Option<Unit>],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> Option<Vec<u8>> {
    let mut tw = TableWriter::new(pool, paths, syms);
    let mut o = Writer::default();
    o.len_of(units);
    for unit in units {
        let Some((bytes, tys)) = unit else {
            o.u8(0);
            o.str("unstored");
            continue;
        };
        o.u8(1);
        o.len_of(tys);
        for &t in tys {
            o.u32(tw.ty(t).ok()?);
        }
        o.blob(bytes);
    }
    let mut w = Writer::default();
    tw.write(&mut w);
    w.bytes.extend_from_slice(&o.bytes);
    Some(w.bytes)
}

/// Reads the `n` units [`write_units`]'s form holds, with each refusal's
/// reason.
///
/// # Errors
/// Bytes that are not `n` units: a bug of the stage that wrote them.
pub fn read_units(
    bytes: &[u8],
    n: usize,
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> StageResult<Vec<Result<Unit, String>>> {
    let read = || {
        let r = &mut Reader::new(bytes);
        let tables = Tables::read(r, pool, paths, syms)?;
        if r.count() != n {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            if r.u8() == 0 {
                out.push(Err(r.str().to_owned()));
                continue;
            }
            let tys = (0..r.count())
                .map(|_| tables.ty(r.u32()))
                .collect::<Option<Vec<_>>>()?;
            out.push(Ok((r.blob().to_vec(), tys)));
        }
        (r.ok() && r.at_end()).then_some(out)
    };
    read().ok_or_else(|| {
        NotImplemented::bug(
            Stage::Emit,
            "the ported `emit` stage's answer does not hold the link's units",
        )
    })
}
