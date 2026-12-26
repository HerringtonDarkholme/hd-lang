//! Declaration queries over real local and decoded interface items.

use std::sync::Arc;

use hd_base::{DefId, UnitId};
use hd_iface::iface::IfaceIndex;
use hd_iface::{
    KnownItems, Lookup, Names, declares_assoc_function, decode_items, encode_items, unit_iface,
};
use hd_intern::{PathTable, ShardedInterner};
use hd_types::InternPool;

struct Shared<'a>(&'a [(UnitId, &'a hd_iface::UnitIface)]);
impl hd_iface::iface::InterfaceContext for Shared<'_> {
    fn unit(&self, unit: UnitId) -> Option<&hd_iface::UnitIface> {
        self.0.iter().find(|p| p.0 == unit).map(|p| p.1)
    }
    fn iter(&self) -> Box<dyn Iterator<Item = &hd_iface::UnitIface> + '_> {
        Box::new(self.0.iter().map(|p| p.1))
    }
}

fn with_lookups(mut test: impl FnMut(Names<'_>, &Lookup<'_>)) {
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let (items, exports) =
        super::resolved::resolve_in(names, include_str!("inputs/trait_queries.hd"));
    let bytes = encode_items(&names, &items, &exports, &[]).expect("valid source interface");
    let (decoded, exports) = decode_items(&names, &bytes).expect("interface roundtrip");
    let iface = unit_iface(
        "app",
        super::resolved::held(&names, &decoded),
        exports,
        Arc::from(bytes),
        None,
        &[],
        Vec::new(),
    );
    let unit = UnitId::from_raw(0);
    let index = IfaceIndex::default();
    index.insert(unit, &iface);
    let interfaces = [];
    let local = Lookup::new(&items, &interfaces, &index);
    let interfaces = [(unit, &iface)];
    let cached = Lookup::new(&[], &interfaces, &index);
    test(names, &local);
    test(names, &cached);
    let held = [(unit, &iface)];
    let shared = Shared(&held);
    let lookup = Lookup::new(&[], &shared, &index);
    test(names, &lookup);
}

#[test]
fn declaration_queries_keep_misses_neutral() {
    with_lookups(|names, lookup| {
        for missing in [
            names.item("app", "Record"),
            names.item("app", "Absent"),
            DefId::NONE,
        ] {
            assert!(!declares_assoc_function(|d| lookup.item(d), missing));
        }
        let base = names.item("app", "Base");
        assert!(declares_assoc_function(|d| lookup.item(d), base));
    });
}

#[test]
fn shared_lookup_preserves_duplicate_identity_recovery_and_visibility() -> Result<(), String> {
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let (items, _) = super::resolved::resolve_in(names, include_str!("inputs/trait_queries.hd"));
    let def = names.item("app", "Base");
    let mut item = items
        .into_iter()
        .find(|i| i.def == def)
        .ok_or("fixture has no Base")?;
    item.public = false;
    let first = unit_iface(
        "first",
        super::resolved::held(&names, &[item.clone()]),
        Vec::new(),
        Arc::from([]),
        None,
        &[],
        Vec::new(),
    );
    item.public = true;
    let second = unit_iface(
        "second",
        super::resolved::held(&names, &[item]),
        Vec::new(),
        Arc::from([]),
        None,
        &[],
        Vec::new(),
    );
    let (a, b) = (UnitId::from_raw(0), UnitId::from_raw(1));
    let index = IfaceIndex::default();
    index.insert(a, &first);
    index.insert(b, &second);
    for order in [[(a, &first), (b, &second)], [(b, &second), (a, &first)]] {
        let shared = Shared(&order);
        let lookup = Lookup::new(&[], &shared, &index);
        assert_eq!(
            lookup.interface_item(def).map(|i| i.public),
            Some(order[0].0 == b)
        );
    }
    let held = [(a, &first)];
    let shared = Shared(&held);
    let lookup = Lookup::new(&[], &shared, &index);
    assert!(lookup.unit(b).is_none());
    Ok(())
}
