//! Sparse closure copies. Index an enclosing body once, then copy only a
//! selected sub-body's instructions, operand records and referenced locals.

use crate::ir::Topology;

use hd_base::{HashMap, HashSet, Range32, SliceSort as _, SubId};

use crate::ir::{
    Body, BodyKind, INLINED, NONE, Remap, SideRows, Tag, copy_rows, grow, local_flags, local_words,
    push_frame, u32_of,
};

/// Shared instruction and side-row groups for all closure copies of a body.
struct Index {
    rows: Vec<Vec<usize>>,
    side: Vec<SideRows>,
    shared: Vec<Vec<u32>>,
    roots: HashSet<u32>,
    params: Vec<Vec<u32>>,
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
        Self {
            copy_roots,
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
