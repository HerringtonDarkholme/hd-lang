use hd_driver::testing::prelude_export_name;
use hd_intern::PathTable;

#[test]
fn prelude_names_follow_export_identity_not_declaration_spelling_or_home() {
    let paths = PathTable::new();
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
    assert_eq!(prelude_export_name(list, exported), Some("List"));
    assert_eq!(prelude_export_name(map, exported), Some("Map"));
    assert_eq!(prelude_export_name(debug, exported), Some("Debug"));
    // User source cannot shadow a prelude name; metadata can still carry
    // distinct declarations with those spellings. Never shorten their IDs.
    probes.set(0);
    assert_eq!(prelude_export_name(user_list, exported), None);
    let prelude_width: usize = hd_resolve::PRELUDE
        .iter()
        .map(|(_, names)| names.len())
        .sum();
    assert_eq!(probes.get(), prelude_width);
    assert_eq!(prelude_export_name(user_map, exported), None);
    assert_eq!(prelude_export_name(error, exported), None);
}
