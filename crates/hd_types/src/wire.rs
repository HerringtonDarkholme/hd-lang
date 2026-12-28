//! Entry-local tables (`docs/compiler/data-structures.md` §3.20.2): run IDs never reach a
//! cache entry. A writer collects the stable paths, types, type lists and
//! symbols one blob mentions and gives each a row; the reader re-interns
//! the rows into this run's tables. Rows refer only to earlier rows.

use std::borrow::Cow;

use hd_base::{HashMap, HashSet};

use crate::intern::{PathKind, PathTable, ShardedInterner};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, PathId, Symbol};

use crate::pool::{InternPool, Ty, TyList, Word, kind, tag, well_formed};

const NONE: u32 = u32::MAX;

/// Collects the rows of one blob's tables.
pub struct TableWriter<'a> {
    pool: &'a InternPool,
    paths: &'a PathTable,
    syms: &'a ShardedInterner,
    path_rows: Vec<(u32, PathId)>,
    path_index: HashMap<PathId, u32>,
    /// Unwritten ancestors, collected leaf first and emitted parent first.
    path_walk: Vec<PathId>,
    ty_rows: Vec<(u8, std::ops::Range<usize>)>,
    ty_words: Vec<u32>,
    /// The row of each type, list and requirement row written.
    ty_index: HashMap<u32, u32>,
    sym_rows: Vec<Symbol>,
    sym_index: HashMap<Symbol, u32>,
    /// The explicit stack of [`TableWriter::ty`]: each type with whether
    /// its parts are pushed. A nested call (a row's keys) works above the
    /// caller's entries, so one buffer serves every call.
    walk: Vec<(Ty, bool)>,
    /// The content hash of a type whose row a fingerprint writes as that
    /// hash ([`TableWriter::hashing`]); `None` writes its rows.
    hashed: Option<&'a dyn Fn(Ty) -> Option<Hash128>>,
    /// The types the reader has, each a row of its position there
    /// ([`TableWriter::knowing`], [`TableWriter::telling`]).
    known: Cow<'a, Told>,
    /// The types written in full, in row order: what a reader of the rows
    /// has once it read them.
    made: Vec<Ty>,
}

/// The types two programs that talk have told each other, in the order they
/// were told. Each keeps its own copy, so a later table names one by its
/// position, at any depth of the type; and each table begins with how many
/// its writer had, so a reader that missed one refuses the table instead of
/// taking one type for another. rustc's incremental cache names a type it
/// wrote before by its place in the same way (`encode_with_shorthand`).
///
/// Cost: one entry per distinct type told, and a table's rows are the types
/// it is the first to name.
#[derive(Clone, Default)]
pub struct Told {
    types: Vec<Ty>,
    at: HashMap<u32, u32>,
    /// The deep types whose rows it was told, by hash.
    pub deep: HashSet<Hash128>,
}

impl Told {
    /// What a reader that supplies `known` has.
    #[must_use]
    pub fn of(known: &[Ty]) -> Self {
        let mut told = Told::default();
        told.learn(known);
        told
    }

    /// The types, by position.
    #[must_use]
    pub fn types(&self) -> &[Ty] {
        &self.types
    }

    /// Takes in what a table told ([`TableWriter::made`]).
    pub fn learn(&mut self, types: &[Ty]) {
        for &t in types {
            let next = crate::word(self.types.len());
            self.at.entry(t.0).or_insert(next);
            self.types.push(t);
        }
    }

    /// Forgets all but the first `len`: the tables after them were never
    /// sent. Cost: what it forgets.
    pub fn forget(&mut self, len: usize) {
        for (at, t) in (0u32..).zip(&self.types).skip(len) {
            if self.at.get(&t.0) == Some(&at) {
                self.at.remove(&t.0);
            }
        }
        self.types.truncate(len);
    }
}

/// Pushes the parts of `t` not `written` yet, unexpanded, in the order of its
/// words: not a requirement row's keys or a trait value's bindings, which
/// follow the lists that stand before them.
fn nested_parts(pool: &InternPool, written: &HashMap<u32, u32>, t: Ty, out: &mut Vec<(Ty, bool)>) {
    let (tag, words) = pool.row(t.0);
    let direct = if tag == tag::TRAIT_VALUE {
        2
    } else {
        words.len()
    };
    for (i, &word) in words.iter().enumerate().take(direct) {
        if kind(tag, words, i) != Word::Row {
            continue;
        }
        let parts = match pool.row(word.0) {
            (tag::LIST, items) => items,
            (tag::ROW, _) => continue,
            _ => std::slice::from_ref(&word),
        };
        let new = parts.iter().filter(|p| !written.contains_key(&p.0));
        out.extend(new.map(|&p| (p, false)));
    }
}

impl<'a> TableWriter<'a> {
    #[must_use]
    pub fn new(pool: &'a InternPool, paths: &'a PathTable, syms: &'a ShardedInterner) -> Self {
        Self {
            pool,
            paths,
            syms,
            path_rows: Vec::new(),
            path_index: HashMap::default(),
            path_walk: Vec::new(),
            ty_rows: Vec::new(),
            ty_words: Vec::new(),
            ty_index: HashMap::default(),
            sym_rows: Vec::new(),
            sym_index: HashMap::default(),
            walk: Vec::new(),
            hashed: None,
            known: Cow::Owned(Told::default()),
            made: Vec::new(),
        }
    }

    /// A writer whose tables name each of `known` by its position, not by
    /// its rows: an entry whose key pins those types, read back with the
    /// same list ([`Tables::read_knowing`]). A count shim's unit is keyed
    /// on its type, so it names that type's parts in a row each, where
    /// writing them cost the whole type per shim, quadratic in a nest
    /// (#3342). rustc's on-disk cache writes a type it wrote before as a
    /// back reference (`encode_with_shorthand`); here the earlier writer is
    /// the key. Cost: one map entry per known type.
    #[must_use]
    pub fn knowing(mut self, known: &[Ty]) -> Self {
        self.known = Cow::Owned(Told::of(known));
        self
    }

    /// A writer whose tables name each type `told` holds by its position:
    /// one of a talk's, which [`Self::finish`] ends.
    #[must_use]
    pub fn telling(mut self, told: &'a Told) -> Self {
        self.known = Cow::Borrowed(told);
        self
    }

    /// Ends a talk's tables, which [`Tables::read_told`] reads: how many
    /// types the talk had told, then the tables. With them come the types
    /// they tell, which the writer's [`Told`] learns as it sends the bytes.
    #[must_use]
    pub fn finish(self) -> (Vec<u8>, Vec<Ty>) {
        let mut w = Writer::default();
        w.u32(crate::word(self.known.types.len()));
        self.write(&mut w);
        (w.bytes, self.made)
    }

    /// The types written in full, in row order.
    #[must_use]
    pub fn made(self) -> Vec<Ty> {
        self.made
    }

    /// A writer for a fingerprint, never a cache entry: each type
    /// `hashed` gives a hash for is one row of that hash, not its rows,
    /// so a fingerprint over a memo of type hashes costs the record's own
    /// size, not its types' (#2423).
    #[must_use]
    pub(crate) fn hashing(
        pool: &'a InternPool,
        paths: &'a PathTable,
        syms: &'a ShardedInterner,
        hashed: &'a dyn Fn(Ty) -> Option<Hash128>,
    ) -> Self {
        Self {
            hashed: Some(hashed),
            ..Self::new(pool, paths, syms)
        }
    }

    /// How many type rows the tables hold.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn ty_rows(&self) -> usize {
        self.ty_rows.len()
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
            let row = crate::word(self.path_rows.len());
            self.path_rows.push((parent, path));
            self.path_index.insert(path, row);
            parent = row;
        }
        parent
    }

    pub fn def(&mut self, d: DefId) -> u32 {
        self.path(PathId::from_raw(d.raw()))
    }

    /// Every path the blob names so far, each once, with its ancestors:
    /// the declarations its items and types name.
    pub fn paths(&self) -> impl Iterator<Item = PathId> + '_ {
        self.path_rows.iter().map(|&(_, p)| p)
    }

    pub fn sym(&mut self, s: Symbol) -> u32 {
        if let Some(&r) = self.sym_index.get(&s) {
            return r;
        }
        let row = crate::word(self.sym_rows.len());
        self.sym_rows.push(s);
        self.sym_index.insert(s, row);
        row
    }

    fn row(&mut self, tag: u8, words: &[u32]) -> u32 {
        let start = self.ty_words.len();
        self.ty_words.extend_from_slice(words);
        self.finish_row(tag, start..self.ty_words.len())
    }

    /// Reserve the parent's words before recursive calls append child rows.
    /// Only the range is kept across recursion; Vec growth cannot invalidate it.
    fn reserve_words(&mut self, len: usize) -> std::ops::Range<usize> {
        let start = self.ty_words.len();
        self.ty_words.resize(start + len, 0);
        start..start + len
    }

    /// Assign the row ID after its dependencies, regardless of word storage order.
    fn finish_row(&mut self, tag: u8, words: std::ops::Range<usize>) -> u32 {
        let row = crate::word(self.ty_rows.len());
        self.ty_rows.push((tag, words));
        row
    }

    pub fn list(&mut self, l: TyList) -> u32 {
        self.part(l.0)
    }

    /// The row of a type, a list or a requirement row.
    fn part(&mut self, id: u32) -> u32 {
        if let Some(&row) = self.ty_index.get(&id) {
            return row;
        }
        match self.pool.row(id).0 {
            tag::LIST | tag::ROW => self.stored(id),
            _ => self.ty(Ty(id)),
        }
    }

    /// Writes a stored row, which is not written yet, after those it names.
    fn stored(&mut self, id: u32) -> u32 {
        let (tag, words) = self.pool.row(id);
        let to = self.reserve_words(words.len());
        for (i, word) in words.iter().enumerate() {
            let word = match kind(tag, words, i) {
                Word::Plain => word.0,
                Word::Path => self.path(PathId::from_raw(word.0)),
                Word::Row => self.part(word.0),
            };
            self.ty_words[to.start + i] = word;
        }
        let row = self.finish_row(tag, to);
        self.ty_index.insert(id, row);
        row
    }

    /// The row of `t`, after the rows of its parts: each part is written
    /// before the type that holds it, with an explicit stack, so the
    /// native stack stays the same at any type depth (#2423). A type
    /// whose parts are all written is one probe. Cost: one visit per part
    /// not written yet, plus a nested call per row key and trait-value
    /// binding.
    pub fn ty(&mut self, t: Ty) -> u32 {
        if let Some(&r) = self.ty_index.get(&t.0) {
            return r;
        }
        let base = self.walk.len();
        self.walk.push((t, false));
        let row = self.walk_from(base);
        self.walk.truncate(base);
        row
    }

    /// Pops the walk down to `base`, writing each type after its parts;
    /// the row of the type at `base`, which is written last.
    fn walk_from(&mut self, base: usize) -> u32 {
        let mut last = NONE;
        while self.walk.len() > base {
            // ruled out: len > base proves an entry, without an empty-stack arm.
            let top = self.walk.len() - 1;
            let (u, expanded) = self.walk[top];
            self.walk.truncate(top);
            if self.ty_index.contains_key(&u.0) {
                continue;
            }
            if expanded {
                last = self.stored(u.0);
                self.made.push(u);
            } else if let Some(&i) = self.known.at.get(&u.0) {
                last = self.row(tag::KNOWN, &[i]);
                self.ty_index.insert(u.0, last);
            } else if let Some(h) = self.hashed.and_then(|f| f(u)) {
                let b = h.0.to_le_bytes();
                let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                last = self.row(tag::HASHED, &[word(0), word(4), word(8), word(12)]);
                self.ty_index.insert(u.0, last);
            } else {
                self.walk.push((u, true));
                let first = self.walk.len();
                nested_parts(self.pool, &self.ty_index, u, &mut self.walk);
                // Popped in the order of the words.
                self.walk[first..].reverse();
            }
        }
        last
    }

    /// Writes the tables: paths, symbols, then type rows.
    pub fn write(&self, w: &mut Writer) {
        w.len_of(&self.path_rows);
        for (parent, path) in &self.path_rows {
            w.u32(*parent);
            w.u8(self.paths.kind(*path) as u8);
            w.str(self.paths.segment(*path));
        }
        w.len_of(&self.sym_rows);
        for s in &self.sym_rows {
            w.str(self.syms.resolve(*s));
        }
        w.len_of(&self.ty_rows);
        for (t, range) in &self.ty_rows {
            let words = &self.ty_words[range.clone()];
            w.u8(*t);
            w.len_of(words);
            for x in words {
                w.u32(*x);
            }
        }
    }
}

/// A blob's rows re-interned into this run.
#[derive(Default, Debug)]
pub struct Tables {
    pub paths: Vec<PathId>,
    pub syms: Vec<Symbol>,
    /// Type rows: a type, or a list for `LIST` rows.
    pub rows: Vec<u32>,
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
            if tag == tag::HASHED && n == 4 {
                out.push(r.hash());
            } else {
                r.skip(n.checked_mul(4)?);
            }
        }
        r.ok().then_some(out)
    }

    /// Steps over the tables `r` starts at and gives the text of each symbol,
    /// interning nothing; `None` when they are cut short.
    pub fn skip<'a>(r: &mut Reader<'a>) -> Option<Vec<&'a str>> {
        for _ in 0..r.count() {
            r.u32();
            r.u8();
            r.blob();
        }
        let texts = (0..r.count()).map(|_| r.str()).collect();
        for _ in 0..r.count() {
            r.u8();
            let n = r.count();
            r.skip(n.checked_mul(4)?);
        }
        r.ok().then_some(texts)
    }

    /// Reads the tables; `None` when a row is malformed (a cache miss).
    pub fn read(
        r: &mut Reader<'_>,
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
    ) -> Option<Tables> {
        Self::read_knowing(r, pool, paths, syms, &[])
    }

    /// [`Tables::read`] of tables a [`TableWriter::knowing`] `known`
    /// wrote, naming each of `known` by position; `None` when a position
    /// is past it.
    pub fn read_knowing(
        r: &mut Reader<'_>,
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
        known: &[Ty],
    ) -> Option<Tables> {
        Self::read_in(r, pool, paths, syms, known, None)
    }

    /// Reads the tables [`TableWriter::finish`] gave, and learns what they
    /// tell; `None` when `told` is not what their writer had.
    pub fn read_told(
        r: &mut Reader<'_>,
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
        told: &mut Told,
    ) -> Option<Tables> {
        if r.u32() as usize != told.types.len() {
            return None;
        }
        let mut made = Vec::new();
        let t = Self::read_making(r, pool, paths, syms, &told.types, &mut made)?;
        told.learn(&made);
        Some(t)
    }

    /// [`Tables::read_knowing`], and into `made` the types whose rows are
    /// theirs, in row order.
    pub fn read_making(
        r: &mut Reader<'_>,
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
        known: &[Ty],
        made: &mut Vec<Ty>,
    ) -> Option<Tables> {
        Self::read_in(r, pool, paths, syms, known, Some(made))
    }

    fn read_in(
        r: &mut Reader<'_>,
        pool: &InternPool,
        paths: &PathTable,
        syms: &ShardedInterner,
        known: &[Ty],
        mut made: Option<&mut Vec<Ty>>,
    ) -> Option<Tables> {
        // Each body carries its own tables. Reserve from the bounded
        // counts and reuse the word buffer across type rows.
        let mut t = Tables::default();
        let mut words = Vec::new();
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
            t.syms.push(syms.intern(r.str()));
        }
        let count = r.count();
        t.rows.reserve_exact(count);
        for _ in 0..count {
            let tag = r.u8();
            let n = r.count();
            words.clear();
            words.extend((0..n).map(|_| Ty(r.u32())));
            if tag == tag::KNOWN {
                t.rows.push(known.get(words.first()?.0 as usize)?.0);
                continue;
            }
            if !well_formed(tag, &words) {
                return None;
            }
            // What a word names follows from its row's plain words, which stay.
            for i in 0..n {
                let at = words[i].0 as usize;
                match kind(tag, &words, i) {
                    Word::Plain => {}
                    Word::Path => words[i] = Ty(t.paths.get(at)?.raw()),
                    Word::Row => words[i] = Ty(*t.rows.get(at)?),
                }
            }
            let row = pool.intern(tag, &words);
            t.rows.push(row);
            if let Some(made) = &mut made
                && !matches!(tag, tag::LIST | tag::ROW)
            {
                made.push(Ty(row));
            }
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
    pub fn ty(&self, row: u32) -> Option<Ty> {
        self.rows.get(row as usize).map(|&x| Ty(x))
    }
    #[must_use]
    pub fn list(&self, row: u32) -> Option<TyList> {
        self.rows.get(row as usize).map(|&x| TyList(x))
    }
    #[must_use]
    pub fn sym(&self, row: u32) -> Option<Symbol> {
        self.syms.get(row as usize).copied()
    }
}

#[cfg(test)]
mod tests;
