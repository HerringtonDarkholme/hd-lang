//! Recognize the counted source idiom by data flow, independent of the
//! implementing type. A constant directory alone does not imply order:
//! arbitrary sources can repeat, reorder, reject or skip members.
use super::StructureEnv;
use hd_tir::ir::{Body, Callee, NONE, PlaceRoot, PrimOp, Proj, Ref, Tag};
use hd_types::{Prim, Ty};

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Cursor(u32),
    Directory,
    Infos,
    Length,
    AtEnd(u32),
    Info,
    Position,
    Increment,
    Key,
    Success,
}

/// The only permitted exit before the step is return Ok(None).
fn exhausted(b: &Body, branch: u32) -> Option<()> {
    let &[yes, NONE] = b.record(branch) else {
        return None;
    };
    let &[none, ok, ret] = b.record(b.data[yes as usize][0]) else {
        return None;
    };
    let variant = |i: u32, args: &[u32]| {
        let [tag, rec] = b.data[i as usize];
        b.tags[i as usize] == Tag::NewVariant && tag == 0 && b.record(rec) == args
    };
    (variant(none, &[])
        && variant(ok, &[none])
        && b.tags[ret as usize] == Tag::Return
        && b.data[ret as usize][0] == ok)
        .then_some(())
}

/// Interpret the straight-line prefix and success path. Reads of the
/// source must be of one usize field. After its single increment no
/// read can refer to the old cursor except a saved value. No other
/// operations or exits may disappear. Cost: bounded by the inline
/// metadata budget on next; one scan, no callees traversed.
pub(super) fn cursor(env: &dyn StructureEnv, b: &Body) -> Option<u32> {
    use Value::{AtEnd, Cursor, Directory, Increment, Info, Infos, Key, Length, Position, Success};
    let &[root] = b.sub_root.as_slice() else {
        return None;
    };
    // Only the root and the early-return block may run. In particular
    // never ignore a nested block containing user effects.
    if b.tags.iter().filter(|&&tag| tag == Tag::Block).count() != 2 {
        return None;
    }
    let [rows, result] = b.data[root as usize];
    let mut values = vec![None; b.len()];
    let mut locals = vec![None; b.local_ty.len()];
    let mut cursor = None;
    let mut stored = false;
    let mut indexed = false;
    for &row in b.record(rows) {
        let i = row as usize;
        let [a, w] = b.data[i];
        let val = |x: u32| values.get(x as usize).copied().flatten();
        let v = match b.tags[i] {
            Tag::LoanBegin | Tag::LoanClose | Tag::Block => continue,
            Tag::Read | Tag::Ref => {
                let p = b.decode_place(a)?;
                match (p.root, p.proj.as_slice()) {
                    (PlaceRoot::Local(l), [Proj::Deref, Proj::Field(f)])
                        if l.raw() == 0
                            && !stored
                            && b.tags[i] == Tag::Read
                            && b.ty[i] == Ty::prim(Prim::Usize) =>
                    {
                        Cursor(*f)
                    }
                    (PlaceRoot::Local(l), [Proj::Deref, Proj::Field(0)]) if l.raw() == 1 => Infos,
                    (PlaceRoot::Local(l), []) if l.raw() == 1 => Directory,
                    (PlaceRoot::Local(l), []) => locals[l.raw() as usize]?,
                    (PlaceRoot::Local(l), [Proj::Deref, Proj::Field(1)])
                        if locals[l.raw() as usize] == Some(Info) =>
                    {
                        Position
                    }
                    (PlaceRoot::Value(r), [Proj::Deref]) if val(r.0) == Some(Info) => Info,
                    (PlaceRoot::Value(r), [Proj::Deref, Proj::Field(1)])
                        if val(r.0) == Some(Info) =>
                    {
                        Position
                    }
                    _ => return None,
                }
            }
            Tag::Call => match (b.callee(i)?, b.call_args(i)) {
                (Callee::Item { def, .. }, &[x])
                    if val(x) == Some(Infos)
                        && env.directory_method(def, "len", b.ty[x as usize]) =>
                {
                    Length
                }
                (Callee::TraitMethod { method, .. }, &[x, y])
                    if method == env.index_method()
                        && val(x) == Some(Infos)
                        && val(y) == Some(Cursor(cursor?))
                        && !indexed =>
                {
                    indexed = true;
                    Info
                }
                (Callee::Item { def, .. }, &[x, y])
                    if val(x) == Some(Directory)
                        && val(y) == Some(Position)
                        && env.directory_method(def, "at", b.ty[x as usize]) =>
                {
                    Key
                }
                _ => return None,
            },
            Tag::Prim => {
                let &[x, y] = b.record(w) else { return None };
                let Cursor(field) = val(x)? else { return None };
                match PrimOp::from_u32(a)? {
                    PrimOp::Ge if val(y) == Some(Length) => AtEnd(field),
                    PrimOp::Add
                        if Some(field) == cursor
                            && y & Ref::CONST_BIT != 0
                            && b.consts[(y & !Ref::CONST_BIT) as usize]
                                == (Ty::prim(Prim::Usize), 1) =>
                    {
                        Increment
                    }
                    _ => return None,
                }
            }
            Tag::If if cursor.is_none() => {
                let AtEnd(f) = val(a)? else { return None };
                exhausted(b, w)?;
                cursor = Some(f);
                continue;
            }
            Tag::Store => {
                let p = b.decode_place(a)?;
                match (p.root, p.proj.as_slice()) {
                    (PlaceRoot::Local(l), []) if l.raw() > 1 => {
                        locals[l.raw() as usize] = Some(val(w)?);
                    }
                    (PlaceRoot::Local(l), [Proj::Deref, Proj::Field(f)])
                        if l.raw() == 0
                            && Some(*f) == cursor
                            && indexed
                            && !stored
                            && val(w) == Some(Increment) =>
                    {
                        stored = true;
                    }
                    _ => return None,
                }
                continue;
            }
            Tag::NewVariant if a == 0 && stored => {
                let &[x] = b.record(w) else { return None };
                if val(x) != Some(Key) {
                    return None;
                }
                Success
            }
            _ => return None,
        };
        values[i] = Some(v);
    }
    (values.get(result as usize) == Some(&Some(Success))).then_some(cursor?)
}

use hd_base::{Hash128, StableHasher};

fn local(b: &Body, row: u32) -> Option<u32> {
    let p = b.decode_place(b.data[row as usize][0])?;
    if let (PlaceRoot::Local(l), []) = (p.root, p.proj.as_slice()) {
        Some(l.raw())
    } else {
        None
    }
}

fn field(b: &Body, row: u32) -> Option<u32> {
    let p = b.decode_place(b.data[row as usize][0])?;
    if let (PlaceRoot::Local(l), [Proj::Deref, Proj::Field(f)]) = (p.root, p.proj.as_slice())
        && l.raw() == 0
    {
        Some(*f)
    } else {
        None
    }
}

/// Constructor, assignment, loan and call must be adjacent. No intervening
/// code can set the cursor or redirect the mutable loan.
pub(super) fn starts_at_zero(b: &Body, call: usize, cursor: u32) -> bool {
    if call < 3 || b.tags[call - 3..call] != [Tag::NewStruct, Tag::Store, Tag::Ref] {
        return false;
    }
    let Some(&at) = b.record(b.data[call - 3][1]).get(cursor as usize) else {
        return false;
    };
    let Some(l) = local(b, hd_tir::ir::u32_of(call - 2)) else {
        return false;
    };
    at & Ref::CONST_BIT != 0
        && b.consts[(at & !Ref::CONST_BIT) as usize] == (Ty::prim(Prim::Usize), 0)
        && b.data[call - 2][1] as usize == call - 3
        && local(b, hd_tir::ir::u32_of(call - 1)) == Some(l)
        && b.call_args(call) == [hd_tir::ir::u32_of(call - 1)]
}

/// An input borrowed only for field reads cannot change its cursor.
/// Handle a forwarding data hook by checking the method it delegates to.
fn reads_only(b: &Body) -> bool {
    // Keep the slot-based cleanup on every path that may return an
    // error after earlier members have already been initialized.
    let &[root] = b.sub_root.as_slice() else {
        return false;
    };
    let result = b.data[root as usize][1] as usize;
    b.tags[root as usize] == Tag::Block
        && b.tags.get(result) == Some(&Tag::NewVariant)
        && b.data[result][0] == 0
        && b.tags.iter().enumerate().all(|(i, &tag)| match tag {
            Tag::Read | Tag::Store | Tag::Ref => {
                let Some(p) = b.decode_place(b.data[i][0]) else {
                    return false;
                };
                !matches!(p.root, PlaceRoot::Local(l) if l.raw()==0)
                    || tag == Tag::Read
                        && matches!(p.proj.as_slice(), [Proj::Deref, Proj::Field(_)])
            }
            Tag::LoanBegin
            | Tag::LoanClose
            | Tag::Call
            | Tag::Coerce
            | Tag::NewVariant
            | Tag::Block => true,
            _ => false,
        })
}

fn forward(b: &Body) -> Option<Callee> {
    let &[root] = b.sub_root.as_slice() else {
        return None;
    };
    if b.tags[root as usize] != Tag::Block {
        return None;
    }
    let [rows, value] = b.data[root as usize];
    let &[receiver, handle, coerce, previous, call] = b.record(rows) else {
        return None;
    };
    let plain = |r: u32| b.local_read(r as usize).map(hd_base::LocalId::raw);
    if value != call
        || plain(receiver) != Some(0)
        || plain(handle) != Some(1)
        || plain(previous) != Some(2)
        || b.tags[coerce as usize] != Tag::Coerce
        || b.data[coerce as usize][0] != handle
        || b.tags[call as usize] != Tag::Call
        || b.call_args(call as usize) != [receiver, coerce, previous]
    {
        return None;
    }
    b.callee(call as usize)
}

/// Cost: inspect each selected method once per closed argument list.
/// Both bridge and delegate charge the same fixed metadata allowance.
pub(super) fn sequence(
    env: &dyn super::FactEnv,
    b: &Body,
    target: Ty,
) -> Option<(Option<u32>, Hash128)> {
    let mut key = StableHasher::new("structure-sequence-v1");
    let mut budget = crate::inline::COPY_METADATA_BUDGET;
    let mut seen = hd_base::HashSet::default();
    let mut subject = None;
    for i in 0..b.len() {
        let Some(callee @ Callee::TraitMethod { trait_, method, .. }) =
            hd_tir::inline::known_call(b, i)
        else {
            continue;
        };
        if trait_ != env.source_trait()
            || env.source_method(method, "next")
            || env.source_method(method, "missing")
        {
            continue;
        }
        let (def, args) = env.impl_target(&callee)?;
        if !seen.insert((def, args)) {
            continue;
        }
        let (hook, h, left) = super::instance(env, def, args, budget)?;
        budget = left;
        key.hash(h);
        if env.source_method(method, "variant") {
            subject = Some(held(env, &hook, target)?);
        } else if !reads_only(&hook) {
            let forwarded = forward(&hook)?;
            if !env.source_method(method, "data_member")
                || !matches!(forwarded, Callee::TraitMethod{trait_,method,..}
                    if trait_ == env.source_trait() && env.source_method(method,"member"))
            {
                return None;
            }
            let (def, args) = env.impl_target(&forwarded)?;
            let (inner, h, left) = super::instance(env, def, args, budget)?;
            if !reads_only(&inner) {
                return None;
            }
            budget = left;
            key.hash(h);
        }
    }
    Some((subject, key.finish()))
}

/// Match the fixed list traversal below independently of implicit result
/// guards. Both iterator calls disappear with the traversal. Their result
/// markers only transport guards and cannot be the handle borrow checked
/// by held. Keep all ordinary loans and every other instruction visible.
/// One visit per statement in the matched blocks, fixed stack space.
fn protocol<const N: usize>(b: &Body, block: u32) -> Option<[u32; N]> {
    use hd_tir::ir::loan_word;

    if b.tags[block as usize] != Tag::Block {
        return None;
    }
    let result = |i: usize| b.tags[i] == Tag::LoanBegin && b.data[i][1] == loan_word::RESULT;
    let mut rows = b
        .record(b.data[block as usize][0])
        .iter()
        .copied()
        .filter(|&row| {
            let i = row as usize;
            !(result(i) || b.tags[i] == Tag::LoanClose && result(b.data[i][0] as usize))
        });
    let mut matched = [0; N];
    for item in &mut matched {
        *item = rows.next()?;
    }
    rows.next().is_none().then_some(matched)
}

/// A for loop over the supplied list, returning the first handle that
/// holds a borrowed field. The list contains every tag exactly once, so
/// no code after exhaustion can run. Match the lowered iterator protocol
/// and both arms, including the origin of the returned handle.
fn held(env: &dyn StructureEnv, b: &Body, target: Ty) -> Option<u32> {
    let &[root] = b.sub_root.as_slice() else {
        return None;
    };
    let tag = |i: u32| b.tags[i as usize];
    let data = |i: u32| b.data[i as usize];
    let [choices, into, init, loan, save, body, lp, _exit] = protocol::<8>(b, root)?;
    let (start, step) = env.list_iteration();
    let call = |r: u32, m, arg| {
        tag(r) == Tag::Call
            && matches!(b.callee(r as usize),Some(Callee::TraitMethod{method,..}) if method==m)
            && b.call_args(r as usize) == [arg]
    };
    let set = |r: u32, val| {
        (tag(r) == Tag::Store && data(r)[1] == val)
            .then(|| local(b, r))
            .flatten()
    };
    let read = |r: u32, l| tag(r) == Tag::Read && local(b, r) == Some(l);
    if !read(choices, 1)
        || !call(into, start, choices)
        || tag(loan) != Tag::Ref
        || local(b, loan)? != set(init, into)?
        || tag(lp) != Tag::Loop
        || data(lp)[0] != body
    {
        return None;
    }
    let [it, next, some, none, decision, branch] = protocol::<6>(b, body)?;
    if !read(it, set(save, loan)?)
        || !call(next, step, it)
        || tag(branch) != Tag::Match
        || data(branch)[0] != next
        || b.record(data(branch)[1]) != [decision, some, none]
    {
        return None;
    }
    let [yes, no, switch] = protocol::<3>(b, decision)?;
    let [payload, store, first] = protocol::<3>(b, yes)?;
    let [second] = protocol::<1>(b, no)?;
    let [exit_loop] = protocol::<1>(b, none)?;
    if tag(switch) != Tag::SwitchTag
        || data(switch)[0] != next
        || b.record(data(switch)[1]) != [1, yes, no]
        || tag(first) != Tag::ToArm
        || data(first)[0] != 0
        || tag(second) != Tag::ToArm
        || data(second)[0] != 1
        || tag(exit_loop) != Tag::Break
        || tag(payload) != Tag::Read
    {
        return None;
    }
    let place = b.decode_place(data(payload)[0])?;
    if place.root != PlaceRoot::Value(Ref(next)) || place.proj != [Proj::Variant(1), Proj::Field(0)]
    {
        return None;
    }
    let item = set(store, payload)?;
    let [handle, begin, subject, holds, end, found, test] = protocol::<7>(b, some)?;
    let [value, ok, ret] = protocol::<3>(b, found)?;
    let deref = |r: u32| {
        tag(r) == Tag::Read
            && b.decode_place(data(r)[0]).is_some_and(|p| {
                matches!(p.root,PlaceRoot::Local(l) if l.raw()==item) && p.proj == [Proj::Deref]
            })
    };
    if !deref(handle)
        || !deref(value)
        || tag(begin) != Tag::LoanBegin
        || tag(end) != Tag::LoanClose
        || tag(subject) != Tag::Read
        || tag(holds) != Tag::Call
        || b.call_args(holds as usize) != [handle, subject]
        || tag(test) != Tag::If
        || data(test)[0] != holds
        || b.record(data(test)[1]) != [found, NONE]
        || tag(ok) != Tag::NewVariant
        || data(ok)[0] != 0
        || b.record(data(ok)[1]) != [value]
        || tag(ret) != Tag::Return
        || data(ret)[0] != ok
    {
        return None;
    }
    let Callee::Item { def, .. } = b.callee(holds as usize)? else {
        return None;
    };
    if !matches!(env.pool().get(b.ty[subject as usize]), hd_types::TyData::Ref {
        mutable: false, counted: false, inner
    } if inner == target)
        || !env.directory_method(def, "holds", b.ty[handle as usize])
    {
        return None;
    }
    field(b, subject)
}
