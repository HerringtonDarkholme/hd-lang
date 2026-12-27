mod tests {
    use hd_run::{Grants, Limit};
    use hd_run_wasmtime::internals::net::validate::valid_host;

    #[test]
    fn names_literal_spelling_and_lookup_grants_match_node() {
        for valid in [
            "localhost",
            "a.",
            "a-b.example",
            "127.0.0.1",
            "::1",
            "fe80::1%lo0",
        ] {
            assert!(valid_host(valid), "{valid}");
        }
        for invalid in ["", "-a", "a-", "a..b", "a/b", "[::1]", "a\0b", "é.example"] {
            assert!(!valid_host(invalid), "{invalid}");
        }
        let grants = Grants::with_limits(vec![(
            "Net".into(),
            Limit::Entries(vec![
                "127.0.0.1:80".into(),
                "[::1]:9".into(),
                "*.example:8".into(),
            ]),
        )]);
        assert!(grants.covers_host_name("Net", "127.0.0.1"));
        assert!(grants.covers_host_name("Net", "::1"));
        assert!(grants.covers_host_name("Net", "one.example"));
        assert!(!grants.covers_host_name("Net", "example"));
        assert!(grants.covers_host_name("Net", "one.EXAMPLE"));
    }
}
