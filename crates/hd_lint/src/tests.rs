use super::RULES;

#[test]
fn registry_names_and_codes_are_unique() {
    for (i, rule) in RULES.iter().enumerate() {
        assert!(
            RULES[..i]
                .iter()
                .all(|earlier| earlier.name() != rule.name() && earlier.code() != rule.code()),
            "duplicate registry entry for {}",
            rule.name()
        );
    }
}
