//! Prefix queries retain exactly the keys of a packed secondary index.
use hd_types::context_map::Map;

#[test]
fn pointer_equality_tells_shared_roots_and_empty_maps_apart() {
    let empty = Map::<u32>::default();
    let mut one = Map::default();
    one.insert(5, 50);
    let mut other = Map::default();
    other.insert(5, 50);
    assert!(empty.ptr_eq(&Map::default()));
    assert!(!empty.ptr_eq(&one) && !one.ptr_eq(&empty));
    assert!(one.ptr_eq(&one.clone()));
    assert!(!one.ptr_eq(&other), "equal contents, separate roots");
}

#[test]
fn debug_and_iteration_list_the_entries_in_key_order() {
    let mut map = Map::default();
    for (key, value) in [(9u128, 'b'), (2, 'a'), (1 << 70, 'c')] {
        map.insert(key, value);
    }
    assert_eq!(
        format!("{map:?}"),
        "{2: 'a', 9: 'b', 1180591620717411303424: 'c'}"
    );
    let mut values = String::new();
    for (_, value) in &map {
        values.push(*value);
    }
    assert_eq!(values, "abc");
}
