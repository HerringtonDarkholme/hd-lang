//! A local immutable element address needs no copy-on-write buffer split
//! when nothing can change its collection while the address lives
//! (`ref.elem.access.live`). Two forms carry the proof:
//!
//! - one read-only direct call takes the address, with nothing that can
//!   change storage between them ([`Calls::lending`]);
//! - one inline reference binding holds it: a local stored once with the
//!   address, then only read through and its loan ended, the form a
//!   read-only reader's inlined copy leaves for its reference parameter
//!   ([`Calls::accesses`]). Its access runs from the address to the
//!   statement of the address's block that holds the binding's last use,
//!   loops in between included, and nothing in it may change the
//!   collection: no call that may write, no write the effect summaries
//!   count, no change or move of a place the collection is held in, and
//!   no other address that may need its own split.
//!
//! So inlining a read-only callee keeps the proof its call had, as LLVM's
//! `readonly`/`argmemonly` facts (`FunctionAttrs`) survive inlining because
//! alias analysis then sees the callee's instructions instead. This proof
//! does not remove pointer access checks or call loans.

use super::effect_places::Places;
use super::{OwnCx, Role, Tri, derive, operands};
use crate::ir::{
    Body, IntrinsicOp, NONE, Op, Proj, ReadMode, Ref, Root, Tag, Topology, local_flags, ref_word,
    u32_of,
};

/// Immutable def-use census, shared across effect-summary queries.
pub(super) struct Calls {
    counts: Vec<u32>,
    last: Vec<u32>,
}

/// The inline reference bindings of one body ([`Calls::accesses`]), under
/// one context's type facts.
pub(super) struct Accesses {
    /// Per bound address: the last statement of its block its access
    /// reaches; `NONE` for any other instruction.
    end: Vec<u32>,
    /// Per element address one direct call takes: that call, which may
    /// still make it split its collection; `NONE` otherwise.
    consumer: Vec<u32>,
    /// Per instruction: whether it may change a bound address's
    /// collection whatever any call does.
    fixed: Vec<bool>,
}

impl Calls {
    pub(super) fn new(b: &Body) -> Self {
        let mut counts = vec![0; b.len()];
        let mut last = vec![NONE; b.len()];
        let mut ops = Vec::new();
        for i in 0..b.len() {
            super::flow::charge(1);
            operands(b, i, &mut ops);
            for op in &ops {
                super::flow::charge(1);
                if op.role != Role::Dropped {
                    counts[op.value as usize] += 1;
                    last[op.value as usize] = u32_of(i);
                }
            }
        }
        Self { counts, last }
    }

    /// O(instructions + operands + block members + locals), independently
    /// of the number of addresses, their nesting or coercion depth. Call
    /// policy is deliberately queried afresh: recursive-component summaries
    /// can change.
    pub(super) fn elements(&self, b: &Body, cx: &dyn OwnCx, topo: &Topology) -> Vec<bool> {
        let lending = self.lending(b, cx);
        // One policy query per call, however many accesses hold it.
        let mut known = vec![0u8; b.len()];
        let mut writes = |call: usize| {
            if known[call] == 0 {
                let w = b.callee(call).is_none_or(|callee| cx.may_write(&callee));
                known[call] = 1 + u8::from(w);
            }
            known[call] == 2
        };
        let bound = self
            .accesses(b, cx, &lending, None, Some(topo))
            .map(|accesses| accesses.reach(b, &mut writes, false));
        lending
            .iter()
            .enumerate()
            .map(|(i, &call)| {
                super::flow::charge(1);
                bound.as_ref().is_some_and(|reach| reach[i] != NONE)
                    || call != NONE && !writes(call as usize)
            })
            .collect()
    }

    /// Structural loans with their policy-dependent consumer call. The effect
    /// equations retain this dependency instead of freezing an SCC's current
    /// optimistic call policy into the structural index.
    pub(super) fn lending(&self, b: &Body, cx: &dyn OwnCx) -> Vec<u32> {
        let calls = derive::local_lending_calls(b, cx, &self.counts, &self.last);
        let mut out = vec![NONE; b.len()];
        for block in 0..b.len() {
            super::flow::charge(1);
            if b.tags[block] != Tag::Block {
                continue;
            }
            let mut endpoint = NONE;
            for &word in b.record(b.data[block][0]).iter().rev() {
                super::flow::charge(1);
                let i = word as usize;
                match b.tags[i] {
                    Tag::Call => {
                        endpoint = if b.callee(i).is_some() { word } else { NONE };
                    }
                    Tag::Ref
                        if endpoint != NONE
                            && calls[i] == endpoint
                            && b.data[i][1] & ref_word::MUT == 0 =>
                    {
                        out[i] = endpoint;
                    }
                    // A read, scalar operation or same-value coercion cannot
                    // change the buffer. Pointer reads may move their target.
                    Tag::Read
                        if !cx.counted(b.ty[i])
                            && cx.holds_drop(b.ty[i]) == Tri::No
                            && b.data[i][1] != ReadMode::Move as u32
                            && !matches!(b.view(b.data[i][0]).root, Root::Ptr(_))
                            && !b
                                .view(b.data[i][0])
                                .steps(b)
                                .any(|step| matches!(step, Proj::Deref)) => {}
                    // A loan's statements change no buffer.
                    Tag::Prim | Tag::LoanBegin | Tag::LoanClose | Tag::OwnLoans => {}
                    Tag::Coerce if b.same_value_coercion(i) => {}
                    _ => endpoint = NONE,
                }
            }
        }
        out
    }

    /// The body's inline reference bindings of immutable element addresses,
    /// or `None` when it has none (most bodies: then one census pass is the
    /// whole cost). `lending` is [`Self::lending`]'s answer; `places` and
    /// `topo`, when the caller holds them, are this body's.
    ///
    /// cost: O(instructions + projection words + locals + block members):
    /// one census of the place words, one walk of each address's coercion
    /// chain (chains are disjoint), one counting sort of the bindings' uses
    /// by their address's block, and one merge of each such block's
    /// statements with its sorted uses.
    pub(super) fn accesses(
        &self,
        b: &Body,
        cx: &dyn OwnCx,
        lending: &[u32],
        places: Option<&Places>,
        topo: Option<&Topology>,
    ) -> Option<Accesses> {
        let n = b.len();
        let locals = b.local_ty.len();
        // A binding is stored once, whole, and otherwise only read through
        // or has its loan ended; a parameter or a captured local is none.
        let shared = local_flags::PARAM | local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED;
        let mut bad: Vec<bool> = (b.local_flags.iter())
            .map(|&f| {
                super::flow::charge(1);
                f & shared != 0
            })
            .collect();
        let mut store = vec![NONE; locals];
        let mut uses: Vec<(u32, u32)> = Vec::new();
        // Whole reads of a binding: the address goes on in what they
        // feed ([`Carriers::trace`]).
        let mut flows: Vec<(u32, u32)> = Vec::new();
        for i in 0..n {
            super::flow::charge(1);
            let tag = b.tags[i];
            let (oa, ob) = tag.operands();
            for (k, op) in [(0, oa), (1, ob)] {
                let word = b.data[i][k];
                if op != Op::Place || word == NONE {
                    continue;
                }
                let place = b.view(word);
                let Root::Local(l) = place.root else {
                    continue;
                };
                let Some(slot) = bad.get_mut(l as usize) else {
                    continue;
                };
                let through = || place.steps(b).next() == Some(Proj::Deref);
                let ok = match tag {
                    Tag::Store if place.whole() => {
                        let first = store[l as usize] == NONE;
                        store[l as usize] = u32_of(i);
                        first
                    }
                    Tag::Read if place.whole() => {
                        flows.push((u32_of(i), l));
                        true
                    }
                    // What a read through it yields holds no address that
                    // could outlive the access.
                    Tag::Read => {
                        through()
                            && b.data[i][1] != ReadMode::Move as u32
                            && (!cx.holds_ref(b.ty[i]) || cx.counted_refs_only(b.ty[i]))
                    }
                    Tag::LoanEnd => place.whole(),
                    _ => false,
                };
                if ok {
                    uses.push((u32_of(i), l));
                } else {
                    *slot = true;
                }
            }
        }
        let topo_built;
        let topo = if let Some(topo) = topo {
            topo
        } else {
            topo_built = Topology::new(b);
            &topo_built
        };
        // Only a binding of an element address is traced: the rest keep
        // the census's answer.
        // Each local's answer is taken once: one walk of its address's
        // coercion chain.
        let mut addressed: Vec<Option<bool>> = vec![None; locals];
        for &(_, l) in &flows {
            let l = l as usize;
            if !bad[l] && store[l] != NONE && addressed[l].is_none() {
                addressed[l] = Some(self.bound_address(b, b.data[store[l] as usize][1]) != NONE);
            }
        }
        let binds = |l: u32, bad: &[bool]| !bad[l as usize] && addressed[l as usize] == Some(true);
        if flows.iter().any(|&(_, l)| binds(l, &bad)) {
            // Each use a binding's address reaches through what it is
            // read into is a use of the binding; one that may outlive the
            // access voids it.
            let mut carriers = Carriers::new(b);
            let mut derived = Vec::new();
            for &(i, l) in &flows {
                if !binds(l, &bad) {
                    bad[l as usize] = true;
                    continue;
                }
                derived.clear();
                if carriers.trace(b, cx, topo, i as usize, &mut derived) {
                    uses.extend(derived.iter().map(|&j| (j, l)));
                } else {
                    bad[l as usize] = true;
                }
            }
            uses = by_instruction(n, &uses);
        } else {
            for &(_, l) in &flows {
                bad[l as usize] = true;
            }
        }
        let mut held = vec![NONE; locals];
        let mut any = false;
        for l in 0..locals {
            super::flow::charge(1);
            if !bad[l] && store[l] != NONE {
                held[l] = self.bound_address(b, b.data[store[l] as usize][1]);
                any |= held[l] != NONE;
            }
        }
        if !any {
            return None;
        }
        let built;
        let places = if let Some(places) = places {
            places
        } else {
            built = Places::new(b);
            &built
        };
        // The locals the bound collections are held in, and the values
        // that hold one or are read from such a place.
        let mut holder = vec![false; locals];
        let mut read_from = vec![false; n];
        for r in &mut held {
            super::flow::charge(1);
            if *r != NONE {
                match holder_of(b, places, b.data[*r as usize][0]) {
                    Holder::Outside => {}
                    Holder::Local(h) => holder[h] = true,
                    Holder::Value(v, h) => {
                        read_from[v] = true;
                        if let Some(h) = h {
                            holder[h] = true;
                        }
                    }
                    Holder::Unknown => *r = NONE,
                }
            }
        }
        let rooted = |read_from: &[bool], word: u32| match b.view(word).root {
            Root::Local(l) => holder.get(l as usize) == Some(&true),
            Root::Value(v) => read_from.get(v as usize) == Some(&true),
            _ => false,
        };
        for i in 0..n {
            super::flow::charge(1);
            read_from[i] |= match b.tags[i] {
                Tag::Read => rooted(&read_from, b.data[i][0]),
                Tag::Coerce if b.same_value_coercion(i) => Ref(b.data[i][0])
                    .as_inst()
                    .is_some_and(|v| read_from[v.0 as usize]),
                _ => false,
            };
        }
        // A use that takes such a value's count may hand its collection
        // to an owner that changes it in place.
        let mut ops = Vec::new();
        let mut takes = vec![false; n];
        for (i, slot) in takes.iter_mut().enumerate() {
            super::flow::charge(1);
            operands(b, i, &mut ops);
            *slot = ops.iter().any(|op| {
                super::flow::charge(1);
                read_from[op.value as usize] && !matches!(op.role, Role::Lend | Role::Dropped)
            });
        }
        let changes = |word: u32| !places.get(b, word).0 || rooted(&read_from, word);
        let mut consumer = vec![NONE; n];
        let fixed: Vec<bool> = (0..n)
            .map(|i| {
                super::flow::charge(1);
                let [a, w] = b.data[i];
                takes[i]
                    || match b.tags[i] {
                        // A known call's effects are the policy's.
                        Tag::Call => b.callee(i).is_none(),
                        Tag::Store | Tag::IsUnique | Tag::Drop => changes(a),
                        Tag::FlagSet | Tag::FlagClear => !places.get(b, a).0,
                        Tag::Read => {
                            let mode = ReadMode::from_u32(w);
                            let ty = b.ty[i];
                            // An undecided read of a holder's counted value may
                            // become a move of it.
                            let may_move = mode == Some(ReadMode::Use)
                                && (cx.counted(ty) || cx.holds_drop(ty) != Tri::No);
                            (mode == Some(ReadMode::Use) && matches!(b.view(a).root, Root::Ptr(_)))
                                || mode == Some(ReadMode::Move) && changes(a)
                                || may_move && rooted(&read_from, a)
                        }
                        Tag::Ref => {
                            let (own, elem) = places.get(b, a);
                            let reaches = !own || rooted(&read_from, a);
                            if w & ref_word::MUT != 0 {
                                reaches
                            } else if elem && reaches {
                                // Another address may need its own split: only
                                // its consumer's or its binding's proof spares it.
                                consumer[i] = lending.get(i).copied().unwrap_or(NONE);
                                consumer[i] == NONE
                            } else {
                                false
                            }
                        }
                        Tag::Intrinsic => {
                            matches!(IntrinsicOp::from_u32(a), None | Some(IntrinsicOp::Item))
                                || super::changed(b, i).any(|(_, v)| {
                                    Ref(v)
                                        .as_inst()
                                        .filter(|r| b.tags[r.0 as usize] == Tag::Read)
                                        .is_none_or(|r| changes(b.data[r.0 as usize][0]))
                                })
                        }
                        Tag::CallValue
                        | Tag::DefaultCall
                        | Tag::ProviderGet
                        | Tag::With
                        | Tag::ContextNew => true,
                        t => t.is_await(),
                    }
            })
            .collect();
        let end = Self::ends(b, topo, &held, &uses);
        Some(Accesses {
            end,
            consumer,
            fixed,
        })
    }

    /// The immutable local element address a binding's one store holds,
    /// through same-value coercions, each value used once.
    fn bound_address(&self, b: &Body, value: u32) -> u32 {
        let mut v = Ref(value).as_inst().map_or(NONE, |v| v.0);
        while v != NONE {
            super::flow::charge(1);
            let i = v as usize;
            if self.counts[i] != 1 {
                return NONE;
            }
            match b.tags[i] {
                Tag::Ref => break,
                Tag::Coerce if b.same_value_coercion(i) => {
                    v = Ref(b.data[i][0]).as_inst().map_or(NONE, |v| v.0);
                }
                _ => return NONE,
            }
        }
        if v == NONE {
            return NONE;
        }
        let [a, w] = b.data[v as usize];
        let element = b.view(a).steps(b).any(|s| matches!(s, Proj::Elem(_)));
        if w & ref_word::MUT == 0 && w & ref_word::LOCAL != 0 && element {
            v
        } else {
            NONE
        }
    }

    /// Each bound address's access end: the statement of the address's
    /// block holding its binding's last use. The uses arrive in
    /// instruction order, so one counting sort by block keeps each block's
    /// uses sorted, and one merge with the block's statements (each one's
    /// instructions `first..=itself`, as [`Topology::first`] numbers them)
    /// places every use. A use outside the block's statements after the
    /// address voids the binding.
    fn ends(b: &Body, topo: &Topology, held: &[u32], uses: &[(u32, u32)]) -> Vec<u32> {
        let n = b.len();
        let block_of = |l: u32| {
            let r = held[l as usize];
            if r == NONE {
                NONE
            } else {
                topo.blk[r as usize]
            }
        };
        let mut start = vec![0u32; n + 1];
        for &(_, l) in uses {
            super::flow::charge(1);
            let blk = block_of(l);
            if blk != NONE {
                start[blk as usize + 1] += 1;
            }
        }
        for k in 0..n {
            start[k + 1] += start[k];
        }
        let mut fill = start.clone();
        let mut sorted = vec![(0, 0); start[n] as usize];
        for &(i, l) in uses {
            super::flow::charge(1);
            let blk = block_of(l);
            if blk != NONE {
                sorted[fill[blk as usize] as usize] = (i, l);
                fill[blk as usize] += 1;
            }
        }
        let mut last = vec![NONE; held.len()];
        let mut void = vec![false; held.len()];
        for blk in 0..n {
            let (lo, hi) = (start[blk] as usize, start[blk + 1] as usize);
            if lo == hi {
                continue;
            }
            let statements = b.record(b.data[blk][0]);
            let mut at = 0;
            for &(i, l) in &sorted[lo..hi] {
                super::flow::charge(1);
                let (k, r) = (l as usize, held[l as usize]);
                while at < statements.len() && statements[at] < i {
                    super::flow::charge(1);
                    at += 1;
                }
                match statements.get(at) {
                    Some(&s) if i > r && topo.first[s as usize] <= i => {
                        last[k] = if last[k] == NONE { s } else { last[k].max(s) };
                    }
                    _ => void[k] = true,
                }
            }
        }
        let mut end = vec![NONE; n];
        for (k, &r) in held.iter().enumerate() {
            super::flow::charge(1);
            if r != NONE && !void[k] && last[k] != NONE {
                end[r as usize] = last[k];
            }
        }
        end
    }
}

/// `uses` in instruction order, by one counting sort: O(n + uses).
fn by_instruction(n: usize, uses: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut start = vec![0u32; n + 1];
    for &(i, _) in uses {
        super::flow::charge(1);
        start[i as usize + 1] += 1;
    }
    for k in 0..n {
        start[k + 1] += start[k];
    }
    let mut out = vec![(0, 0); uses.len()];
    for &(i, l) in uses {
        let at = &mut start[i as usize];
        out[*at as usize] = (i, l);
        *at += 1;
    }
    out
}

/// What may carry a binding's address on from a whole read of it, as an
/// inlined walker's copy does: `let mut w = OrderWalker { other: other, ..
/// }` keeps it in `w.other`, and each member's step reads `w.other` and
/// lends a reference to a field through it. Like LLVM's capture tracking
/// (`PointerMayBeCaptured`), the trace follows each value and local the
/// address flows into and gives up at any use that could keep it past
/// the access.
struct Carriers {
    /// Value `v`'s users are `rows[at[v]..at[v + 1]]`.
    at: Vec<u32>,
    rows: Vec<(u32, Role)>,
    /// Local `l`'s place users are `places[local_at[l]..local_at[l + 1]]`,
    /// as (instruction, place word).
    local_at: Vec<u32>,
    places: Vec<(u32, u32)>,
    /// Values and locals a trace reached: each is reached from one
    /// definition, so a second reach is another address's and voids it.
    seen: Vec<bool>,
    seen_local: Vec<bool>,
}

/// What [`Carriers::trace`] follows.
#[derive(Clone, Copy)]
enum Carrier {
    /// A value that is the address, or a shared reference to a part of
    /// its referent.
    Value(usize),
    /// A struct value whose part `k` is one.
    Part(usize, u32),
    /// A local whose one whole store (the instruction) holds one, in
    /// field `k` when given.
    Local(usize, u32, Option<u32>),
}

impl Carriers {
    fn new(b: &Body) -> Self {
        let n = b.len();
        let locals = b.local_ty.len();
        let mut ops = Vec::new();
        let (mut at, mut rows) = (Vec::new(), Vec::new());
        super::use_rows(
            b,
            &mut ops,
            |_, op| Some(op.role),
            Role::Lend,
            (&mut at, &mut rows),
        );
        let rooted = |i: usize, k: usize| {
            let (oa, ob) = b.tags[i].operands();
            let op = if k == 0 { oa } else { ob };
            let word = b.data[i][k];
            if op != Op::Place || word == NONE {
                return None;
            }
            match b.view(word).root {
                Root::Local(l) if (l as usize) < locals => Some((l as usize, word)),
                _ => None,
            }
        };
        let mut local_at = vec![0u32; locals + 1];
        for i in 0..n {
            super::flow::charge(1);
            for k in 0..2 {
                if let Some((l, _)) = rooted(i, k) {
                    local_at[l + 1] += 1;
                }
            }
        }
        for l in 0..locals {
            local_at[l + 1] += local_at[l];
        }
        let mut next = local_at.clone();
        let mut places = vec![(0, 0); local_at[locals] as usize];
        for i in 0..n {
            for k in 0..2 {
                if let Some((l, word)) = rooted(i, k) {
                    places[next[l] as usize] = (u32_of(i), word);
                    next[l] += 1;
                }
            }
        }
        Self {
            at,
            rows,
            local_at,
            places,
            seen: vec![false; n],
            seen_local: vec![false; locals],
        }
    }

    /// Whether everything the whole read `read` of a binding feeds only
    /// lends the address within the body: each use, collected into
    /// `out`, is a read through it whose result holds no address, a
    /// shared reference to a part of its referent (traced on), a
    /// same-value coercion or whole read of it, a block's value, an
    /// argument of a call whose result holds no address, its loan's end
    /// or drop, a match on it, its one store into a local no closure
    /// shares (traced on), or a struct part stored once into such a local,
    /// whose field is then only read. Each value and local is visited
    /// once over all traces of a body.
    fn trace(
        &mut self,
        b: &Body,
        cx: &dyn OwnCx,
        topo: &Topology,
        read: usize,
        out: &mut Vec<u32>,
    ) -> bool {
        let shared = local_flags::PARAM | local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED;
        let no_address = |t| !cx.holds_ref(t) || cx.counted_refs_only(t);
        let part_steps = |word: u32| {
            let mut steps = b.view(word).steps(b);
            steps.next() == Some(Proj::Deref)
                && steps.all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)))
        };
        let through = |word: u32| b.view(word).steps(b).next() == Some(Proj::Deref);
        let mut work = vec![Carrier::Value(read)];
        while let Some(c) = work.pop() {
            super::flow::charge(1);
            match c {
                Carrier::Value(v) | Carrier::Part(v, _) => {
                    if std::mem::replace(&mut self.seen[v], true) && v != read {
                        return false;
                    }
                    let part = match c {
                        Carrier::Part(_, k) => Some(k),
                        _ => None,
                    };
                    let (lo, hi) = (self.at[v] as usize, self.at[v + 1] as usize);
                    for &(j, role) in &self.rows[lo..hi] {
                        super::flow::charge(1);
                        let j = j as usize;
                        let [a, w] = b.data[j];
                        out.push(u32_of(j));
                        let next = match (b.tags[j], part) {
                            (Tag::Store, _) if w == u32_of(v) => match b.view(a).root {
                                Root::Local(l)
                                    if b.view(a).whole()
                                        && b.local_flags
                                            .get(l as usize)
                                            .is_some_and(|f| f & shared == 0) =>
                                {
                                    Some(Carrier::Local(l as usize, u32_of(j), part))
                                }
                                _ => return false,
                            },
                            (Tag::NewStruct, None) => {
                                let parts = b.record(w);
                                let mut at = (0..parts.len()).filter(|&k| parts[k] == u32_of(v));
                                match (at.next(), at.next()) {
                                    (Some(k), None) => Some(Carrier::Part(j, u32_of(k))),
                                    _ => return false,
                                }
                            }
                            (Tag::Break, None) if w == u32_of(v) => {
                                let block = b.label_inst.get(a as usize).copied();
                                match Self::joined(b, topo, block) {
                                    Some(o) => Some(Carrier::Value(o)),
                                    None => return false,
                                }
                            }
                            (Tag::Block, None) if role == Role::Tail => {
                                match Self::joined(b, topo, Some(u32_of(j))) {
                                    Some(o) => Some(Carrier::Value(o)),
                                    None => return false,
                                }
                            }
                            (Tag::Coerce, None) if b.same_value_coercion(j) => {
                                Some(Carrier::Value(j))
                            }
                            (Tag::Call, None)
                                if matches!(role, Role::Arg(_)) && no_address(b.ty[j]) =>
                            {
                                None
                            }
                            (Tag::Match, None) if a == u32_of(v) => None,
                            (Tag::LoanEnd | Tag::Drop, _) if b.view(a).whole() => None,
                            (Tag::Read, None) if b.view(a).whole() => Some(Carrier::Value(j)),
                            (Tag::Read, None)
                                if through(a)
                                    && w != ReadMode::Move as u32
                                    && no_address(b.ty[j]) =>
                            {
                                None
                            }
                            (Tag::Ref, None) if w & ref_word::MUT == 0 && part_steps(a) => {
                                Some(Carrier::Value(j))
                            }
                            _ => return false,
                        };
                        work.extend(next);
                    }
                }
                Carrier::Local(l, store, field) => {
                    if std::mem::replace(&mut self.seen_local[l], true) {
                        return false;
                    }
                    let (lo, hi) = (self.local_at[l] as usize, self.local_at[l + 1] as usize);
                    for &(j, word) in &self.places[lo..hi] {
                        super::flow::charge(1);
                        let j = j as usize;
                        let tag = b.tags[j];
                        let place = b.view(word);
                        if tag == Tag::Store && j == store as usize && place.whole() {
                            out.push(u32_of(j));
                            continue;
                        }
                        let steps: Vec<Proj> = place.steps(b).collect();
                        super::flow::charge(steps.len());
                        // The steps after the field that holds the address.
                        let rest = match (field, steps.first()) {
                            (None, _) => &steps[..],
                            (Some(k), Some(&Proj::Field(f))) if f == k => &steps[1..],
                            // A field other than the one holding the
                            // address reaches none of it.
                            (Some(_), Some(&Proj::Field(_))) => continue,
                            (Some(_), _) => {
                                if matches!(tag, Tag::LoanEnd | Tag::Drop) && place.whole() {
                                    out.push(u32_of(j));
                                    continue;
                                }
                                return false;
                            }
                        };
                        out.push(u32_of(j));
                        let rest_whole = rest.is_empty();
                        let rest_through = rest.first() == Some(&Proj::Deref);
                        let rest_part = rest_through
                            && rest[1..]
                                .iter()
                                .all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_)));
                        let [_, w] = b.data[j];
                        let next = match tag {
                            Tag::Store if j == store as usize && place.whole() => None,
                            Tag::LoanEnd | Tag::Drop if place.whole() => None,
                            Tag::Read if rest_whole => Some(Carrier::Value(j)),
                            Tag::Read
                                if rest_through
                                    && w != ReadMode::Move as u32
                                    && no_address(b.ty[j]) =>
                            {
                                None
                            }
                            Tag::Ref if rest_part && w & ref_word::MUT == 0 => {
                                Some(Carrier::Value(j))
                            }
                            _ => return false,
                        };
                        work.extend(next);
                    }
                }
            }
        }
        true
    }

    /// The value a block's exit gives: its owner's, when the owner takes
    /// its block's tail.
    fn joined(b: &Body, topo: &Topology, block: Option<u32>) -> Option<usize> {
        let block = block.filter(|&x| x != NONE)?;
        let owner = *topo.owner.get(block as usize)?;
        (owner != NONE && super::owner_takes_tail(b, owner, block)).then_some(owner as usize)
    }
}

/// Where a bound address's collection is held ([`holder_of`]).
enum Holder {
    /// Outside the body's private storage: only a write the effect
    /// summaries count reaches it.
    Outside,
    /// In a local.
    Local(usize),
    /// In a value, read from a local's place when the local is given.
    Value(usize, Option<usize>),
    /// Somewhere the proof cannot name: an alias of private storage.
    Unknown,
}

fn holder_of(b: &Body, places: &Places, word: u32) -> Holder {
    if !places.get(b, word).0 {
        return Holder::Outside;
    }
    let deref = |w: u32| b.view(w).steps(b).any(|s| matches!(s, Proj::Deref));
    if deref(word) {
        return Holder::Unknown;
    }
    match b.view(word).root {
        Root::Local(h) => Holder::Local(h as usize),
        Root::Value(v) => {
            let v = v as usize;
            if b.tags[v] != Tag::Read {
                return Holder::Value(v, None);
            }
            let read = b.data[v][0];
            match b.view(read).root {
                Root::Local(h) if !deref(read) => Holder::Value(v, Some(h as usize)),
                _ => Holder::Unknown,
            }
        }
        _ => Holder::Unknown,
    }
}

impl Accesses {
    /// Per bound address, how far its proved access reaches, or `NONE`
    /// where something in it may change its collection. `writes(call)` is
    /// the call policy. With `extend`, a call is only a condition: an
    /// address the access holds extends it to the end of its own access or
    /// to its consumer, so every call that could cost the proof lies in
    /// `(address, reach]` ([`super::WriteEffects::equation_in`] makes each
    /// one an edge). Without, the answer is final.
    ///
    /// cost: O(instructions). The addresses go last to first; a scan stops
    /// at its first change and jumps over each address it holds whose
    /// access is proved, so each instruction is scanned for at most one
    /// address.
    pub(super) fn reach(
        &self,
        b: &Body,
        writes: &mut dyn FnMut(usize) -> bool,
        extend: bool,
    ) -> Vec<u32> {
        let n = b.len();
        let mut reach = vec![NONE; n];
        for r in (0..n).rev() {
            super::flow::charge(1);
            if self.end[r] == NONE {
                continue;
            }
            let mut e = self.end[r] as usize;
            let mut p = r + 1;
            let proved = loop {
                if p > e {
                    break true;
                }
                super::flow::charge(1);
                if self.end[p] != NONE {
                    if reach[p] == NONE {
                        break false;
                    }
                    if extend {
                        e = e.max(reach[p] as usize);
                    }
                    p = reach[p] as usize + 1;
                    continue;
                }
                let call = self.consumer[p];
                let changes = if call != NONE {
                    if extend {
                        e = e.max(call as usize);
                    }
                    writes(call as usize)
                } else if b.tags[p] == Tag::Call && !self.fixed[p] {
                    writes(p)
                } else {
                    self.fixed[p]
                };
                if changes {
                    break false;
                }
                p += 1;
            };
            if proved {
                reach[r] = u32_of(e);
            }
        }
        reach
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Callee;
    use crate::ir::{
        BodyKind, Coercion, Place, PlaceRoot, Proj, Providers, TirBuilder, local_flags,
    };
    use crate::own::WriteEffects;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};
    use std::cell::Cell;

    const LOCAL_REF: Ty = Ty(1_000_004);
    struct Cx(Cell<bool>);
    crate::own::test_cx::own_cx!(
        Cx,
        [temporary_owner_name, parts],
        lent = [pass, pass_value, received, holds_coll],
        {
            fn counted(&self, ty: Ty) -> bool {
                ty == Ty::STRING
            }
            fn holds_drop(&self, ty: Ty) -> Tri {
                if ty == Ty::I32 { Tri::No } else { Tri::Maybe }
            }
            fn may_write(&self, c: &Callee) -> bool {
                self.0.get() || matches!(c, Callee::Item { def, .. } if *def == DefId::from_raw(9))
            }

            fn holds_ref(&self, ty: Ty) -> bool {
                ty == LOCAL_REF
            }
            fn suspending(&self, _: DefId) -> bool {
                false
            }
        }
    );
    fn call(b: &mut TirBuilder, def: u32, arg: &[crate::ir::Ref], ty: Ty) {
        b.call(
            &Callee::Item {
                def: DefId::from_raw(def),
                targs: TyList::EMPTY,
            },
            arg,
            Providers::None,
            ty,
            NodeIdx::from_raw(1),
        );
    }
    fn body(width: usize, depth: usize, control: usize) -> Result<(Body, Vec<usize>), String> {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        let local = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, n);
        let index = b.const_value(Ty::I32, 0);
        let mut refs = Vec::new();
        for _ in 0..width {
            let place = b.place(&Place {
                root: PlaceRoot::Local(local),
                proj: vec![Proj::Elem(index)],
            });
            let mut r = b.emit(
                Tag::Ref,
                place,
                ref_word::LOCAL | if control == 1 { ref_word::MUT } else { 0 },
                LOCAL_REF,
                n,
            );
            refs.push(r.0 as usize);
            for _ in 0..depth {
                r = b.coerce(Coercion::Identity, NONE, r, LOCAL_REF, n);
            }
            if control == 4 {
                let changed = b.const_str("changed");
                b.set(local, changed, n);
            }
            if control == 7 {
                b.get(local, Ty::STRING, n);
            }
            if control == 6 {
                call(&mut b, 8, &[], Ty::VOID);
            }
            call(
                &mut b,
                if control == 5 { 9 } else { 8 },
                &[r],
                if control == 3 { LOCAL_REF } else { Ty::VOID },
            );
            if control == 2 {
                call(&mut b, 8, &[r], Ty::VOID);
            }
        }
        let root = b.close_block(block, None, Ty::VOID, n);
        Ok((b.finish(root, &[]).map_err(|e| format!("{e:?}"))?, refs))
    }
    #[test]
    fn only_one_readonly_nonretaining_call_without_intervening_effects_is_admitted()
    -> Result<(), String> {
        for control in 0..8 {
            let (body, refs) = body(1, 3, control)?;
            let cx = Cx(Cell::new(false));
            let elements = Calls::new(&body).elements(&body, &cx, &Topology::new(&body));
            assert_eq!(elements[refs[0]], control == 0, "control {control}");
        }
        Ok(())
    }
    #[test]
    fn integrated_effect_queries_count_linear_work_across_width_and_coercion_depth()
    -> Result<(), String> {
        for (width, depth) in [(1, 1), (1000, 1), (1, 20), (1000, 20)] {
            let (body, _) = body(width, depth, 0)?;
            let cx = Cx(Cell::new(false));
            let (effects, work) = super::super::flow::work::measure(|| {
                let effects = WriteEffects::new(&body);
                assert!(!effects.writes(&cx));
                effects
            });
            assert!(
                work <= 16 * body.len() + body.local_ty.len(),
                "{width}x{depth}: {work}"
            );
            cx.0.set(true);
            assert!(
                effects.writes(&cx),
                "cached index must not freeze callee effects"
            );
        }
        Ok(())
    }

    /// An element address held by an inline reference binding, the form a
    /// read-only reader's inlined copy leaves: `list` is the collection's
    /// holder, or with `through`, a parameter reference to it.
    struct Bound {
        b: TirBuilder,
        list: hd_base::LocalId,
        index: crate::ir::Ref,
        n: NodeIdx,
    }

    impl Bound {
        fn new(through: bool) -> Self {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let ty = if through { LOCAL_REF } else { Ty::STRING };
            let list = b.local(ty, Symbol::NONE, local_flags::PARAM, n);
            let index = b.const_value(Ty::I32, 0);
            Self { b, list, index, n }
        }
        /// `&list[0]`, or `&(*list)[0]`.
        fn address(&mut self, through: bool) -> crate::ir::Ref {
            let mut proj = vec![Proj::Elem(self.index)];
            if through {
                proj.insert(0, Proj::Deref);
            }
            let place = self.b.place(&Place {
                root: PlaceRoot::Local(self.list),
                proj,
            });
            self.b
                .emit(Tag::Ref, place, ref_word::LOCAL, LOCAL_REF, self.n)
        }
        /// [`Self::address`] stored into a fresh binding.
        fn bind(&mut self, through: bool) -> (hd_base::LocalId, usize) {
            let r = self.address(through);
            let binding = self.b.local(LOCAL_REF, Symbol::NONE, 0, self.n);
            self.b.set(binding, r, self.n);
            (binding, r.0 as usize)
        }
        /// `*binding`, a scalar.
        fn read(&mut self, binding: hd_base::LocalId) {
            let place = self.b.place(&Place {
                root: PlaceRoot::Local(binding),
                proj: vec![Proj::Deref],
            });
            self.b
                .emit(Tag::Read, place, ReadMode::Use as u32, Ty::I32, self.n);
        }
        /// A loop that runs `inside` once.
        fn in_loop(&mut self, inside: impl FnOnce(&mut Self)) {
            let lp = self.b.open_loop();
            let block = self.b.open_block();
            inside(self);
            self.b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, self.n);
            let body = self.b.close_block(block, None, Ty::VOID, self.n);
            self.b.close_loop(lp, body, Ty::VOID, self.n);
        }
    }

    #[test]
    fn an_inline_binding_keeps_its_address_read_only_unless_its_access_may_change_it()
    -> Result<(), String> {
        for control in 0..14 {
            let mut t = Bound::new(false);
            let root = t.b.open_block();
            let (binding, r) = t.bind(false);
            match control {
                1 => call(&mut t.b, 9, &[], Ty::VOID),
                2 => call(&mut t.b, 8, &[], Ty::VOID),
                3 => {
                    let changed = t.b.const_str("changed");
                    t.b.set(t.list, changed, t.n);
                }
                _ => {}
            }
            match control {
                // A write after the last use, inside a loop the access
                // began outside of, runs while the access lives.
                6 => t.in_loop(|t| {
                    t.read(binding);
                    call(&mut t.b, 9, &[], Ty::VOID);
                }),
                7 => t.in_loop(|t| {
                    t.read(binding);
                    call(&mut t.b, 8, &[], Ty::VOID);
                }),
                _ => t.read(binding),
            }
            match control {
                // The binding's value handed to a call whose result may
                // hold it.
                4 => {
                    let v = t.b.get(binding, LOCAL_REF, t.n);
                    call(&mut t.b, 8, &[v], LOCAL_REF);
                }
                // Read whole and kept in a walker, as a derived `cmp`
                // copy keeps `other`: only read through there.
                9..=13 => {
                    let v = t.b.get(binding, LOCAL_REF, t.n);
                    let parts = t.b.refs_record(&[t.index, v]);
                    let walker = t.b.emit(Tag::NewStruct, NONE, parts, Ty::I32, t.n);
                    let w = t.b.local(Ty::I32, Symbol::NONE, 0, t.n);
                    t.b.set(w, walker, t.n);
                    let field = |t: &mut Bound, k: u32| {
                        t.b.place(&Place {
                            root: PlaceRoot::Local(w),
                            proj: vec![Proj::Field(k)],
                        })
                    };
                    let other = field(&mut t, 1);
                    let held =
                        t.b.emit(Tag::Read, other, ReadMode::Use as u32, LOCAL_REF, t.n);
                    let through = t.b.place(&Place {
                        root: PlaceRoot::Value(held),
                        proj: vec![Proj::Deref],
                    });
                    t.b.emit(Tag::Read, through, ReadMode::Use as u32, Ty::I32, t.n);
                    match control {
                        // Its other field changes: no business of the address.
                        10 => {
                            let index = field(&mut t, 0);
                            t.b.emit(Tag::Store, index, t.index.0, Ty::VOID, t.n);
                        }
                        // The walker's field the address is in is replaced.
                        11 => {
                            let replaced = field(&mut t, 1);
                            t.b.emit(Tag::Store, replaced, v.0, Ty::VOID, t.n);
                        }
                        // The whole walker is lent mutably: anything may
                        // keep the address.
                        12 => {
                            let whole = t.b.place(&Place::local(w));
                            t.b.emit(
                                Tag::Ref,
                                whole,
                                ref_word::LOCAL | ref_word::MUT,
                                LOCAL_REF,
                                t.n,
                            );
                        }
                        // The walker is returned.
                        13 => {
                            let whole = t.b.get(w, Ty::I32, t.n);
                            t.b.emit(Tag::Return, whole.0, NONE, Ty::NEVER, t.n);
                        }
                        _ => {}
                    }
                }
                5 => {
                    let other = t.address(false);
                    t.b.set(binding, other, t.n);
                }
                // After the access: no longer its business.
                8 => call(&mut t.b, 9, &[], Ty::VOID),
                _ => {}
            }
            let root = t.b.close_block(root, None, Ty::VOID, t.n);
            let body = t.b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let cx = Cx(Cell::new(false));
            let elements = Calls::new(&body).elements(&body, &cx, &Topology::new(&body));
            let admitted = matches!(control, 0 | 2 | 7 | 8 | 9 | 10);
            assert_eq!(elements[r], admitted, "control {control}");
        }
        Ok(())
    }

    /// `width` bound addresses, each read whole into a walker local and
    /// on through `depth` rebinding locals before a read through it: one
    /// trace visits each value and local once, so the proof's work stays
    /// linear in the body.
    #[test]
    fn carried_addresses_are_traced_in_linear_work() -> Result<(), String> {
        let mut per_row = Vec::new();
        for (width, depth) in [(100, 20), (1_000, 20), (1_000, 1)] {
            let mut t = Bound::new(false);
            let root = t.b.open_block();
            let mut addresses = Vec::new();
            for _ in 0..width {
                let (binding, r) = t.bind(false);
                addresses.push(r);
                let mut v = t.b.get(binding, LOCAL_REF, t.n);
                let parts = t.b.refs_record(&[t.index, v]);
                let walker = t.b.emit(Tag::NewStruct, NONE, parts, Ty::I32, t.n);
                let w = t.b.local(Ty::I32, Symbol::NONE, 0, t.n);
                t.b.set(w, walker, t.n);
                let other = t.b.place(&Place {
                    root: PlaceRoot::Local(w),
                    proj: vec![Proj::Field(1)],
                });
                v =
                    t.b.emit(Tag::Read, other, ReadMode::Use as u32, LOCAL_REF, t.n);
                for _ in 0..depth {
                    let next = t.b.local(LOCAL_REF, Symbol::NONE, 0, t.n);
                    t.b.set(next, v, t.n);
                    v = t.b.get(next, LOCAL_REF, t.n);
                }
                let through = t.b.place(&Place {
                    root: PlaceRoot::Value(v),
                    proj: vec![Proj::Deref],
                });
                t.b.emit(Tag::Read, through, ReadMode::Use as u32, Ty::I32, t.n);
            }
            let root = t.b.close_block(root, None, Ty::VOID, t.n);
            let body = t.b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let cx = Cx(Cell::new(false));
            let topo = Topology::new(&body);
            let (elements, work) =
                super::super::flow::work::measure(|| Calls::new(&body).elements(&body, &cx, &topo));
            assert!(addresses.iter().all(|&r| elements[r]));
            let rows = body.len() + body.local_ty.len();
            assert!(work <= 24 * rows, "{width}x{depth}: {work} for {rows}");
            per_row.push((work * 100 / rows, width, depth));
        }
        // Ten times as wide costs the same per row (21.46 at depth 20).
        assert!(per_row[1].0 <= per_row[0].0 + 1, "{per_row:?}");
        Ok(())
    }

    /// Through a parameter, the address's split would write the caller's
    /// collection: the summary keeps it as an edge on each call in the
    /// access, and needs no edge when the access holds no call.
    #[test]
    fn a_bound_address_through_a_parameter_writes_only_if_a_call_in_its_access_does()
    -> Result<(), String> {
        for with_call in [false, true] {
            let mut t = Bound::new(true);
            let root = t.b.open_block();
            let (binding, _) = t.bind(true);
            if with_call {
                call(&mut t.b, 8, &[], Ty::VOID);
            }
            t.read(binding);
            let root = t.b.close_block(root, None, Ty::VOID, t.n);
            let body = t.b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let effects = WriteEffects::new(&body);
            let cx = Cx(Cell::new(false));
            assert!(!effects.writes(&cx), "with_call {with_call}");
            cx.0.set(true);
            assert_eq!(effects.writes(&cx), with_call, "with_call {with_call}");
            let equation = effects.equation(&cx);
            assert!(!equation.direct.any());
        }
        Ok(())
    }

    /// `width` bindings whose accesses all overlap, their uses `depth`
    /// scopes deep, one call among them: the insertion proof and the
    /// summary's edges both cost linear work, and the summary has one edge
    /// for the call however many accesses hold it.
    #[test]
    fn overlapping_bound_accesses_cost_linear_work_across_width_and_depth() -> Result<(), String> {
        for (width, depth) in [(1, 1), (1000, 1), (1, 20), (1000, 20)] {
            let mut t = Bound::new(true);
            let root = t.b.open_block();
            let bindings: Vec<_> = (0..width).map(|_| t.bind(true).0).collect();
            let mut scopes = Vec::new();
            for _ in 0..depth {
                scopes.push((t.b.open_scope(), t.b.open_block()));
            }
            call(&mut t.b, 8, &[], Ty::VOID);
            for &binding in &bindings {
                t.read(binding);
            }
            while let Some((scope, block)) = scopes.pop() {
                let inside = t.b.close_block(block, None, Ty::VOID, t.n);
                t.b.close_scope(scope, inside, Ty::VOID, t.n);
            }
            let root = t.b.close_block(root, None, Ty::VOID, t.n);
            let body = t.b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let cx = Cx(Cell::new(false));
            let limit = 24 * body.len() + body.local_ty.len();
            let (elements, work) = super::super::flow::work::measure(|| {
                Calls::new(&body).elements(&body, &cx, &Topology::new(&body))
            });
            assert!(work <= limit, "{width}x{depth}: insertion {work} > {limit}");
            assert_eq!(elements.iter().filter(|&&e| e).count(), width);
            let (equation, work) =
                super::super::flow::work::measure(|| WriteEffects::new(&body).equation(&cx));
            // The summary's figure includes building the body's effect
            // index (places, allocation origins), as the existing queries do.
            let limit = 32 * body.len() + body.local_ty.len();
            assert!(work <= limit, "{width}x{depth}: summary {work} > {limit}");
            assert!(!equation.direct.any());
            let held = equation
                .calls
                .iter()
                .filter(|c| matches!(c.transfer, super::super::memory_effects::Transfer::Any(_)))
                .count();
            assert_eq!(held, 1, "{width}x{depth}");
        }
        Ok(())
    }
}
