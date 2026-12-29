//! The index of a section of declarations that hd wrote, as the driver reads
//! it: its rows, and damaged bytes.

use std::sync::Arc;

use hd_driver::iface::{Items, Row};
use hd_driver::paths::PathTable;

/// A declaration of each kind of record.
const SOURCE: &str = include_str!("declarations.hd");

/// Its interface, as a build stores it.
fn stored() -> &'static [u8] {
    static BLOB: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BLOB.get_or_init(|| {
        let mut sources = hd_project::MemorySources::default();
        sources.insert("src/lib.hd", SOURCE);
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let out = hd_driver::build(&host, "app", &hd_driver::Goal::Analyze);
        assert!(out.diags.is_empty(), "{SOURCE}: {}", out.render());
        let unit = out.ifaces.iter().find(|(unit, _)| unit == "app");
        unit.expect("the run builds the unit").1.to_vec()
    })
}

struct Run {
    paths: PathTable,
}

impl Run {
    fn new() -> Self {
        Self {
            paths: PathTable::new(),
        }
    }

    fn read(&self, bytes: &[u8]) -> Option<Items> {
        Items::read(&self.paths, Arc::from(bytes), 0..bytes.len())
    }
}

#[test]
fn a_row_says_what_the_driver_asks_of_a_declaration() {
    let run = Run::new();
    let names = &run.paths;
    let items = run.read(stored()).expect("the index reads");
    let row = |path: &str| -> Row {
        let found = items.rows().iter().find(|row| names.path(row.def) == path);
        *found.unwrap_or_else(|| {
            let all: Vec<_> = items.rows().iter().map(|r| names.path(r.def)).collect();
            panic!("no `{path}` in {all:?}")
        })
    };
    let first = row("app/first");
    assert!(first.has_sig() && first.has_params());
    let record = row("app/Record");
    assert!(record.is_struct() && record.has_params() && !record.has_sig());
    assert!(!row("app/Shape").is_struct());
    let area = row("app/Area");
    assert!(area.is_trait());
    let twice = row("app/Area.twice");
    assert!(twice.has_sig() && twice.of == area.def);
    let written: Vec<_> = items.rows().iter().filter(|r| r.is_written()).collect();
    assert!(written.iter().any(|row| row.of == area.def));
    assert!(items.deprecated().is_empty(), "an experimental module");
}

#[test]
fn a_range_reads_nothing_around_it() {
    let run = Run::new();
    let packed: Arc<[u8]> = Arc::from([&[0xff; 17], stored(), &[0xff; 13]].concat());
    let range = 17..17 + stored().len();
    let items = Items::read(&run.paths, packed, range).expect("range");
    let whole = run.read(stored()).expect("whole");
    assert_eq!((items.rows(), items.stored()), (whole.rows(), stored()));
    let past = 0..stored().len() + 1;
    assert!(Items::read(&run.paths, Arc::from(stored()), past).is_none());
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
