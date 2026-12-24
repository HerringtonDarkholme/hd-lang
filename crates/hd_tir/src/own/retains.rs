//! Counts made explicit after a result copies borrowed bits.
//! The result is an owned value; its existing drops still end that owner.
//! A count that would only cancel is never written ([`handed`]).

use super::{OwnCx, ref_copy, splice};
use crate::ir::count::{At, Info, Part};
use crate::ir::{
    Body, Coercion, NONE, Proj, ReadMode, Ref, Root, Tag, Topology, local_flags, ref_word, u32_of,
};
use hd_base::{HashMap, HashSet};
use hd_types::Ty;
use std::cell::OnceCell;

/// The body's `Break`s per labeled block and its `Store`s per stored value
/// and per stored local, listed in one pass over the body on first use, so
/// each [`owns_its_count`] question is a lookup, not a body scan. That is
/// one pass per body, as LLVM's use-lists give a value its users.
#[derive(Default)]
pub(crate) struct Uses(OnceCell<UseLists>);

#[derive(Default)]
struct UseLists {
    /// The values each labeled block's `Break`s carry, by the block.
    breaks: HashMap<u32, Vec<u32>>,
    /// The values some `Store` writes.
    kept: HashSet<u32>,
    /// The `Store`s that fill a local through fields, in body order.
    stores: HashMap<hd_base::LocalId, Vec<usize>>,
}

impl Uses {
    fn lists(&self, b: &Body) -> &UseLists {
        crate::work::retain_scan_work(1);
        self.0.get_or_init(|| {
            crate::work::retain_scan_work(b.len());
            let mut u = UseLists::default();
            // Only breaks and stores are listed.
            for x in 0..b.len() {
                let tag = b.tags[x];
                if tag == Tag::Break {
                    if let Some(&blk) = b.label_inst.get(b.data[x][0] as usize) {
                        u.breaks.entry(blk).or_default().push(b.data[x][1]);
                    }
                } else if tag == Tag::Store {
                    u.kept.insert(b.data[x][1]);
                    if let Some((l, _)) = b.stored_local(x) {
                        u.stores.entry(l).or_default().push(x);
                    }
                }
            }
            u
        })
    }
}

pub(super) fn plan(
    b: &mut Body,
    cx: &dyn OwnCx,
    topo: &Topology,
    edits: &mut splice::Tables,
) -> Result<(), String> {
    let results = results(b, cx, topo);
    let returned = returned_ends(b, cx, topo, Tag::Drop);
    let uses = Uses::default();
    let mut consumers = Vec::new();
    super::consumers(b, topo, cx, &mut consumers);
    let record = Info::new(At::Value, Part::Result, 0).write(b);
    for (i, &retained) in results.iter().enumerate() {
        if !retained && !copied(b, cx, &consumers, i) {
            if let Some((blk, at, v)) = tail_copy(b, cx, topo, &consumers, i) {
                edits.insert(blk, at, Tag::Retain, [v, record], Ty::VOID, b.syn[i]);
            }
            continue;
        }
        let block = topo.blk[i];
        if block == NONE {
            return Err("a retained borrowed result outside a block".into());
        }
        if retained
            && let Some(drop) =
                returned[i].or_else(|| handed(b, cx, topo, &results, &uses, i, Tag::Drop))
        {
            b.tags[drop as usize] = Tag::LoanEnd;
            continue;
        }
        let position = topo.pos[i] + 1;
        let members = b.record(b.data[block as usize][0]);
        if members.get(position as usize).is_some_and(|&next| {
            b.tags[next as usize] == Tag::Retain && b.data[next as usize][0] == u32_of(i)
        }) {
            continue;
        }
        // Stored: the result keeps a reference to the borrowed source.
        // A string slice's empty form points at static storage.
        edits.insert(
            block,
            position,
            Tag::Retain,
            [u32_of(i), record],
            Ty::VOID,
            b.syn[i],
        );
    }
    Ok(())
}

/// Whether value `i` is a copy whose count is stated after it, as Swift's
/// `OwnershipModelEliminator` splits `load [copy]` into `load` and
/// `strong_retain`: a `copy` read, a trait value reference to a place
/// that keeps its own count, or a coercion that keeps its operand's
/// value without taking it ([`super::consumers`]).
fn copied(b: &Body, cx: &dyn OwnCx, consumers: &[u32], i: usize) -> bool {
    let [a, w] = b.data[i];
    let copy = match b.tags[i] {
        Tag::Read => w == ReadMode::Copy as u32,
        Tag::Ref => matches!(cx.reference_target(b.ty[i]), Some(t) if cx.trait_value(t)),
        Tag::Coerce => b.same_value_coercion(i) && consumers.get(a as usize) != Some(&u32_of(i)),
        _ => false,
    };
    copy && super::tracked(b, cx, i)
}

/// The `Retain` of a block's tail, or a `Break`'s value, that its block
/// does not take (the tail has another consumer): at the block's end, or
/// right before the `Break`, as (block, position, value). `None` for any
/// other instruction, a sub-body's root, and a borrowed block value.
fn tail_copy(
    b: &Body,
    cx: &dyn OwnCx,
    topo: &Topology,
    consumers: &[u32],
    i: usize,
) -> Option<(u32, u32, u32)> {
    let (value, block, position, target) = match b.tags[i] {
        Tag::Block if !topo.is_root[i] => {
            let n = b.record(b.data[i][0]).len();
            (b.data[i][1], u32_of(i), u32_of(n), topo.owner[i])
        }
        Tag::Break => {
            let target = *b.label_inst.get(b.data[i][0] as usize)?;
            (b.data[i][1], topo.blk[i], topo.pos[i], target)
        }
        _ => return None,
    };
    let v = Ref(value).as_inst()?.0 as usize;
    let user = u32_of(i);
    (block != NONE
        && consumers.get(v) != Some(&user)
        && super::tracked(b, cx, v)
        && !b.is_borrowed_coercion(user)
        && (target == NONE || !b.is_borrowed_coercion(target)))
    .then_some((block, position, u32_of(v)))
}

#[cfg(test)]
pub(super) fn run(
    b: &mut Body,
    cx: &dyn OwnCx,
    topo: &Topology,
    edits: &mut splice::Tables,
) -> Result<(), String> {
    plan(b, cx, topo, edits)?;
    splice::apply(b, topo, edits)?;
    anchor(b);
    Ok(())
}

pub(super) fn anchor(b: &mut Body) {
    if !b.anchors.is_empty() {
        for i in 0..b.len() {
            if b.tags[i] == Tag::Retain && Info::read(b, i).is_some_and(|c| c.at == At::Value) {
                b.anchors[i] = b.anchors[b.data[i][0] as usize];
            }
        }
    }
}

/// Cancel the count of a result that shares an argument's storage
/// ([`OwnCx::shared_argument`]) when that storage stays held for the
/// result's whole life: the argument is a borrow of a local that stays
/// unchanged and unaddressed, as Perceus and Lean infer a borrow and as
/// Swift's OSSA keeps a borrowed projection within its base's borrow scope.
/// A parameter is held for the entire frame. Any other local is held
/// from its one store until a drop of its own, so every such drop must
/// come after the result's end, which is its drop as a temporary, through
/// wrapper scopes, or the drop of the one local it fills. That drop is the
/// local's only end when no way out releases it too: a row of the exit set
/// would release a count the result never took. Index local and
/// SSA uses once: O(instructions + locals + operand edges), with no body
/// scan or lifetime search per call, plus, for a source that is no
/// parameter, one walk up the blocks from each of its drops. Other sources
/// take an explicit count.
pub(crate) fn returned_ends(
    b: &Body,
    cx: &dyn OwnCx,
    topo: &Topology,
    end: Tag,
) -> Vec<Option<u32>> {
    #[derive(Default)]
    struct Local {
        invalid: bool,
        donor_invalid: bool,
        stores: usize,
        ends: usize,
        end: Option<u32>,
        source: Option<u32>,
        /// Whether a whole move ends it, which a filled local may not have.
        moved: bool,
        /// Whether some way out releases it (`Body::exit_drops`), an end no
        /// statement states: its one `Drop` does not end every path.
        exits: bool,
        /// Its drops and whole moves, kept for a local that is no
        /// parameter: each ends its hold where it runs.
        drops: Vec<u32>,
    }
    let mut candidates = Vec::new();
    for (i, &tag) in b.tags.iter().enumerate() {
        crate::ir::flow::charge(1);
        if tag == Tag::Call
            && let Some(callee) = b.callee(i)
            && let Some(k) = cx.shared_argument(&callee)
        {
            // Only a returned loan always holds its argument's block, so
            // only it can take the argument's count; a view may be the
            // empty value, which holds no block.
            let carries = cx.returned_loan(&callee).is_some();
            candidates.push((i, usize::from(k), carries));
        }
    }
    let mut answer = vec![None; b.len()];
    if candidates.is_empty() || b.tags.iter().copied().any(Tag::is_await) {
        return answer;
    }
    let mut locals: Vec<Local> = (0..b.local_ty.len()).map(|_| Local::default()).collect();
    for l in &b.cap_local {
        locals[l.idx()].invalid = true;
        locals[l.idx()].donor_invalid = true;
    }
    for &(_, l) in &b.exit_drops {
        crate::ir::flow::charge(1);
        locals[l.idx()].exits = true;
    }
    let mut invalid = vec![false; b.len()];
    let mut ends = vec![None; b.len()];
    let mut stores = vec![None; b.len()];
    // The wrapper `Scope` whose value a value becomes through its block's
    // one `Break` ([`Body::wrapper_value`]), by the wrapped block.
    let mut wrapper_of = HashMap::default();
    for s in 0..b.len() {
        crate::ir::flow::charge(1);
        if b.wrapper_value(s).is_some() {
            wrapper_of.insert(b.data[s][0], u32_of(s));
        }
    }
    let mut forward: Vec<Option<u32>> = vec![None; b.len()];
    let mut ops = Vec::new();
    let mut heap_changed = false;
    let mut breaks = vec![0usize; b.label_inst.len()];
    for i in 0..b.len() {
        crate::ir::flow::charge(1);
        let tag = b.tags[i];
        if tag == Tag::Break {
            breaks[b.data[i][0] as usize] += 1;
        }
        heap_changed |= match tag {
            Tag::Call => b.callee(i).is_none_or(|c| cx.may_write(&c)),
            Tag::CallValue | Tag::DefaultCall | Tag::ProviderGet | Tag::With | Tag::ContextNew => {
                true
            }
            Tag::Intrinsic => {
                matches!(
                    crate::ir::IntrinsicOp::from_u32(b.data[i][0]),
                    None | Some(crate::ir::IntrinsicOp::Item)
                )
            }
            Tag::Ref if b.data[i][1] & ref_word::MUT != 0 => {
                let p = b.view(b.data[i][0]);
                !matches!(p.root, Root::Local(_) | Root::Value(_))
                    || p.steps(b).any(|s| matches!(s, Proj::Deref))
            }
            Tag::Store | Tag::Drop | Tag::LoanEnd => {
                let p = b.view(b.data[i][0]);
                !matches!(p.root, Root::Local(_) | Root::Value(_))
                    || p.steps(b).any(|s| matches!(s, Proj::Deref))
            }
            Tag::Read if b.data[i][1] == ReadMode::Move as u32 => {
                let p = b.view(b.data[i][0]);
                p.steps(b).any(|s| matches!(s, Proj::Deref))
            }
            _ => false,
        };
        if tag.operands().0 == crate::ir::Op::Place {
            let p = b.view(b.data[i][0]);
            if let Root::Local(l) = p.root {
                let info = &mut locals[l as usize];
                match tag {
                    Tag::Read if b.is_borrow(u32_of(i)) || !cx.counted(b.ty[i]) => {}
                    Tag::Store if p.whole() => {
                        info.stores += 1;
                        info.source = Some(b.data[i][1]);
                    }
                    t if t == end && p.whole() => {
                        info.ends += 1;
                        info.end = Some(u32_of(i));
                        info.drops.push(u32_of(i));
                    }
                    // A last use that moves the whole local hands its block
                    // on there, so it ends the hold as a drop does.
                    Tag::Read
                        if p.whole()
                            && b.data[i][1] == ReadMode::Move as u32
                            && b.local_flags[l as usize] & local_flags::PARAM == 0 =>
                    {
                        info.moved = true;
                        info.drops.push(u32_of(i));
                    }
                    _ => {
                        info.invalid = true;
                        info.donor_invalid |= tag != Tag::Read;
                    }
                }
            }
        }
        super::operands(b, i, &mut ops);
        for op in &ops {
            crate::ir::flow::charge(1);
            let v = op.value as usize;
            if tag == end && whole_value(b, u32_of(i), op.value) {
                if ends[v].replace(u32_of(i)).is_some() {
                    invalid[v] = true;
                }
            } else if tag == Tag::Store && b.data[i][1] == op.value {
                let local = b
                    .view(b.data[i][0])
                    .local()
                    .filter(|_| b.view(b.data[i][0]).whole());
                if local.is_none() || stores[v].replace(local).is_some() {
                    invalid[v] = true;
                }
            } else if tag == Tag::Break
                && b.data[i][1] == op.value
                && let Some(&blk) = b.label_inst.get(b.data[i][0] as usize)
                && let Some(&s) = wrapper_of.get(&blk)
                && b.wrapper_value(s as usize) == Some(op.value)
            {
                if forward[v].replace(s).is_some() {
                    invalid[v] = true;
                }
            } else if (tag != Tag::Retain && !returned_lending_use(b, cx, i, op))
                || matches!(tag, Tag::Ref | Tag::Closure)
            {
                invalid[v] = true;
            }
        }
    }
    for &(i, k, _) in &candidates {
        crate::ir::flow::charge(1);
        let Some(&arg) = b.call_args(i).get(k) else {
            continue;
        };
        let Some(source) = Ref(arg).as_inst().map(|r| r.0 as usize) else {
            continue;
        };
        if b.tags[source] != Tag::Read || !b.is_borrow(arg) {
            continue;
        }
        let p = b.view(b.data[source][0]);
        let Some(l) = p.local() else { continue };
        // Inline fields cannot change without addressing their holder.
        // Heap projections additionally need an effect-free frame: calls
        // and writes through another alias must not invalidate the loan.
        if heap_changed && p.steps(b).any(|s| matches!(s, Proj::Deref)) {
            continue;
        }
        let info = &locals[l as usize];
        let param = b.local_flags[l as usize] & local_flags::PARAM != 0;
        let held = if param {
            info.stores == 0 && info.ends == 0
        } else {
            info.stores == 1
        };
        if info.invalid || !held || invalid[i] {
            continue;
        }
        // The result's value through its wrapper scopes: each takes it
        // from the one `Break` that ends its block.
        let mut w = i;
        while let Some(s) = forward[w] {
            crate::ir::flow::charge(1);
            if invalid[w] || ends[w].is_some() || stores[w].is_some() {
                break;
            }
            w = s as usize;
        }
        if forward[w].is_some() || invalid[w] {
            continue;
        }
        let last = match stores[w] {
            Some(Some(l)) if ends[w].is_none() => {
                let info = &locals[l as usize];
                let one = info.stores == 1 && info.ends == 1;
                (one && !info.invalid && !info.moved && !info.exits)
                    .then_some(info.end)
                    .flatten()
            }
            None => ends[w],
            _ => None,
        };
        // A source held only from its store: none of its drops runs while
        // the result lives. A drop after the result's end cannot; nor can
        // one placed before the call, which no path through the call
        // reaches, since the call reads the source after it.
        let call = u32_of(i);
        answer[i] = last.filter(|&e| {
            param
                || info.drops.iter().all(|&d| {
                    runs_after(topo, d, e)
                        || (runs_after(topo, call, d) && runs_after(topo, e, call))
                })
        });
    }
    // A temporary's existing count can become the result's. Calls are in
    // SSA definition order, so an earlier returned call either owns its
    // result (a retain or handoff), or is a canceled read-only loan.
    let mut owned: Vec<_> = b
        .tags
        .iter()
        .map(|&t| t == Tag::Call || t == Tag::CallValue)
        .collect();
    for (i, k, carries) in candidates {
        crate::ir::flow::charge(1);
        if answer[i].is_some() {
            owned[i] = false;
            continue;
        }
        if let Some(next) = next_after(b, topo, i)
            && b.tags[next as usize] == end
            && whole_value(b, next, u32_of(i))
        {
            answer[i] = Some(next);
            owned[i] = false;
            continue;
        }
        // The argument's count becomes the result's only when the result
        // holds the argument's block.
        if !carries {
            continue;
        }
        let Some(&arg) = b.call_args(i).get(k) else {
            continue;
        };
        let Some(next) = next_after(b, topo, i) else {
            continue;
        };
        if b.tags[next as usize] != end {
            continue;
        }
        let drop = b.view(b.data[next as usize][0]);
        let mut source = arg;
        let donor = if whole_value(b, next, arg) {
            true
        } else if let Some(r) = Ref(arg).as_inst() {
            if b.tags[r.0 as usize] == Tag::Read {
                let read = b.view(b.data[r.0 as usize][0]);
                read.whole() && drop.whole() && read.root == drop.root
            } else {
                false
            }
        } else {
            false
        };
        if !donor {
            continue;
        }
        for _ in 0..16 {
            crate::ir::flow::charge(1);
            let Some(r) = Ref(source).as_inst() else {
                break;
            };
            let x = r.0 as usize;
            let owns = match b.tags[x] {
                Tag::Call | Tag::CallValue => owned[x],
                // A fresh closure owns its environment; an empty or
                // frame-local environment has no physical count to move.
                Tag::Closure => true,
                Tag::Ref => b.data[x][1] & ref_word::TAKES != 0,
                _ => false,
            };
            if owns {
                answer[i] = Some(next);
                break;
            }
            if b.same_value_coercion(x) {
                source = b.data[x][0];
                continue;
            }
            if let Some(value) = b.wrapper_value(x) {
                let block = b.data[x][0] as usize;
                if let Some(&last) = b.record(b.data[block][0]).last()
                    && breaks[b.data[last as usize][0] as usize] == 1
                {
                    source = value;
                    continue;
                }
            }
            if b.tags[x] == Tag::Read {
                let p = b.view(b.data[x][0]);
                if p.whole()
                    && drop.whole()
                    && p.root == drop.root
                    && let Root::Value(value) = p.root
                {
                    source = value;
                    continue;
                }
                if let Some(l) = p.local().filter(|_| p.whole())
                    && (b.data[x][1] == ReadMode::Move as u32
                        || drop.whole() && drop.root == p.root)
                {
                    let info = &locals[l as usize];
                    if b.local_flags[l as usize] & local_flags::PARAM == 0
                        && !info.donor_invalid
                        && info.stores == 1
                        && let Some(value) = info.source
                    {
                        source = value;
                        continue;
                    }
                }
            }
            break;
        }
    }
    answer
}

/// Whether `d` comes after `e` in the body's order: in the deepest block
/// around both, the statement that holds `d` is later than the one that
/// holds `e`. Statements of one owner, as an `If`'s two branches, are not
/// ordered. Cost: the depth of each, with one map of `e`'s blocks.
fn runs_after(topo: &Topology, d: u32, e: u32) -> bool {
    let up = |x: u32| {
        std::iter::successors(Some(x), |&x| {
            let b = topo.blk[x as usize];
            (b != NONE && !topo.is_root[x as usize]).then_some(b)
        })
    };
    let at: HashMap<u32, u32> = up(e)
        .filter(|&x| topo.blk[x as usize] != NONE)
        .map(|x| (topo.blk[x as usize], topo.pos[x as usize]))
        .collect();
    for x in up(d) {
        crate::ir::flow::charge(1);
        let blk = topo.blk[x as usize];
        if blk == NONE {
            break;
        }
        if let Some(&p) = at.get(&blk) {
            return topo.pos[x as usize] > p;
        }
    }
    false
}

// Constant work per operand, including calls with many arguments. An
// owned formal rejects the proof even when a default might lend it; that
// narrower fallback avoids rescanning the argument list for each operand.
fn returned_lending_use(b: &Body, cx: &dyn OwnCx, i: usize, op: &super::Operand) -> bool {
    match op.role {
        super::Role::Lend | super::Role::Dropped => true,
        super::Role::Arg(k) if b.tags[i] == Tag::Call => b
            .callee(i)
            .is_some_and(|c| cx.pass(&c, k as usize, b.call_args(i).len()) == super::Pass::Lent),
        _ => false,
    }
}

/// The statement of tag `end` (`Drop`, or `LoanEnd` once [`run`] has made it
/// one) that ends the one count result `i` would take, so neither runs: the
/// source's right after a coercion that keeps the source's address, whose
/// count becomes the result's; or, for a provider, its reference's, read only
/// through, since the body's caller holds the provider for the whole body.
pub(crate) fn handed(
    b: &Body,
    cx: &dyn OwnCx,
    topo: &Topology,
    results: &[bool],
    uses: &Uses,
    i: usize,
    end: Tag,
) -> Option<u32> {
    let ends = |x: u32, v: u32| b.tags[x as usize] == end && whole_value(b, x, v);
    if b.tags[i] == Tag::Coerce {
        let next = next_after(b, topo, i)?;
        let source = Ref(b.data[i][0]).as_inst()?;
        let target = b.ty[source.0 as usize];
        // Loading an erased referent takes its data owner's count, not the
        // outer reference's. Fresh erasure and provider references keep the
        // source owner, so its adjacent cleanup can donate that count.
        let provider = b.record(b.data[i][1]).first() == Some(&(Coercion::RefAsProvider as u32));
        if !provider && !cx.trait_value(target) && cx.trait_value_widens(target, b.ty[i]) {
            return None;
        }
        return (ends(next, source.0) && owns_its_count(b, cx, results, uses, source.0, 8))
            .then_some(next);
    }
    // A borrowed result dropped at once: nothing wanted the count.
    if b.tags[i] == Tag::Call {
        let next = next_after(b, topo, i)?;
        return ends(next, u32_of(i)).then_some(next);
    }
    if b.tags[i] != Tag::ProviderGet {
        return None;
    }
    let members = member_list(b, topo, i)?;
    let (&coercion, rest) = members.split_first()?;
    if !b.provider_ref(coercion as usize) || b.data[coercion as usize][0] != u32_of(i) {
        return None;
    }
    for &x in rest {
        if ends(x, coercion) {
            return Some(x);
        }
        if b.tags[x as usize] == Tag::Store && b.data[x as usize][1] == coercion {
            return read_through_end(b, x as usize, end);
        }
        if b.tags[x as usize] != Tag::Read
            || b.view(b.data[x as usize][0]).root != Root::Value(coercion)
        {
            return None;
        }
    }
    None
}

/// The one end of the local that `store` fills, when nothing else stores it,
/// references it, captures it or reads all of it, and no suspension point can
/// hold it: every read is through it, so nothing takes a count it doesn't hold.
fn read_through_end(b: &Body, store: usize, end: Tag) -> Option<u32> {
    let p = b.view(b.data[store][0]);
    let l = p.local().filter(|_| p.whole())?;
    // A frame's way out at a suspension point releases the locals it holds,
    // and any way out the locals of the exit set.
    if b.cap_local.iter().any(|c| c.idx() == l as usize)
        || b.exit_drops.iter().any(|(_, x)| x.idx() == l as usize)
        || b.tags.iter().any(|&tag| tag.is_await())
    {
        return None;
    }
    let mut found = None;
    for i in 0..b.len() {
        if !matches!(
            b.tags[i],
            Tag::Store | Tag::Ref | Tag::Read | Tag::Drop | Tag::LoanEnd
        ) {
            continue;
        }
        let v = b.view(b.data[i][0]);
        if v.local() != Some(l) || i == store {
            continue;
        }
        match b.tags[i] {
            Tag::Read if v.steps(b).next() == Some(Proj::Deref) => {}
            t if t == end && v.whole() && found.is_none() => found = Some(u32_of(i)),
            _ => return None,
        }
    }
    found
}

/// Whether value `v` certainly holds a count of its own, whatever the backend keeps
/// uncounted (its loans start at a local's storage or a borrow, never at these): a `Ref`
/// that takes its local's count, a call's result, a read through a reference, a coercion
/// that takes a count or keeps such a value, a `&dyn` or a block whose every value is one,
/// and a move or a stored counted copy of all of a local whose one store is one. A call
/// that lends its result counts too: a trait-value coercion is no use a short loan allows.
fn owns_its_count(
    b: &Body,
    cx: &dyn OwnCx,
    results: &[bool],
    uses: &Uses,
    v: u32,
    depth: u32,
) -> bool {
    let i = v as usize;
    if depth == 0 || Ref(v).as_inst().is_none() {
        return false;
    }
    match b.tags[i] {
        // A physical reference copied from a frame cell has its own count
        // from this pass's result retain. A Ref never hands off its source.
        Tag::Ref => b.data[i][1] & ref_word::TAKES != 0 || results[i],
        Tag::Call => b.callee(i).is_none_or(|c| cx.returned_loan(&c).is_none()),
        Tag::CallValue => true,
        // A result that takes a count, stated or its source's.
        Tag::Coerce if b.row_adaptation(i).is_some() || result(b, cx, i) => true,
        Tag::Coerce => {
            b.same_value_coercion(i)
                && owns_its_count(b, cx, results, uses, b.data[i][0], depth - 1)
        }
        Tag::RefDyn => owns_its_count(b, cx, results, uses, b.data[i][0], depth - 1),
        // Its tail and each `break` to it.
        Tag::Block | Tag::Scope => {
            let tail = if b.tags[i] == Tag::Scope {
                b.data[i][0]
            } else {
                b.data[i][1]
            };
            let breaks = uses.lists(b).breaks.get(&v).map_or(&[][..], Vec::as_slice);
            (tail != NONE || !breaks.is_empty())
                && (tail == NONE || owns_its_count(b, cx, results, uses, tail, depth - 1))
                && breaks
                    .iter()
                    .all(|&x| owns_its_count(b, cx, results, uses, x, depth - 1))
        }
        Tag::Read if b.is_borrow(v) => false,
        Tag::Read => {
            if b.view(b.data[i][0]).steps(b).next() == Some(Proj::Deref) {
                return true;
            }
            let Some(l) = b.local_read(i) else {
                return false;
            };
            let kept = uses.lists(b).kept.contains(&v);
            let copy = b.data[i][1] == ReadMode::Copy as u32 && b.ty[i] == b.local_ty[l.idx()];
            if b.data[i][1] != ReadMode::Move as u32 && !(copy && kept && cx.counted(b.ty[i]))
                || b.local_flags[l.idx()] & local_flags::PARAM != 0
                || b.cap_local.iter().any(|c| c.idx() == l.idx())
            {
                return false;
            }
            let stores = uses.lists(b).stores.get(&l);
            match stores.map(Vec::as_slice) {
                Some(&[x]) if b.stored_local(x).is_some_and(|(_, whole)| whole) => {
                    owns_its_count(b, cx, results, uses, b.data[x][1], depth - 1)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether coercion `i` took its source's count: the next statement ends the
/// source's loan where a stated retain would stand.
#[must_use]
pub fn took_source(b: &Body, topo: &Topology, i: usize) -> bool {
    next_after(b, topo, i)
        .is_some_and(|x| b.tags[x as usize] == Tag::LoanEnd && whole_value(b, x, b.data[i][0]))
}

/// The next value/lifetime statement after `i`, skipping its ABI packet;
/// or, past a `&dyn` built from the block `i` ends, the one after that.
/// Only adjacent packets are visited, so all lookups together cost the
/// body's instruction and packet words, with at most one parent step.
fn next_after(b: &Body, topo: &Topology, i: usize) -> Option<u32> {
    // Operation count packets describe their target's ABI action rather
    // than a new value use. counts::run appends them after this plan;
    // producer and verifier must see the same adjacent source cleanup.
    let next = |members: &[u32]| {
        members
            .iter()
            .copied()
            .find(|&x| !crate::ir::count::boundary(b, x as usize))
    };
    if let Some(x) = next(member_list(b, topo, i)?) {
        return Some(x);
    }
    let block = topo.blk[i] as usize;
    let owner = *topo.owner.get(block)?;
    if b.data[block][1] != u32_of(i) || owner == NONE || b.tags[owner as usize] != Tag::RefDyn {
        return None;
    }
    next(member_list(b, topo, owner as usize)?)
}

/// The statements after `i` in its block.
fn member_list<'a>(b: &'a Body, topo: &Topology, i: usize) -> Option<&'a [u32]> {
    let block = topo.blk[i];
    (block != NONE).then(|| &b.record(b.data[block as usize][0])[topo.pos[i] as usize + 1..])
}

/// Whether statement `x`'s place is all of value `v`.
fn whole_value(b: &Body, x: u32, v: u32) -> bool {
    let p = b.view(b.data[x as usize][0]);
    p.whole() && p.root == Root::Value(v)
}

pub(crate) fn results(b: &Body, cx: &dyn OwnCx, topo: &Topology) -> Vec<bool> {
    let mut out = ref_copy::results(b, cx, topo);
    for (i, retained) in out.iter_mut().enumerate() {
        *retained |= result(b, cx, i);
    }
    out
}

/// The `ProviderAsRef` coercion that makes `ProviderGet` `i` a `&dyn`, a
/// local reference: the checker emits it right after the lookup
/// (`hd_check`'s `provider_get`), and a few statements at most come between.
/// `plain` says whether a type is a local reference.
pub fn provider_view(b: &Body, i: usize, plain: impl Fn(Ty) -> bool) -> Option<usize> {
    (i + 1..b.len().min(i + 5))
        .find(|&c| b.provider_ref(c) && b.data[c][0] == u32_of(i) && plain(b.ty[c]))
}

pub(crate) fn result(b: &Body, cx: &dyn OwnCx, i: usize) -> bool {
    match b.tags.get(i) {
        Some(Tag::Call) => b.callee(i).is_some_and(|c| cx.retains_result(&c)),
        Some(Tag::Coerce) if cx.counted(b.ty[i]) => {
            let kind = b.record(b.data[i][1]).first().copied();
            if kind == Some(Coercion::RefAsProvider as u32) {
                return true;
            }
            if ![Coercion::Supertrait, Coercion::RefToTraitValue]
                .iter()
                .any(|c| kind == Some(*c as u32))
                || super::dyn_view(b, cx, i).is_some()
            {
                return false;
            }
            let value = Ref(b.data[i][0]);
            let source = b.value_ty(value.0).unwrap_or(Ty::POISON);
            // A materialized trait value already has its data words;
            // widening only selects a different vtable path.
            if cx.trait_value(source) {
                return true;
            }
            // The conversion either loads the erased referent's owner or
            // keeps a direct counted source address. A fresh backend box
            // already arrives with its count. Use collection's decision on
            // the complete source, not a peeled inner trait reference.
            cx.trait_value_widens(source, b.ty[i]) || cx.single_counted_address(source)
        }
        // Lookup copies the caller-held provider into a result of its own,
        // except for the `&dyn` a `$.use` makes of it: a local reference,
        // which counts nothing (`ref.count.local`), while the caller holds
        // the provider for the whole body.
        Some(Tag::ProviderGet) => {
            cx.counted(b.ty[i]) && provider_view(b, i, |t| cx.plain_reference(t)).is_none()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Callee;
    use crate::ir::{BodyKind, Providers, TirBuilder, verify_owned};
    use crate::own::{OwnScratch, Pass, consumers};
    use hd_base::{DefId, NodeIdx};
    use hd_types::TyList;

    struct Facts;

    crate::own::test_cx::own_cx!(
        Facts,
        [temporary_owner_name, parts],
        lent = [pass, pass_value, received, may_write, holds_coll],
        {
            fn counted(&self, ty: Ty) -> bool {
                ty == Ty::STRING || ty == Ty(43)
            }
            fn single_counted_address(&self, ty: Ty) -> bool {
                matches!(ty, Ty(42 | 47))
            }
            fn reference_target(&self, ty: Ty) -> Option<Ty> {
                match ty {
                    Ty(44 | 46) => Some(Ty(43)),
                    Ty(45) => Some(Ty(46)),
                    Ty(47) => Some(Ty(44)),
                    _ => None,
                }
            }
            fn trait_value_widens(&self, from: Ty, to: Ty) -> bool {
                matches!(from, Ty(45 | 46)) && to == Ty(43)
            }
            fn trait_value(&self, ty: Ty) -> bool {
                ty == Ty(43)
            }

            fn retains_result(&self, c: &Callee) -> bool {
                matches!(c, Callee::Item { def, .. } if *def == DefId::from_raw(7))
            }
            fn returned_loan(&self, c: &Callee) -> Option<u8> {
                matches!(c, Callee::Item { def, .. } if *def == DefId::from_raw(8)).then_some(0)
            }
            fn shared_argument(&self, c: &Callee) -> Option<u8> {
                matches!(c, Callee::Item { def, .. } if matches!(def.raw(), 8 | 10)).then_some(0)
            }
        }
    );

    /// A temporary dropped right after a call that shares it gives the
    /// result its count only when the call returns a loan, which always
    /// holds the temporary's block. A view (`10`) may be the empty value,
    /// which holds none: the count stays with the temporary.
    #[test]
    fn only_a_returned_loan_takes_over_its_temporary_count() -> Result<(), String> {
        for (def, takes) in [(8, true), (10, false)] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let node = NodeIdx::from_raw(1);
            let sink = Callee::Item {
                def: DefId::from_raw(9),
                targs: TyList::EMPTY,
            };
            let block = builder.open_block();
            let fresh = builder.call(&sink, &[], Providers::None, Ty::STRING, node);
            let call = builder.call(
                &Callee::Item {
                    def: DefId::from_raw(def),
                    targs: TyList::EMPTY,
                },
                &[fresh],
                Providers::None,
                Ty::STRING,
                node,
            );
            let place = builder.place(&crate::ir::Place {
                root: crate::ir::PlaceRoot::Value(fresh),
                proj: vec![],
            });
            let drop = builder.call(&sink, &[fresh], Providers::None, Ty::VOID, node);
            builder.call(&sink, &[call], Providers::None, Ty::VOID, node);
            let root = builder.close_block(block, None, Ty::VOID, node);
            let mut b = builder.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            b.tags[drop.0 as usize] = Tag::Drop;
            b.data[drop.0 as usize] = [place, NONE];
            let answer = returned_ends(&b, &Facts, &Topology::new(&b), Tag::Drop);
            assert_eq!(answer[call.0 as usize], takes.then_some(drop.0));
        }
        Ok(())
    }

    #[test]
    fn returned_loan_cancellation_requires_a_stable_whole_parameter() -> Result<(), String> {
        for changed in [false, true] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let node = NodeIdx::from_raw(1);
            let block = builder.open_block();
            let param = builder.local(Ty::STRING, hd_base::Symbol::NONE, local_flags::PARAM, node);
            let value = builder.get(param, crate::ir::ReadMode::Copy, Ty::STRING, node);
            let call = builder.call(
                &Callee::Item {
                    def: DefId::from_raw(8),
                    targs: TyList::EMPTY,
                },
                &[value],
                Providers::None,
                Ty::STRING,
                node,
            );
            if changed {
                let replacement = builder.const_str("replacement");
                builder.set(param, replacement, node);
            }
            builder.call(
                &Callee::Item {
                    def: DefId::from_raw(9),
                    targs: TyList::EMPTY,
                },
                &[call],
                Providers::None,
                Ty::VOID,
                node,
            );
            let place = builder.place(&crate::ir::Place {
                root: crate::ir::PlaceRoot::Value(call),
                proj: vec![],
            });
            let drop = builder.call(
                &Callee::Item {
                    def: DefId::from_raw(9),
                    targs: TyList::EMPTY,
                },
                &[call],
                Providers::None,
                Ty::VOID,
                node,
            );
            let root = builder.close_block(block, None, Ty::VOID, node);
            let mut b = builder.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            b.tags[drop.0 as usize] = Tag::Drop;
            b.data[drop.0 as usize] = [place, NONE];
            b.data[value.0 as usize][1] = ReadMode::Borrow as u32;
            let answer = returned_ends(&b, &Facts, &Topology::new(&b), Tag::Drop);
            assert_eq!(answer[call.0 as usize], (!changed).then_some(drop.0));
            // A canceled call cannot donate a count to another coercion.
            let mut results = vec![false; b.len()];
            results[call.0 as usize] = true;
            assert!(!owns_its_count(
                &b,
                &Facts,
                &results,
                &Uses::default(),
                call.0,
                8
            ));
        }
        Ok(())
    }

    /// A source that is no parameter holds the shared result while its
    /// one store's value lives: the result's count cancels when the
    /// local's drop comes after the result's, and not when it comes first.
    #[test]
    fn a_held_local_lends_a_shared_result_until_its_own_drop() -> Result<(), String> {
        for local_first in [false, true] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let node = NodeIdx::from_raw(1);
            let sink = Callee::Item {
                def: DefId::from_raw(9),
                targs: TyList::EMPTY,
            };
            let block = builder.open_block();
            let local = builder.local(Ty::STRING, hd_base::Symbol::NONE, 0, node);
            let fresh = builder.call(&sink, &[], Providers::None, Ty::STRING, node);
            builder.set(local, fresh, node);
            let value = builder.get(local, crate::ir::ReadMode::Copy, Ty::STRING, node);
            let call = builder.call(
                &Callee::Item {
                    def: DefId::from_raw(8),
                    targs: TyList::EMPTY,
                },
                &[value],
                Providers::None,
                Ty::STRING,
                node,
            );
            builder.call(&sink, &[call], Providers::None, Ty::VOID, node);
            let first = builder.call(&sink, &[call], Providers::None, Ty::VOID, node);
            let second = builder.call(&sink, &[call], Providers::None, Ty::VOID, node);
            let of_value = builder.place(&crate::ir::Place {
                root: crate::ir::PlaceRoot::Value(call),
                proj: vec![],
            });
            let of_local = builder.place(&crate::ir::Place::local(local));
            let root = builder.close_block(block, None, Ty::VOID, node);
            let mut b = builder.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let (result_drop, local_drop) = if local_first {
                (second, first)
            } else {
                (first, second)
            };
            b.tags[result_drop.0 as usize] = Tag::Drop;
            b.data[result_drop.0 as usize] = [of_value, NONE];
            b.tags[local_drop.0 as usize] = Tag::Drop;
            b.data[local_drop.0 as usize] = [of_local, NONE];
            b.data[value.0 as usize][1] = ReadMode::Borrow as u32;
            let answer = returned_ends(&b, &Facts, &Topology::new(&b), Tag::Drop);
            assert_eq!(
                answer[call.0 as usize],
                (!local_first).then_some(result_drop.0)
            );
        }
        Ok(())
    }

    #[test]
    fn returned_loan_handoff_work_is_bounded_at_width_1000_depth_20() -> Result<(), String> {
        for width in [1, 1000] {
            for depth in [1, 20] {
                let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                let node = NodeIdx::from_raw(1);
                let block = builder.open_block();
                let mut cases = Vec::new();
                for _ in 0..width {
                    let sink = Callee::Item {
                        def: DefId::from_raw(9),
                        targs: TyList::EMPTY,
                    };
                    let mut value = builder.call(&sink, &[], Providers::None, Ty::STRING, node);
                    for _ in 0..depth {
                        value = builder.coerce(Coercion::Identity, NONE, value, Ty::STRING, node);
                    }
                    let call = builder.call(
                        &Callee::Item {
                            def: DefId::from_raw(8),
                            targs: TyList::EMPTY,
                        },
                        &[value],
                        Providers::None,
                        Ty::STRING,
                        node,
                    );
                    let place = builder.place(&crate::ir::Place {
                        root: crate::ir::PlaceRoot::Value(value),
                        proj: vec![],
                    });
                    // Finish checks raw TIR first; the test then supplies the
                    // post-insertion end in this statement's existing slot.
                    let drop = builder.call(&sink, &[value], Providers::None, Ty::VOID, node);
                    builder.call(&sink, &[call], Providers::None, Ty::VOID, node);
                    cases.push((call.0, drop.0, place));
                }
                let root = builder.close_block(block, None, Ty::VOID, node);
                let mut b = builder.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                for &(_, drop, place) in &cases {
                    b.tags[drop as usize] = Tag::Drop;
                    b.data[drop as usize] = [place, NONE];
                }
                let topo = Topology::new(&b);
                let (answer, work) =
                    crate::ir::flow::work::measure(|| returned_ends(&b, &Facts, &topo, Tag::Drop));
                for (call, drop, _) in cases {
                    assert_eq!(answer[call as usize], (depth < 16).then_some(drop));
                }
                // Three visits per instruction, depth+3 operand edges per
                // chain, two candidate visits and at most 16 donor steps.
                assert_eq!(
                    work,
                    3 * b.len() + (depth + 5 + (depth + 1).min(16)) * width
                );
            }
        }
        Ok(())
    }

    fn body() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let syn = NodeIdx::from_raw(1);
        let block = b.open_block();
        let text = b.const_str("abc");
        let zero = b.const_value(Ty::I32, 0);
        let value = b.call(
            &Callee::Item {
                def: DefId::from_raw(7),
                targs: TyList::EMPTY,
            },
            &[text, zero, zero],
            Providers::None,
            Ty::STRING,
            syn,
        );
        let root = b.close_block(block, Some(value), Ty::STRING, syn);
        b.finish(root, &[]).expect("slice body")
    }

    #[test]
    fn queued_value_retain_precedes_operation_cleanup_in_one_splice() -> Result<(), String> {
        struct Rows;
        crate::own::test_cx::own_cx!(Rows, [temporary_owner_name], {
            fn counted(&self, ty: Ty) -> bool {
                Facts.counted(ty)
            }
            fn retains_result(&self, c: &Callee) -> bool {
                Facts.retains_result(c)
            }
            fn pass(&self, c: &Callee, k: usize, n: usize) -> Pass {
                Facts.pass(c, k, n)
            }
            fn pass_value(&self, ty: Ty, k: usize, n: usize) -> Pass {
                Facts.pass_value(ty, k, n)
            }
            fn may_write(&self, c: &Callee) -> bool {
                Facts.may_write(c)
            }
            fn parts(&self, ty: Ty, variant: Option<u32>, out: &mut Vec<Ty>) -> bool {
                Facts.parts(ty, variant, out)
            }
            fn received(&self, item: DefId, k: usize, n: usize) -> Pass {
                Facts.received(item, k, n)
            }
            fn holds_coll(&self, ty: Ty) -> bool {
                Facts.holds_coll(ty)
            }
            fn call_has_requirement_context(&self, _: &Callee) -> bool {
                true
            }
        });
        let mut b = body();
        let topo = Topology::new(&b);
        let mut edits = splice::Tables::default();
        plan(&mut b, &Rows, &topo, &mut edits)?;
        assert!(!b.tags.contains(&Tag::Retain), "the retain is still queued");
        crate::own::counts::run(&mut b, &Rows, &topo, &mut edits)?;
        let call = b
            .tags
            .iter()
            .position(|&tag| tag == Tag::Call)
            .ok_or("call")?;
        let members = b.record(b.data[b.sub_root[0] as usize][0]);
        let at = members
            .iter()
            .position(|&i| i as usize == call)
            .ok_or("call member")?;
        let packet: Vec<_> = members[at + 1..]
            .iter()
            .take(3)
            .map(|&i| (b.tags[i as usize], Info::read(&b, i as usize)))
            .collect();
        assert_eq!(
            packet,
            [
                (Tag::Retain, Some(Info::new(At::Value, Part::Result, 0))),
                (Tag::Retain, Some(Info::new(At::Operation, Part::Row, 0))),
                (Tag::Release, Some(Info::new(At::Operation, Part::Row, 2))),
            ]
        );
        Ok(())
    }

    #[test]
    fn direct_trait_results_count_but_fresh_boxes_and_indirect_loads_do_not() {
        for (kind, source, counted) in [
            (Coercion::RefToTraitValue, Ty(42), true),
            (Coercion::Supertrait, Ty(43), true),
            // An indirect/fat source needs a fresh backend box; an outer
            // one-word counted box keeps its own address instead.
            (Coercion::RefToTraitValue, Ty(44), false),
            (Coercion::RefToTraitValue, Ty(47), true),
            (Coercion::RefToTraitValue, Ty(46), true),
            (Coercion::RefToTraitValue, Ty(45), true),
            (Coercion::RefAsProvider, Ty(43), true),
        ] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = builder.open_block();
            let value = builder.const_value(source, 0);
            let value = builder.coerce(kind, NONE, value, Ty(43), NodeIdx::NONE);
            let root = builder.close_block(block, Some(value), Ty(43), NodeIdx::NONE);
            let mut body = builder.finish(root, &[]).unwrap();
            let topo = Topology::new(&body);
            run(&mut body, &Facts, &topo, &mut splice::Tables::default()).unwrap();
            assert_eq!(
                body.tags.contains(&Tag::Retain),
                counted,
                "{kind:?} {source:?}"
            );
            assert!(verify_owned(&body, &Facts).is_empty());
        }
    }

    #[test]
    fn the_count_statement_preserves_the_results_single_consumer() {
        let mut b = body();
        let mut out = Vec::new();
        consumers(&b, &Topology::new(&b), &Facts, &mut out);
        let call = b.tags.iter().position(|&t| t == Tag::Call).unwrap();
        assert_eq!(out[call], b.sub_root[0]);
        crate::own::run(&mut b, &Facts, &mut OwnScratch::default()).unwrap();
        consumers(&b, &Topology::new(&b), &Facts, &mut out);
        let call = b.tags.iter().position(|&t| t == Tag::Call).unwrap();
        assert_eq!(out[call], b.sub_root[0]);
        assert_eq!(b.tags.iter().filter(|&&t| t == Tag::Retain).count(), 1);
        let topo = Topology::new(&b);
        run(&mut b, &Facts, &topo, &mut splice::Tables::default()).unwrap();
        assert_eq!(b.tags.iter().filter(|&&t| t == Tag::Retain).count(), 1);
        assert!(verify_owned(&b, &Facts).is_empty());
    }
}
