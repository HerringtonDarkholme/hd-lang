//! Interface cache codecs: auxiliary sections, damaged blobs and lazy reads, of
//! an interface that hd wrote.

use std::sync::Arc;

use hd_iface::iface::{
    Item, Names, decode_items, decode_lazy, decode_lazy_in, decode_module_uses,
    decode_private_names,
};
use hd_iface::{KnownItems, MarkKind};
use hd_intern::{PathTable, ShardedInterner};
use hd_types::InternPool;

/// A declaration of each kind of record.
const SOURCE: &str = include_str!("declarations.hd");

/// Its interface, as a build stores it.
fn stored() -> &'static [u8] {
    static BLOB: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BLOB.get_or_init(|| super::resolved::stored(SOURCE))
}

/// A section of rows of strings, as the front stage writes it.
fn section<const N: usize>(rows: &[[&str; N]]) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    w.len_of(rows);
    for text in rows.iter().flatten() {
        w.str(text);
    }
    w.bytes
}

struct Run {
    pool: InternPool,
    paths: PathTable,
    syms: ShardedInterner,
    known: KnownItems,
}

impl Run {
    fn new() -> Self {
        let paths = PathTable::new();
        let known = KnownItems::new(&paths);
        Self {
            pool: InternPool::new(),
            paths,
            syms: ShardedInterner::default(),
            known,
        }
    }

    fn names(&self) -> Names<'_> {
        Names {
            pool: &self.pool,
            paths: &self.paths,
            syms: &self.syms,
            known: &self.known,
        }
    }
}

#[test]
fn module_alias_section_preserves_order_and_unicode_and_rejects_truncation() {
    let rows = vec![
        ("app.one".into(), "renamed".into(), "dep.math".into()),
        ("app.two".into(), "測定".into(), "std.time".into()),
    ];
    let bytes = section(&[
        ["app.one", "renamed", "dep.math"],
        ["app.two", "測定", "std.time"],
    ]);
    assert_eq!(decode_module_uses(&bytes), Some(rows));
    for end in 0..bytes.len() {
        assert!(decode_module_uses(&bytes[..end]).is_none(), "prefix {end}");
    }
    assert_eq!(decode_module_uses(&section::<3>(&[])), Some(Vec::new()));
}

#[test]
fn private_name_section_preserves_distinct_modules_and_rejects_truncation() {
    let run = Run::new();
    let names = run.names();
    let rows = vec![
        ("app.one".into(), run.syms.intern("hidden")),
        ("app.two".into(), run.syms.intern("hidden")),
    ];
    let bytes = section(&[["app.one", "hidden"], ["app.two", "hidden"]]);
    assert_eq!(decode_private_names(&names, &bytes), Some(rows));
    for end in 0..bytes.len() {
        assert!(
            decode_private_names(&names, &bytes[..end]).is_none(),
            "prefix {end}"
        );
    }
    assert_eq!(
        decode_private_names(&names, &section::<2>(&[])),
        Some(Vec::new())
    );
}

#[test]
fn auxiliary_sections_reject_invalid_utf8() -> Result<(), &'static str> {
    let run = Run::new();
    let names = run.names();
    let mut bytes = section(&[["app.unique", "alias", "std.time"]]);
    let at = bytes
        .windows(10)
        .position(|s| s == b"app.unique")
        .ok_or("module text")?;
    bytes[at] = 0xff;
    assert!(decode_module_uses(&bytes).is_none());
    let mut bytes = section(&[["app.unique", "secret"]]);
    let at = bytes
        .windows(6)
        .position(|s| s == b"secret")
        .ok_or("private text")?;
    bytes[at] = 0xff;
    assert!(decode_private_names(&names, &bytes).is_none());
    Ok(())
}

#[test]
fn an_interface_decodes_the_records_it_is_asked_for() {
    let run = Run::new();
    let names = run.names();
    let (all, _) = decode_items(&names, stored()).expect("the items read");
    let (items, exports) = decode_lazy(&names, Arc::from(stored())).expect("the index reads");
    assert_eq!(items.len(), all.len());
    assert_eq!(items.decoded(), 0, "the index reads no record");
    let place = |name: &str| (all.iter().position(|i| names.text(i.name) == name)).expect("item");
    // The parameter names come with the index, before any record.
    let first = place("first");
    assert_eq!(names.param_name(items.defs()[first], 0), "T");
    assert!(exports.iter().any(|e| names.text(e.name) == "first"));
    let marks = items.module_marks();
    assert_eq!((marks.len(), marks[0].1.kind), (1, MarkKind::Experimental));
    assert_eq!(items.decoded(), 0);
    for _ in 0..2 {
        assert_eq!(items.get(first), Some(&all[first]));
        assert_eq!(items.decoded(), 1, "one record, decoded once");
    }
    assert!(items.get(all.len()).is_none());
    let configured: Vec<_> = items.configured().map(|i| names.text(i.name)).collect();
    assert_eq!(configured, ["profile"]);
    assert_eq!(items.decoded(), 2, "only the configured record");
    assert!(items.iter().eq(all.iter()));
    let iface = hd_iface::unit_iface("app", items, Vec::new(), Vec::new());
    assert_eq!(iface.item(all[first].def), Some(&all[first]));
}

/// The auxiliary section of `items`' documentation
/// (`selfhost/src/resolve/iface.hd` writes it).
fn docs_of(items: &[Item]) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    w.len_of(items);
    for item in items {
        w.len_of(&item.docs);
        for (path, text) in &item.docs {
            w.len_of(path);
            for part in path {
                w.str(part);
            }
            w.str(text);
        }
    }
    w.bytes
}

#[test]
fn docs_attach_to_read_and_unread_records_and_damaged_ones_change_nothing() {
    let run = Run::new();
    let names = run.names();
    let (mut wanted, _) = decode_items(&names, stored()).expect("the items read");
    let (mut items, _) = decode_lazy(&names, Arc::from(stored())).expect("the index reads");
    assert_eq!(items.get(0), Some(&wanted[0]));
    for revision in ["initial", "updated"] {
        for item in &mut wanted {
            item.docs = vec![
                (Vec::new(), format!("{revision} docs")),
                (vec!["member".into()], "member docs".into()),
            ];
        }
        (items.attach_docs(&docs_of(&wanted))).expect("the docs read");
        assert_eq!(items.decoded(), 1, "docs decode no record");
        assert_eq!(items.get(0), Some(&wanted[0]));
    }
    let docs = docs_of(&wanted);
    assert!(items.attach_docs(&docs_of(&wanted[..1])).is_none());
    for end in 0..docs.len() {
        assert!(items.attach_docs(&docs[..end]).is_none(), "prefix {end}");
    }
    let mut trailing = docs;
    trailing.push(0);
    assert!(items.attach_docs(&trailing).is_none());
    assert!(items.iter().eq(wanted.iter()));
}

#[test]
fn interface_range_owns_the_blob_without_reading_surrounding_bytes() {
    let run = Run::new();
    let names = run.names();
    let (wanted, _) = decode_items(&names, stored()).expect("the items read");
    let packed: Arc<[u8]> = Arc::from([&[0xff; 17], stored(), &[0xff; 13]].concat());
    let range = 17..17 + stored().len();
    let (items, _) = decode_lazy_in(&names, Arc::clone(&packed), range).expect("range");
    drop(packed);
    assert!(items.iter().eq(wanted.iter()));
    let past = 0..stored().len() + 1;
    assert!(decode_lazy_in(&names, Arc::from(stored()), past).is_none());
}

/// A blob cut short is a cache miss, and so is one that names a row or a tag
/// that nothing writes; no damage stops the compiler.
#[test]
fn a_damaged_interface_is_a_cache_miss() {
    let run = Run::new();
    let names = run.names();
    for end in 0..stored().len() {
        assert!(
            decode_items(&names, &stored()[..end]).is_none(),
            "prefix {end}"
        );
    }
    let mut missed = 0;
    let mut bytes = stored().to_vec();
    for at in 0..bytes.len() {
        let was = std::mem::replace(&mut bytes[at], 0xff);
        // Fresh tables, as a damaged name is a new one.
        let run = Run::new();
        missed += usize::from(decode_items(&run.names(), &bytes).is_none());
        bytes[at] = was;
    }
    assert!(missed * 2 > bytes.len(), "{missed} of {}", bytes.len());
}
