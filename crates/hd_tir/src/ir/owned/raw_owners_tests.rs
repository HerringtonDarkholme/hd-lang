//! #3138's shape: a string a call views as an address (`string_bytes`),
//! dropped before a write through that address. The check refuses it,
//! whether a local or a value owns the string, and accepts the drop after
//! the write.

use super::verify;
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Providers, ReadMode, Ref, Tag, TirBuilder, Topology,
    local_flags,
};
use crate::own::CallMemory;
use hd_base::{DefId, NodeIdx, Symbol};
use hd_types::{Prim, Ty, TyList};

const N: NodeIdx = NodeIdx::from_raw(1);
/// `new_string`, `string_bytes` and `store_u8` in these bodies.
const MAKE: u32 = 10;
const VIEW: u32 = 20;
const STORE: u32 = 21;

/// The test facts, with `VIEW` viewing its argument and `STORE` writing
/// through its first.
struct Raw;

crate::own::test_cx::own_cx!(
    Raw,
    [
        temporary_owner_name,
        counted,
        pass,
        pass_value,
        parts,
        received,
        holds_coll,
        may_write
    ],
    {
        fn call_memory(&self, callee: &Callee) -> CallMemory {
            match callee {
                Callee::Item { def, .. } if *def == DefId::from_raw(VIEW) => CallMemory::Derive(0),
                _ => CallMemory::None,
            }
        }
        fn raw_addresses(&self, callee: &Callee) -> u32 {
            match callee {
                Callee::Item { def, .. } if *def == DefId::from_raw(STORE) => 0b1,
                _ => 0,
            }
        }
    }
);

fn call(b: &mut TirBuilder, def: u32, args: &[Ref], ty: Ty) -> Ref {
    let callee = Callee::Item {
        def: DefId::from_raw(def),
        targs: TyList::EMPTY,
    };
    b.call(&callee, args, Providers::None, ty, N)
}

/// `s := new_string(); at := string_bytes(s); store_u8(at)`, with `s`
/// a local (`local`) or the call's value, dropped before the write
/// (`early`) or after it.
fn body(local: bool, early: bool) -> Result<Body, String> {
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let root = b.open_block();
    let made = call(&mut b, MAKE, &[], Ty::STRING);
    let (arg, owner) = if local {
        let s = b.local(Ty::STRING, Symbol::from_raw(1), local_flags::ASSIGNED, N);
        b.set(s, made, N);
        (
            b.get(s, ReadMode::Borrow, Ty::STRING, N),
            Place {
                root: PlaceRoot::Local(s),
                proj: Vec::new(),
            },
        )
    } else {
        (
            made,
            Place {
                root: PlaceRoot::Value(made),
                proj: Vec::new(),
            },
        )
    };
    let at = call(&mut b, VIEW, &[arg], Ty::prim(Prim::Usize));
    let drop = |b: &mut TirBuilder| {
        let p = b.place(&owner);
        b.emit(Tag::Drop, p, 0, Ty::VOID, N);
    };
    if early {
        drop(&mut b);
    }
    call(&mut b, STORE, &[at], Ty::VOID);
    if !early {
        drop(&mut b);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    b.finish_tolerating(root, &[], &[22])
        .map_err(|e| format!("{e:?}"))
}

fn errors(body: &Body) -> Vec<String> {
    let topo = Topology::new(body);
    let mut errs = Vec::new();
    verify(body, &topo, &Raw, &mut errs);
    errs.iter().map(|e| format!("{e:?}")).collect()
}

#[test]
fn a_write_through_a_viewed_local_after_its_drop_is_refused() -> Result<(), String> {
    let errs = errors(&body(true, true)?);
    assert!(
        errs.len() == 1 && errs[0].contains("raw access through an address into $"),
        "{errs:?}"
    );
    assert_eq!(errors(&body(true, false)?), Vec::<String>::new());
    Ok(())
}

#[test]
fn a_write_through_a_viewed_value_after_its_drop_is_refused() -> Result<(), String> {
    let errs = errors(&body(false, true)?);
    assert!(
        errs.len() == 1 && errs[0].contains("raw access through an address into %"),
        "{errs:?}"
    );
    assert_eq!(errors(&body(false, false)?), Vec::<String>::new());
    Ok(())
}
