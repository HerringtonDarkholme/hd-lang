//! What the driver reads of a unit's interface, which hd's resolver writes
//! (`encode_items` of `selfhost/src/resolve/item.hd`,
//! `docs/compiler/resolution.md` §4.11): the few facts of each declaration that
//! the driver answers with. hd alone reads their records.

pub mod known;

use std::ops::Range;
use std::sync::Arc;

use hd_base::wire::Reader;
use hd_base::{DefId, Hash128, HashMap, PathId, Symbol};
use hd_types::intern::{PathKind, PathTable, ShardedInterner};
use hd_types::wire::Tables;
use hd_types::{InternPool, Ty, TyData};

pub use known::{KnownItems, PRELUDE};

/// The run-wide tables a resolver writes into.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    pub pool: &'a InternPool,
    pub paths: &'a PathTable,
    pub syms: &'a ShardedInterner,
    /// The std items the compiler recognizes, resolved once for the run.
    pub known: &'a KnownItems,
}

/// A type parameter as a message names it: an argument-position `impl Trait`
/// has no name of its own, and its label (`<impl:0>`) is not in the source
/// (`types.impl-parameter.distinct`).
fn shown_param(name: &str) -> &str {
    if name.starts_with("<impl:") {
        "impl Trait"
    } else {
        name
    }
}

impl Names<'_> {
    /// The trie node of a dotted module path (`app.geo.shapes`): the first
    /// segment is the package.
    #[must_use]
    pub fn module(&self, module: &str) -> PathId {
        let mut segs = module.split('.');
        let package = segs.next().unwrap_or("");
        let mut p = self.paths.intern(PathId::NONE, PathKind::Package, package);
        for s in segs {
            p = self.paths.intern(p, PathKind::Module, s);
        }
        p
    }
    #[must_use]
    pub fn item(&self, module: &str, name: &str) -> DefId {
        DefId::from_raw(
            self.paths
                .intern(self.module(module), PathKind::Item, name)
                .raw(),
        )
    }
    #[must_use]
    pub fn member(&self, owner: DefId, kind: PathKind, name: &str) -> DefId {
        DefId::from_raw(
            self.paths
                .intern(PathId::from_raw(owner.raw()), kind, name)
                .raw(),
        )
    }
    /// Dotted text at a display or serialization boundary. Hot lookups keep IDs.
    #[must_use]
    pub fn module_text(&self, mut p: PathId) -> String {
        let mut segs = Vec::new();
        while p.get().is_some() {
            segs.push(self.paths.segment(p).to_owned());
            p = self.paths.parent(p);
        }
        segs.reverse();
        segs.join(".")
    }
    /// The trie node of the module that declares `d`: its nearest module
    /// or package ancestor.
    #[must_use]
    pub fn module_node(&self, d: DefId) -> PathId {
        self.paths.def_module(PathId::from_raw(d.raw()))
    }
    /// The stable path of an item, for messages and relocations.
    #[must_use]
    pub fn path(&self, d: DefId) -> String {
        self.paths.display(PathId::from_raw(d.raw())).to_string()
    }
    /// An item as its user writes it: its declared name (`Eq`).
    #[must_use]
    pub(crate) fn display_name(&self, d: DefId) -> &str {
        self.paths.segment(PathId::from_raw(d.raw()))
    }
    /// A declared parameter as its user writes it (`T`), or by position
    /// where no declaration was recorded.
    #[must_use]
    pub fn param_name(&self, owner: DefId, index: u16) -> String {
        self.paths
            .param_name(PathId::from_raw(owner.raw()), index)
            .unwrap_or_else(|| format!("{}#{index}", self.display_name(owner)))
    }
    #[must_use]
    pub fn path_hash(&self, d: DefId) -> Hash128 {
        self.paths.hash(PathId::from_raw(d.raw()))
    }
    #[must_use]
    pub fn text(&self, s: Symbol) -> &str {
        self.syms.resolve(s)
    }
}

/// The tags of what is no implementation of a trait (`Item.index_tag`): a trait,
/// any other item, and in the high bit an implementation without a trait.
const TRAIT: u8 = 0xfe;
/// The tags of an implementation that the source writes, and of a derivation
/// template (`WRITTEN` and `TEMPLATE` of `selfhost/src/resolve/item.hd`).
const WRITTEN: u8 = 0;
const TEMPLATE: u8 = 2;

/// What the index says of a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub def: DefId,
    /// A member's owner, and the trait of an implementation; else none.
    pub of: DefId,
    tag: u8,
    flags: u8,
}

/// The bits of `Item.index_flags`.
impl Row {
    #[must_use]
    pub const fn is_trait(&self) -> bool {
        self.tag == TRAIT
    }
    /// An implementation of a trait that the source writes.
    #[must_use]
    pub const fn is_written(&self) -> bool {
        self.tag == WRITTEN
    }
    #[must_use]
    pub const fn is_template(&self) -> bool {
        self.tag == TEMPLATE
    }
    #[must_use]
    pub const fn has_sig(&self) -> bool {
        self.flags & 2 != 0
    }
    /// Whether it has parameters of its own.
    #[must_use]
    pub const fn has_params(&self) -> bool {
        self.flags & 4 != 0
    }
    #[must_use]
    pub const fn suspends(&self) -> bool {
        self.flags & 8 != 0
    }
    /// Whether a call of it passes the place of the call
    /// (`takes_site` of `selfhost/src/check/caller.hd`).
    #[must_use]
    pub const fn takes_site(&self) -> bool {
        self.flags & 16 != 0
    }
    /// Whether it is an intrinsic other than a `std.simd` one.
    #[must_use]
    pub const fn is_supplied(&self) -> bool {
        self.flags & 32 != 0
    }
    #[must_use]
    pub const fn is_struct(&self) -> bool {
        self.flags & 64 != 0
    }
}

/// The declarations of a module's `check` entry or of a unit's interface.
#[derive(Debug, Default)]
pub struct Items {
    bytes: Arc<[u8]>,
    /// Where the section is in `bytes`.
    range: Range<usize>,
    rows: Vec<Row>,
    /// What each module exports under each name.
    exports: HashMap<(String, Symbol), DefId>,
    /// The modules that are deprecated (`annot.lifecycle.module`), each by its
    /// path.
    deprecated: Vec<DefId>,
    /// The section of the documentation of each, and its part of that.
    docs: Vec<u8>,
    documented: Vec<Range<usize>>,
}

impl Items {
    /// Reads the index of the section at `range` of `bytes`, which it keeps, and
    /// records the names of the declarations' parameters; `None` when it is
    /// malformed, a cache miss. Cost: the tables, and one step for each row.
    #[must_use]
    pub fn read(names: &Names<'_>, bytes: Arc<[u8]>, range: Range<usize>) -> Option<Items> {
        let mut r = Reader::new(bytes.get(range.clone())?);
        let t = Tables::read(&mut r, names.pool, names.paths, names.syms)?;
        let mut rows = Vec::new();
        for _ in 0..r.count() {
            let def = t.def(r.u32())?;
            r.u32();
            let (tag, flags) = (r.u8(), r.u8());
            let of = match r.u32() {
                u32::MAX => DefId::NONE,
                row => t.def(row)?,
            };
            let row = Row {
                def,
                of,
                tag,
                flags,
            };
            let owner = PathId::from_raw(def.raw());
            let own = u16::from(row.is_trait());
            if own != 0 {
                names.paths.set_param_name(owner, 0, "Self");
            }
            for i in 0..r.count() {
                let name = shown_param(names.text(t.sym(r.u32())?));
                let index = own + u16::try_from(i).unwrap_or(u16::MAX - 1);
                names.paths.set_param_name(owner, index, name);
            }
            rows.push(row);
        }
        r.blob();
        let mut exports = HashMap::default();
        for _ in 0..r.count() {
            let module = r.str().to_owned();
            let (name, def) = (t.sym(r.u32())?, t.def(r.u32())?);
            r.u8();
            exports.insert((module, name), def);
        }
        let mut deprecated = Vec::new();
        for _ in 0..r.count() {
            let module = t.def(r.u32())?;
            if r.u8() == 0 {
                deprecated.push(module);
            }
            r.u32();
        }
        // Whether a goal may need an implementation that no name of it leads to.
        r.u8();
        if !r.ok() {
            return None;
        }
        Some(Items {
            bytes,
            range,
            rows,
            exports,
            deprecated,
            ..Items::default()
        })
    }

    /// Takes the section of the documentation, which has a row for each
    /// declaration: a count, then each text after its member's path. `None`
    /// when it is malformed.
    pub fn attach_docs(&mut self, docs: &[u8]) -> Option<()> {
        let mut r = Reader::new(docs);
        if r.count() != self.rows.len() {
            return None;
        }
        let mut documented = Vec::with_capacity(self.rows.len());
        for _ in &self.rows {
            let start = r.pos();
            for _ in 0..r.count() {
                for _ in 0..=r.count() {
                    r.str();
                }
            }
            documented.push(start..r.pos());
        }
        if !r.ok() || !r.at_end() {
            return None;
        }
        (self.docs, self.documented) = (docs.to_vec(), documented);
        Some(())
    }

    /// The documentation of declaration `i`, as its section has it: a count,
    /// then each text after its member's path.
    #[must_use]
    pub fn docs(&self, i: usize) -> &[u8] {
        let at = self.documented.get(i).cloned();
        at.and_then(|at| self.docs.get(at)).unwrap_or(&[0; 4])
    }

    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The section, which a stage reads whole.
    #[must_use]
    pub fn stored(&self) -> &[u8] {
        self.bytes.get(self.range.clone()).unwrap_or_default()
    }

    /// What `module` exports as `name`.
    #[must_use]
    pub fn export(&self, module: &str, name: Symbol) -> Option<DefId> {
        self.exports.get(&(module.to_owned(), name)).copied()
    }

    /// The modules that are deprecated.
    #[must_use]
    pub fn deprecated(&self) -> &[DefId] {
        &self.deprecated
    }
}

/// The items the type `t` names itself, onto `defs` (`DefId::NONE` may
/// be among them), and the types it is made of, onto `tys`.
pub fn ty_parts(pool: &InternPool, t: Ty, defs: &mut Vec<DefId>, tys: &mut Vec<Ty>) {
    match pool.get(t) {
        TyData::Adt(def, _) => defs.extend(def.get()),
        TyData::TraitValue { def, .. } => defs.push(def),
        // The closure's item is its owner's, which names it.
        TyData::Closure { item, .. } => defs.push(item),
        TyData::Assoc { trait_, .. } => defs.push(trait_),
        _ => {}
    }
    pool.types().children(t, tys);
}
