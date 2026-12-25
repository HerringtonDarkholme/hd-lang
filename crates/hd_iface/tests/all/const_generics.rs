//! Const generic parameters and arguments in an interface: a bare parameter
//! is itself, and a closed const argument is its value.

use hd_iface::{KnownItems, Names, show_ty};
use hd_intern::{PathTable, ShardedInterner};
use hd_types::{ConstValue, InternPool, ParamRef, Prim, TyData};

#[test]
fn const_parameters_and_parameter_arguments_survive_an_interface() {
    let text = "pub struct Buffer[T, N < const usize]:\n    value: T\n\npub struct Flag[B < const bool, S < const string]:\n    value: i32\n\npub fn keep[T, N < const usize](value: Buffer[T, N]) -> Buffer[T, N]:\n    value\n";
    let (pool, paths, syms) = (
        InternPool::new(),
        PathTable::new(),
        ShardedInterner::default(),
    );
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let (items, exports) = super::resolved::resolve_in(names, text);
    let bytes = hd_iface::encode_items(&names, &items, &exports, &[]).expect("encode");

    // A fresh session, whose tables number paths and symbols differently.
    let (pool, paths, syms) = (
        InternPool::new(),
        PathTable::new(),
        ShardedInterner::default(),
    );
    paths.item("other", "x", "Y");
    syms.intern("an earlier symbol");
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let (read, _) = hd_iface::decode_items(&names, &bytes).expect("decode");
    let item = |name: &str| {
        read.iter()
            .find(|i| names.text(i.name) == name)
            .unwrap_or_else(|| panic!("no item `{name}`"))
    };
    let kinds = |gs: &[hd_iface::Generic]| gs.iter().map(|g| g.const_type).collect::<Vec<_>>();
    assert_eq!(kinds(&item("Buffer").generics), [None, Some(Prim::Usize)]);
    assert_eq!(
        kinds(&item("Flag").generics),
        [Some(Prim::Bool), Some(Prim::String)]
    );

    // `N` in `Buffer[T, N]` is `keep`'s own parameter, by path and position.
    let keep = item("keep");
    let hd_iface::ItemData::Fn(sig, _) = &keep.data else {
        panic!("`keep` is not a function");
    };
    assert_eq!(kinds(&sig.generics), [None, Some(Prim::Usize)]);
    let TyData::Adt(_, args) = pool.get(sig.params[0].1) else {
        panic!("not a struct type");
    };
    assert_eq!(
        pool.get(pool.list_items(args)[1]),
        TyData::Param(ParamRef {
            owner: keep.def,
            index: 1,
        })
    );
    names.record_params(keep);
    assert_eq!(show_ty(&names, sig.ret), "Buffer[T, N]");
}

#[test]
fn const_arguments_display_as_canonical_literals() {
    let (pool, paths, syms) = (
        InternPool::new(),
        PathTable::new(),
        ShardedInterner::default(),
    );
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let shown = |v| show_ty(&names, pool.intern_ty(&TyData::Const(v)));
    let int = |prim, bits| ConstValue::Int { prim, bits };
    assert_eq!(shown(int(Prim::I32, u64::MAX - 6)), "-7");
    assert_eq!(shown(int(Prim::U64, u64::MAX)), "18446744073709551615");
    assert_eq!(shown(ConstValue::Bool(false)), "false");
    assert_eq!(shown(ConstValue::Char('\'')), "'\\''");
    assert_eq!(shown(ConstValue::Char('\n')), "'\\n'");
    assert_eq!(
        shown(ConstValue::Str(paths.intern(
            hd_base::PathId::NONE,
            hd_intern::PathKind::Text,
            "say \"$x\"\t"
        ))),
        "\"say \\\"\\$x\\\"\\t\""
    );
}
