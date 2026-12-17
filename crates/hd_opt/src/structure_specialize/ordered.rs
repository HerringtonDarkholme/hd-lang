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
