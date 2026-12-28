//! The stable-path trie (`docs/compiler/data-structures.md` §3.2) and the string
//! interner under it (§3.3).
//!
//! Every package, module segment and item segment is one trie node, and a
//! `DefId` is a `PathId` whose node is an item. Equal paths are the same
//! node. Each node's 128-bit stable hash is computed once, at intern time:
//! `hash(node) = H(hash(parent) ‖ kind ‖ segment bytes)`.

use std::fmt::Write as _;
use std::hash::{BuildHasher as _, Hash};
use std::sync::{Mutex, MutexGuard};

use hd_base::{
    AppendVec, DefId, FixedState, Hash128, HashMap, PathId, StableHasher, Symbol, UnitId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PathKind {
    Package,
    Module,
    Item,
    Member,
    Variant,
    Impl,
    Hidden,
    /// The text of a string const generic argument, as a root path: its
    /// interned path gives the value a stable hash and wire form.
    Text,
}

impl PathKind {
    pub const ALL: [PathKind; 8] = [
        PathKind::Package,
        PathKind::Module,
        PathKind::Item,
        PathKind::Member,
        PathKind::Variant,
        PathKind::Impl,
        PathKind::Hidden,
        PathKind::Text,
    ];
    #[must_use]
    pub fn from_u8(v: u8) -> Option<PathKind> {
        Self::ALL.get(v as usize).copied()
    }
}

/// Which row each key has, in parts behind a lock each, so that threads that
/// ask about different keys rarely wait on each other, as rustc's `Sharded`.
/// Which part has a key never reaches output.
struct Index<K> {
    parts: Box<[Part<K>]>,
    /// Kept, as a test sets another seed for the tables made after it.
    hashes: FixedState,
}

/// A part, on cache lines of its own.
#[repr(align(128))]
struct Part<K>(Mutex<HashMap<K, u32>>);

impl<K> Default for Index<K> {
    fn default() -> Self {
        // On the heap: inline, 8 KiB overflowed a small thread's stack.
        let parts = (0..64).map(|_| Part(Mutex::default())).collect();
        let hashes = FixedState::default();
        Index { parts, hashes }
    }
}

impl<K> Index<K> {
    /// The part of the keys like `key`.
    fn part(&self, key: &(impl Hash + ?Sized)) -> MutexGuard<'_, HashMap<K, u32>> {
        // The map takes the hash's other bits.
        let part = usize::from(self.hashes.hash_one(key).to_be_bytes()[1]);
        let Part(part) = &self.parts[part % self.parts.len()];
        part.lock().expect("a part of an index")
    }
}

/// A path: its last segment under its parent.
struct Node {
    parent: PathId,
    seg: Symbol,
    kind: PathKind,
    /// The module or package that the parent is in, or is.
    around: PathId,
    hash: Hash128,
}

/// The trie. Nodes are append-only, so a reader takes no lock.
///
/// cost: a lookup hashes its segment and its key once and locks two parts.
#[derive(Default)]
pub struct PathTable {
    nodes: AppendVec<Node>,
    pub symbols: Interner,
    index: Index<(PathId, PathKind, Symbol)>,
}

impl PathTable {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Finds an existing node without adding a path or a segment symbol.
    #[must_use]
    pub fn find(&self, parent: PathId, kind: PathKind, seg: &str) -> Option<PathId> {
        let key = (parent, kind, self.symbols.find(seg)?);
        let found = self.index.part(&key).get(&key).copied();
        found.map(PathId::from_raw)
    }

    /// Interns one node under `parent` (`PathId::NONE` for a package root).
    pub fn intern(&self, parent: PathId, kind: PathKind, seg: &str) -> PathId {
        let key = (parent, kind, self.symbols.intern(seg));
        let mut part = self.index.part(&key);
        let row = *part.entry(key).or_insert_with(|| {
            let above = parent.get().map_or(Hash128(0), |p| self.hash(p));
            self.nodes.push(Node {
                parent,
                seg: key.2,
                kind,
                around: self.def_module(parent),
                hash: Self::child_hash(above, kind, seg),
            })
        });
        PathId::from_raw(row)
    }

    /// Interns a dotted module path under a package root, then an item.
    pub fn item(&self, package: &str, module: &str, item: &str) -> DefId {
        let mut p = self.intern(PathId::NONE, PathKind::Package, package);
        for seg in module.split('.') {
            p = self.intern(p, PathKind::Module, seg);
        }
        DefId::from_raw(self.intern(p, PathKind::Item, item).raw())
    }

    #[must_use]
    pub fn parent(&self, id: PathId) -> PathId {
        self.nodes[id.raw()].parent
    }
    #[must_use]
    pub fn kind(&self, id: PathId) -> PathKind {
        self.nodes[id.raw()].kind
    }
    #[must_use]
    pub fn hash(&self, id: PathId) -> Hash128 {
        self.nodes[id.raw()].hash
    }
    /// The stable hash of the path `seg` of kind `kind` under the path
    /// whose hash is `parent` (`Hash128(0)` for a root), as [`Self::hash`]
    /// gives it once interned: a reader can hash a stored path without
    /// interning it.
    #[must_use]
    pub fn child_hash(parent: Hash128, kind: PathKind, seg: &str) -> Hash128 {
        let mut h = StableHasher::new("path");
        h.hash(parent);
        h.u8(kind as u8);
        h.str(seg);
        h.finish()
    }
    #[must_use]
    pub fn segment(&self, id: PathId) -> &str {
        self.symbols.resolve(self.nodes[id.raw()].seg)
    }
    #[must_use]
    pub fn def_module(&self, id: PathId) -> PathId {
        match id.get().map(|id| &self.nodes[id.raw()]) {
            None => PathId::NONE,
            Some(node) if matches!(node.kind, PathKind::Package | PathKind::Module) => id,
            Some(node) => node.around,
        }
    }
    #[must_use]
    pub fn len(&self) -> u32 {
        self.nodes.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Prints the path: `pkg/mod.sub/Item.member`.
    pub fn print(&self, id: PathId, out: &mut String) {
        let mut chain = Vec::new();
        let mut p = id;
        while let Some(q) = p.get() {
            chain.push(q);
            p = self.parent(q);
        }
        let mut prev: Option<PathKind> = None;
        for q in chain.into_iter().rev() {
            let k = self.kind(q);
            match (prev, k) {
                (None, _) => {}
                (Some(PathKind::Package), _) => out.push('/'),
                (Some(PathKind::Module), PathKind::Item | PathKind::Impl | PathKind::Hidden) => {
                    out.push('/');
                }
                _ => out.push('.'),
            }
            let _ = write!(out, "{}", self.segment(q));
            prev = Some(k);
        }
    }

    #[must_use]
    pub fn display(&self, id: PathId) -> StablePath<'_> {
        StablePath { table: self, id }
    }
}

/// A view that prints a stable path.
pub struct StablePath<'a> {
    pub table: &'a PathTable,
    pub id: PathId,
}

impl core::fmt::Display for StablePath<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut s = String::new();
        self.table.print(self.id, &mut s);
        f.write_str(&s)
    }
}

/// The string interner of §3.3: a symbol's text is read without a lock.
///
/// cost: a lookup hashes the text twice and locks one part.
#[derive(Default)]
pub struct Interner {
    text: AppendVec<Box<str>>,
    index: Index<Box<str>>,
}

impl Interner {
    /// Finds an existing symbol without inserting text on a miss.
    #[must_use]
    pub fn find(&self, s: &str) -> Option<Symbol> {
        self.index.part(s).get(s).copied().map(Symbol::from_raw)
    }

    pub fn intern(&self, s: &str) -> Symbol {
        let mut part = self.index.part(s);
        if let Some(&row) = part.get(s) {
            return Symbol::from_raw(row);
        }
        let row = self.text.push(s.into());
        part.insert(s.into(), row);
        Symbol::from_raw(row)
    }
    #[must_use]
    pub fn resolve(&self, s: Symbol) -> &str {
        &self.text[s.raw()]
    }
    #[must_use]
    pub fn len(&self) -> u32 {
        self.text.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// Which unit declares what: module path node to unit, built once per
/// run from the module table.
#[derive(Debug, Default)]
pub struct OwnerMap {
    by_module: HashMap<PathId, UnitId>,
}

impl OwnerMap {
    pub fn insert(&mut self, module: PathId, unit: UnitId) {
        self.by_module.insert(module, unit);
    }

    /// The unit of the module that declares `d`.
    #[must_use]
    pub fn owner(&self, paths: &PathTable, d: DefId) -> Option<UnitId> {
        self.by_module
            .get(&paths.def_module(PathId::from_raw(d.raw())))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::{PathKind, PathTable};
    use hd_base::PathId;

    #[test]
    fn tokens_and_path_segments_intern_each_spelling_once() {
        let paths = PathTable::new();
        let symbols = &paths.symbols;
        let root = paths.intern(PathId::NONE, PathKind::Package, "app");
        for i in 0..1000 {
            let name = format!("name{i}");
            if i % 2 == 0 {
                symbols.intern(&name);
            }
            let path = paths.intern(root, PathKind::Item, &name);
            assert_eq!(paths.nodes[path.raw()].seg, symbols.intern(&name));
            assert_eq!(symbols.len(), i + 2);
        }
    }

    #[test]
    fn equal_paths_are_one_node_with_a_stable_hash() {
        let t = PathTable::new();
        let a = t.item("std", "collections.list", "List");
        let b = t.item("std", "collections.list", "List");
        assert_eq!(a, b);
        let c = t.item("std", "collections.map", "List");
        assert_ne!(a, c);
        let p = PathId::from_raw(a.raw());
        assert_eq!(t.display(p).to_string(), "std/collections.list/List");
        let t2 = PathTable::new();
        t2.intern(PathId::NONE, PathKind::Package, "other");
        let a2 = t2.item("std", "collections.list", "List");
        assert_eq!(
            t.hash(p),
            t2.hash(PathId::from_raw(a2.raw())),
            "the hash is content, not ID"
        );
    }

    #[test]
    fn finding_paths_never_inserts_paths_or_symbols() {
        let t = PathTable::new();
        let package = t.intern(PathId::NONE, PathKind::Package, "app");
        let module = t.intern(package, PathKind::Module, "data");
        let item = t.intern(module, PathKind::Item, "Record");
        let count = (t.len(), t.symbols.len());
        assert_eq!(t.find(module, PathKind::Item, "Record"), Some(item));
        assert_eq!(t.find(module, PathKind::Item, "unknown"), None);
        assert_eq!(t.find(module, PathKind::Member, "Record"), None);
        assert_eq!(t.find(package, PathKind::Item, "Record"), None);
        assert_eq!((t.len(), t.symbols.len()), count);
        assert_eq!(t.intern(module, PathKind::Item, "Record"), item);
        assert_eq!((t.len(), t.symbols.len()), count);
    }

    #[test]
    fn declaring_module_is_the_nearest_module_or_package_node() {
        let t = PathTable::new();
        let package = t.intern(PathId::NONE, PathKind::Package, "app");
        let module = t.intern(package, PathKind::Module, "data");
        assert_eq!(t.def_module(PathId::NONE), PathId::NONE);
        assert_eq!(t.def_module(package), package);
        assert_eq!(t.def_module(module), module);
        let root_item = t.intern(package, PathKind::Item, "root");
        assert_eq!(t.def_module(root_item), package);
        let mut parent = module;
        for kind in [
            PathKind::Item,
            PathKind::Impl,
            PathKind::Hidden,
            PathKind::Variant,
            PathKind::Member,
        ] {
            parent = t.intern(parent, kind, "nested");
            assert_eq!(t.def_module(parent), module);
        }
        let nested_module = t.intern(module, PathKind::Module, "child");
        let nested_item = t.intern(nested_module, PathKind::Item, "Record");
        assert_eq!(t.def_module(nested_item), nested_module);
    }

    #[test]
    fn concurrent_interning_publishes_each_key_once() {
        let table = PathTable::new();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for worker in 0..2 {
                let (table, start) = (&table, &start);
                // cost: two workers, each visiting the same 2048 names once.
                scope.spawn(move || {
                    start.wait();
                    for i in 0..2048 {
                        let name = format!("item{}", (i + worker * 1024) % 2048);
                        let id = table.item("app", "data", &name);
                        let path = PathId::from_raw(id.raw());
                        assert_eq!(table.display(path).to_string(), format!("app/data/{name}"));
                        assert_eq!(
                            table.find(table.def_module(path), PathKind::Item, &name),
                            Some(path)
                        );
                        let symbol = table.symbols.intern(&name);
                        assert_eq!(table.symbols.resolve(symbol), name);
                    }
                });
            }
        });
        assert_eq!(table.len(), 2050);
        assert_eq!(table.symbols.len(), 2050);
    }

    #[test]
    fn symbols_dedup() {
        let i = super::Interner::default();
        let a = i.intern("x");
        assert_eq!(a, i.intern("x"));
        assert_eq!(i.resolve(a), "x");
    }
}
