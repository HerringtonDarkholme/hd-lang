//! What a package's files name (`src/modules.rs`), over the whole of
//! Unicode; `selfhost/src/modules/graph_test.hd` holds the other cases.

use hd_base::SliceSort as _;
use hd_cache::MemoryStore;
use hd_diag::Code;
use hd_driver::testing::{discover, listing};
use hd_project::{MemorySources, PackageIn, Scope, SourceSet};

/// Every character's lowercase and uppercase forms name one module
/// with it (`module.path.case-collision`), one directory for each
/// character.
#[test]
fn every_case_variant_folds_alike() {
    let mut files = MemorySources::default();
    let mut variants = 0;
    for c in '\u{80}'..=char::MAX {
        let mut forms = vec![c.to_string(), c.to_lowercase().collect()];
        forms.push(c.to_uppercase().collect());
        forms.sort_stable();
        forms.dedup();
        if forms.len() > 1 {
            variants += forms.len() - 1;
            for form in forms {
                files.insert(&format!("src/d{:x}/{form}.hd", u32::from(c)), "");
            }
        }
    }
    assert!(variants > 2_000, "{variants}");
    let packages = [PackageIn {
        name: "shop",
        identity: "shop",
        sources: &files,
        scope: Scope::All,
        requires: Vec::new(),
        entries: Vec::new(),
        dev_requires: Vec::new(),
    }];
    let found = discover(&packages, &listing(&packages), &MemoryStore::default());
    let table = found.unwrap().0;
    assert_eq!(table.modules.len(), files.list().len());
    let duplicates = table.problems.iter();
    let duplicates = duplicates.filter(|(_, code, _)| *code == Code::DuplicateModuleName);
    assert_eq!(duplicates.count(), variants);
}
