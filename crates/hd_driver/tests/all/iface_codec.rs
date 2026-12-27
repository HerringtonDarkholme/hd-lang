//! The index of a section of declarations that hd wrote, as the driver reads
//! it: its rows, its documentation, and damaged bytes.

use std::sync::Arc;

use hd_driver::iface::{Items, KnownItems, Names, Row};
use hd_types::InternPool;
use hd_types::intern::{PathTable, ShardedInterner};

/// A declaration of each kind of record.
const SOURCE: &str = include_str!("declarations.hd");

/// Its interface, as a build stores it.
fn stored() -> &'static [u8] {
    static BLOB: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BLOB.get_or_init(|| super::resolved::stored(SOURCE))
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

    fn read(&self, bytes: &[u8]) -> Option<Items> {
        Items::read(&self.names(), Arc::from(bytes), 0..bytes.len())
    }
}

#[test]
fn a_row_says_what_the_driver_asks_of_a_declaration() {
    let run = Run::new();
    let names = run.names();
    let items = run.read(stored()).expect("the index reads");
    let row = |path: &str| -> Row {
        let found = items.rows().iter().find(|row| names.path(row.def) == path);
        *found.unwrap_or_else(|| {
            let all: Vec<_> = items.rows().iter().map(|r| names.path(r.def)).collect();
            panic!("no `{path}` in {all:?}")
        })
    };
    let first = row("app/first");
    assert!(first.has_sig() && first.has_params() && !first.suspends());
    assert_eq!(names.param_name(first.def, 0), "T");
    let export = items.export("app", run.syms.intern("first"));
    assert_eq!(export, Some(first.def));
    let record = row("app/Record");
    assert!(record.is_struct() && record.has_params() && !record.has_sig());
    assert!(!row("app/Shape").is_struct());
    let area = row("app/Area");
    assert!(area.is_trait());
    assert_eq!(names.param_name(area.def, 0), "Self");
    let twice = row("app/Area.twice");
    assert!(twice.has_sig() && twice.of == area.def);
    let written: Vec<_> = items.rows().iter().filter(|r| r.is_written()).collect();
    assert!(written.iter().any(|row| row.of == area.def));
    assert!(items.deprecated().is_empty(), "an experimental module");
}

/// The section of the documentation of `count` declarations.
fn docs_of(count: usize, text: &str) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    w.u32(u32::try_from(count).expect("few"));
    for _ in 0..count {
        w.u32(2);
        w.u32(0);
        w.str(text);
        w.u32(1);
        w.str("member");
        w.str("member docs");
    }
    w.bytes
}

#[test]
fn docs_attach_by_place_and_damaged_ones_change_nothing() {
    let run = Run::new();
    let mut items = run.read(stored()).expect("the index reads");
    assert_eq!(items.docs(0), [0; 4]);
    let count = items.rows().len();
    let docs = docs_of(count, "docs");
    items.attach_docs(&docs).expect("the docs read");
    let each = (docs.len() - 4) / count;
    assert_eq!(items.docs(count - 1), &docs[docs.len() - each..]);
    assert!(items.attach_docs(&docs_of(1, "docs")).is_none());
    for end in 0..docs.len() {
        assert!(items.attach_docs(&docs[..end]).is_none(), "prefix {end}");
    }
    let trailing = [&docs[..], &[0]].concat();
    assert!(items.attach_docs(&trailing).is_none());
    assert_eq!(items.docs(0), &docs[4..4 + each]);
    assert_eq!(items.docs(count), [0; 4]);
}

#[test]
fn a_range_reads_nothing_around_it() {
    let run = Run::new();
    let packed: Arc<[u8]> = Arc::from([&[0xff; 17], stored(), &[0xff; 13]].concat());
    let range = 17..17 + stored().len();
    let items = Items::read(&run.names(), packed, range).expect("range");
    let whole = run.read(stored()).expect("whole");
    assert_eq!((items.rows(), items.stored()), (whole.rows(), stored()));
    let past = 0..stored().len() + 1;
    assert!(Items::read(&run.names(), Arc::from(stored()), past).is_none());
}

/// A section cut short is a cache miss, and no damage stops the compiler.
#[test]
fn a_damaged_section_is_a_cache_miss() {
    let run = Run::new();
    for end in 0..stored().len() {
        assert!(run.read(&stored()[..end]).is_none(), "prefix {end}");
    }
    let mut bytes = stored().to_vec();
    for at in 0..bytes.len() {
        let was = std::mem::replace(&mut bytes[at], 0xff);
        // Fresh tables, as a damaged name is a new one.
        let _ = Run::new().read(&bytes);
        bytes[at] = was;
    }
}
