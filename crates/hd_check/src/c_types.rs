//! The C value table (`module.host.package.c-types`): how a type crosses to a
//! C provider and back.

use hd_base::DefId;
use hd_iface::Names;
use hd_types::{AdtId, Ty, TyData, Types};

/// The trait of `t` when it is a returned host handle a C provider may
/// return (`module.host.package.c-handles`): a reference to a trait value
/// of a program trait, not std's.
#[must_use]
pub fn c_handle(names: &Names<'_>, t: Ty) -> Option<DefId> {
    let pool = names.pool.types();
    let TyData::Ref { inner, .. } = pool.get(t) else {
        return None;
    };
    let TyData::TraitValue { def, .. } = pool.get(inner) else {
        return None;
    };
    (!names.path(def).starts_with("std/")).then_some(def)
}

/// The number row of `t`, when it is a number type.
fn c_num(pool: Types<'_>, t: Ty) -> Option<hd_host_abi::c::Num> {
    use hd_host_abi::c::Num;
    use hd_types::Prim;
    let TyData::Prim(p) = pool.get(t) else {
        return None;
    };
    Some(match p {
        Prim::I8 => Num::I8,
        Prim::I16 => Num::I16,
        Prim::I32 => Num::I32,
        Prim::I64 => Num::I64,
        Prim::U8 => Num::U8,
        Prim::U16 => Num::U16,
        Prim::U32 => Num::U32,
        Prim::U64 => Num::U64,
        Prim::Usize => Num::Usize,
        Prim::F32 => Num::F32,
        Prim::F64 => Num::F64,
        Prim::Bool | Prim::Char | Prim::String => return None,
    })
}

/// The element of `t` when it is a `List`.
fn c_list_of(names: &Names<'_>, t: Ty) -> Option<Ty> {
    let pool = names.pool.types();
    match pool.get(t) {
        TyData::Adt(AdtId::Declared(def), args) if def == names.known.list => {
            pool.list_items(args).first().copied()
        }
        _ => None,
    }
}

/// The C value table row of parameter type `t` of a method that
/// suspends when `suspends` (`module.host.package.c-types`,
/// `c-references`, `c-suspend`), or why it has none: `bool` and the
/// numbers; for a method that returns at once, also `string` and a local
/// reference to a number or to a list of numbers. `span` is the element
/// of the sequence a reference lends through `AsSpan` (`FnSig::spans`),
/// which the checker resolved.
///
/// Cost: a constant number of pool reads.
pub fn c_param(
    names: &Names<'_>,
    t: Ty,
    suspends: bool,
    span: Option<Ty>,
) -> Result<hd_host_abi::c::Param, &'static str> {
    use hd_host_abi::c::Param;
    let pool = names.pool.types();
    if t == Ty::BOOL {
        return Ok(Param::Bool);
    }
    if let Some(num) = c_num(pool, t) {
        return Ok(Param::Num(num));
    }
    if suspends {
        return Err(
            "a suspending method of a C-bound trait takes only numbers and `bool`, since the instance runs on while C works",
        );
    }
    if t == Ty::STRING {
        return Ok(Param::Str);
    }
    match pool.get(t) {
        TyData::Ref {
            inner,
            counted: false,
            mutable,
        } => {
            if let Some(num) = c_num(pool, inner) {
                Ok(Param::Ref { num, mutable })
            } else if let Some(num) = c_list_of(names, inner)
                .or(span)
                .and_then(|e| c_num(pool, e))
            {
                Ok(Param::List { num, mutable })
            } else {
                Err(
                    "a local reference crosses to C only to a number, or to a list or an `AsSpan` sequence of numbers",
                )
            }
        }
        _ => Err(
            "a C function takes `bool`, numbers, `string`, and local references to numbers and to lists of numbers",
        ),
    }
}

/// The C value table row of result type `t` of a method that suspends
/// when `suspends`, or why it has none: `void`, `bool` or a number; a
/// suspending method's completion is a number, `List[u8]`, or a `Result`
/// of one of them with an `i32` error.
///
/// Cost: a constant number of pool reads.
pub fn c_result(
    names: &Names<'_>,
    t: Ty,
    suspends: bool,
) -> Result<hd_host_abi::c::Ret, &'static str> {
    use hd_host_abi::c::{Num, Ret};
    let pool = names.pool.types();
    if suspends {
        let completed = |t: Ty| {
            if let Some(num) = c_num(pool, t) {
                Some(Ret::Num(num))
            } else {
                (c_list_of(names, t).and_then(|e| c_num(pool, e)) == Some(Num::U8))
                    .then_some(Ret::Bytes)
            }
        };
        return completed(t)
            .or_else(|| match pool.get(t) {
                TyData::Adt(AdtId::Declared(def), args) if def == names.known.result => {
                    match pool.list_items(args) {
                        [value, error] if *error == Ty::I32 => {
                            completed(*value).map(|r| Ret::Result(Box::new(r)))
                        }
                        _ => None,
                    }
                }
                _ => None,
            })
            .ok_or(
                "a C completion is a number, `List[u8]`, or a `Result` of one of them with an `i32` error",
            );
    }
    if t == Ty::VOID {
        return Ok(Ret::Void);
    }
    if t == Ty::BOOL {
        return Ok(Ret::Bool);
    }
    if let Some(num) = c_num(pool, t) {
        return Ok(Ret::Num(num));
    }
    if let Some(handle) = c_handle(names, t) {
        let path = names.path(handle);
        return Ok(Ret::Handle(
            path.rsplit(['.', '/']).next().unwrap_or("").to_owned(),
        ));
    }
    if matches!(pool.get(t), TyData::Ref { inner, .. }
        if matches!(pool.get(inner), TyData::TraitValue { .. }))
    {
        return Err("a C provider returns a handle of a program's own trait, not of std's");
    }
    Err(
        "a C function returns `void`, `bool` or a number; a string or a list comes back from a suspending method's completion",
    )
}
