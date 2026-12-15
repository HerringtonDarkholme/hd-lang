//! Each local's stores ([`Body::stored_local`]), built once per body for
//! every pass that asks which values a local holds.

use super::{Body, NONE, Nest, Proj, ReadMode, Root, Tag, Topology, csr, place, u32_of};

/// Each local's `Store`s into all or part of it, in instruction order:
/// compressed rows of (store, stored value), the value `NONE` for a store
/// into a part. `stores[l]` is local `l`'s row. One pass over the body and
/// a counting sort: O(instructions + locals + distinct place projection words).
#[derive(Debug, Default)]
pub struct LocalStores {
    at: Vec<u32>,
    rows: Vec<(u32, u32)>,
}

impl LocalStores {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        let mut places = hd_base::HashMap::default();
        let stores: Vec<(u32, u32, u32)> = (0..b.len())
            .filter_map(|i| {
                work!(1);
                if b.tags[i] != super::Tag::Store {
                    return None;
                }
                let word = b.data[i][0];
                let (l, whole) = if word & super::place::BARE_LOCAL != 0 {
                    b.stored_local(i)
                } else {
                    *places.entry(word).or_insert_with(|| {
                        work!({
                            let view = b.view(word);
                            (view.to - view.from) as usize
                        });
                        b.stored_local(i)
                    })
                }?;
                Some((l.raw(), u32_of(i), if whole { b.data[i][1] } else { NONE }))
            })
            .collect();
        let rows = stores.iter().enumerate().map(|(k, s)| (s.0, u32_of(k)));
        let (at, order) = csr(b.local_ty.len(), rows);
        let rows = order
            .iter()
            .map(|&k| (stores[k as usize].1, stores[k as usize].2));
        Self {
            at,
            rows: rows.collect(),
        }
    }

    /// The value of local `l`'s one store, when it stores all of `l`.
    #[must_use]
    pub fn unique(&self, l: usize) -> Option<u32> {
        match self[l] {
            [(_, value)] if value != NONE => Some(value),
            _ => None,
        }
    }
}

impl std::ops::Index<usize> for LocalStores {
    type Output = [(u32, u32)];

    /// Local `l`'s stores; none for a local the body does not have.
    fn index(&self, l: usize) -> &Self::Output {
        match (self.at.get(l), self.at.get(l + 1)) {
            (Some(&from), Some(&to)) => &self.rows[from as usize..to as usize],
            _ => &[],
        }
    }
}

/// LLVM SCCP tracks a struct's elements separately. Here a whole definition
/// supplies every untouched field lazily, without expanding a wide record at
/// each store. Explicit overwrites use the existing straight-line GVN rule.
/// A unique initializer also works inside a loop: definite initialization
/// requires every use of an unaliased, non-parameter local to follow it.
///
/// One index for all consumers. O(rows + locals + capture and storage rows +
/// distinct dynamic-reference record words), expected constant-time lookups.
/// Each place inspects at most two projections. No recursive alias search.
#[derive(Default)]
pub struct FieldStores {
    roots: Vec<RootInfo>,
    members: hd_base::HashMap<(u32, u32), Definition>,
    reads: hd_base::HashMap<usize, (u32, u32)>,
    values: hd_base::HashMap<usize, u32>,
}

#[derive(Default)]
struct RootInfo {
    escaped: bool,
    // Preorder is meaningful within one control-flow tree. A closure
    // owning other locals does not expose this one. A cross-tree use
    // rules it out even before capture metadata has been finalized.
    sub: Option<u32>,
    changed: bool,
    whole: Definition,
    /// The one `Ref` that lends the local, its only route out, and its
    /// entry; `NONE` for any other local ([`FieldStores::lent_fields`]).
    lent: (u32, u32),
    /// The fields stored one by one.
    fields: Vec<u32>,
    /// The lent local's known fields at its lend.
    known: Vec<(u32, u32)>,
}

#[derive(Default)]
struct Definition {
    multiple: bool,
    last: Option<(u32, u32)>,
}

impl Definition {
    fn record(&mut self, row: u32, value: u32, entry: &impl Fn(usize) -> u32) {
        self.multiple |= self.last.is_some();
        if self
            .last
            .is_none_or(|(old, _)| entry(old as usize) < entry(row as usize))
        {
            self.last = Some((row, value));
        }
    }
}

impl FieldStores {
    /// The stored value reaching a copy read, if proven.
    #[must_use]
    pub fn reaching(&self, read: usize) -> Option<u32> {
        self.values.get(&read).copied()
    }

    /// The local and member of an exact copy read on unexposed storage.
    #[must_use]
    pub fn field(&self, read: usize) -> Option<(u32, u32)> {
        self.reads
            .get(&read)
            .copied()
            .filter(|&(l, _)| !self.roots[l as usize].escaped)
    }

    /// The sole explicit member write, when the whole initialization and
    /// this update are the only definitions a recurrence needs to check.
    #[must_use]
    pub fn single_update(&self, local: u32, member: u32) -> Option<(u32, u32)> {
        self.initializer(local as usize)?;
        let d = self.members.get(&(local, member))?;
        if d.multiple {
            return None;
        }
        d.last
    }

    /// Reuse a caller's existing structural index.
    #[must_use]
    pub fn with_nest(body: &Body, topo: &Topology, nest: &Nest, visit: &mut impl FnMut()) -> Self {
        // Loop facts also query whole-local exposure and immutable
        // aliases in bodies with no projected reads.
        Self::index(body, topo, |i| nest.entry(u32_of(i)), visit)
    }

    fn candidate(body: &Body, visit: &mut impl FnMut()) -> bool {
        body.tags.iter().enumerate().any(|(i, tag)| {
            visit();
            *tag == Tag::Read
                && body.data[i][1] == ReadMode::Copy as u32
                && body.data[i][0] & place::BARE_LOCAL == 0
                && field(body, body.data[i][0]).is_some()
        })
    }

    #[must_use]
    pub fn new(body: &Body) -> Self {
        Self::with_work(body, &mut || {})
    }

    /// Count visits in the field analysis, excluding the common topology.
    #[must_use]
    pub fn with_work(body: &Body, visit: &mut impl FnMut()) -> Self {
        if !Self::candidate(body, visit) {
            return Self::default();
        }
        let topo = Topology::new(body);
        let nest = Nest::new(body, &topo);
        Self::index(body, &topo, |i| nest.entry(u32_of(i)), visit)
    }

    /// The index with every local lent once by a `Ref` too, whether or not
    /// the body reads a field: what [`Self::lent_fields`] answers.
    #[must_use]
    pub fn for_lends(body: &Body) -> Self {
        if body.sub_root.len() != 1 || !body.tags.contains(&Tag::Ref) {
            return Self::default();
        }
        let topo = Topology::new(body);
        let nest = Nest::new(body, &topo);
        Self::index(body, &topo, |i| nest.entry(u32_of(i)), &mut || {})
    }

    /// The fields of the local that `Ref` row `lend` lends whole, with the
    /// value each holds when the lend is taken, where the straight-line
    /// stores and the whole initializer prove it, by the rule a field read
    /// is proven by. Only a local whose one route out is this lend, not a
    /// parameter, not in storage and never dropped: no other borrow can
    /// have written it first. As LLVM's argument promotion passes a local
    /// struct's fields as scalars, and IPSCCP then propagates the constant
    /// ones into the callee. Empty for any other row.
    #[must_use]
    pub fn lent_fields(&self, body: &Body, lend: usize) -> &[(u32, u32)] {
        let p = body.view(body.data[lend][0]);
        match (p.root, p.whole()) {
            (Root::Local(l), true) => self
                .roots
                .get(l as usize)
                .filter(|r| r.lent.0 == u32_of(lend))
                .map_or(&[], |r| &r.known[..]),
            _ => &[],
        }
    }

    /// The unique whole initializer behind a lend. This is a scheduling
    /// dependency only. After an initializer is inlined, `lent_fields` must
    /// prove each value again, including any intervening writes and loops.
    #[must_use]
    pub fn lent_initializer(&self, body: &Body, lend: usize) -> Option<u32> {
        let place = body.view(body.data[lend][0]);
        let root = self.roots.get(place.local()? as usize)?;
        if !place.whole() || root.lent.0 != u32_of(lend) || root.whole.multiple {
            return None;
        }
        let (_, value) = root.whole.last?;
        Some(super::Ref(value).as_inst()?.0)
    }

    /// Use the caller's block preorder. An unreachable instruction has entry NONE.
    #[must_use]
    pub fn with_preorder(body: &Body, topo: &Topology, entry: &[u32]) -> Self {
        if !Self::candidate(body, &mut || {}) {
            return Self::default();
        }
        Self::index(body, topo, |i| entry[i], &mut || {})
    }

    fn index(
        body: &Body,
        topo: &Topology,
        entry: impl Fn(usize) -> u32,
        visit: &mut impl FnMut(),
    ) -> Self {
        let (exposure, only_ref) = crate::inline::exposure_routes(body, visit);
        let mut out = Self::default();
        for (l, escaped) in exposure.into_iter().enumerate() {
            let param = body.local_flags[l] & super::local_flags::PARAM != 0;
            let lend = only_ref[l];
            visit();
            out.roots.push(RootInfo {
                escaped: escaped || param,
                lent: if lend == NONE || param {
                    (NONE, NONE)
                } else {
                    (lend, entry(lend as usize))
                },
                ..RootInfo::default()
            });
        }
        for &(_, local, _) in &body.storage {
            visit();
            out.roots[local.idx()].escaped = true;
            out.roots[local.idx()].lent = (NONE, NONE);
        }
        let mut end = NONE;
        let mut exits = vec![None; body.len()];
        for (i, &tag) in body.tags.iter().enumerate() {
            visit();
            let at = entry(i);
            let [word, mode] = body.data[i];
            if tag == Tag::Block && !topo.is_root[i] {
                let owner = topo.owner[i] as usize;
                if body.tags.get(owner) != Some(&Tag::Scope)
                    || body.data[owner][0] != u32_of(i)
                    || body.data[owner][1] == NONE
                    || !body.record(body.data[owner][1]).is_empty()
                {
                    end = end.min(at);
                }
            }
            if matches!(tag, Tag::Break | Tag::Continue | Tag::Return | Tag::ToArm) {
                end = end.min(at);
                if tag == Tag::Break
                    && let Some(&target) = body.label_inst.get(word as usize)
                    && let Some(exit) = exits.get_mut(target as usize)
                {
                    *exit = Some(if exit.is_none() { mode } else { NONE });
                }
            }
            if !matches!(tag, Tag::Read | Tag::Store | Tag::Drop) {
                continue;
            }
            let p = body.view(word);
            let Root::Local(l) = p.root else { continue };
            let root = &mut out.roots[l as usize];
            if *root.sub.get_or_insert(topo.sub[i]) != topo.sub[i] {
                root.escaped = true;
            }
            if tag == Tag::Read && mode == ReadMode::Copy as u32 {
                if let Some(key) = field(body, word) {
                    out.reads.insert(i, key);
                }
            } else if tag == Tag::Read {
                root.escaped = true;
            } else if tag != Tag::Store || at == NONE {
                root.escaped = true;
                root.lent = (NONE, NONE);
            } else if p.whole() {
                root.whole.record(u32_of(i), mode, &entry);
            } else if let Some(key) = field(body, word) {
                root.changed = true;
                if !root.fields.contains(&key.1) {
                    root.fields.push(key.1);
                }
                out.members
                    .entry(key)
                    .or_default()
                    .record(u32_of(i), mode, &entry);
            } else {
                root.escaped = true;
                root.lent = (NONE, NONE);
            }
        }
        let mut constructors = vec![NONE; body.len()];
        for (i, &tag) in body.tags.iter().enumerate() {
            visit();
            let [a, mode] = body.data[i];
            let origin = |word: u32| constructors.get(word as usize).copied().unwrap_or(NONE);
            constructors[i] = match tag {
                Tag::NewTuple | Tag::NewStruct => u32_of(i),
                Tag::Coerce
                    if matches!(body.record(mode).first().copied(),
                    Some(k) if k == super::Coercion::Identity as u32 || k == super::Coercion::Weaken as u32) =>
                {
                    origin(a)
                }
                Tag::Scope if body.record(mode).is_empty() => {
                    let tail = body.data[a as usize][1];
                    match (exits[a as usize], tail) {
                        (None, value) | (Some(value), NONE) => origin(value),
                        _ => NONE,
                    }
                }
                Tag::Read if mode == ReadMode::Copy as u32 => body
                    .local_read(i)
                    .filter(|l| out.whole_unchanged(l.idx()))
                    .and_then(|l| out.initializer(l.idx()))
                    .map_or(NONE, |(_, value)| origin(value)),
                _ => NONE,
            };
            let Some(&key) = out.reads.get(&i) else {
                continue;
            };
            let read = entry(i);
            if out.roots[key.0 as usize].escaped || read == NONE {
                continue;
            }
            if let Some(word) = out.proven(body, &constructors, end, &entry, key, read)
                && body.value_ty(word) == Some(body.ty[i])
            {
                out.values.insert(i, word);
            }
        }
        // A local lent once: its fields at the lend, by the same rule. A
        // `&mut` lend that runs again without the local's initializer
        // running first, in a loop the initializer is outside of, sees
        // what the callee wrote through the last one (#3152): its fields
        // are known at its first run only.
        for l in 0..out.roots.len() {
            let (lend, read) = out.roots[l].lent;
            if lend == NONE || read == NONE {
                continue;
            }
            let again = topo.loop_of[lend as usize];
            if again != NONE
                && body.data[lend as usize][1] & super::ref_word::MUT != 0
                && out.roots[l]
                    .whole
                    .last
                    .is_none_or(|(init, _)| topo.loop_of[init as usize] != again)
            {
                continue;
            }
            let l32 = u32_of(l);
            let record = out.roots[l]
                .whole
                .last
                .filter(|_| !out.roots[l].whole.multiple)
                .and_then(|(_, value)| {
                    body.data
                        .get(constructors.get(value as usize).copied()? as usize)
                })
                .map_or(0, |&[_, record]| body.record(record).len());
            let mut fields = out.roots[l].fields.clone();
            fields.extend((0..u32_of(record)).filter(|k| !out.roots[l].fields.contains(k)));
            let known = fields
                .into_iter()
                .filter_map(|k| {
                    visit();
                    out.proven(body, &constructors, end, &entry, (l32, k), read)
                        .map(|word| (k, word))
                })
                .collect();
            out.roots[l].known = known;
        }
        out
    }

    /// The value field `key` of its local holds at a row of entry `read`,
    /// where proven: the field's last straight-line store before it, or
    /// else the whole initializer's constructor's part.
    fn proven(
        &self,
        body: &Body,
        constructors: &[u32],
        end: u32,
        entry: &impl Fn(usize) -> u32,
        key: (u32, u32),
        read: u32,
    ) -> Option<u32> {
        let root = &self.roots[key.0 as usize];
        let whole = root
            .whole
            .last
            .map(|(row, value)| (entry(row as usize), value));
        if let Some((row, word)) = self.members.get(&key).and_then(|d| d.last)
            && whole.is_none_or(|(init, _)| init < entry(row as usize))
        {
            let at = entry(row as usize);
            (at < end && at < read).then_some(word)
        } else if let Some((at, word)) = whole
            && at < read
            && (at < end || !root.whole.multiple && !self.members.contains_key(&key))
            && let Some(&[_, record]) = body
                .data
                .get(constructors.get(word as usize).copied().unwrap_or(NONE) as usize)
        {
            body.record(record).get(key.1 as usize).copied()
        } else {
            None
        }
    }

    /// The single complete initialization, excluding aliased storage.
    #[must_use]
    pub fn initializer(&self, local: usize) -> Option<(u32, u32)> {
        let root = self.roots.get(local)?;
        if root.whole.multiple || root.escaped {
            return None;
        }
        root.whole.last
    }

    #[must_use]
    pub fn whole_unchanged(&self, local: usize) -> bool {
        self.roots
            .get(local)
            .is_some_and(|r| !r.changed && !r.escaped)
    }
}

#[cfg(test)]
mod constructor_tests;

fn field(body: &Body, word: u32) -> Option<(u32, u32)> {
    let p = body.view(word);
    let Root::Local(l) = p.root else { return None };
    let mut steps = p.steps(body);
    match (steps.next(), steps.next()) {
        (Some(Proj::Field(k)), None) => Some((l, k)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Place, PlaceRoot, Proj, local_flags};
    use super::*;
    use crate::{BodyKind, Tag, TirBuilder};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    #[test]
    fn shared_deep_store_places_have_linear_counted_census_work() -> Result<(), String> {
        for indirect in [false, true] {
            for depth in [20, 1000] {
                let mut counts = Vec::new();
                for n in [250, 1000] {
                    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                    let block = b.open_block();
                    let local = b.local(Ty(9001), Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
                    let mut proj = vec![Proj::Field(0); depth];
                    if indirect {
                        proj.push(Proj::Deref);
                    }
                    let place_word = b.place(&Place {
                        root: PlaceRoot::Local(local),
                        proj,
                    });
                    let zero = b.const_value(Ty::I32, 0);
                    for _ in 0..n {
                        b.emit(Tag::Store, place_word, zero.0, Ty::VOID, NodeIdx::NONE);
                    }
                    let block = b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
                    let body = b
                        .finish_tolerating(block, &[], &[22])
                        .map_err(|e| format!("{e:?}"))?;
                    crate::measurements::reset();
                    let stores = LocalStores::new(&body);
                    let work = crate::measurements::total();
                    assert_eq!(
                        stores[local.raw() as usize].len(),
                        if indirect { 0 } else { n }
                    );
                    assert!(
                        work <= body.len() + depth + 1,
                        "{indirect}/{depth}/{n}: {work}"
                    );
                    eprintln!(
                        "local-store census: indirect={indirect}, queries={n}, depth={depth}, work={work}"
                    );
                    counts.push(work);
                }
                assert!(counts[1] <= 4 * counts[0] + 64, "{counts:?}");
            }
        }
        Ok(())
    }
}
