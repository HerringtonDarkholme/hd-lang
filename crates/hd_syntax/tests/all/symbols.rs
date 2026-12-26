//! The interned names of a token buffer.

use hd_base::TokenIdx;
use hd_testkit::lex;

#[test]
fn identifier_symbols_use_the_run_interner_and_raw_spelling() {
    let source = "name `name` Self self `type` café name + 1";
    let mut tokens = lex(source.as_bytes()).tokens;
    assert_eq!(tokens.symbols, [] as [hd_base::Symbol; 0]);
    let syms = hd_intern::ShardedInterner::default();
    syms.intern("already present");
    tokens.intern_symbols(source, &syms);
    assert_eq!(tokens.symbols.len(), tokens.len());
    let names: Vec<_> = (0..tokens.len())
        .map(|i| {
            tokens
                .symbol(TokenIdx::from_raw(u32::try_from(i).unwrap()))
                .map(|s| syms.resolve(s))
        })
        .collect();
    assert_eq!(
        names,
        [
            Some("name"),
            Some("name"),
            Some("Self"),
            Some("self"),
            Some("type"),
            Some("café"),
            Some("name"),
            None,
            None,
        ]
    );
    assert_eq!(tokens.symbols[0], tokens.symbols[1]);
    assert_eq!(tokens.symbols[0], tokens.symbols[6]);
    assert_eq!(tokens.symbol(TokenIdx::NONE), None);
}

#[test]
fn token_symbols_are_populated_for_each_owning_interner() {
    let source = "name";
    let mut first = lex(source.as_bytes()).tokens;
    let mut second = first.clone();
    let a = hd_intern::ShardedInterner::default();
    let b = hd_intern::ShardedInterner::default();
    b.intern("another symbol");
    first.intern_symbols(source, &a);
    second.intern_symbols(source, &b);
    assert_ne!(first.symbols[0], second.symbols[0]);
    assert_eq!(a.resolve(first.symbols[0]), source);
    assert_eq!(b.resolve(second.symbols[0]), source);
}
