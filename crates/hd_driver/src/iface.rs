//! What the driver reads of a unit's interface, which hd's resolver writes
//! (`encode_items` of `selfhost/src/resolve/item.hd`,
//! `docs/compiler/resolution.md` §4.11): the few facts of each declaration that
//! the driver answers with. hd alone reads their records.

use std::ops::Range;
use std::sync::Arc;

use crate::paths::PathTable;
use crate::tables::Tables;
use hd_base::DefId;
use hd_base::wire::Reader;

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
    /// The modules that are deprecated (`annot.lifecycle.module`), each by its
    /// path.
    deprecated: Vec<DefId>,
    /// The section of the documentation of each, and its part of that.
    docs: Vec<u8>,
    documented: Vec<Range<usize>>,
}

impl Items {
    /// Reads the index of the section at `range` of `bytes`, which it keeps;
    /// `None` when it is malformed, a cache miss. Cost: the tables, and one step for each row.
    #[must_use]
    pub fn read(paths: &PathTable, bytes: Arc<[u8]>, range: Range<usize>) -> Option<Items> {
        let mut r = Reader::new(bytes.get(range.clone())?);
        let t = Tables::read(&mut r, paths)?;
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
            // The names of its parameters.
            let names = r.count();
            r.skip(names.checked_mul(4)?);
            rows.push(row);
        }
        r.blob();
        for _ in 0..r.count() {
            // What a module exports: its path, the name, the item and a flag.
            r.blob();
            r.skip(4 + 4 + 1);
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

    /// The modules that are deprecated.
    #[must_use]
    pub fn deprecated(&self) -> &[DefId] {
        &self.deprecated
    }
}
