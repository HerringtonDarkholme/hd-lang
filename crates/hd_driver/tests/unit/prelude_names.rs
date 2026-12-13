use hd_driver::testing::PreludeNames;
use hd_intern::PathTable;

#[test]
fn prelude_names_follow_export_identity_not_declaration_spelling_or_home() {
    let paths = PathTable::new();
    let names = PreludeNames::default();
    let list = paths.item("std", "collections.list", "List");
    let map = paths.item("std", "collections.map", "Map");
    let debug = paths.item("std", "private_format", "Printer");
    let user_list = paths.item("user", "model", "List");
    let user_map = paths.item("user", "model", "Map");
    let error = paths.item("std", "error", "Error");
    let exports = [
        ("std.collections", "List", list),
        ("std.collections", "Map", map),
        ("std.format", "Debug", debug),
        ("std.cmp", "Eq", debug), // first public binding remains canonical
        ("std.error", "Error", error),
    ];
    let probes = std::cell::Cell::new(0usize);
    let exported = |module: &str, name: &str| {
        probes.set(probes.get() + 1);
        exports
            .iter()
            .find(|(home, binding, _)| *home == module && *binding == name)
            .map(|(_, _, def)| *def)
    };
    assert_eq!(names.get(hd_base::DefId::NONE, exported), None);
    assert_eq!(probes.get(), 0);
    // The first real render may be a nonprelude type. It must still build
    // the complete shared index once, rather than cache an empty answer.
    assert_eq!(names.get(user_list, exported), None);
    assert_eq!(names.get(list, exported), Some("List"));
    assert_eq!(names.get(map, exported), Some("Map"));
    assert_eq!(names.get(debug, exported), Some("Debug"));
    // User source cannot shadow a prelude name; metadata can still carry
    // distinct declarations with those spellings. Never shorten their IDs.
    assert_eq!(names.get(user_list, exported), None);
    let prelude_width: usize = hd_resolve::PRELUDE
        .iter()
        .map(|(_, names)| names.len())
        .sum();
    assert_eq!(probes.get(), prelude_width);
    assert_eq!(names.get(user_map, exported), None);
    assert_eq!(names.get(error, exported), None);
    for width in [1000, 4000] {
        for _ in 0..width {
            assert_eq!(names.get(list, exported), Some("List"));
            assert_eq!(names.get(user_list, exported), None);
        }
        assert_eq!(
            probes.get(),
            prelude_width,
            "renders must not probe exports again"
        );
    }
}

#[test]
fn concurrent_first_names_share_one_export_index() {
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    let paths = PathTable::new();
    let list = paths.item("std", "collections.list", "List");
    let user = paths.item("user", "model", "List");
    let names = PreludeNames::default();
    let start = Barrier::new(2);
    let probes = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                for _ in 0..1000 {
                    let exported = |module: &str, name: &str| {
                        probes.fetch_add(1, Ordering::Relaxed);
                        (module == "std.collections" && name == "List").then_some(list)
                    };
                    assert_eq!(names.get(list, exported), Some("List"));
                    assert_eq!(names.get(user, exported), None);
                }
            });
        }
    });
    let width: usize = hd_resolve::PRELUDE
        .iter()
        .map(|(_, names)| names.len())
        .sum();
    assert_eq!(probes.load(Ordering::Relaxed), width);
}
