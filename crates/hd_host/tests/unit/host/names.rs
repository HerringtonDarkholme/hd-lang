use hd_host::internals::host::names::of_configured_families;

#[test]
fn a_lookup_leaves_out_families_without_a_route_unless_nothing_is_left() {
    let v6a = "[2001:db8::1]:80".parse().unwrap();
    let v4a = "192.0.2.1:80".parse().unwrap();
    let v6b = "[2001:db8::2]:80".parse().unwrap();
    let v4b = "192.0.2.2:80".parse().unwrap();
    let all = vec![v6a, v4a, v6b, v4b];
    for (found, families, kept) in [
        (all.clone(), (true, true), all.clone()),
        (all.clone(), (true, false), vec![v4a, v4b]),
        (all.clone(), (false, true), vec![v6a, v6b]),
        (all.clone(), (false, false), all.clone()),
        (vec![v6a, v6b], (true, false), vec![v6a, v6b]),
        (Vec::new(), (true, false), Vec::new()),
    ] {
        assert_eq!(
            of_configured_families(|| Ok(found), || families).unwrap(),
            kept
        );
    }
    let failed = of_configured_families(
        || Err(std::io::ErrorKind::NotFound.into()),
        || panic!("a failed lookup needs no family probe"),
    );
    assert_eq!(failed.unwrap_err().kind(), std::io::ErrorKind::NotFound);
}
