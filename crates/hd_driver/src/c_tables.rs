//! The C tables of the packages' host traits (`module.host.package.c-types`),
//! which the check of a module makes (`selfhost/src/check/boundary.hd`,
//! `c_bound`) and its `check` entry keeps: for each trait of the module that a
//! `[host]` table binds to a C library, and each handle trait that one returns
//! (`module.host.package.c-handles`), its library and its table. The link and
//! the header that `hd build` writes read them.
use hd_base::wire::Reader;
use hd_base::{DefId, HashMap, SliceSort as _};
use hd_host_abi::c::Table;

use crate::Run;

/// The tables of an entry's section, each with its library. Its `module` is
/// the trait's own module. Empty when the section is.
fn read(section: &[u8]) -> Vec<(String, Table)> {
    let mut r = Reader::new(section);
    if r.at_end() {
        return Vec::new();
    }
    let libraries: Vec<String> = (0..r.count()).map(|_| r.str().to_owned()).collect();
    let tables = hd_host_abi::c::decode(r.blob()).unwrap_or_default();
    libraries.into_iter().zip(tables).collect()
}

impl Run<'_> {
    /// The tables of the checked modules that `of` takes, each trait's once,
    /// with its library, its path below its package and its import module.
    ///
    /// Cost: a look at each module, and one decode of each table.
    fn c_tables(&self, of: impl Fn(usize) -> bool) -> Vec<(DefId, String, String, Table)> {
        let names = self.names();
        let mut seen = hd_base::HashSet::default();
        let mut out = Vec::new();
        for (m, checked) in self.check.iter().enumerate() {
            let Some(Some(checked)) = checked.get().filter(|_| of(m)) else {
                continue;
            };
            for (library, table) in read(&checked.c_tables) {
                let def = names.item(&table.module, &table.trait_name);
                let identity = self.package_trait_identity(def);
                let Some((_, identity)) = identity.filter(|_| seen.insert(def)) else {
                    continue;
                };
                let module = identity.module(table.handle);
                out.push((def, library, identity.trait_path, Table { module, ..table }));
            }
        }
        out
    }

    /// The tables of the root package's traits, for the header, by the traits'
    /// paths, each with its library.
    pub(crate) fn c_header_tables(&self) -> Vec<(String, String, Table)> {
        let mut out: Vec<_> = self
            .c_tables(|m| self.table.modules[m].package == 0)
            .into_iter()
            .map(|(_, library, path, table)| (path, library, table))
            .collect();
        out.sort_stable_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The program's tables, by trait.
    pub(crate) fn c_link_tables(&self) -> HashMap<DefId, Table> {
        let tables = self.c_tables(|_| true).into_iter();
        tables.map(|(def, _, _, table)| (def, table)).collect()
    }
}
