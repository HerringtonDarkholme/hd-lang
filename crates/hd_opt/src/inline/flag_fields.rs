//! Constant propagation through local records on a disposable flag copy.
//! Like rustc MIR `dataflow_const_prop`, bound the number of tracked places.
//! The structured forward walk handles jumps and joins. No callee is run.
//! Only `defaults::local_only` can authorize dropping the original evaluation.

use super::{Body, HashMap, Ref, Tag, Ty, index_word};
use hd_tir::ir::{
    Coercion, FieldStores, IntrinsicOp, NONE, Nest, PrimOp, Proj, Root, Topology,
    flow::{self, BitArena, Flow, Forward, Suites},
};

// The frontier is one word per place. Like rustc's place limit this
// caps time and memory per node independent of the record width.
const MAX_PLACES: usize = 32;

// Offset computes an address, ptr_ref returns it, and a shared
// downcast compares descriptors. local_only checks argument effects.
pub(super) fn quiet_address(env: &dyn super::OptEnv, b: &Body, i: usize) -> bool {
    if b.tags[i] != Tag::Call {
        return false;
    }
    let Some(hd_tir::ir::Callee::Item { def, .. }) = b.callee(i) else {
        return false;
    };
    matches!(
        env.intrinsic(def).as_deref(),
        Some("ptr_offset" | "ptr_ref" | "downcast_ref")
    )
}

// String equality gates the cost of the walk. Transfer works on any constant word.
pub(super) fn candidate(b: &Body) -> bool {
    b.tags
        .iter()
        .enumerate()
        .any(|(i, t)| *t == Tag::Intrinsic && b.data[i][0] == IntrinsicOp::StrEq as u32)
}

// An inlined length read is a projection on a shared list of facts.
// Field 1 is the length as in hd_wasm::emit::vector::uniq_offsets.
// Only a compiler-built list with a known origin supplies its count.
// Its producer stays in place for the ordinary effect check.
pub(super) fn lengths(env: &dyn super::OptEnv, b: &mut Body) {
    let Some(items) = env.fact_items_type() else {
        return;
    };
    let mut origins = hd_mono::facts::Origins::for_local_folding();
    let mut sources = HashMap::default();
    hd_mono::facts::prepare_sources(&mut origins, &mut sources, env, b);
    let values = origins.analyze(
        env.fact_pool(),
        &env.fact_shapes(false),
        &|ty| env.fact_type_hash(ty),
        b,
        &[],
        &sources,
    );
    let storage = std::cell::OnceCell::new();
    for k in 0..b.len() {
        if b.tags[k] != Tag::Read || b.ty[k] != Ty::prim(hd_types::Prim::Usize) {
            continue;
        }
        let p = b.view(b.data[k][0]);

        if p.to - p.from != 2 || !p.steps(b).eq([Proj::Deref, Proj::Field(1)]) {
            continue;
        }
        let root = match p.root {
            Root::Value(v) => v,
            Root::Local(l) => {
                let stores = storage.get_or_init(|| FieldStores::new(b));
                if !stores.whole_unchanged(l as usize) {
                    continue;
                }
                let Some((_, v)) = stores.initializer(l as usize) else {
                    continue;
                };
                v
            }
            _ => continue,
        };
        if !matches!(b.value_ty(root).map(|t|env.fact_pool().get(t)),Some(hd_types::TyData::Ref{inner,mutable:false,..}) if inner==items)
        {
            continue;
        }
        let Some(size) = values
            .get(root as usize)
            .and_then(|&o| origins.items_length(o))
        else {
            continue;
        };
        let value = Ref::konst(index_word(b.consts.len()));
        b.consts.push((b.ty[k], size as u64));
        b.tags[k] = Tag::Coerce;
        b.data[k] = [value.0, b.push_record(&[Coercion::Identity as u32, NONE])];
    }
}

// The operand word that produced each value, or NONE. Joining
// incompatible origins loses a proof. Values never escape this body.
struct Walk<'a> {
    env: Option<&'a dyn super::OptEnv>,
    inputs: Vec<u32>,
    origins: hd_mono::facts::Origins,
    pointers: Vec<Option<(u32, usize)>>,
    tags: Vec<Option<u32>>,

    visits: usize,
    slots: HashMap<(u32, u32), usize>,
    reads: Vec<u32>,
    fields: FieldStores,
    topo: &'a Topology,
    chosen: Vec<Option<u32>>,
    joined: Vec<bool>,
    bits: Vec<Option<u64>>,
    text: Vec<usize>,
    /// The build's Wasm target, the width a `usize` folds at.
    target: hd_base::WasmTarget,
}

// Flow joins states by bitwise union. A word paired with its
// complement survives exactly when every reaching store agrees.
// Zero is unreachable and code(NONE) is a live unknown value.
fn code(x: u32) -> u64 {
    u64::from(x) | (u64::from(!x) << 32)
}

impl Walk<'_> {
    fn store(&self, b: &Body, row: &mut [u64], a: u32, value: u32) {
        let p = b.view(a);
        let Some(l) = p.local() else { return };
        if p.whole() {
            // Cost: at most MAX_PLACES entries per whole store.
            for (&(local, f), &slot) in &self.slots {
                if local != l {
                    continue;
                }
                let value = self.word(value);
                row[slot] = code(if f == NONE {
                    value
                } else if b.tags.get(value as usize) == Some(&Tag::NewStruct) {
                    b.record(b.data[value as usize][1])
                        .get(f as usize)
                        .copied()
                        .unwrap_or(NONE)
                } else {
                    NONE
                });
            }
        } else if p.to - p.from == 1
            && let Some(Proj::Field(f)) = p.first(b)
            && let Some(&slot) = self.slots.get(&(l, f))
        {
            row[slot] = code(value);
        }
    }

    fn word(&self, w: u32) -> u32 {
        if w & Ref::CONST_BIT != 0 {
            w
        } else {
            self.reads[w as usize]
        }
    }
    fn bits(&self, b: &Body, w: u32) -> Option<u64> {
        let v = self.word(w);
        if v == NONE {
            return None;
        }
        if v & Ref::CONST_BIT != 0 {
            Some(b.consts[(v & !Ref::CONST_BIT) as usize].1)
        } else {
            self.bits[v as usize]
        }
    }
    fn put(&mut self, b: &Body, blk: u32, w: u32) {
        let i = blk as usize;
        let owner = self.topo.owner[i] as usize;
        if owner < b.len() && matches!(b.tags[owner], Tag::And | Tag::Or) {
            let left = b.data[owner][0];
            if let Some(bits) = self.bits(b, left) {
                let short = (bits == 0) == (b.tags[owner] == Tag::And);
                self.reads[owner] = self.word(if short { left } else { w });
            }
            return;
        }
        if owner >= b.len()
            || !matches!(
                b.tags[owner],
                Tag::Match | Tag::If | Tag::Scope | Tag::SwitchTag | Tag::SwitchInt
            )
        {
            return;
        }
        let v = self.word(w);
        self.reads[owner] = if self.joined[owner] && self.reads[owner] != v {
            NONE
        } else {
            v
        };
        self.joined[owner] = true;
    }
    fn calc(&self, b: &Body, i: usize) -> Option<u64> {
        use hd_mono::scalar;
        let [op, record] = b.data[i];
        let &[x, y] = b.record(record) else {
            return None;
        };
        let (l, r) = (self.bits(b, x)?, self.bits(b, y)?);
        if b.tags[i] == Tag::Intrinsic {
            if op != IntrinsicOp::StrEq as u32 {
                return None;
            }
            return Some(u64::from(
                self.text.get(usize::try_from(l).ok()?)?
                    == self.text.get(usize::try_from(r).ok()?)?,
            ));
        }
        let op = PrimOp::from_u32(op)?;
        let p = scalar::primitive(b.value_ty(x)?)?;
        scalar::comparison(op, p, l, r, self.target)
            .or_else(|| scalar::arithmetic(op, p, l, r, self.target))
    }
    // A reference to an immutable list with a proved origin is
    // the only source of a cursor. An offset can reach the end,
    // but only an in-bounds element can supply a dynamic type.
    fn pointer(&mut self, b: &Body, i: usize) -> Option<()> {
        let env = self.env?;
        if b.tags[i] == Tag::Read {
            let p = b.view(b.data[i][0]);
            if p.to - p.from != 3 || !p.steps(b).eq([Proj::Deref, Proj::Field(0), Proj::Field(0)]) {
                return None;
            }
            let l = p.local()? as usize;
            if !self.fields.whole_unchanged(l) {
                return None;
            }
            let root = self.fields.initializer(l)?.1;
            if !matches!(env.fact_pool().get(b.value_ty(root)?), hd_types::TyData::Ref{inner,mutable:false,..} if Some(inner)==env.fact_items_type())
            {
                return None;
            }
            let list = self.origins.dereference(*self.inputs.get(root as usize)?);
            self.origins.items_length(list)?;
            self.pointers[i] = Some((list, 0));
            return Some(());
        }
        let hd_tir::ir::Callee::Item { def, targs } = b.callee(i)? else {
            return None;
        };
        let args = b.call_args(i);
        let base = self.word(*args.first()?) as usize;
        let (list, slot) = self.pointers.get(base).copied().flatten()?;
        let len = self.origins.items_length(list)?;
        match env.intrinsic(def)?.as_str() {
            "ptr_offset" => {
                let delta = usize::try_from(self.bits(b, *args.get(1)?)?).ok()?;
                let next = slot.checked_add(delta)?;
                if next > len {
                    return None;
                }
                self.pointers[i] = Some((list, next));
            }
            "ptr_ref" if slot < len => self.pointers[i] = Some((list, slot)),
            "downcast_ref" if slot < len => {
                let actual = self.origins.concrete(self.origins.field(list, slot))?;
                let want = *env.fact_pool().list_items(targs).first()?;
                let id = self
                    .origins
                    .type_identity(&|ty| env.fact_type_hash(ty), want);
                self.tags[i] = Some(u32::from(actual == id));
            }
            _ => return None,
        }

        Some(())
    }
    fn read(&self, b: &Body, i: usize, row: &[u64]) -> Option<u32> {
        let p = b.view(b.data[i][0]);
        if let Some(key) = self.fields.field(i) {
            let v = row[self.slots[&key]];
            let word = u32::try_from(v & u64::from(u32::MAX)).ok()?;
            if word != NONE && v == code(word) {
                return Some(self.word(word));
            }
        }
        let mut v = match p.root {
            Root::Local(l) if self.slots.contains_key(&(l, NONE)) => {
                let v = row[self.slots[&(l, NONE)]];
                let word = u32::try_from(v & u64::from(u32::MAX)).ok()?;
                if v != code(word) || word == NONE {
                    return None;
                }
                word
            }
            Root::Local(l) if self.fields.whole_unchanged(l as usize) => {
                self.word(self.fields.initializer(l as usize)?.1)
            }
            Root::Value(x) => self.word(x),
            _ => return None,
        };
        if p.to - p.from > 2 {
            return None;
        }
        for (n, step) in p.steps(b).enumerate() {
            let j = v as usize;
            match step {
                Proj::Deref
                    if n + 1 == (p.to - p.from) as usize
                        && self.pointers.get(j).copied().flatten().is_some()
                        && b.tags[j] == Tag::Call
                        && matches!(b.callee(j), Some(hd_tir::ir::Callee::Item { def, .. }) if self.env?.intrinsic(def).as_deref() == Some("ptr_ref")) =>
                    {}
                Proj::Variant(k) if *b.tags.get(j)? == Tag::NewVariant && b.data[j][0] == k => {}
                Proj::Field(k)
                    if matches!(
                        b.tags.get(j)?,
                        Tag::NewVariant | Tag::NewStruct | Tag::NewTuple
                    ) =>
                {
                    v = self.word(*b.record(b.data[j][1]).get(k as usize)?);
                }
                _ => return None,
            }
        }
        Some(v)
    }
}
impl Forward for Walk<'_> {
    const SUITES: Suites = Suites::FromEnd { union: true };
    fn enter(&mut self, b: &Body, x: u32, _: &mut BitArena, _: usize) {
        let i = x as usize;
        let [a, r] = b.data[i];
        if b.tags[i] == Tag::If
            && let Some(test) = self.bits(b, a)
        {
            self.chosen[i] = Some(
                b.record(r)
                    .get(usize::from(test == 0))
                    .copied()
                    .unwrap_or(NONE),
            );
        }
        if b.tags[i] == Tag::SwitchTag {
            let v = self.word(a) as usize;
            if let Some(tag) = self
                .tags
                .get(v)
                .copied()
                .flatten()
                .or_else(|| (b.tags.get(v) == Some(&Tag::NewVariant)).then(|| b.data[v][0]))
            {
                let Some((&d, cases)) = b.record(r).split_last() else {
                    return;
                };
                self.chosen[i] = Some(
                    cases
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .find(|c| c[0] == tag)
                        .map_or(d, |c| c[1]),
                );
            }
        }
    }
    fn case(&mut self, _: &Body, x: u32, blk: u32, s: &mut BitArena, st: usize) {
        if self.chosen[x as usize].is_some_and(|k| k != blk) {
            s.clear(st);
        }
    }
    fn tail(&mut self, b: &Body, blk: u32, s: &mut BitArena, st: usize) {
        let tail = b.data[blk as usize][1];
        if s.row(st)[0] != 0 && tail != NONE {
            self.put(b, blk, tail);
        }
    }
    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize) {
        let i = x as usize;
        let row = s.row_mut(st);
        self.visits += 1;
        if row[0] == 0 {
            return;
        }

        let [a, c] = b.data[i];
        match b.tags[i] {
            Tag::Read | Tag::Call if self.pointer(b, i).is_some() => self.reads[i] = x,
            Tag::Read => self.reads[i] = self.read(b, i, row).unwrap_or(NONE),
            Tag::NewStruct | Tag::NewVariant | Tag::NewTuple => self.reads[i] = x,
            Tag::Coerce if b.same_value_coercion(i) => self.reads[i] = self.word(a),
            Tag::Break if c != NONE => self.put(b, b.label_inst[a as usize], c),
            Tag::Prim | Tag::Intrinsic => {
                self.bits[i] = self.calc(b, i);
                if self.bits[i].is_some() {
                    self.reads[i] = x;
                }
            }
            Tag::Store => self.store(b, row, a, c),
            _ => self.reads[i] = NONE,
        }
    }
}

/// One acyclic pass. At most `MAX_PLACES` words cross an edge, each
/// constructor projection has at most two steps, and interning touches
/// each string's bytes once. No analysis of a loop or a cleanup suite.
pub(super) fn fold(b: &mut Body, env: Option<&dyn super::OptEnv>, target: hd_base::WasmTarget) {
    if b.sub_root.len() != 1 {
        return;
    }
    // FieldStores also records writes to fields that are never read.
    // Bound that width before constructing its per-local field lists.
    let mut writes = hd_base::HashSet::default();
    for (i, &tag) in b.tags.iter().enumerate() {
        let [a, r] = b.data[i];
        if tag == Tag::Loop || tag == Tag::Scope && r != NONE && !b.record(r).is_empty() {
            return;
        }
        if tag == Tag::Store {
            let p = b.view(a);
            if let (Some(local), Some(Proj::Field(f))) = (p.local(), p.first(b)) {
                writes.insert((local, f));
                if writes.len() > MAX_PLACES {
                    return;
                }
            }
        }
    }
    let mut words = HashMap::default();
    let text = b
        .strings
        .iter()
        .enumerate()
        .map(|(i, s)| *words.entry(s).or_insert(i))
        .collect();
    drop(words);
    let topo = Topology::new(b);
    let fields = FieldStores::with_nest(b, &topo, &Nest::new(b, &topo), &mut || {});
    let mut origins = hd_mono::facts::Origins::for_local_folding();
    let inputs = if let Some(env) = env {
        let mut sources = HashMap::default();
        hd_mono::facts::prepare_sources(&mut origins, &mut sources, env, b);
        origins.analyze(
            env.fact_pool(),
            &env.fact_shapes(false),
            &|ty| env.fact_type_hash(ty),
            b,
            &[],
            &sources,
        )
    } else {
        Vec::new()
    };

    let inputs_len = inputs.len();
    let mut walk = Walk {
        env,
        inputs,
        origins,
        pointers: vec![None; inputs_len],
        tags: vec![None; inputs_len],
        visits: 0,
        topo: &topo,
        text,
        chosen: vec![None; b.len()],
        joined: vec![false; b.len()],
        bits: vec![None; b.len()],
        slots: HashMap::default(),
        reads: vec![NONE; b.len()],
        fields,
        target,
    };

    for i in 0..b.len() {
        if let Some(key) = walk.fields.field(i).or_else(|| {
            if env.is_none() || b.tags[i] != Tag::Read {
                return None;
            }
            let l = b.view(b.data[i][0]).local()?;
            (walk.fields.whole_unchanged(l as usize)
                && walk.fields.initializer(l as usize).is_none())
            .then_some((l, NONE))
        }) {
            let at = walk.slots.len();
            walk.slots.entry(key).or_insert(at);
            if walk.slots.len() > MAX_PLACES {
                return;
            }
        }
    }
    if !walk.slots.is_empty() || env.is_some() {
        let mut flow = Flow::default();
        flow.arena.words = walk.slots.len().max(1);
        let st = flow.arena.alloc(None);
        flow.arena.row_mut(st).fill(code(NONE));
        flow::forward(b, &topo, &mut flow, &mut walk, b.sub_root[0], st);
    }
    // Record only a known switch successor or a pure operation's
    // answer. Keep all argument evaluations, calls, stores and drops
    // for local_only, even those on a path the proof never visits.
    for (i, selected) in walk.chosen.iter().enumerate() {
        if b.tags[i] == Tag::SwitchTag
            && let Some(k) = selected
        {
            b.data[i][1] = b.push_record(&[*k]);
        }
    }
    let mut folds = 0;
    for (i, answer) in walk.bits.iter().enumerate() {
        let Some(bits) = answer else { continue };
        if b.tags[i] == Tag::Intrinsic {
            folds += 1;
        }
        let k = Ref::konst(index_word(b.consts.len()));
        b.consts.push((b.ty[i], *bits));
        b.tags[i] = Tag::Coerce;
        b.data[i] = [
            k.0,
            b.push_record(&[hd_tir::ir::Coercion::Identity as u32, NONE]),
        ];
    }
    hd_mono::work::flag_work(walk.visits, folds);
}
