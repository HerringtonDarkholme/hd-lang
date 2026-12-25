//! What the tokens of a text are: the lexer the syntax stage runs.

use hd_base::TokenIdx;
use hd_diag::Code;
use hd_syntax::{CommentKind, LineFlags, TokenKind};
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

#[test]
fn duration_units_and_radix_numbers_remain_unambiguous() {
    let source = "500ms 30s 1_500ms 90min 1h 0xffB ms min";
    let lexed = lex(source.as_bytes());
    assert_eq!(lexed.diagnostics, [] as [hd_diag::Diagnostic; 0]);
    assert_eq!(lexed.tokens.reconstruct(source), source);
    assert_eq!(
        lexed.tokens.kind,
        [
            TokenKind::Number,
            TokenKind::Number,
            TokenKind::Number,
            TokenKind::Number,
            TokenKind::Number,
            TokenKind::Number,
            TokenKind::Ident,
            TokenKind::Ident
        ]
    );
    assert!(
        lex(b"0xFF_u8")
            .diagnostics
            .iter()
            .any(|d| d.code == Code::InvalidToken)
    );
}

/// `lex.lifetime.form`: a closing `'` makes a character literal.
#[test]
fn an_apostrophe_name_without_a_closing_quote_is_a_lifetime() {
    for (source, kinds, bad) in [
        ("'a'", &[TokenKind::Char][..], false),
        ("'\\n'", &[TokenKind::Char], false),
        ("'_'", &[TokenKind::Char], false),
        ("'a", &[TokenKind::Lifetime], false),
        ("'ab", &[TokenKind::Lifetime], false),
        (
            "&'a mut T",
            &[
                TokenKind::Amp,
                TokenKind::Lifetime,
                TokenKind::KwMut,
                TokenKind::Ident,
            ],
            false,
        ),
        (
            "['a, T]",
            &[
                TokenKind::LBracket,
                TokenKind::Lifetime,
                TokenKind::Comma,
                TokenKind::Ident,
                TokenKind::RBracket,
            ],
            false,
        ),
        ("'ab'", &[TokenKind::Char], true),
        ("' '", &[TokenKind::Char], false),
    ] {
        let lexed = lex(source.as_bytes());
        assert_eq!(lexed.tokens.kind, kinds, "{source}");
        assert_eq!(
            !lexed.diagnostics.is_empty(),
            bad,
            "{source}: {:?}",
            lexed.diagnostics
        );
        assert_eq!(lexed.tokens.reconstruct(source), source);
    }
}

#[test]
fn lexes_losslessly() {
    let source = include_str!("lexer_lossless.hd");
    let lexed = lex(source.as_bytes());
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    assert_eq!(lexed.tokens.reconstruct(source), source);
    assert_eq!(
        lexed.tokens.com_kind,
        [CommentKind::Doc, CommentKind::Plain]
    );
    assert!(lexed.tokens.kind.contains(&TokenKind::KwFn));
}

#[test]
fn a_raw_identifier_is_one_token_even_for_a_reserved_word() {
    let source = "`type` `name` `_x` `\u{e9}t\u{e9}`";
    let lexed = lex(source.as_bytes());
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    assert_eq!(lexed.tokens.kind, [TokenKind::RawIdent; 4]);
    let first = TokenIdx::from_raw(0);
    assert_eq!(lexed.tokens.text(first, source), "`type`");
}

#[test]
fn defer_is_an_identifier() {
    let lexed = lex(b"defer");
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    assert_eq!(lexed.tokens.kind, [TokenKind::Ident]);
}

#[test]
fn a_bad_raw_identifier_is_an_invalid_token() {
    for source in ["``", "`x", "`1a`", "`a b`", "`_`"] {
        let lexed = lex(source.as_bytes());
        assert!(
            lexed
                .diagnostics
                .iter()
                .any(|d| d.code == Code::InvalidToken),
            "{source}: {:?}",
            lexed.diagnostics
        );
    }
}

#[test]
fn mixed_script_identifiers_remain_valid_without_lexical_advice() {
    for source in ["аbc", "aαя", "`аbc`", "日本a"] {
        let lexed = lex(source.as_bytes());
        assert!(
            lexed.diagnostics.is_empty(),
            "{source}: {:?}",
            lexed.diagnostics
        );
        assert!(matches!(
            lexed.tokens.kind.as_slice(),
            [TokenKind::Ident | TokenKind::RawIdent]
        ));
    }
}

#[test]
fn recognizes_longest_operators_and_dyn() {
    let source = "dyn Show ...= ..= >>= **=";
    let kinds = lex(source.as_bytes()).tokens.kind;
    assert_eq!(
        kinds,
        [
            TokenKind::KwDyn,
            TokenKind::Ident,
            TokenKind::Ellipsis,
            TokenKind::Eq,
            TokenKind::DotDotEq,
            TokenKind::ShrEq,
            TokenKind::StarStar,
            TokenKind::Eq
        ]
    );
}

#[test]
fn the_first_colon_at_bracket_depth_zero_starts_a_raw_format_spec() {
    let spec = |source: &str| {
        let lexed = lex(source.as_bytes());
        assert!(
            lexed.diagnostics.is_empty(),
            "{source}: {:?}",
            lexed.diagnostics
        );
        assert_eq!(lexed.tokens.reconstruct(source), source);
        (0..lexed.tokens.len())
            .filter(|&i| lexed.tokens.kind[i] == TokenKind::FormatSpec)
            .map(|i| {
                source[lexed.tokens.start[i] as usize..lexed.tokens.end[i] as usize].to_owned()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(spec("\"${x:>8.2} ${y:#x}\""), [":>8.2", ":#x"]);
    // `#` and `"` in a spec are text; the nested string has its own spec.
    assert_eq!(spec("\"${f(\"${a:<3}\"):\"^9}\""), [":<3", ":\"^9"]);
    assert_eq!(spec("\"${x:::>8}\""), [":>8"]);
    for none in [
        "\"${T::zero()}\"",
        "\"${f(fn(x): x + 1)}\"",
        "\"${xs[a.b(fn(): 1)]}\"",
        "\"${P { x: 1 }}\"",
        "\"$host:$port\"",
        "\"a: ${b}\"",
    ] {
        assert_eq!(spec(none), Vec::<String>::new(), "{none}");
    }
    // A spec never crosses a line.
    assert_ne!(
        lex(b"\"${x:>8\n}\"").diagnostics,
        [] as [hd_diag::Diagnostic; 0]
    );
}

#[test]
fn lexes_multiline_raw_and_nested_interpolation_strings() {
    let source = "\"\"\"first\nsecond\"\"\" r\"\\q\" \"outer ${call(\"inner ${x}\")}\"";
    let lexed = lex(source.as_bytes());
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    assert_eq!(
        lexed.tokens.kind,
        [
            TokenKind::String,
            TokenKind::String,
            TokenKind::StrHead,
            TokenKind::Ident,
            TokenKind::LParen,
            TokenKind::StrHead,
            TokenKind::Ident,
            TokenKind::StrTail,
            TokenKind::RParen,
            TokenKind::StrTail
        ]
    );
    assert_eq!(lexed.tokens.reconstruct(source), source);
    assert_ne!(
        lexed.tokens.line_flags[1].0 & LineFlags::CONTINUES_STRING,
        0
    );
}

#[test]
fn lexes_every_number_family() {
    let source = "0 1_000 0b1010 0o755 0xCAFE 1.25 6e23 9.0e-2";
    let lexed = lex(source.as_bytes());
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    assert!(
        lexed
            .tokens
            .kind
            .iter()
            .all(|kind| *kind == TokenKind::Number)
    );
}

#[test]
fn radix_prefixes_lex_in_both_cases_with_a_separator() {
    for source in [
        "0b1010",
        "0B1010",
        "0o755",
        "0O755",
        "0xCAFE",
        "0Xcafe",
        "0b_1010_0110",
        "0B_1",
        "0o_7_5",
        "0O_7",
        "0x_FF_FF_00",
        "0X_a",
    ] {
        let lexed = lex(source.as_bytes());
        assert!(
            lexed.diagnostics.is_empty(),
            "{source}: {:?}",
            lexed.diagnostics
        );
        assert_eq!(lexed.tokens.kind, [TokenKind::Number], "{source}");
    }
}

#[test]
fn a_bad_radix_literal_is_an_error() {
    let cases = [
        ("0o8", "syntax-error"),
        ("0O8", "syntax-error"),
        ("0x", "syntax-error"),
        ("0X", "syntax-error"),
        ("0b2", "syntax-error"),
        ("0B2", "syntax-error"),
        ("0b1z", "syntax-error"),
        ("0b12", "syntax-error"),
        ("0x1fs", "syntax-error"),
        ("0x_", "invalid-token"),
        ("0b__1", "invalid-token"),
        ("0O7_", "invalid-token"),
    ];
    for (source, code) in cases {
        let lexed = lex(source.as_bytes());
        assert!(
            lexed.diagnostics.iter().any(|d| d.code.as_str() == code),
            "{source}: {:?}",
            lexed.diagnostics
        );
    }
}

#[test]
fn records_comment_only_lines_and_tabs() {
    let source = "# plain\n    # indented\n\tname\n";
    let lexed = lex(source.as_bytes());
    assert!(lexed.tokens.line_tok[0].get().is_none());
    assert!(lexed.tokens.line_tok[1].get().is_none());
    assert_eq!(lexed.tokens.line_indent[1], 4);
    assert_ne!(lexed.tokens.line_flags[2].0 & LineFlags::HAS_TAB, 0);
    assert!(
        lexed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_str() == "tab-whitespace")
    );
}

#[test]
fn a_file_at_the_size_limit_lexes_and_one_byte_more_is_too_large() {
    let limit = hd_base::limits::FILE_SIZE as usize;
    // One comment line of `limit` bytes.
    let mut source = vec![b'x'; limit];
    source[0] = b'#';
    let at = lex(&source);
    assert!(at.diagnostics.is_empty(), "{:?}", at.diagnostics);
    assert_eq!(at.tokens.com_kind.len(), 1);
    source.push(b'x');
    let past = lex(&source);
    let codes: Vec<&str> = past.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["file-too-large"]);
    assert!(past.tokens.is_empty());
}

#[test]
fn unterminated_string_is_an_error_token() {
    let lexed = lex(b"\"unfinished");
    assert_eq!(lexed.tokens.kind, [TokenKind::Error]);
    assert!(
        lexed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_str() == "unterminated-string")
    );
}

/// The Rust stages ask [`hd_syntax::keyword`] of a name, so its words are the
/// lexer's: each reserved word, and none that only looks like one.
#[test]
fn a_reserved_word_is_the_lexers() {
    let words = "Self break continue dyn else enum false fn for if impl in is let match mut pass \
                 pub return self struct tests trait true type while";
    let lexed = lex(words.as_bytes());
    let kinds = words.split(' ').map(hd_syntax::keyword);
    assert!(kinds.eq(lexed.tokens.kind.iter().copied().map(Some)));
    assert!(
        lexed
            .tokens
            .kind
            .iter()
            .all(|kind| *kind != TokenKind::Ident)
    );
    for name in ["use", "as", "where", "test", "selfs", "None", "async"] {
        assert_eq!(hd_syntax::keyword(name), None, "{name}");
        assert_eq!(lex(name.as_bytes()).tokens.kind, [TokenKind::Ident]);
    }
}
