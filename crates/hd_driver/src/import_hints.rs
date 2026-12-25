//! Import advice from the supplied std, independent of a program's checked
//! interfaces. Like rust-analyzer's `ImportMap`, index names and re-export
//! identities without checking bodies. Unlike its workspace query, std is
//! immutable for one library handle, which shares one lazily built index.

use std::sync::Arc;

use hd_base::{FileId, HashSet, ModuleId};
use hd_intern::{PathTable, ShardedInterner};
use hd_project::{ModuleTable, SourceSet};
use hd_resolve::iface::ImportIndex;
use hd_resolve::{Cx, KnownItems, ModIn, Names, Src, UnitIface, World};
use hd_types::InternPool;

/// A names-only view: all supplied std modules participate in resolution, not
/// in the program's source-cycle graph or checking closure.
struct Modules(HashSet<String>);

impl World for Modules {
    fn import_hints(&self) -> hd_resolve::iface::ImportHints<'_> {
        hd_resolve::iface::ImportHints::Index(&hd_resolve::iface::EMPTY_IMPORT_INDEX)
    }

    fn module_unit(&self, module: &str) -> Option<u32> {
        self.0.contains(module).then_some(0)
    }
    fn usable(&self, module: &str) -> bool {
        self.0.contains(module)
    }
    fn test_only(&self, _module: &str) -> bool {
        false
    }
    fn published(&self, module: &str) -> Option<bool> {
        self.0.contains(module).then_some(false)
    }
    fn iface(&self, _unit: u32) -> Option<Arc<UnitIface>> {
        None
    }
}

pub(crate) fn build(std: &dyn SourceSet) -> ImportIndex {
    // Cost: read supplied std texts and index declarations/uses once, only on
    // the first missing-name diagnostic. Memoized export chains cost O(E)
    // for E links; later hints probe one index plus their matching names.
    let table = ModuleTable::discover("std", std);
    let texts: Vec<_> = table
        .modules
        .iter()
        .map(|m| {
            std.text(&table.files[m.file.idx()])
                .unwrap_or_else(|| Arc::from(""))
        })
        .collect();
    let parsed: Vec<_> = texts
        .iter()
        .map(|text| hd_syntax::parse(text.as_bytes()))
        .collect();
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let known = KnownItems::new(&paths);
    let names = Names {
        pool: &pool,
        paths: &paths,
        syms: &syms,
        known: &known,
    };
    let world = Modules(table.modules.iter().map(|m| m.path.clone()).collect());
    let mods: Vec<_> = table
        .modules
        .iter()
        .enumerate()
        .map(|(i, m)| ModIn {
            path: m.path.clone(),
            roots: table.use_roots(ModuleId::from_raw(crate::u32_of(i))),
            src: Src {
                parse: &parsed[i],
                text: &texts[i],
                file: FileId::from_raw(m.file.raw()),
            },
            seeds: hd_resolve::seed::items(&names, &m.path),
            tests: false,
            session: None,
            uses: false,
            imports: false,
        })
        .collect();
    let mut exports = hd_resolve::lower::public_exports(
        &Cx {
            names,
            unit: 0,
            world: &world,
        },
        &mods,
    );
    // Advice names only a path a module outside std may use: a child
    // module its parent does not re-export (`module.vis.parent`), such as
    // `std.encoding.serde`, is no home. A parent publishes a child by its
    // own grouped `pub use`, as `ModuleGraph::build` reads it. Cost: one
    // pass over the uses, then one probe per export path segment.
    let mut published = HashSet::default();
    for m in &mods {
        for u in hd_resolve::use_decls(&m.src, &m.roots) {
            if let (true, Some(group)) = (u.public && u.module() == m.path, &u.group) {
                published.extend(group.iter().map(|g| format!("{}.{}", m.path, g.name)));
            }
        }
    }
    exports.retain(|e| {
        let path: Vec<&str> = e.module.split('.').collect();
        let published = |p: &str| table.module(p).map(|_| published.contains(p));
        hd_project::hidden_prefix("", &path, published).is_none()
    });
    ImportIndex::new(&names, &exports)
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_advice_keeps_reexports_module_leaves_and_runtime_privacy() {
        hd_testkit::install_parser();
        let index = super::build(hd_testkit::std_library());
        for (name, path) in [
            ("json", "std.encoding.json"),
            ("min", "std.cmp.min"),
            ("StringBuilder", "std.text.StringBuilder"),
            ("Eq", "std.cmp.Eq"),
            ("Serialize", "std.encoding.Serialize"),
        ] {
            assert_eq!(index.hint(name).path.as_deref(), Some(path));
        }
        let ambiguous = index.hint("max");
        assert!(ambiguous.path.is_none());
        assert!(ambiguous.text.contains("`std.cmp`, `std.validate`"));
        for hidden in ["TextBuilderValue", "TextBuffer", "missing_name"] {
            assert!(index.hint(hidden).text.is_empty(), "{hidden}");
        }
    }
}
