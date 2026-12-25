//! A stage's columns make the parse they were taken from, with one copy
//! each, and columns that make none are refused (`hd_syntax::columns`).

use hd_syntax::columns::{ALL_TAGS, ColumnError, Columns, Owned, Syntax, Tag, export, read_files};
use hd_testkit::{lex, parse};

const SOURCES: &[&str] = &[
    "",
    "fn main() -> void:\n    println(\"hi ${1 + 2:>4}\")\n",
    "## Module doc.\n\n# plain\nstruct P:\n    x: i32 # tail\n\n\tfn broken(:\n",
    "fn f(\nfn g() -> i32: 1\n'unterminated \"string\n",
    include_str!("../../../../lib/std/iter.hd"),
];

fn columns_of(text: &str) -> Vec<(Tag, Owned)> {
    let syntax = hd_testkit::syntax(text);
    let diagnostics = syntax.lexed.diagnostics.clone();
    let skeleton = syntax.skeleton.clone();
    export(&diagnostics, &syntax.into_parse(), &skeleton)
}

fn take(text: &str, columns: &[(Tag, Owned)]) -> Result<Option<Syntax>, ColumnError> {
    let mut c = Columns::new(text.as_bytes());
    for (tag, values) in columns {
        c.put(*tag, values.column())?;
    }
    c.finish()
}

#[test]
fn a_parse_round_trips_column_for_column() {
    for text in SOURCES {
        let columns = columns_of(text);
        let syntax = take(text, &columns).unwrap().unwrap();
        let lexed_diagnostics = syntax.lexed.diagnostics.clone();
        let skeleton = syntax.skeleton.clone();
        let taken = syntax.into_parse();
        assert_eq!(export(&lexed_diagnostics, &taken, &skeleton), columns);
        let whole = parse(text.as_bytes());
        assert_eq!(taken.items, whole.items);
        assert_eq!(taken.diagnostics, whole.diagnostics);
    }
}

/// The syntax stage lexes too: its tokens are those of the lexing stage.
#[test]
fn the_parsers_tokens_are_the_lexers() {
    for text in SOURCES {
        let lexed = lex(text.as_bytes());
        let parsed = parse(text.as_bytes());
        assert_eq!(parsed.tokens.kind, lexed.tokens.kind);
        assert_eq!(parsed.tokens.start, lexed.tokens.start);
        assert_eq!(parsed.tokens.end, lexed.tokens.end);
    }
}

/// One copy per column (#3389): each put copies its column once, so
/// the columns count one copy each and their bytes once.
#[test]
fn taking_columns_copies_each_once() {
    for text in &SOURCES[1..] {
        let columns = columns_of(text);
        let payload: usize = columns.iter().map(|(_, v)| v.column().bytes()).sum();
        let (_, copies, bytes) =
            hd_syntax::work::count_column_copies(|| take(text, &columns).unwrap().unwrap());
        assert_eq!(copies, ALL_TAGS.len() as u64);
        assert_eq!(bytes, payload as u64);
    }
}

/// The file `selfhost/src/bin/columns.hd` writes of `texts`, each at the
/// path of its number.
fn columns_file(texts: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    let blob = |out: &mut Vec<u8>, bytes: &[u8]| {
        out.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
        out.extend(bytes);
    };
    out.extend(u32::try_from(texts.len()).unwrap().to_le_bytes());
    for (at, text) in texts.iter().enumerate() {
        blob(&mut out, at.to_string().as_bytes());
        out.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
        for (tag, column) in columns_of(text) {
            if tag as u32 > Tag::LexDiagnostics as u32 && tag != Tag::Skeleton {
                continue;
            }
            match column {
                Owned::Bytes(v) => blob(&mut out, &v),
                Owned::Halves(v) => blob(&mut out, &halves(&v)),
                Owned::Words(v) => blob(&mut out, &words(&v)),
            }
        }
    }
    out
}

fn halves(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A build script reads the tokens and the skeletons the stages would give
/// it, and no file that was cut or runs on.
#[test]
fn a_file_of_columns_gives_each_files_tokens_and_skeleton() {
    let bytes = columns_file(SOURCES);
    let files = read_files(&bytes).unwrap();
    assert_eq!(files.len(), SOURCES.len());
    for (at, (file, text)) in files.iter().zip(SOURCES).enumerate() {
        let syntax = hd_testkit::syntax(text);
        assert_eq!(file.path, at.to_string());
        assert_eq!(file.lexed.diagnostics, syntax.lexed.diagnostics);
        assert_eq!(
            format!("{:?}", file.lexed.tokens),
            format!("{:?}", syntax.lexed.tokens)
        );
        assert_eq!(
            format!("{:?}", file.skeleton),
            format!("{:?}", syntax.skeleton)
        );
    }
    let small = columns_file(&SOURCES[..3]);
    for end in 0..small.len() {
        assert!(read_files(&small[..end]).is_err(), "cut at {end}");
    }
    let mut long = small;
    long.push(0);
    assert!(read_files(&long).is_err());
}

#[test]
fn bad_columns_are_refused_with_their_reason() {
    let text = SOURCES[1];
    let good = columns_of(text);
    let refuse = |columns: &[(Tag, Owned)], why: &str| {
        let error = take(text, columns).unwrap_err();
        assert!(error.0.contains(why), "{error} lacks {why}");
    };
    let with = |tag: Tag, values: Owned| {
        let mut c = good.clone();
        c.iter_mut().find(|(t, _)| *t == tag).unwrap().1 = values;
        c
    };
    refuse(
        &with(Tag::TokKind, Owned::Bytes(vec![250])),
        "TokKind element 0 out of range",
    );
    refuse(
        &with(Tag::TokStart, Owned::Bytes(vec![0])),
        "of 1-byte elements",
    );
    // A subtree past the tree's end.
    let Owned::Words(mut lens) = good
        .iter()
        .find(|(t, _)| *t == Tag::NodeLen)
        .unwrap()
        .1
        .clone()
    else {
        unreachable!("ruled out: NodeLen is a `u32` column");
    };
    lens[1] = u32::MAX;
    refuse(
        &with(Tag::NodeLen, Owned::Words(lens)),
        "NodeLen element 1 out of range",
    );
    refuse(
        &with(Tag::TokEnd, Owned::Words(vec![0])),
        "different lengths",
    );
    refuse(&good[..3], "no LineFirst column");
    refuse(&good[..20], "no Skeleton column");
    let Some((_, Owned::Words(skeleton))) = good.last() else {
        unreachable!("ruled out: Skeleton is the last column, of `u32`s");
    };
    refuse(
        &with(Tag::Skeleton, Owned::Words(skeleton[1..].to_vec())),
        "skeleton",
    );
    // A body's kind past the last one, and a line past the text's end.
    for (at, value) in [(20 + skeleton[16] as usize + 4, 9), (20, u32::MAX)] {
        let mut words = skeleton.clone();
        words[at] = value;
        refuse(&with(Tag::Skeleton, Owned::Words(words)), "skeleton");
    }
    let twice: Vec<_> = good.iter().chain(&good[..1]).cloned().collect();
    refuse(&twice, "TokKind twice");
    let offset = u32::try_from(text.len() + 1).unwrap();
    refuse(
        &with(Tag::TokStart, Owned::Words(vec![offset; 1])),
        "out of range",
    );
}

#[test]
fn no_column_declines() {
    assert!(take("abc", &[]).unwrap().is_none());
}

#[test]
fn tags_are_numbered_from_one() {
    assert_eq!(Tag::of(1), Some(Tag::TokKind));
    assert_eq!(Tag::of(21), Some(Tag::Skeleton));
    assert_eq!(Tag::of(0), None);
    assert_eq!(Tag::of(22), None);
}
