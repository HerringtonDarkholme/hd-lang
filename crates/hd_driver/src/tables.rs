//! Entry-local tables (`docs/compiler/data-structures.md` §3.20.2): run IDs never reach a
//! cache entry or a message. A blob starts with a row for each path, symbol
//! and type that it names, and a row refers only to earlier ones
//! (`selfhost/src/types/wire.hd`). The driver names paths alone: what a type
//! is, only hd knows, so the rows of types are stepped over.

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, PathId, Symbol};

use crate::paths::{PathKind, PathTable};
use crate::tir::u32_of;

const NONE: u32 = u32::MAX;

/// The tag of a type that a stage names by the hash of its row (`TAG_HASHED`).
const HASHED: u8 = 29;

/// What an instance of a stage has of the rows that a build tells once.
#[derive(Default)]
pub struct Told {
    /// The deep types whose rows it was told, by hash.
    pub deep: HashSet<Hash128>,
    /// The instances whose rows it was told, by name.
    pub nodes: HashSet<Hash128>,
}

/// Collects the rows of the paths that one blob names.
pub struct TableWriter<'a> {
    paths: &'a PathTable,
    path_rows: Vec<(u32, PathId)>,
    path_index: HashMap<PathId, u32>,
    /// Unwritten ancestors, collected leaf first and emitted parent first.
    path_walk: Vec<PathId>,
}

impl<'a> TableWriter<'a> {
    #[must_use]
    pub fn new(paths: &'a PathTable) -> Self {
        Self {
            paths,
            path_rows: Vec::new(),
            path_index: HashMap::default(),
            path_walk: Vec::new(),
        }
    }

    pub fn path(&mut self, mut p: PathId) -> u32 {
        let mut parent = NONE;
        // cost: each new ancestor is collected and inserted once per blob;
        // memoized paths stop the walk. O(new segments + calls) total work,
        // O(blob paths) space, independent of unrelated interned paths.
        // Like rustc's DefPath::make, walk parents iteratively and reverse.
        while p.get().is_some() {
            if let Some(&row) = self.path_index.get(&p) {
                parent = row;
                break;
            }
            self.path_walk.push(p);
            p = self.paths.parent(p);
        }
        // Reserve the input chain, not the whole compiler's path table. A
        // deep first path then hashes each inserted segment only once.
        self.path_index.reserve(self.path_walk.len());
        self.path_rows.reserve(self.path_walk.len());
        while let Some(path) = self.path_walk.pop() {
            let row = u32_of(self.path_rows.len());
            self.path_rows.push((parent, path));
            self.path_index.insert(path, row);
            parent = row;
        }
        parent
    }

    pub fn def(&mut self, d: DefId) -> u32 {
        self.path(PathId::from_raw(d.raw()))
    }

    /// Writes the tables: paths, then no symbol and no type.
    pub fn write(&self, w: &mut Writer) {
        w.len_of(&self.path_rows);
        for (parent, path) in &self.path_rows {
            w.u32(*parent);
            w.u8(self.paths.kind(*path) as u8);
            w.str(self.paths.segment(*path));
        }
        w.u32(0);
        w.u32(0);
    }
}

/// The paths and symbols that a blob names, as this run numbers them.
#[derive(Default, Debug)]
pub struct Tables {
    pub paths: Vec<PathId>,
    pub syms: Vec<Symbol>,
}

impl Tables {
    /// The stable hashes of the paths of the tables `r` starts at
    /// ([`PathTable::hash`]), reading nothing past them and interning
    /// nothing: what the bytes name, each with its ancestors (a path's
    /// parent is a row before it). `None` when a row is malformed.
    pub fn read_path_hashes(r: &mut Reader<'_>) -> Option<Vec<Hash128>> {
        let mut out: Vec<Hash128> = Vec::new();
        for _ in 0..r.count() {
            let parent = r.u32();
            let kind = PathKind::from_u8(r.u8())?;
            let seg = r.str();
            let parent = if parent == NONE {
                Hash128(0)
            } else {
                *out.get(parent as usize)?
            };
            out.push(PathTable::child_hash(parent, kind, seg));
        }
        r.ok().then_some(out)
    }

    /// The hashes that the tables `r` starts at name types by, interning
    /// nothing; `None` when they are cut short.
    pub fn hashes(r: &mut Reader<'_>) -> Option<Vec<Hash128>> {
        for _ in 0..r.count() {
            r.u32();
            r.u8();
            r.blob();
        }
        for _ in 0..r.count() {
            r.blob();
        }
        let mut out = Vec::new();
        for _ in 0..r.count() {
            let tag = r.u8();
            let n = r.count();
            if tag == HASHED && n == 4 {
                out.push(r.hash());
            } else {
                r.skip(n.checked_mul(4)?);
            }
        }
        r.ok().then_some(out)
    }

    /// Reads the tables; `None` when a path is malformed or they are cut short
    /// (a cache miss).
    pub fn read(r: &mut Reader<'_>, paths: &PathTable) -> Option<Tables> {
        let mut t = Tables::default();
        let count = r.count();
        t.paths.reserve_exact(count);
        for _ in 0..count {
            let parent = r.u32();
            let kind = PathKind::from_u8(r.u8())?;
            let seg = r.str();
            let parent = if parent == NONE {
                PathId::NONE
            } else {
                *t.paths.get(parent as usize)?
            };
            t.paths.push(paths.intern(parent, kind, seg));
        }
        let count = r.count();
        t.syms.reserve_exact(count);
        for _ in 0..count {
            t.syms.push(paths.symbols.intern(r.str()));
        }
        for _ in 0..r.count() {
            r.u8();
            let words = r.count();
            r.skip(words.checked_mul(4)?);
        }
        r.ok().then_some(t)
    }

    #[must_use]
    pub fn def(&self, row: u32) -> Option<DefId> {
        self.paths
            .get(row as usize)
            .map(|p| DefId::from_raw(p.raw()))
    }

    /// [`Self::def`] of a row that may name nothing, as a name its header
    /// could not resolve: [`DefId::NONE`] then.
    #[must_use]
    pub fn def_or_none(&self, row: u32) -> Option<DefId> {
        if row == NONE {
            return Some(DefId::NONE);
        }
        self.def(row)
    }

    #[must_use]
    pub fn sym(&self, row: u32) -> Option<Symbol> {
        self.syms.get(row as usize).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::{TableWriter, Tables};
    use crate::paths::{PathKind, PathTable};
    use hd_base::wire::{Reader, Writer};
    use hd_base::{DefId, PathId};

    #[test]
    fn a_deep_path_is_one_row_for_each_segment_and_reads_back() {
        let paths = PathTable::new();
        let mut chain = vec![paths.intern(PathId::NONE, PathKind::Package, "app")];
        for _ in 0..20_000 {
            chain.push(paths.intern(chain[chain.len() - 1], PathKind::Module, "nested"));
        }
        let mut writer = TableWriter::new(&paths);
        // The second writes nothing that the first wrote.
        for length in [65, chain.len()] {
            assert_eq!(writer.path(chain[length - 1]) as usize, length - 1);
            assert_eq!(writer.path_rows.len(), length);
        }
        let mut bytes = Writer::default();
        writer.write(&mut bytes);
        let tables = Tables::read(&mut Reader::new(&bytes.bytes), &paths);
        assert_eq!(tables.map(|t| t.paths), Some(chain));
    }

    #[test]
    fn rows_of_types_are_stepped_over() {
        let paths = PathTable::new();
        let mut w = Writer::default();
        for word in [1, u32::MAX] {
            w.u32(word);
        }
        w.u8(PathKind::Package as u8);
        w.str("app");
        w.u32(1);
        w.str("name");
        w.u32(2);
        for words in [&[][..], &[7, 8, 9]] {
            w.u8(3);
            w.len_of(words);
            for &word in words {
                w.u32(word);
            }
        }
        w.u32(42);
        let mut r = Reader::new(&w.bytes);
        let tables = Tables::read(&mut r, &paths).unwrap_or_default();
        assert_eq!(r.u32(), 42);
        assert!(r.ok() && r.at_end());
        let app = paths.intern(PathId::NONE, PathKind::Package, "app");
        assert_eq!(tables.def(0), Some(DefId::from_raw(app.raw())));
        assert_eq!(tables.def(1), None);
        assert_eq!(tables.sym(0), Some(paths.symbols.intern("name")));
        let cut = &w.bytes[..w.bytes.len() - 5];
        assert!(Tables::read(&mut Reader::new(cut), &paths).is_none());
    }
}
