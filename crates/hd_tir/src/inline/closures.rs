//! Sparse closure copies. Index an enclosing body once, then copy only a
//! selected sub-body's instructions, operand records and referenced locals.

use super::{Site, inlinable, inline_bound_calls};
use crate::ir::{CaptureMode, ReadMode, Topology, Word};
use crate::own::splice::{self, Tables};
use hd_base::{HashMap, HashSet, Range32, SliceSort as _, SubId};
use hd_types::Ty;

use crate::ir::{
    Body, BodyKind, INLINED, Loc, NONE, Op, Proj, Ref, Remap, SideRows, Tag, copy_rows, grow,
    local_flags, local_words, place, push_frame, slots, u32_of,
};

/// Shared instruction and side-row groups for all closure copies of a body.
struct Index {
    rows: Vec<Vec<usize>>,
    side: Vec<SideRows>,
    shared: Vec<Vec<u32>>,
    roots: HashSet<u32>,
    params: Vec<Vec<u32>>,
    recursive: crate::own::RecursiveBindings,
    copy_roots: Vec<Vec<(hd_base::LocalId, hd_base::LocalId)>>,
}

impl Index {
    /// O(instructions + side rows) once, independent of the number of calls.
    #[must_use]
    pub fn new(body: &Body) -> Self {
        work!(body.sub_root.len());
        let subs = body.inst_subs();
        let mut rows = vec![Vec::new(); body.sub_root.len()];
        for (i, &sub) in subs.iter().enumerate() {
            work!(1);
            rows[sub as usize].push(i);
        }
        work!(body.fallback.len() + body.held_args.len());
        work!(
            body.loan_slots
                .iter()
                .map(|row| 4 + row.path.len())
                .sum::<usize>()
        );
        let side = SideRows::group(body, rows.len(), |i| subs[i as usize] as usize);
        let mut shared = vec![Vec::new(); rows.len()];
        for &(sub, capture) in &body.inlined.shared {
            work!(1);
            shared[sub.idx()].push(capture);
        }
        work!(body.local_ty.len());
        let mut params = vec![crate::own::params(body)];
        for sub in 1..body.sub_params.len() {
            let locals = body.sub_param_locals(sub);
            work!(locals.len());
            params.push(locals.to_vec());
        }
        let mut copy_roots = vec![Vec::new(); rows.len()];
        for &(sub, snapshot, creator) in &body.inlined.captures {
            work!(1);
            copy_roots[sub.idx()].push((snapshot, creator));
        }
        let recursive = crate::own::RecursiveBindings::new(body);
        Self {
            copy_roots,
            recursive,
            params,
            roots: body.sub_root.iter().copied().collect(),
            shared,
            rows,
            side,
        }
    }

    fn extract(
        &self,
        body: &Body,
        sub: usize,
        captures: &[(u32, crate::ir::CaptureMode)],
        leading: bool,
        mut budget: usize,
    ) -> Option<(Body, HashMap<u32, u32>)> {
        let order = self.rows.get(sub)?;
        let params = self.params.get(sub)?;
        let side = self.side.get(sub)?;
        budget = budget.checked_sub(
            order.len()
                + params.len()
                + captures.len()
                + side.fallback.len() * 2
                + side.held.len() * 2
                + (side.loan_slots.iter())
                    .map(|row| 4 + row.path.len())
                    .sum::<usize>()
                + self.shared.get(sub)?.len() * 4
                + self.copy_roots.get(sub)?.len() * 3,
        )?;
        let values: HashMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(new, &old)| (u32_of(old), u32_of(new)))
            .collect();
        let parameters: HashSet<_> = params.iter().copied().collect();
        let mut locals: HashSet<_> = params
            .iter()
            .copied()
            .chain(captures.iter().map(|c| c.0))
            .collect();
        for &capture in self.shared.get(sub)? {
            work!(1);
            locals.insert(body.cap_local[capture as usize].raw());
        }
        for &(snapshot, creator) in self.copy_roots.get(sub)? {
            work!(1);
            locals.insert(snapshot.raw());
            locals.insert(creator.raw());
        }
        for &[_, local] in &side.fallback {
            work!(1);
            if local != 0 {
                locals.insert(local - 1);
            }
        }
        for &old in order {
            work!(1);
            local_words(body, old, &mut |l| {
                locals.insert(l);
            });
        }
        let mut locals: Vec<_> = locals.into_iter().collect();
        locals.sort_stable();
        // With `leading`, the captures are the copy's first locals, in order.
        if leading {
            let lead: HashSet<u32> = captures.iter().map(|c| c.0).collect();
            locals.retain(|l| !lead.contains(l));
            locals.splice(0..0, captures.iter().map(|c| c.0));
        }
        let local_map: HashMap<_, _> = locals
            .iter()
            .enumerate()
            .map(|(new, &old)| (old, u32_of(new)))
            .collect();
        let mut out = Body::new(body.item, BodyKind::Fn);
        for &local in &locals {
            work!(1);
            let l = local as usize;
            out.local_ty.push(body.local_ty[l]);
            out.local_name.push(body.local_name[l]);
            out.local_syn.push(body.local_syn[l]);
            out.local_flags.push(
                (body.local_flags[l] & !local_flags::PARAM)
                    | if parameters.contains(&local) {
                        local_flags::PARAM
                    } else {
                        0
                    },
            );
        }
        for &capture in self.shared.get(sub)? {
            work!(1);
            out.inlined
                .shared
                .push((SubId::from_raw(0), u32_of(out.cap_local.len())));
            out.cap_local.push(hd_base::LocalId::from_raw(
                local_map[&body.cap_local[capture as usize].raw()],
            ));
            out.cap_mode.push(body.cap_mode[capture as usize]);
        }
        for &(snapshot, creator) in self.copy_roots.get(sub)? {
            work!(1);
            out.inlined.captures.push((
                SubId::from_raw(0),
                hd_base::LocalId::from_raw(local_map[&snapshot.raw()]),
                hd_base::LocalId::from_raw(local_map[&creator.raw()]),
            ));
        }
        let rows: Vec<(u32, u32)> = (order.iter().enumerate())
            .map(|(new, &old)| (u32_of(old), u32_of(new)))
            .collect();
        grow(&mut out, rows.len());
        let mut map = Sparse {
            body,
            values: &values,
            locals: &local_map,
            roots: &self.roots,
            labels: HashMap::default(),
            consts: HashMap::default(),
        };
        work!(rows.len());
        copy_rows(body, &rows, &mut out, &mut map).ok()?;
        // The copied records, constants and text count against the budget.
        let text: usize = out.strings.iter().map(|s| s.len()).sum();
        work!(out.extra.len() + text);
        budget = budget.checked_sub(out.extra.len() + out.consts.len() + text)?;
        // Every side row names the sub-body's own instructions.
        side.copy(&mut out, &mut map).ok()?;
        if (
            out.fallback.len(),
            out.held_args.len(),
            out.loan_slots.len(),
        ) != (side.fallback.len(), side.held.len(), side.loan_slots.len())
        {
            return None;
        }
        out.sub_root.push(*values.get(body.sub_root.get(sub)?)?);
        out.sub_params.push(Range32::default());
        // A copy of a body that runs once takes its captures at its call.
        out.sub_flags
            .push(body.sub_flags.get(sub)? & crate::ir::sub_flags::ONCE);
        copy_frames(body, &mut out, budget)?;
        Some((out, local_map))
    }
}

/// `body` with the sub-bodies `keep` marks alone, each under its own id: a
/// lifted generic local function's own template (`crate::ir::lift`), or
/// an item's instance without its generic local functions. A sub-body not
/// kept is an empty root block, holding those of `defining` it held: a
/// kept function's defining `Closure`, from which the backend reads its
/// type and captures. The defining `Closure` of one not
/// kept, which makes no value, goes. The kept rows and the records,
/// locals, labels, constants, captures, side rows and inlined frames they
/// name are copied once (`copy_rows`), as [`Index::extract`] copies one
/// closure: O(the kept part), past one pass that groups the rows. With
/// `all_locals`, every local keeps its number (the item's own instance,
/// whose views name locals by the item's).
///
/// # Errors
/// A kept row that names an instruction or label outside the kept part.
pub(crate) fn extract_subs(
    body: &Body,
    keep: &[bool],
    defining: &HashSet<u32>,
    all_locals: bool,
) -> Result<Body, String> {
    let topo = Topology::new(body);
    let subs = &topo.sub;
    let dropped = |i: usize| {
        body.tags[i] == Tag::Closure
            && !body.is_instantiation(i)
            && keep.get(body.data[i][0] as usize) != Some(&true)
    };
    let kept = |i: usize| {
        work!(1);
        defining.contains(&u32_of(i)) || (keep.get(subs[i] as usize) == Some(&true) && !dropped(i))
    };
    let order: Vec<usize> = (0..body.len()).filter(|&i| kept(i)).collect();
    let values: HashMap<u32, u32> = (order.iter().enumerate())
        .map(|(new, &old)| (u32_of(old), u32_of(new)))
        .collect();
    let mut locals: HashSet<u32> = HashSet::default();
    for s in (0..keep.len()).filter(|&s| keep[s]) {
        let params = if s == 0 {
            crate::own::params(body)
        } else {
            body.sub_param_locals(s).to_vec()
        };
        locals.extend(params);
    }
    // A local is a parameter only of a kept sub-body: the root's are read
    // from the flags, so a dropped function's must not keep theirs.
    let params = locals.clone();
    for &old in &order {
        local_words(body, old, &mut |l| {
            locals.insert(l);
        });
    }
    // With `all_locals`, one no kept row names keeps its number, typed
    // `void`: it may be a dropped function's, of its open type.
    let named = locals.clone();
    if all_locals {
        locals.extend(0..u32_of(body.local_ty.len()));
    }
    let mut locals: Vec<u32> = locals.into_iter().collect();
    locals.sort_stable();
    let local_map: HashMap<u32, u32> = (locals.iter().enumerate())
        .map(|(new, &old)| (old, u32_of(new)))
        .collect();
    let mut out = Body::new(body.item, body.kind);
    out.phase = body.phase;
    out.instance = body.instance;
    out.label = body.label.clone();
    out.const_inits.clone_from(&body.const_inits);
    out.const_values.clone_from(&body.const_values);
    out.const_words.clone_from(&body.const_words);
    for &l in &locals {
        let l = l as usize;
        out.local_ty.push(if named.contains(&u32_of(l)) {
            body.local_ty[l]
        } else {
            hd_types::Ty::VOID
        });
        out.local_name.push(body.local_name[l]);
        out.local_syn.push(body.local_syn[l]);
        let param = if params.contains(&u32_of(l)) {
            0
        } else {
            local_flags::PARAM
        };
        out.local_flags.push(body.local_flags[l] & !param);
    }
    let rows: Vec<(u32, u32)> = (order.iter().enumerate())
        .map(|(new, &old)| (u32_of(old), u32_of(new)))
        .collect();
    grow(&mut out, rows.len());
    // Declared in a kept block list but not copied: the roots of the
    // sub-bodies not kept and the defining `Closure`s that go.
    let roots = (body.sub_root.iter().copied())
        .chain(
            (0..body.len())
                .filter(|&i| dropped(i) && !defining.contains(&u32_of(i)))
                .map(u32_of),
        )
        .collect();
    let mut map = Sparse {
        body,
        values: &values,
        locals: &local_map,
        roots: &roots,
        labels: HashMap::default(),
        consts: HashMap::default(),
    };
    copy_rows(body, &rows, &mut out, &mut map)?;
    let side = SideRows::group(body, body.sub_root.len(), |i| subs[i as usize] as usize);
    for (side, _) in side.iter().zip(keep).filter(|(_, k)| **k) {
        side.copy(&mut out, &mut map)?;
    }
    // Each kept sub-body's root and parameters; an empty root for the rest,
    // holding, in instruction order as in `body`, its defining `Closure`s
    // and the roots its blocks listed of the kept sub-bodies and of the
    // empty roots that hold something. So every block but the root stays
    // listed in one (`Topology`), and a pass that walks the tree from the
    // root, as a relisting does (`known_ctor`), meets each kept sub-body;
    // unlisted, it would be emptied as a rootless one (#3347). The empty
    // roots go after the copied rows, in sub-body order. Cost: one step
    // per sub-body and per held row, each sub-body listed once, plus the
    // sort of the held rows.
    let subs_n = body.sub_root.len();
    let mut fresh = vec![NONE; subs_n];
    for (row, s) in (u32_of(out.len())..).zip((0..subs_n).filter(|&s| !keep[s])) {
        fresh[s] = row;
    }
    // The sub-body whose block lists sub-body `s`'s root in `body`.
    let lister = |s: usize| {
        let blk = topo
            .blk
            .get(body.sub_root[s] as usize)
            .copied()
            .unwrap_or(NONE);
        (s != 0 && blk != NONE).then(|| subs[blk as usize] as usize)
    };
    // (row in `body`, the sub-body whose empty root holds it, its new row)
    let mut sorted: Vec<(u32, usize, u32)> = (defining.iter())
        .map(|&d| (d, subs[d as usize] as usize, values[&d]))
        .collect();
    for s in (0..subs_n).filter(|&s| keep[s]) {
        work!(1);
        if let Some(up) = lister(s).filter(|&up| !keep[up]) {
            sorted.push((body.sub_root[s], up, values[&body.sub_root[s]]));
        }
    }
    // Each empty root that holds something is listed in its lister's, up
    // the chain, each once: O(sub-bodies) over all the chains.
    // ruled out: a kept lister above an empty root that holds something;
    // a kept sub-body is a target or a closure made inside one, and a
    // target is an innermost function.
    let mut chained = vec![false; subs_n];
    for k in 0..sorted.len() {
        let mut at = sorted[k].1;
        while !keep[at]
            && !std::mem::replace(&mut chained[at], true)
            && let Some(up) = lister(at).filter(|&up| !keep[up])
        {
            work!(1);
            sorted.push((body.sub_root[at], up, fresh[at]));
            at = up;
        }
    }
    sorted.sort_stable();
    let mut held: Vec<Vec<u32>> = vec![Vec::new(); subs_n];
    for (_, sub, row) in sorted {
        work!(1);
        held[sub].push(row);
    }
    let none = out.push_record(&[]);
    for s in 0..subs_n {
        let root = if keep[s] {
            values[&body.sub_root[s]]
        } else {
            let members = if held[s].is_empty() {
                none
            } else {
                out.push_record(&held[s])
            };
            out.tags.push(Tag::Block);
            out.data.push([members, NONE]);
            out.ty.push(hd_types::Ty::VOID);
            out.syn.push(body.syn[body.sub_root[s] as usize]);
            out.anchors.push(NONE);
            debug_assert_eq!(u32_of(out.len() - 1), fresh[s]);
            fresh[s]
        };
        out.sub_root.push(root);
        let params: Vec<u32> = if keep[s] && s != 0 {
            (body.sub_param_locals(s).iter())
                .map(|l| local_map[l])
                .collect()
        } else {
            Vec::new()
        };
        let range = if params.is_empty() {
            Range32::default()
        } else {
            Range32 {
                start: out.push_record(&params),
                len: u32_of(params.len()),
            }
        };
        out.sub_params.push(range);
        out.sub_flags.push(body.sub_flags[s]);
    }
    copy_frames(body, &mut out, usize::MAX).ok_or("an inlined frame outside the kept part")?;
    Ok(out)
}

/// A sparse copy's tables: the sub-body's rows, its referenced locals, its
/// labels and constants as first named, and the roots of other sub-bodies,
/// which a block list declares but the copy does not run.
struct Sparse<'a> {
    body: &'a Body,
    values: &'a HashMap<u32, u32>,
    locals: &'a HashMap<u32, u32>,
    roots: &'a HashSet<u32>,
    labels: HashMap<u32, u32>,
    consts: HashMap<u32, u32>,
}

impl Remap for Sparse<'_> {
    fn inst(&self, w: u32) -> Option<u32> {
        self.values.get(&w).copied()
    }

    fn konst(&mut self, out: &mut Body, c: u32) -> Option<u32> {
        if let Some(&new) = self.consts.get(&c) {
            return Some(new);
        }
        let mut constant = self.body.consts[c as usize];
        if constant.0 == hd_types::Ty::STRING {
            let text = self.body.strings.get(usize::try_from(constant.1).ok()?)?;
            constant.1 = out.strings.len() as u64;
            out.strings.push(text.clone());
        }
        out.consts.push(constant);
        self.consts.insert(c, u32_of(out.consts.len() - 1));
        Some(u32_of(out.consts.len() - 1))
    }

    fn local(&self, l: u32) -> Option<u32> {
        self.locals.get(&l).copied()
    }

    fn label(&mut self, out: &mut Body, l: u32) -> Option<u32> {
        if let Some(&label) = self.labels.get(&l) {
            return Some(label);
        }
        let at = *self.values.get(self.body.label_inst.get(l as usize)?)?;
        out.label_inst.push(at);
        self.labels.insert(l, u32_of(out.label_inst.len() - 1));
        Some(u32_of(out.label_inst.len() - 1))
    }

    fn members(&self, m: u32, push: &mut dyn FnMut(u32)) -> bool {
        match self.values.get(&m) {
            Some(&n) => push(n),
            None => return self.roots.contains(&m),
        }
        true
    }
}

fn copy_frames(source: &Body, out: &mut Body, mut budget: usize) -> Option<()> {
    let frame = |anchor: u32| {
        if anchor == NONE || anchor & INLINED == 0 {
            return None;
        }
        let at = anchor & !INLINED;
        let k = source
            .inlined
            .frames
            .partition_point(|f| f[0] <= at)
            .checked_sub(1)?;
        (at - source.inlined.frames[k][0] < source.inlined.frames[k][1]).then_some((k, at))
    };
    let mut todo = out.anchors.clone();
    let mut used = HashSet::default();
    while let Some(anchor) = todo.pop() {
        work!(1);
        if let Some((k, at)) = frame(anchor)
            && used.insert((k, at))
        {
            // Four frame words and at most two origin words per projection.
            // Reject before walking the rest of an arbitrarily deep ancestry.
            budget = budget.checked_sub(6)?;
            todo.push(source.inlined.frames[k][3]);
        }
    }
    let mut used: Vec<_> = used.into_iter().collect();
    used.sort_stable();
    let positions: HashMap<_, _> = used
        .iter()
        .enumerate()
        .map(|(i, &key)| (key, u32_of(i)))
        .collect();
    let remap = |anchor| frame(anchor).map_or(anchor, |key| INLINED | positions[&key]);
    for anchor in &mut out.anchors {
        work!(1);
        *anchor = remap(*anchor);
    }
    let mut cursor = 0;
    while cursor < used.len() {
        work!(1);
        let (k, first) = (used[cursor].0, cursor);
        while cursor < used.len() && used[cursor].0 == k {
            work!(1);
            cursor += 1;
        }
        let f = source.inlined.frames[k];
        let original = |&(_, at): &(usize, u32)| {
            (source.inlined.origins)
                .binary_search_by_key(&at, |row| row[0])
                .map_or(at - f[0], |i| source.inlined.origins[i][1])
        };
        push_frame(
            out,
            used[first..cursor].iter().map(original),
            f[2],
            remap(f[3]),
        );
    }
    Some(())
}

struct Flow {
    values: Vec<u32>,
    locals: Vec<u32>,
    calls: Vec<Vec<usize>>,
    escapes: Vec<bool>,
    /// A literal a struct literal holds as a member, which only field
    /// reads take apart: its calls may be copies, but it stays.
    held: Vec<bool>,
}

impl Flow {
    fn new(body: &Body) -> Self {
        let n = body.len();
        let unresolved = u32::MAX;
        let mut stores = vec![(0u32, unresolved); body.local_ty.len()];
        for i in 0..n {
            work!(1);
            if let Some((local, whole)) = body.stored_local(i) {
                let s = &mut stores[local.idx()];
                *s = (s.0 + 1, if whole { body.data[i][1] } else { unresolved });
            }
            if body.tags[i] == Tag::Ref
                && let Some(local) = body.local_in_place(body.data[i][0])
            {
                stores[local.idx()].0 = 2;
            }
        }
        let mut edges = vec![Vec::new(); n + stores.len()];
        let mut origins = vec![unresolved; edges.len()];
        let mut queue = Vec::new();
        let mut link = |from: u32, to: usize| {
            if let Some(value) = Ref(from).as_inst() {
                edges[value.0 as usize].push(to);
            }
        };
        let fixed = |local: usize| {
            stores[local].0 == 1
                && body.local_flags[local]
                    & (local_flags::PARAM | local_flags::MUTATED | local_flags::CAPTURED_ASSIGNED)
                    == 0
        };
        for (local, &(_, value)) in stores.iter().enumerate() {
            work!(1);
            if fixed(local) {
                link(value, n + local);
            }
        }
        // A field read of a local stored once, whole, with a struct
        // literal reads the literal's member: store-to-load forwarding
        // through the record, as LLVM's `SROA` splits an aggregate whose
        // address only feeds loads. The literal holds its members only for
        // such reads, so a member does not escape through it: no read takes
        // the local whole, and each reference to it is a shared one (`&`,
        // `ref_word::MUT` clear) that only roots field reads (`*r.k`).
        let flags = local_flags::PARAM | local_flags::MUTATED | local_flags::CAPTURED_ASSIGNED;
        let mut writes = vec![0u32; stores.len()];
        let mut whole = vec![false; stores.len()];
        let mut shared = vec![NONE; n];
        let mut uses = crate::ir::use_counts(body, 0..n, |w| matches!(w, Word::Value(_)), |_| {});
        // The local each value is stored to whole, and the local each
        // local is a copy of: its one store is a whole read of it.
        let mut stored_to = vec![NONE; n];
        let mut copy_of = vec![NONE; stores.len()];
        for i in 0..n {
            if let Some((local, true)) = body.stored_local(i)
                && let Some(v) = Ref(body.data[i][1]).as_inst()
            {
                stored_to[v.0 as usize] = local.raw();
            }
        }
        for i in 0..n {
            work!(1);
            if let Some((local, _)) = body.stored_local(i) {
                writes[local.idx()] += 1;
            }
            if let Some(local) = body.local_read(i) {
                match stored_to[i] {
                    NONE => whole[local.idx()] = true,
                    to => copy_of[to as usize] = local.raw(),
                }
            }
            if body.tags[i] == Tag::Ref
                && let Some(local) = body.local_in_place(body.data[i][0])
            {
                let view = body.view(body.data[i][0]);
                if view.whole() && body.data[i][1] & crate::ir::ref_word::MUT == 0 {
                    shared[i] = local.raw();
                } else {
                    whole[local.idx()] = true;
                }
            }
        }
        // Each field read, with the local it reads and the field.
        let mut reads = Vec::new();
        for i in 0..n {
            work!(1);
            if body.tags[i] != Tag::Read || body.data[i][1] == ReadMode::Move as u32 {
                continue;
            }
            let view = body.view(body.data[i][0]);
            let mut steps = view.steps(body);
            let (local, field) = match (view.root, steps.next(), steps.next(), steps.next()) {
                (crate::ir::Root::Local(l), Some(Proj::Field(k)), None, None) => (l, k),
                (crate::ir::Root::Value(r), Some(Proj::Deref), Some(Proj::Field(k)), None)
                    if shared.get(r as usize).is_some_and(|&l| l != NONE) =>
                {
                    // One use of the reference is this read's root.
                    uses[r as usize] -= 1;
                    (shared[r as usize], k)
                }
                _ => continue,
            };
            reads.push((i, local, field));
        }
        // A reference with a use besides a field read's root gives the
        // record away.
        for (r, &local) in shared.iter().enumerate() {
            if local != NONE && uses[r] != 0 {
                whole[local as usize] = true;
            }
        }
        // A copy that changes, is stored more than once or gives the
        // record away gives away the local it copies, up the chain; each
        // local is marked once.
        let changes = |local: usize| writes[local] != 1 || body.local_flags[local] & flags != 0;
        for local in 0..stores.len() {
            work!(1);
            let mut at = local;
            if !(whole[at] || changes(at)) {
                continue;
            }
            while copy_of[at] != NONE {
                let up = copy_of[at] as usize;
                copy_of[at] = NONE;
                if whole[up] {
                    break;
                }
                whole[up] = true;
                at = up;
            }
        }
        let mut records = vec![false; n];
        // The struct literal a local holds: its own store's, or that of the
        // local it copies, at most a fixed number of copies up.
        let record_of = |local: usize| {
            let mut at = local;
            for _ in 0..16 {
                if whole[at] || changes(at) {
                    return None;
                }
                match copy_of[at] {
                    NONE => break,
                    up => at = up as usize,
                }
            }
            let (_, value) = stores[at];
            Ref(value)
                .as_inst()
                .map(|v| v.0 as usize)
                .filter(|&v| copy_of[at] == NONE && body.tags[v] == Tag::NewStruct)
        };
        for local in 0..stores.len() {
            if let Some(v) = record_of(local) {
                records[v] = true;
            }
        }
        for &(i, local, k) in &reads {
            if let Some(v) = record_of(local as usize)
                && let Some(&member) = body.record(body.data[v][1]).get(k as usize)
            {
                link(member, i);
            }
        }
        for (i, origin) in origins.iter_mut().enumerate().take(n) {
            work!(1);
            if body.tags[i] == Tag::Closure {
                *origin = u32_of(i);
                queue.push(i);
            } else if body.tags[i] == Tag::Coerce && body.same_value_coercion(i) {
                link(body.data[i][0], i);
            }
        }
        for i in 0..n {
            work!(1);
            if body.tags[i] == Tag::Read
                && let Some(local) = body.local_read(i)
            {
                // ruled out: origin seeds are concrete Closure instructions;
                // a parameter read only propagates an already known origin.
                edges[n + local.idx()].push(i);
            }
        }
        let mut cursor = 0;
        while cursor < queue.len() {
            work!(1);
            let node = queue[cursor];
            cursor += 1;
            for &user in &edges[node] {
                work!(1);
                if origins[user] == unresolved {
                    origins[user] = origins[node];
                    queue.push(user);
                }
            }
        }
        let locals = origins.split_off(n);
        let mut out = Self {
            values: origins,
            locals,
            calls: vec![Vec::new(); n],
            escapes: vec![false; n],
            held: vec![false; n],
        };
        let subs = body.inst_subs();
        // The members of each `Scope`'s cleanup suites.
        let mut cleanup = vec![false; n];
        for i in 0..n {
            if body.tags[i] == Tag::Scope {
                for &suite in body.record(body.data[i][1]) {
                    for &m in body.record(body.data[suite as usize][0]) {
                        cleanup[m as usize] = true;
                    }
                }
            }
        }
        for i in 0..n {
            work!(1);
            slots(body, i, |loc, value, kind| {
                if !kind.uses_value() {
                    return;
                }
                let Some(value) = Ref(value).as_inst() else {
                    return;
                };
                let made = out.values[value.0 as usize];
                if made == unresolved {
                    return;
                }
                let alias =
                    out.values[i] == made && matches!(body.tags[i], Tag::Read | Tag::Coerce);
                let binding_used = body
                    .stored_local(i)
                    .is_some_and(|(l, whole)| whole && out.locals[l.idx()] == made);
                let called = body.tags[i] == Tag::CallValue
                    && matches!(loc, Loc::Data(0))
                    && subs[i] == subs[made as usize];
                // A member of a record only field reads take apart.
                let member = records[i];
                if called {
                    out.calls[made as usize].push(i);
                }
                if member {
                    out.held[made as usize] = true;
                }
                if !(alias || binding_used || called || member) {
                    out.escapes[made as usize] = true;
                }
            });
            if body.tags[i] == Tag::Closure {
                let captures = body.record(body.data[i][1]);
                if let [start, count, ..] = captures {
                    for local in &body.cap_local[*start as usize..(*start + *count) as usize] {
                        work!(1);
                        let made = out.locals[local.idx()];
                        if made != unresolved {
                            out.escapes[made as usize] = true;
                        }
                    }
                }
            }
            if body.tags[i].operands().0 == Op::Place
                && let Some(local) = body.local_in_place(body.data[i][0])
            {
                let made = out.locals[local.idx()];
                // A cleanup suite's borrow is an ownership lifetime use, not
                // another function-value alias we may erase with its
                // constructor.
                if made != unresolved
                    && (!matches!(body.tags[i], Tag::Read | Tag::Store)
                        || body.tags[i] == Tag::Read
                            && body.data[i][1] == ReadMode::Borrow as u32
                            && cleanup[i])
                {
                    out.escapes[made as usize] = true;
                }
            }
        }
        for &(_, capture) in &body.inlined.shared {
            work!(1);
            let made = out.locals[body.cap_local[capture as usize].idx()];
            if made != unresolved {
                out.escapes[made as usize] = true;
            }
        }
        out
    }
}

struct Template {
    body: Body,
    captures: Vec<(u32, u32, CaptureMode)>,
}

fn template(
    body: &Body,
    index: &Index,
    made: usize,
    limit: usize,
    cost: &dyn super::RowCost,
) -> Option<Template> {
    // The caller selects only ordinary Closure rows, whose record has two
    // words (close_sub).
    let record = body.record(body.data[made][1]);
    let (start, count) = (record[0], record[1]);
    // Capture lifetime uses alone already consume the instruction allowance.
    if count as usize >= limit {
        return None;
    }
    let captures: Vec<_> = (start..start + count)
        .map(|c| {
            let local = body.cap_local[c as usize];
            (
                local.raw(),
                index
                    .recursive
                    .capture_mode(local, body.cap_mode[c as usize]),
            )
        })
        .collect();
    let sub = body.data[made][0] as usize;
    // Ordinary closures come from open_sub (sub >0); a generic local
    // function is referenced only by the instantiation Flow excluded.
    // Independently cap projected IR and source metadata. The instruction
    // heuristic does not count operand records or inline ancestry; without
    // this bound many tiny literals could each scan the same deep trace.
    let (copy, locals) = index.extract(body, sub, &captures, false, limit.saturating_mul(16))?;
    let captures: Vec<_> = captures
        .into_iter()
        .map(|(outer, mode)| (locals[&outer], outer, mode))
        .collect();
    // Each captured lifetime contributes one cleanup use, plus its suite.
    let capture_cost = captures.len() + usize::from(!captures.is_empty());
    inlinable(&copy, limit.saturating_sub(capture_cost), cost).then_some(Template {
        body: copy,
        captures,
    })
}

/// Generic local function `sub` of `b`, an instance of its template
/// (`crate::ir::lift`), as a body of its own: its rows, its root last, and
/// the captures the `Closure` that defines it lists as its first locals,
/// in that order, which a call's environment binds to its caller's
/// ([`super::inline_bound_calls`]). `None` without that `Closure` or past
/// `budget` (`Index::extract`). O(`b`).
#[must_use]
pub fn function_body(b: &Body, sub: usize, budget: usize) -> Option<Body> {
    let made = (0..b.len()).find(|&i| {
        b.tags[i] == Tag::Closure && !b.is_instantiation(i) && b.data[i][0] as usize == sub
    })?;
    let r = b.record(b.data[made][1]);
    let captures: Vec<_> = (r[0]..r[0] + r[1])
        .map(|c| (b.cap_local[c as usize].raw(), b.cap_mode[c as usize]))
        .collect();
    let (copy, _) = Index::new(b).extract(b, sub, &captures, true, budget)?;
    Some(copy)
}

/// Binds the captures of `copy`, a closure's code as [`function_body`]
/// makes it, its first `captures.len()` locals, from the closure value
/// itself (#2910): a new last parameter of the closure's own type
/// `closure`, which a call passes after its written arguments
/// ([`super::Site::callee`]), and at the copy's entry, per capture `j`,
/// field `1 + j` of that value read as `repr`, the tuple of the code's
/// table slot and the captures the closure's own type is laid out as
/// (`fn.closure.own-type`, `hd_mono::layout::strip_newtype`), stored to
/// the capture's local. So the copy reads each capture once, where the
/// code would load it from its environment. A by-value capture must be
/// of a type that counts nothing; the caller checks that.
///
/// A shared capture (`fields[j]`, the tuple's member, is a pointer to
/// the local's cell where `captures[j]` is the local's own type) is the
/// cell itself: the pointer is stored to a new local, and each place of
/// the copy rooted at the capture's local is rooted at its referent
/// instead, so a write the code makes reaches the cell every other user
/// of the variable reads, as a Rust closure's `FnMut::call_mut` writes an
/// upvar through `&mut self`'s reference field. Each such place crosses
/// the cell object, so it keeps the cell's borrow check
/// (`ref.excl.alias.shared-variable`). A by-value capture the code writes is the closure's own state,
/// which a copy's local would lose, and a closure the copy makes that
/// captures a shared one would need the cell itself: both are refused.
/// O(captures + place operands) and one rebuild.
#[must_use]
pub fn bind_captures(
    copy: &mut Body,
    closure: Ty,
    repr: Ty,
    captures: &[Ty],
    fields: &[Ty],
) -> Option<()> {
    let root = *copy.sub_root.first()?;
    if copy.tags.get(root as usize) != Some(&Tag::Block)
        || copy.local_ty.len() < captures.len()
        || fields.len() != captures.len()
    {
        return None;
    }
    let written = written_locals(copy, captures.len());
    let mut enclosed = vec![false; captures.len()];
    for i in (0..copy.len()).filter(|&i| copy.tags[i] == Tag::Closure) {
        let rec = copy.record(copy.data[i][1]);
        let (start, n) = (rec[0] as usize, rec[1] as usize);
        for l in copy.cap_local.get(start..start + n)? {
            if let Some(e) = enclosed.get_mut(l.idx()) {
                *e = true;
            }
        }
    }
    // The cell reference's local of each shared capture.
    let mut cell = vec![None; captures.len()];
    for (j, (&ty, &field)) in captures.iter().zip(fields).enumerate() {
        if ty == field && written[j] {
            return None;
        }
        if ty != field {
            if enclosed[j] {
                return None;
            }
            let r = u32_of(copy.local_ty.len());
            copy.local_ty.push(field);
            copy.local_name.push(copy.local_name[j]);
            copy.local_syn.push(copy.local_syn[j]);
            copy.local_flags
                .push(local_flags::READ | local_flags::ASSIGNED);
            cell[j] = Some(r);
        }
    }
    if cell.iter().any(Option::is_some) {
        reroot_through(copy, &cell)?;
        // The variable's cell is the caller's now: no logical shared row
        // of the copy stands for it.
        let (locals, shared) = (&copy.cap_local, &mut copy.inlined.shared);
        shared.retain(|&(_, c)| {
            cell.get(locals[c as usize].idx())
                .is_none_or(Option::is_none)
        });
    }
    let syn = copy.syn[root as usize];
    let env = u32_of(copy.local_ty.len());
    copy.local_ty.push(closure);
    copy.local_name
        .push(copy.local_name.first().copied().unwrap_or_default());
    copy.local_syn.push(syn);
    copy.local_flags
        .push(local_flags::PARAM | local_flags::READ);
    let topo = Topology::new(copy);
    let first = u32_of(copy.len());
    let at = |tag, data, ty| splice::BatchInsert {
        block: root,
        pos: 0,
        tag,
        data,
        ty,
        syn,
    };
    let coerce = copy.push_record(&[crate::ir::Coercion::Identity as u32, crate::ir::NONE]);
    let mut inserts = vec![
        at(
            Tag::Read,
            [place::BARE_LOCAL | env, ReadMode::Copy as u32],
            closure,
        ),
        at(Tag::Coerce, [first, coerce], repr),
    ];
    for (j, &ty) in captures.iter().enumerate() {
        let j = u32_of(j);
        let field = copy.push_record(&[place::ROOT_VALUE, first + 1, place::PROJ_FIELD | (j + 1)]);
        let read = first + u32_of(inserts.len());
        let (to, ty) = match cell[j as usize] {
            Some(r) => (r, fields[j as usize]),
            None => (j, ty),
        };
        inserts.push(at(Tag::Read, [field, ReadMode::Copy as u32], ty));
        inserts.push(at(Tag::Store, [place::BARE_LOCAL | to, read], Ty::VOID));
        copy.local_flags[to as usize] |= local_flags::ASSIGNED;
    }
    splice::insert_batch(copy, &topo, &inserts).ok()?;
    Some(())
}

/// Whether `copy` may write memory other than through the cells of the
/// shared captures [`bind_captures`] bound: an instruction that writes
/// (`crate::own::writes_in`) and whose place is not one dereference of
/// such a cell local (`[*$r p..]`). A cell holds a variable a closure
/// shares, an object of its own (`ref.excl.alias.shared-variable`): a
/// `&T` argument that reached it would hold a run-time loan on it, and
/// the copy's write would then panic before any read of the argument
/// (`ref.excl.alias.conflict`). So a write through a cell changes no
/// referent a call argument lends, as Rust's `noalias readonly` `&T`
/// parameter tells LLVM. A cell local is a local stored once, whole,
/// with a field read of the closure value the copy's last parameter
/// holds, as `bind_captures` emits it, of a type `cell` takes for a cell's
/// address. A by-value capture of such a type would match too; the
/// caller copies only closures whose by-value captures count nothing and
/// hold no reference (`hd_opt`'s `closure_call`).
/// O(instructions + place operands).
#[must_use]
pub fn writes_beyond_cells(
    copy: &Body,
    may_write: &dyn Fn(&crate::ir::Callee) -> bool,
    cell: &dyn Fn(Ty) -> bool,
) -> bool {
    let cells = cell_locals(copy, cell);
    let effects = crate::own::WriteEffects::new(copy);
    (0..copy.len()).any(|i| {
        work!(1);
        let through_cell = matches!(copy.tags[i], Tag::Store | Tag::Read | Tag::Ref | Tag::Drop)
            && {
                let p = copy.view(copy.data[i][0]);
                p.local()
                    .is_some_and(|l| cells.get(l as usize).copied().unwrap_or(false))
                    && p.steps(copy).next() == Some(Proj::Deref)
            };
        !through_cell && effects.in_range(i..i + 1, may_write)
    })
}

/// The cell locals [`bind_captures`] made in `copy`: each local of a
/// reference type stored once, whole, with a `Read` of a field of a
/// same-value `Coerce` of a whole read of the copy's last parameter.
/// O(instructions).
fn cell_locals(copy: &Body, cell: &dyn Fn(Ty) -> bool) -> Vec<bool> {
    let mut cells = vec![false; copy.local_ty.len()];
    let Some(&env) = crate::own::params(copy).last() else {
        return cells;
    };
    let reads_env = |v: u32| {
        Ref(v).as_inst().is_some_and(|r| {
            let r = r.0 as usize;
            copy.tags[r] == Tag::Read && {
                let p = copy.view(copy.data[r][0]);
                p.local() == Some(env) && p.whole()
            }
        })
    };
    let mut stores = vec![0u32; copy.local_ty.len()];
    let mut bound = vec![false; copy.local_ty.len()];
    for i in 0..copy.len() {
        work!(1);
        if !matches!(copy.tags[i], Tag::Store | Tag::Ref) {
            continue;
        }
        let p = copy.view(copy.data[i][0]);
        let Some(l) = p.local().map(|l| l as usize) else {
            continue;
        };
        if p.steps(copy).any(|s| s == Proj::Deref) {
            continue;
        }
        stores[l] += 1;
        bound[l] = copy.tags[i] == Tag::Store
            && p.whole()
            && Ref(copy.data[i][1]).as_inst().is_some_and(|v| {
                let v = v.0 as usize;
                copy.tags[v] == Tag::Read
                    && copy.view(copy.data[v][0]).value().is_some_and(|c| {
                        Ref(c).as_inst().is_some_and(|c| {
                            let c = c.0 as usize;
                            copy.tags[c] == Tag::Coerce && reads_env(copy.data[c][0])
                        })
                    })
            });
    }
    for (l, is) in cells.iter_mut().enumerate() {
        *is = stores[l] == 1
            && bound[l]
            && copy.local_flags[l] & local_flags::PARAM == 0
            && cell(copy.local_ty[l]);
    }
    cells
}

/// Which of `copy`'s first `n` locals an instruction writes: a `Store`
/// or `Drop` into a place rooted at it, or a `&mut` reference to one.
/// O(place operands).
fn written_locals(copy: &Body, n: usize) -> Vec<bool> {
    let mut out = vec![false; n];
    for i in 0..copy.len() {
        work!(1);
        let writes = match copy.tags[i] {
            Tag::Store | Tag::Drop => true,
            Tag::Ref => copy.data[i][1] & crate::ir::ref_word::MUT != 0,
            _ => false,
        };
        if let Some(l) = writes.then(|| copy.view(copy.data[i][0]).local()).flatten()
            && let Some(w) = out.get_mut(l as usize)
        {
            *w = true;
        }
    }
    out
}

/// Roots each place of `copy` at local `j` with `cell[j]` set at the
/// referent of local `cell[j]` instead: `[$j p..]` becomes
/// `[*$r p..]`. `None` when a place does not decode. O(place operands).
fn reroot_through(copy: &mut Body, cell: &[Option<u32>]) -> Option<()> {
    use crate::ir::PlaceRoot;
    for i in 0..copy.len() {
        work!(1);
        if copy.tags[i].operands().0 != Op::Place {
            continue;
        }
        let p = copy.decode_place(copy.data[i][0])?;
        let PlaceRoot::Local(l) = p.root else {
            continue;
        };
        let Some(&Some(r)) = cell.get(l.idx()) else {
            continue;
        };
        let mut words = vec![place::ROOT_LOCAL, r, place::PROJ_DEREF];
        words.extend(p.proj.iter().map(|s| match *s {
            Proj::Field(k) => place::PROJ_FIELD | k,
            Proj::Deref => place::PROJ_DEREF,
            Proj::Variant(k) => place::PROJ_VARIANT | k,
        }));
        copy.data[i][0] = copy.push_record(&words);
    }
    Some(())
}

/// Copy ordinary small literals only when every use of their function value
/// is a visible call or an immutable alias. Escaping values retain their
/// environment and its existing ownership contract.
pub fn inline_local_closures(
    body: &mut Body,
    limit: usize,
    cost: &dyn super::RowCost,
    fits: &dyn Fn(&Body, usize, &mut Body) -> bool,
) -> Result<bool, String> {
    if !body.tags.contains(&Tag::Closure) {
        return Ok(false);
    }
    let flow = Flow::new(body);
    let index = Index::new(body);
    let mut selected = Vec::new();
    for made in 0..body.len() {
        work!(1);
        // A generic local function's call is the inliner's, as any
        // function's (`hd_opt`), not a literal's.
        if flow.calls[made].is_empty() || flow.escapes[made] || body.is_instantiation(made) {
            continue;
        }
        let Some(template) = template(body, &index, made, limit, cost) else {
            continue;
        };
        // A local function's default call lends earlier arguments the
        // closure views (`Body::call_lends`), which a copy's binding
        // `Store` would take: its closure stays.
        if flow.calls[made].iter().any(|&call| {
            body.call_lends(call) != 0 || !fits(body, call, &mut template.body.clone())
        }) {
            continue;
        }
        selected.push((body.data[made], made, template));
    }
    if selected.is_empty() {
        return Ok(false);
    }
    let topo = Topology::new(body);
    let mut edits = Tables::default();
    let mut environments = HashMap::default();
    for &(key, made, ref template) in &selected {
        work!(1);
        let mut bindings = Vec::new();
        for &(copy, outer, mode) in &template.captures {
            work!(1);
            let local = if mode.shares() {
                outer
            } else {
                let local = u32_of(body.local_ty.len());
                body.local_ty.push(body.local_ty[outer as usize]);
                body.local_name.push(body.local_name[outer as usize]);
                body.local_syn.push(body.syn[made]);
                body.local_flags
                    .push(local_flags::READ | local_flags::ASSIGNED);
                let read = edits.insert(
                    topo.blk[made],
                    topo.pos[made],
                    Tag::Read,
                    [place::BARE_LOCAL | outer, ReadMode::Copy as u32],
                    body.local_ty[outer as usize],
                    body.syn[made],
                );
                body.inlined.captures.push((
                    SubId::from_raw(topo.sub[made]),
                    hd_base::LocalId::from_raw(local),
                    hd_base::LocalId::from_raw(outer),
                ));
                let value = u32_of(body.len()) + read;
                edits.insert(
                    topo.blk[made],
                    topo.pos[made],
                    Tag::Store,
                    [place::BARE_LOCAL | local, value],
                    hd_types::Ty::VOID,
                    body.syn[made],
                );
                local
            };
            bindings.push((copy, local));
        }
        bindings.sort_stable();
        environments.insert(key, (template.body.clone(), bindings));
    }
    splice::apply(body, &topo, &mut edits)?;
    let flow = Flow::new(body);
    let mut sites = Vec::new();
    for made in 0..body.len() {
        work!(1);
        let Some((copy, bindings)) = environments
            .get(&body.data[made])
            .filter(|_| body.tags[made] == Tag::Closure)
        else {
            continue;
        };
        for &call in &flow.calls[made] {
            work!(1);
            let mut copy = copy.clone();
            if fits(body, call, &mut copy) {
                sites.push((
                    Site {
                        call,
                        copy,
                        by_value: 0,
                        by_ref: 0,
                        places: 0,
                        callee: false,
                    },
                    bindings.clone(),
                ));
            }
        }
    }
    sites.sort_stable_by_key(|(site, _)| std::cmp::Reverse(site.call));
    let copied = inline_bound_calls(body, None, sites)?;
    if !copied.contains(&true) {
        return Ok(false);
    }
    // Calls no longer reference the function value. Remove only closed alias
    // graphs with no observable use; capture snapshots remain ordinary locals.
    let chosen = |b: &Body, made: u32| environments.contains_key(&b.data[made as usize]);
    remove_unused(body, &chosen, &index.recursive)?;
    // With no live function constructor, dead sub IDs have no code identity
    // left to preserve. A bounded root projection lets ordinary callers copy
    // the resulting small body, including its logical shared-cell facts.
    if !body.tags.contains(&Tag::Closure) && body.label.is_empty() {
        let index = Index::new(body);
        if let Some((mut root, _)) = index.extract(body, 0, &[], false, limit.saturating_mul(16)) {
            root.kind = body.kind;
            if super::copyable(&root) {
                *body = root;
            }
        }
    }
    Ok(true)
}

/// Removes each generic local function's instantiation no call, alias or
/// escape uses, once its calls are copies (`hd_opt`'s inliner), as
/// [`inline_local_closures`] removes its literals. O(`body`).
///
/// # Errors
/// As [`super::inline_calls`].
pub fn remove_unused_instantiations(body: &mut Body) -> Result<(), String> {
    let recursive = crate::own::RecursiveBindings::new(body);
    remove_unused(
        body,
        &|b, made| b.is_instantiation(made as usize),
        &recursive,
    )
}

/// Removes the `chosen` function values that no call, alias or escape
/// uses (`Flow`), their aliases and the stores that bind them; a shared
/// capture stays a logical alias of its cell (`erase_definitions`).
fn remove_unused(
    body: &mut Body,
    chosen: &dyn Fn(&Body, u32) -> bool,
    recursive: &crate::own::RecursiveBindings,
) -> Result<(), String> {
    let flow = Flow::new(body);
    let topo = Topology::new(body);
    let mut edits = Tables::default();
    let dead = |made: u32| {
        made != NONE
            && chosen(body, made)
            && !flow.escapes[made as usize]
            && !flow.held[made as usize]
            && flow.calls[made as usize].is_empty()
    };
    let mut definitions = HashSet::default();
    for i in 0..body.len() {
        work!(1);
        let made = flow.values[i];
        if dead(made) {
            if body.tags[i] == Tag::Closure {
                definitions.insert(u32_of(i));
            }
            edits.remove(u32_of(i));
        } else if let Some((local, whole)) = body.stored_local(i)
            && whole
            && dead(flow.locals[local.idx()])
        {
            edits.remove(u32_of(i));
        }
    }
    erase_definitions(body, &topo, &definitions, &mut edits, recursive);
    splice::apply(body, &topo, &mut edits)?;
    super::settle_captures(body);
    Ok(())
}

/// Sub IDs are code identities used by collection. Keep those identities,
/// but replace a fully eliminated literal's unreachable body by a trap, not
/// its old accesses to captures that no longer exist. No live constructor
/// may name that body. This is dead-sub-body elimination, not a new fallback.
fn erase_definitions(
    body: &mut Body,
    topo: &Topology,
    removed: &HashSet<u32>,
    edits: &mut Tables,
    recursive: &crate::own::RecursiveBindings,
) {
    let mut remaining = vec![false; body.sub_root.len()];
    for i in 0..body.len() {
        work!(1);
        if body.tags[i] == Tag::Closure
            && !removed.contains(&u32_of(i))
            && let Some(r) = remaining.get_mut(body.data[i][0] as usize)
        {
            *r = true;
        }
    }
    // An instantiation names its function's sub-body, possibly another
    // body's (a lifted function's copy), and makes none.
    let mut dead_sub = vec![false; remaining.len()];
    for &made in removed {
        work!(1);
        let sub = body.data[made as usize][0] as usize;
        if !body.is_instantiation(made as usize) && !remaining[sub] {
            dead_sub[sub] = true;
        }
    }
    body.inlined
        .captures
        .retain(|&(sub, _, _)| !dead_sub[sub.idx()]);
    let mut dead_inst = vec![false; body.len()];
    for (i, &sub) in topo.sub.iter().enumerate() {
        work!(1);
        if dead_sub[sub as usize] && u32_of(i) != body.sub_root[sub as usize] {
            dead_inst[i] = true;
            edits.remove(u32_of(i));
        }
    }
    for (sub, &dead) in dead_sub.iter().enumerate() {
        work!(1);
        if !dead {
            continue;
        }
        let root = body.sub_root[sub];
        body.data[root as usize] = [body.push_record(&[]), NONE];
        body.ty[root as usize] = hd_types::Ty::NEVER;
        let trap = edits.insert(
            root,
            0,
            Tag::Unreachable,
            [NONE, NONE],
            hd_types::Ty::NEVER,
            body.syn[root as usize],
        );
        edits.rewrite(root, Loc::Data(1), trap);
    }
    body.fallback.retain(|row| !dead_inst[row[0] as usize]);
    body.held_args.retain(|row| !dead_inst[row.0 as usize]);
    body.loan_slots.retain(|row| !dead_inst[row.call as usize]);
    let mut labels = vec![NONE; body.label_inst.len()];
    let mut kept = Vec::new();
    for (old, &inst) in body.label_inst.iter().enumerate() {
        work!(1);
        if !dead_inst[inst as usize] {
            labels[old] = u32_of(kept.len());
            kept.push(inst);
        }
    }
    for (i, &dead) in dead_inst.iter().enumerate() {
        work!(1);
        if dead {
            continue;
        }
        let ops = body.tags[i].operands();
        for (word, op) in body.data[i].iter_mut().zip([ops.0, ops.1]) {
            work!(1);
            if op == Op::Label {
                *word = labels[*word as usize];
            }
        }
    }
    body.label_inst = kept;
    // The function value disappears, but a shared capture remains a logical
    // alias of its cell, including when a parent writes after a reader call.
    let mut logical = std::mem::take(&mut body.inlined.shared);
    for (made, &tag) in body.tags.iter().enumerate() {
        work!(1);
        if tag != Tag::Closure || !removed.contains(&u32_of(made)) {
            continue;
        }
        let cap = body.record(body.data[made][1]);
        for c in cap[0]..cap[0] + cap[1] {
            work!(1);
            if recursive
                .capture_mode(body.cap_local[c as usize], body.cap_mode[c as usize])
                .shares()
            {
                logical.push((SubId::from_raw(topo.sub[made]), c));
            }
        }
    }
    // Rows only: `remove_unused` settles `cap_local` and the flags once
    // the removed closures are gone (`settle_captures`).
    let mut seen = HashSet::default();
    for (sub, capture) in logical {
        work!(1);
        if !dead_sub[sub.idx()] && seen.insert((sub, body.cap_local[capture as usize])) {
            body.inlined.shared.push((sub, capture));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inline_local_closures;
    use crate::ir::{
        Body, BodyKind, CaptureMode, INLINED, NONE, Tag, TirBuilder, local_flags, u32_of,
        verify_structure,
    };
    use crate::measurements;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    /// Independent literals, each reached through `aliases` immutable locals,
    /// all sharing the same `frames`-deep source ancestry. Generation itself
    /// is iterative, including the deep rejection control.
    fn generated(width: usize, aliases: usize, frames: usize) -> Body {
        let n = NodeIdx::from_raw(1);
        let fn_ty = Ty(1_000_000);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let block = b.open_block();
        for _ in 0..width {
            let x = b.local(Ty::I32, Symbol::from_raw(0), local_flags::CAPTURED, n);
            let one = b.const_value(Ty::I32, 1);
            b.set(x, one, n);
            let sub = b.open_sub(&[]);
            let inner = b.open_block();
            b.capture(sub, x);
            let value = b.get(x, crate::ir::ReadMode::Copy, Ty::I32, n);
            let root = b.close_block(inner, Some(value), Ty::I32, n);
            let mut value = b.close_sub(sub, root, fn_ty, n);
            for _ in 0..aliases {
                let local = b.local(fn_ty, Symbol::from_raw(0), 0, n);
                b.set(local, value, n);
                value = b.get(local, crate::ir::ReadMode::Copy, fn_ty, n);
            }
            let args = b.call_args_record(&[], crate::ir::Providers::None);
            b.emit(Tag::CallValue, value.0, args, Ty::I32, n);
        }
        let root = b.close_block(block, None, Ty::VOID, n);
        let mut body = b
            .finish(root, &vec![CaptureMode::Copy; width])
            .expect("generated TIR");
        if frames != 0 {
            body.anchors = (0..body.len()).map(u32_of).collect();
            for k in 0..frames {
                body.inlined.frames.push([
                    u32_of(k),
                    1,
                    body.item.raw(),
                    if k == 0 { 0 } else { INLINED | u32_of(k - 1) },
                ]);
            }
            let subs = body.inst_subs();
            for (i, sub) in subs.into_iter().enumerate() {
                if sub != 0 {
                    body.anchors[i] = INLINED | u32_of(frames - 1);
                }
            }
        }
        let errors = verify_structure(&body);
        assert!(errors.is_empty(), "{errors:?}");
        body
    }

    fn size(b: &Body) -> usize {
        // Side tables are input/output, not free work hidden by instruction count.
        b.len()
            + b.extra.len()
            + b.local_ty.len()
            + b.cap_local.len()
            + b.inlined.frames.len() * 4
            + b.inlined.origins.len() * 2
            + b.anchors.len()
            + b.inlined.shared.len() * 2
            + b.inlined.captures.len() * 3
            + b.inlined.borrowed.len() * 2
    }

    fn run(
        width: usize,
        aliases: usize,
        frames: usize,
        expected: bool,
        shared: bool,
    ) -> (usize, usize) {
        let mut body = generated(width, aliases, frames);
        if shared {
            body.cap_mode.fill(CaptureMode::Shared);
        }
        let input = size(&body);
        measurements::reset();
        assert_eq!(
            inline_local_closures(&mut body, 16, &crate::inline::EachRow, &|_, _, _| true),
            Ok(expected)
        );
        let work = measurements::total();
        let output = size(&body);
        let errors = verify_structure(&body);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(body.tags.contains(&Tag::CallValue), !expected);
        assert!(
            work < 80 * (input + output),
            "work={work}, input={input}, output={output}"
        );
        if expected {
            assert!(!body.tags.contains(&Tag::Closure));
            assert!(body.inlined.frames.iter().all(|f| f[0] != NONE));
        }
        println!(
            "width={width} aliases={aliases} frames={frames}: input={input} output={output} work={work}"
        );
        (work, output)
    }

    /// Per record, a capture-free literal held as member 0 of a struct
    /// literal in a local, and a call of that member read through the
    /// local (`[$r .0]`) or through a shared reference to it
    /// (`[*%ref .0]`), `calls` times each; with `whole`, the local is
    /// also read whole, which gives the record away.
    fn records(width: usize, calls: usize, through: bool, whole: bool) -> Body {
        use crate::ir::{Place, PlaceRoot, Proj, Providers, ref_word};
        let n = NodeIdx::from_raw(1);
        let fn_ty = Ty(1_000_000);
        let record = Ty::STRING;
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let block = b.open_block();
        for _ in 0..width {
            let sub = b.open_sub(&[]);
            let inner = b.open_block();
            let one = b.const_value(Ty::I32, 1);
            let root = b.close_block(inner, Some(one), Ty::I32, n);
            let literal = b.close_sub(sub, root, fn_ty, n);
            let members = b.refs_record(&[literal]);
            let made = b.emit(Tag::NewStruct, NONE, members, record, n);
            let r = b.local(record, Symbol::from_raw(0), local_flags::ASSIGNED, n);
            b.set(r, made, n);
            let place = b.place(&Place::local(r));
            let shared = b.emit(Tag::Ref, place, ref_word::LOCAL, Ty::BOOL, n);
            for _ in 0..calls {
                let member = if through {
                    Place {
                        root: PlaceRoot::Value(shared),
                        proj: vec![Proj::Deref, Proj::Field(0)],
                    }
                } else {
                    Place {
                        root: PlaceRoot::Local(r),
                        proj: vec![Proj::Field(0)],
                    }
                };
                let at = b.place(&member);
                let callee = b.emit(Tag::Read, at, 0, fn_ty, n);
                let args = b.call_args_record(&[], Providers::None);
                b.emit(Tag::CallValue, callee.0, args, Ty::I32, n);
            }
            if whole {
                b.get(r, crate::ir::ReadMode::Copy, record, n);
            }
        }
        let root = b.close_block(block, None, Ty::VOID, n);
        b.finish(root, &[]).expect("generated TIR")
    }

    #[test]
    fn a_literal_a_record_holds_is_copied_at_each_member_call() {
        for through in [false, true] {
            let mut body = records(3, 2, through, false);
            assert_eq!(
                inline_local_closures(&mut body, 16, &crate::inline::EachRow, &|_, _, _| true),
                Ok(true)
            );
            assert!(!body.tags.contains(&Tag::CallValue));
            // The record still holds the literal.
            assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Closure).count(), 3);
            let errors = verify_structure(&body);
            assert!(errors.is_empty(), "{errors:?}");
        }
        // A whole read gives the record, and so the literal, away.
        let mut body = records(3, 2, true, true);
        assert_eq!(
            inline_local_closures(&mut body, 16, &crate::inline::EachRow, &|_, _, _| true),
            Ok(false)
        );
    }

    /// The work per row stays flat from 1,000 records to 10,000 and from
    /// 2 calls each to 20.
    #[test]
    fn record_members_cost_linear_work_at_width_10000_and_20_calls() {
        for calls in [2, 20] {
            let mut costs = Vec::new();
            for width in [1000, 10_000] {
                let mut body = records(width, calls, true, false);
                let input = size(&body);
                measurements::reset();
                assert_eq!(
                    inline_local_closures(&mut body, 16, &crate::inline::EachRow, &|_, _, _| true),
                    Ok(true)
                );
                let work = measurements::total();
                assert!(work < 80 * (input + size(&body)), "work={work}");
                costs.push(work);
            }
            assert!(costs[1] <= 11 * costs[0], "{calls} calls: {costs:?}");
        }
    }

    #[test]
    fn counted_width_and_alias_depth_include_shared_frame_projection() {
        for shared in [false, true] {
            let small = run(100, 20, 20, true, shared);
            let large = run(1000, 20, 20, true, shared);
            assert!(large.0 <= 11 * small.0);
            assert!(large.1 <= 11 * small.1);
        }
    }

    #[test]
    fn provider_metadata_copies_stay_linear_in_width_and_source_depth() {
        let mut costs = Vec::new();
        for width in [1000, 10000] {
            let mut body = generated(width, 1, 20);
            let subs = body.inst_subs();
            for (i, sub) in subs.into_iter().enumerate() {
                if sub != 0 && body.tags[i] == Tag::Read {
                    let at = u32_of(body.extra.len());
                    body.extra.extend([1, Ty::I32.0]);
                    body.tags[i] = Tag::ProviderGet;
                    body.data[i] = [at, NONE];
                }
            }
            measurements::reset();
            assert_eq!(
                inline_local_closures(&mut body, 16, &crate::inline::EachRow, &|_, _, _| true),
                Ok(true)
            );
            costs.push(measurements::total());
            let keys: Vec<_> = (0..body.len())
                .filter(|&i| body.tags[i] == Tag::ProviderGet)
                .map(|i| body.record(body.data[i][0]))
                .collect();
            assert_eq!(keys.len(), width);
            assert!(keys.iter().all(|&key| key == [Ty::I32.0]));
        }
        assert!(costs[1] <= 11 * costs[0], "{costs:?}");
    }

    #[test]
    fn counted_deep_ancestry_stops_at_metadata_budget() {
        let shallow = run(1000, 1, 1000, false, false);
        let deep = run(1000, 1, 10000, false, false);
        // Tenfold unused source ancestry does not increase projection work.
        assert_eq!(deep.0, shallow.0);
    }
    fn inline_into_caller(copy: Body) -> Body {
        use crate::inline::{Site, inline_calls};
        use crate::ir::{Callee, Providers};
        use hd_types::TyList;

        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(2), BodyKind::Fn);
        let block = b.open_block();
        // A caller local makes every copied local change its identity.
        b.local(Ty::I32, Symbol::from_raw(0), 0, n);
        let call = b.call(
            &Callee::Item {
                def: copy.item,
                targs: TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            n,
        );
        let root = b.close_block(block, Some(call), Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("caller TIR");
        assert_eq!(
            inline_calls(
                &mut body,
                vec![Site {
                    call: call.0 as usize,
                    copy,
                    by_value: 0,
                    by_ref: 0,
                    places: 0,
                    callee: false
                }]
            ),
            Ok(vec![true])
        );
        body
    }

    #[test]
    fn logical_shared_capture_rows_relocate_through_an_ordinary_copy() {
        use crate::inline::captures::tests::{Before, body};
        use crate::inline::copyable;

        // A loan over the copied write keeps the eliminated cell observable
        // (`settle_captures`), in the copy and in its caller.
        let (mut copy, _) = body(1, CaptureMode::Shared, Before::LoanOverCall);
        assert_eq!(
            inline_local_closures(&mut copy, 16, &crate::inline::EachRow, &|_, _, _| true),
            Ok(true)
        );
        assert_eq!(copy.inlined.shared.len(), 1);
        assert!(copyable(&copy), "{copy:?}");
        let original = copy.cap_local[0].raw();
        let body = inline_into_caller(copy);
        let (sub, capture) = body.inlined.shared[0];
        assert_eq!(sub.raw(), 0);
        assert_eq!(body.cap_local[capture as usize].raw(), original + 1);
        assert_eq!(body.cap_mode[capture as usize], CaptureMode::Shared);
        let errors = verify_structure(&body);
        assert!(errors.is_empty(), "{errors:?}");
    }
    #[test]
    fn copy_capture_provenance_relocates_with_its_creator() {
        let mut copy = generated(1, 1, 20);
        assert_eq!(
            inline_local_closures(&mut copy, 16, &crate::inline::EachRow, &|_, _, _| true),
            Ok(true)
        );
        let (scope, snapshot, creator) = copy.inlined.captures[0];
        assert_eq!(scope.raw(), 0);
        assert!(creator.idx() < snapshot.idx());
        let body = inline_into_caller(copy);
        let (scope, moved_snapshot, moved_creator) = body.inlined.captures[0];
        assert_eq!(scope.raw(), 0);
        assert_eq!(moved_snapshot.raw(), snapshot.raw() + 1);
        assert_eq!(moved_creator.raw(), creator.raw() + 1);
        let errors = verify_structure(&body);
        assert!(errors.is_empty(), "{errors:?}");
    }
}
