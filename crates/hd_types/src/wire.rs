//! Entry-local tables (`docs/compiler/data-structures.md` §3.20.2): run IDs never reach a
//! cache entry. A writer collects the stable paths, types, type lists and
//! symbols one blob mentions and gives each a row; the reader re-interns
//! the rows into this run's tables. Rows refer only to earlier rows.

use crate::AdtId;
use std::borrow::Cow;

use hd_base::HashMap;
use hd_base::SliceSort as _;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, NotImplemented, PathId, Stage, StageResult, Symbol};
use hd_intern::{PathKind, PathTable, ShardedInterner};

use crate::pool::{
    ConstValue, FnDeps, Inputs, InternPool, ParamRef, Prim, RowData, RowId, RowParamRef, Ty,
    TyData, TyList, Types,
};

const NONE: u32 = u32::MAX;

/// Collects the rows of one blob's tables.
pub struct TableWriter<'a> {
    pool: Types<'a>,
    /// Whether a type may hold inference variables and canonical
    /// placeholders ([`TableWriter::with_variables`]): a body's replay
    /// recording, never a cache entry.
    variables: bool,
    paths: &'a PathTable,
    syms: &'a ShardedInterner,
    path_rows: Vec<(u32, PathId)>,
    path_index: HashMap<PathId, u32>,
    /// Unwritten ancestors, collected leaf first and emitted parent first.
    path_walk: Vec<PathId>,
    ty_rows: Vec<(u8, std::ops::Range<usize>)>,
    ty_words: Vec<u32>,
    ty_index: HashMap<u32, u32>,
    list_index: HashMap<u32, u32>,
    row_index: HashMap<u32, u32>,
    sym_rows: Vec<Symbol>,
    sym_index: HashMap<Symbol, u32>,
    /// The explicit stack of [`TableWriter::ty`]: each type with whether
    /// its parts are pushed. A nested call (a row's keys) works above the
    /// caller's entries, so one buffer serves every call.
    walk: Vec<(Ty, bool)>,
    /// The content hash of a type whose row a fingerprint writes as that
    /// hash ([`TableWriter::hashing`]); `None` writes its rows.
    hashed: Option<&'a dyn Fn(Ty) -> Option<Hash128>>,
    /// The types written as their hash, each once, in first-use order.
    hashed_tys: Vec<Ty>,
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

/// `t` and its parts, in the order the writer walks them: the types an
/// entry keyed on `t` may name by position ([`TableWriter::knowing`]).
/// Cost: one visit per direct part of `t`, not per nested one.
#[must_use]
pub fn with_parts(pool: &InternPool, t: Ty) -> Vec<Ty> {
    let mut parts = Vec::new();
    nested_parts(pool.types(), &HashMap::default(), t, &mut parts);
    std::iter::once(t)
        .chain(parts.into_iter().map(|p| p.0))
        .collect()
}

/// Pushes the parts of `t` not `written` yet, unexpanded, in the order
/// [`TableWriter::ty_row`] writes them: not a row's keys or a trait
/// value's bindings, which it writes in a content order of their own.
fn nested_parts(pool: Types<'_>, written: &HashMap<u32, u32>, t: Ty, out: &mut Vec<(Ty, bool)>) {
    let mut push = |p: Ty| {
        if !written.contains_key(&p.0) {
            out.push((p, false));
        }
    };
    match pool.get(t) {
        TyData::Adt(_, args) | TyData::TraitValue { args, .. } => {
            pool.list_items(args).iter().copied().for_each(push);
        }
        TyData::Opaque { args, bound, .. } => {
            pool.list_items(args).iter().copied().for_each(&mut push);
            push(bound);
        }
        TyData::Closure {
            args,
            sig,
            captures,
            ..
        } => {
            pool.list_items(args).iter().copied().for_each(&mut push);
            push(sig);
            pool.list_items(captures).iter().copied().for_each(push);
        }
        TyData::Ref { inner, .. } => push(inner),
        TyData::Fn { params, result, .. } => {
            pool.list_items(params).iter().copied().for_each(&mut push);
            push(result);
        }
        TyData::Assoc { self_ty, args, .. } => {
            push(self_ty);
            pool.list_items(args).iter().copied().for_each(push);
        }
        // A leaf, or parts written in an order of their own.
        TyData::Prim(_)
        | TyData::Never
        | TyData::Poison
        | TyData::Param(_)
        | TyData::Const(_)
        | TyData::Row(_)
        | TyData::Context(_)
        | TyData::Infer(_)
        | TyData::Canon(_) => {}
    }
}

/// Type-row tags.
pub(crate) mod tag {
    pub const PRIM: u8 = 0;
    pub const NEVER: u8 = 1;
    pub const POISON: u8 = 2;
    // 3 was the declaration/absence-only ADT row.
    pub const ADT: u8 = 28;
    pub const PARAM: u8 = 6;
    pub const FN: u8 = 8;
    pub const LIST: u8 = 9;
    pub const TRAIT_VALUE: u8 = 12;
    pub const ASSOC: u8 = 13;
    pub const ROW: u8 = 14;
    pub const ROW_TY: u8 = 15;
    pub const CONTEXT: u8 = 16;
    // 5 was an optional, `T?`, now `Option[T]` (`types.option.sugar`), and
    // 10 a canonical variable, which only the solver's memo keys hold.
    // 17 was an owned type, `own T`, 18 a borrowed type, `^T`, and 19
    // and 20 a lifetime and a lifetime argument; they are not reused.
    pub const REF: u8 = 21;
    pub const REF_MUT: u8 = 22;
    pub const OPAQUE: u8 = 23;
    pub const CREF: u8 = 24;
    pub const CREF_MUT: u8 = 25;
    pub const CONST: u8 = 26;
    pub const CLOSURE: u8 = 30;
    /// A monomorphization marker, `[index]` (`crate::CANON_MARKERS`).
    pub const MARKER: u8 = 31;
    // 27 was a union; anonymous sums now use ADT with no declaration.
    /// A type by its content hash, in a fingerprint only
    /// ([`super::TableWriter::hashing`]); a cache entry never holds one.
    pub const HASHED: u8 = 29;
    /// A type the reader supplies, by its position in the list both sides
    /// hold ([`super::TableWriter::knowing`], [`super::Tables::read_knowing`]).
    pub const KNOWN: u8 = 32;
    /// An inference variable, `[number]`, in a replay recording only
    /// ([`super::TableWriter::with_variables`]).
    pub const INFER: u8 = 33;
    /// A canonical placeholder below the markers, `[index]`, in a replay
    /// recording only.
    pub const CANON: u8 = 34;
}

impl<'a> TableWriter<'a> {
    #[must_use]
    pub fn new(pool: &'a InternPool, paths: &'a PathTable, syms: &'a ShardedInterner) -> Self {
        Self::over(pool.types(), false, paths, syms)
    }

    /// A writer whose types may hold a body's inference variables and
    /// canonical placeholders, each a row of its number (`INFER`,
    /// `CANON`): the tables of a unifier replay recording
    /// ([`crate::replay`]), which [`Tables::read_variables`] reads into a
    /// body's local pool. A cache entry never holds one.
    #[must_use]
    pub fn with_variables(
        types: Types<'a>,
        paths: &'a PathTable,
        syms: &'a ShardedInterner,
    ) -> Self {
        Self::over(types, true, paths, syms)
    }

    fn over(
        pool: Types<'a>,
        variables: bool,
        paths: &'a PathTable,
        syms: &'a ShardedInterner,
    ) -> Self {
        Self {
            pool,
            variables,
            paths,
            syms,
            path_rows: Vec::new(),
            path_index: HashMap::default(),
            path_walk: Vec::new(),
            ty_rows: Vec::new(),
            ty_words: Vec::new(),
            ty_index: HashMap::default(),
            list_index: HashMap::default(),
            row_index: HashMap::default(),
            sym_rows: Vec::new(),
            sym_index: HashMap::default(),
            walk: Vec::new(),
            hashed: None,
            hashed_tys: Vec::new(),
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

    /// The types written in full so far, parts included, in row order.
    #[must_use]
    pub fn made_types(&self) -> &[Ty] {
        &self.made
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
    pub fn hashing(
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

    /// The types written as their hash, each once, in first-use order.
    #[must_use]
    pub fn hashed_tys(&self) -> &[Ty] {
        &self.hashed_tys
    }

    /// How many type rows the tables hold.
    #[must_use]
    pub fn ty_rows(&self) -> usize {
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

    pub fn list(&mut self, l: TyList) -> StageResult<u32> {
        if let Some(&r) = self.list_index.get(&l.0) {
            return Ok(r);
        }
        let words = self.reserve_words(self.pool.list_items(l).len());
        for (index, t) in self.pool.list_items(l).iter().copied().enumerate() {
            let row = self.ty(t)?;
            self.ty_words[words.start + index] = row;
        }
        let row = self.finish_row(tag::LIST, words);
        self.list_index.insert(l.0, row);
        Ok(row)
    }

    /// A row (§3.4): sorted keys, then row parameters as (owner, index).
    pub fn row_id(&mut self, r: RowId) -> StageResult<u32> {
        if let Some(&x) = self.row_index.get(&r.0) {
            return Ok(x);
        }
        let mut d = self.pool.row_data(r);
        // Content order (`crates/hd_sched/DESIGN.md` §6.5): the pool lists keys by this
        // run's interning order, which must not reach a cache entry. Each
        // key sorts by its own encoding in a fresh table, which holds only
        // stable paths and content.
        let mut keyed: Vec<(Vec<u8>, Ty)> = Vec::with_capacity(d.keys.len());
        for k in &d.keys {
            let mut tmp = TableWriter {
                hashed: self.hashed,
                ..TableWriter::over(self.pool, self.variables, self.paths, self.syms)
            };
            let at = tmp.ty(*k)?;
            let mut w = Writer::default();
            tmp.write(&mut w);
            w.u32(at);
            keyed.push((w.bytes, *k));
        }
        keyed.sort_stable_by(|a, b| a.0.cmp(&b.0));
        d.keys = keyed.into_iter().map(|(_, k)| k).collect();
        let paths = self.paths;
        d.params.sort_stable_by_cached_key(|p| {
            (
                paths.display(PathId::from_raw(p.owner.raw())).to_string(),
                p.index,
            )
        });
        let words = self.reserve_words(1 + d.keys.len() + 2 * d.params.len());
        self.ty_words[words.start] = crate::word(d.keys.len());
        let mut at = words.start + 1;
        for k in &d.keys {
            let row = self.ty(*k)?;
            self.ty_words[at] = row;
            at += 1;
        }
        for p in &d.params {
            let owner = self.def(p.owner);
            self.ty_words[at] = owner;
            self.ty_words[at + 1] = u32::from(p.index);
            at += 2;
        }
        let row = self.finish_row(tag::ROW, words);
        self.row_index.insert(r.0, row);
        Ok(row)
    }

    /// The row of `t`, after the rows of its parts: each part is written
    /// before the type that holds it, with an explicit stack, so the
    /// native stack stays the same at any type depth (#2423). A type
    /// whose parts are all written is one probe. Cost: one visit per part
    /// not written yet, plus a nested call per row key and trait-value
    /// binding, which keep a content order of their own.
    pub fn ty(&mut self, t: Ty) -> StageResult<u32> {
        if let Some(&r) = self.ty_index.get(&t.0) {
            return Ok(r);
        }
        let base = self.walk.len();
        self.walk.push((t, false));
        let row = self.walk_from(base);
        self.walk.truncate(base);
        row
    }

    /// Pops the walk down to `base`, writing each type after its parts;
    /// the row of the type at `base`, which is written last.
    fn walk_from(&mut self, base: usize) -> StageResult<u32> {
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
                last = self.ty_row(u)?;
                self.made.push(u);
            } else if let Some(&i) = self.known.at.get(&u.0) {
                last = self.row(tag::KNOWN, &[i]);
                self.ty_index.insert(u.0, last);
            } else if let Some(h) = self.hashed.and_then(|f| f(u)) {
                let b = h.0.to_le_bytes();
                let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                last = self.row(tag::HASHED, &[word(0), word(4), word(8), word(12)]);
                self.ty_index.insert(u.0, last);
                self.hashed_tys.push(u);
            } else {
                self.walk.push((u, true));
                let first = self.walk.len();
                nested_parts(self.pool, &self.ty_index, u, &mut self.walk);
                // Popped in the order [`Self::ty_row`] writes them.
                self.walk[first..].reverse();
            }
        }
        Ok(last)
    }

    /// The row of `t`, which is not written yet.
    fn ty_row(&mut self, t: Ty) -> StageResult<u32> {
        let row = match self.pool.get(t) {
            TyData::Prim(p) => self.row(tag::PRIM, &[p as u32]),
            TyData::Never => self.row(tag::NEVER, &[]),
            TyData::Poison => self.row(tag::POISON, &[]),
            TyData::Adt(id, args) => {
                let (shape, declared) = match id {
                    AdtId::Declared(def) => (0, self.def(def)),
                    AdtId::Sum => (1, NONE),
                    AdtId::Product { rest: false } => (2, NONE),
                    AdtId::Product { rest: true } => (3, NONE),
                };
                let words = [shape, declared, self.list(args)?];
                self.row(tag::ADT, &words)
            }

            TyData::Opaque {
                owner,
                site,
                borrows,
                args,
                bound,
            } => {
                let words = [
                    self.def(owner),
                    site,
                    self.list(args)?,
                    self.ty(bound)?,
                    u32::from(borrows),
                ];
                self.row(tag::OPAQUE, &words)
            }
            TyData::Closure {
                item,
                sub,
                args,
                sig,
                captures,
                writes,
            } => {
                let words = [
                    self.def(item),
                    sub,
                    self.list(args)?,
                    self.ty(sig)?,
                    self.list(captures)?,
                    u32::from(writes),
                ];
                self.row(tag::CLOSURE, &words)
            }
            TyData::Param(p) => {
                let owner = self.def(p.owner);
                self.row(tag::PARAM, &[owner, u32::from(p.index)])
            }
            TyData::Ref {
                inner,
                mutable,
                counted,
            } => {
                let inner = self.ty(inner)?;
                let t = match (counted, mutable) {
                    (false, false) => tag::REF,
                    (false, true) => tag::REF_MUT,
                    (true, false) => tag::CREF,
                    (true, true) => tag::CREF_MUT,
                };
                self.row(t, &[inner])
            }
            TyData::Fn {
                params,
                result,
                row,
                suspends,
                inputs,
                deps,
            } => {
                let mut words = vec![
                    self.list(params)?,
                    self.ty(result)?,
                    self.row_id(row)?,
                    inputs.word(suspends),
                ];
                // A dependency map follows as its lifetimes, inputs first.
                if let Some((ins, outs)) = self.pool.deps_of(deps) {
                    words.push(crate::word(ins.len()));
                    words.extend_from_slice(ins);
                    words.extend_from_slice(outs);
                }
                self.row(tag::FN, &words)
            }
            TyData::TraitValue {
                def,
                args,
                bindings,
            } => {
                let words = self.reserve_words(2 + 2 * bindings.len());
                let def = self.def(def);
                let args = self.list(args)?;
                self.ty_words[words.start] = def;
                self.ty_words[words.start + 1] = args;
                let mut bindings = bindings;
                let paths = self.paths;
                bindings.sort_stable_by_cached_key(|(d, _)| {
                    paths.display(PathId::from_raw(d.raw())).to_string()
                });
                for (index, (d, b)) in bindings.into_iter().enumerate() {
                    let def = self.def(d);
                    let ty = self.ty(b)?;
                    let at = words.start + 2 + 2 * index;
                    self.ty_words[at] = def;
                    self.ty_words[at + 1] = ty;
                }
                self.finish_row(tag::TRAIT_VALUE, words)
            }
            TyData::Assoc {
                assoc,
                trait_,
                self_ty,
                args,
            } => {
                let words = [
                    self.def(assoc),
                    self.def(trait_),
                    self.ty(self_ty)?,
                    self.list(args)?,
                ];
                self.row(tag::ASSOC, &words)
            }
            // `[prim, low, high]`; a string's value is its path row.
            TyData::Const(v) => {
                let bits = match v {
                    ConstValue::Str(p) => u64::from(self.path(p)),
                    v => v.bits(),
                };
                let word = crate::low32;
                self.row(tag::CONST, &[v.prim() as u32, word(bits), word(bits >> 32)])
            }
            TyData::Row(r) => {
                let row = self.row_id(r)?;
                self.row(tag::ROW_TY, &[row])
            }
            TyData::Context(r) => {
                let row = self.row_id(r)?;
                self.row(tag::CONTEXT, &[row])
            }
            // A monomorphized body's marker argument: a finished type.
            TyData::Canon(i) if i >= crate::CANON_MARKERS => self.row(tag::MARKER, &[i]),
            // A replay recording's variables, by number.
            TyData::Infer(v) if self.variables => self.row(tag::INFER, &[v.raw()]),
            TyData::Canon(i) if self.variables => self.row(tag::CANON, &[i]),
            // A cache entry holds finished types: inference variables are
            // solved before a body's facts are written, and the solver's
            // canonical variables live only in its memo keys.
            other @ (TyData::Infer(_) | TyData::Canon(_)) => {
                return Err(NotImplemented::bug(
                    Stage::ModuleFinish,
                    format!("a cache entry's type holds a variable: {other:?}"),
                ));
            }
        };
        self.ty_index.insert(t.0, row);
        Ok(row)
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

/// What a checked body has beside its TIR when a ported check stage gives
/// it (`crates/hd_tir/DESIGN.md` §4.13.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Beside {
    /// The row solved for a declaration that omits it.
    pub row: RowId,
    /// The implementations its calls take for the bounds of what they call.
    pub taken: Vec<ImplUse>,
    /// The sub-body of each of its crossing closures, and whether its marker
    /// is `Send` (`fn.crossing.global`).
    pub crossing: Vec<(u32, bool)>,
}

/// An implementation that a call of top-level statement `stmt`, 0 in a
/// function, takes for a bound: `impl_` of `trait_`, or `DefId::NONE` where
/// a bound or a trait value of the body gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImplUse {
    pub stmt: u32,
    pub trait_: DefId,
    pub impl_: DefId,
}

/// Reads what `write_beside` (`selfhost/src/types/wire.hd`) writes: the
/// tables, the row, each implementation, then each crossing closure; nothing
/// when there is none of them.
/// `None` when it is malformed. Cost: one visit of each part.
#[must_use]
pub fn read_beside(
    bytes: &[u8],
    pool: &InternPool,
    paths: &PathTable,
    syms: &ShardedInterner,
) -> Option<Beside> {
    if bytes.is_empty() {
        return Some(Beside {
            row: RowId::EMPTY,
            taken: Vec::new(),
            crossing: Vec::new(),
        });
    }
    let mut r = Reader::new(bytes);
    let t = Tables::read(&mut r, pool, paths, syms)?;
    let row = RowId(*t.rows.get(r.u32() as usize)?);
    let mut taken = Vec::new();
    for _ in 0..r.count() {
        let (stmt, trait_, impl_) = (r.u32(), r.u32(), r.u32());
        let impl_ = if impl_ == NONE {
            DefId::NONE
        } else {
            t.def(impl_)?
        };
        taken.push(ImplUse {
            stmt,
            trait_: t.def(trait_)?,
            impl_,
        });
    }
    let crossing = (0..r.count()).map(|_| (r.u32(), r.u8() != 0)).collect();
    (r.ok() && r.at_end()).then_some(Beside {
        row,
        taken,
        crossing,
    })
}

/// A blob's rows re-interned into this run.
#[derive(Default, Debug)]
pub struct Tables {
    pub paths: Vec<PathId>,
    pub syms: Vec<Symbol>,
    /// Type rows: a type, or a list for `LIST` rows.
    pub rows: Vec<u32>,
    /// Each row's tag, for a replay recording's tables only
    /// ([`Tables::read_variables`]): a type, a list and a row are numbered
    /// apart, so a replay tells them apart by tag. Empty otherwise.
    pub tags: Vec<u8>,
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
        Self::read_in(r, pool.types(), paths, syms, known, None, false)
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
        Self::read_in(r, pool.types(), paths, syms, known, Some(made), false)
    }

    /// Reads the tables of a replay recording
    /// ([`TableWriter::with_variables`]) into `types`, whose local pool
    /// takes the rows that hold a variable.
    pub fn read_variables(
        r: &mut Reader<'_>,
        types: Types<'_>,
        paths: &PathTable,
        syms: &ShardedInterner,
    ) -> Option<Tables> {
        Self::read_in(r, types, paths, syms, &[], None, true)
    }

    fn read_in(
        r: &mut Reader<'_>,
        pool: Types<'_>,
        paths: &PathTable,
        syms: &ShardedInterner,
        known: &[Ty],
        mut made: Option<&mut Vec<Ty>>,
        variables: bool,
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
            let tg = r.u8();
            let n = r.count();
            words.clear();
            words.extend((0..n).map(|_| r.u32()));
            let row = |i: usize| -> Option<u32> { t.rows.get(*words.get(i)? as usize).copied() };
            let def = |i: usize| -> Option<DefId> {
                Some(DefId::from_raw(t.paths.get(*words.get(i)? as usize)?.raw()))
            };
            let v = match tg {
                tag::PRIM => {
                    pool.intern_ty(&TyData::Prim(*Prim::ALL.get(*words.first()? as usize)?))
                        .0
                }
                tag::NEVER => Ty::NEVER.0,
                tag::POISON => Ty::POISON.0,
                tag::ADT => {
                    pool.intern_ty(&TyData::Adt(
                        match words.as_slice() {
                            [0, _, _] => AdtId::Declared(def(1)?),
                            [1, NONE, _] => AdtId::Sum,
                            [2, NONE, _] => AdtId::Product { rest: false },
                            [3, NONE, _] if !pool.list_items(TyList(row(2)?)).is_empty() => {
                                AdtId::Product { rest: true }
                            }
                            _ => return None,
                        },
                        TyList(row(2)?),
                    ))
                    .0
                }

                tag::OPAQUE => {
                    pool.intern_ty(&TyData::Opaque {
                        owner: def(0)?,
                        site: *words.get(1)?,
                        borrows: *words.get(4)? != 0,
                        args: TyList(row(2)?),
                        bound: Ty(row(3)?),
                    })
                    .0
                }
                tag::CLOSURE => {
                    pool.intern_ty(&TyData::Closure {
                        item: def(0)?,
                        sub: *words.get(1)?,
                        args: TyList(row(2)?),
                        sig: Ty(row(3)?),
                        captures: TyList(row(4)?),
                        writes: *words.get(5)? != 0,
                    })
                    .0
                }
                tag::PARAM => {
                    let index = u16::try_from(*words.get(1)?).ok()?;
                    pool.intern_ty(&TyData::Param(ParamRef {
                        owner: def(0)?,
                        index,
                    }))
                    .0
                }
                tag::CONST => {
                    let prim = *Prim::ALL.get(*words.first()? as usize)?;
                    let bits = u64::from(*words.get(1)?) | u64::from(*words.get(2)?) << 32;
                    let value = match prim {
                        Prim::String => ConstValue::Str(*t.paths.get(usize::try_from(bits).ok()?)?),
                        Prim::Char => ConstValue::Char(char::from_u32(u32::try_from(bits).ok()?)?),
                        Prim::F32 | Prim::F64 => return None,
                        prim => ConstValue::from_bits(prim, bits),
                    };
                    pool.intern_ty(&TyData::Const(value)).0
                }
                tag::REF | tag::REF_MUT | tag::CREF | tag::CREF_MUT => {
                    pool.reference(
                        Ty(row(0)?),
                        tg == tag::REF_MUT || tg == tag::CREF_MUT,
                        tg == tag::CREF || tg == tag::CREF_MUT,
                    )
                    .0
                }
                tag::FN => {
                    let deps = match words.get(4) {
                        Some(&n) => {
                            let rest = words.get(5..)?;
                            let (ins, outs) = rest.split_at_checked(n as usize)?;
                            if outs.is_empty() {
                                let open: Vec<bool> = ins.iter().map(|&x| x != 0).collect();
                                pool.fn_deps_open(&open)
                            } else {
                                pool.fn_deps(ins, outs)
                            }
                        }
                        None => FnDeps::NONE,
                    };
                    pool.intern_ty(&TyData::Fn {
                        params: TyList(row(0)?),
                        result: Ty(row(1)?),
                        row: RowId(row(2)?),
                        suspends: *words.get(3)? & 1 != 0,
                        inputs: Inputs::from_bits(*words.get(3)?),
                        deps,
                    })
                    .0
                }

                tag::TRAIT_VALUE => {
                    let mut bindings = Vec::new();
                    let mut i = 2;
                    while i + 1 < words.len() {
                        bindings.push((def(i)?, Ty(row(i + 1)?)));
                        i += 2;
                    }
                    pool.intern_ty(&TyData::TraitValue {
                        def: def(0)?,
                        args: TyList(row(1)?),
                        bindings,
                    })
                    .0
                }
                tag::ASSOC => {
                    pool.intern_ty(&TyData::Assoc {
                        assoc: def(0)?,
                        trait_: def(1)?,
                        self_ty: Ty(row(2)?),
                        args: TyList(row(3)?),
                    })
                    .0
                }
                tag::ROW => {
                    let n = *words.first()? as usize;
                    let keys: Option<Vec<Ty>> = (1..=n).map(|i| row(i).map(Ty)).collect();
                    let mut params = Vec::new();
                    let mut i = n + 1;
                    while i + 1 < words.len() {
                        params.push(RowParamRef {
                            owner: def(i)?,
                            index: u16::try_from(*words.get(i + 1)?).ok()?,
                        });
                        i += 2;
                    }
                    pool.row(&RowData {
                        keys: keys?,
                        params,
                    })
                    .0
                }
                tag::LIST => {
                    let items: Option<Vec<Ty>> = (0..words.len()).map(|i| row(i).map(Ty)).collect();
                    pool.list(&items?).0
                }
                tag::MARKER => {
                    let i = Some(*words.first()?).filter(|&i| i >= crate::CANON_MARKERS)?;
                    pool.intern_ty(&TyData::Canon(i)).0
                }
                tag::KNOWN => known.get(*words.first()? as usize)?.0,
                tag::INFER if variables => {
                    pool.intern_ty(&TyData::Infer(hd_base::InferVar::from_raw(*words.first()?)))
                        .0
                }
                tag::CANON if variables => {
                    let i = Some(*words.first()?).filter(|&i| i < crate::CANON_MARKERS)?;
                    pool.intern_ty(&TyData::Canon(i)).0
                }
                tag::ROW_TY => pool.intern_ty(&TyData::Row(RowId(row(0)?))).0,
                tag::CONTEXT => pool.intern_ty(&TyData::Context(RowId(row(0)?))).0,
                _ => return None,
            };
            t.rows.push(v);
            if let Some(made) = &mut made
                && !matches!(tg, tag::LIST | tag::ROW | tag::KNOWN)
            {
                made.push(Ty(v));
            }
            if variables {
                t.tags.push(tg);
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
    pub fn row(&self, row: u32) -> Option<RowId> {
        self.rows.get(row as usize).map(|&x| RowId(x))
    }
    #[must_use]
    pub fn sym(&self, row: u32) -> Option<Symbol> {
        self.syms.get(row as usize).copied()
    }
}

#[cfg(test)]
mod tests {
    use crate::AdtId;
    #[test]
    fn path_storage_ignores_unrelated_interned_state() {
        let pool = InternPool::new();
        let paths = PathTable::new();
        let syms = ShardedInterner::default();
        let root = paths.intern(PathId::NONE, PathKind::Package, "app");
        let mut capacity = None;
        for total in [1_000, 10_000] {
            for n in 0..total {
                paths.intern(PathId::NONE, PathKind::Package, &format!("other{n}"));
            }
            let mut writer = TableWriter::new(&pool, &paths, &syms);
            assert_eq!(writer.path(root), 0);
            let actual = (
                writer.path_index.capacity(),
                writer.path_rows.capacity(),
                writer.path_walk.capacity(),
            );
            if let Some(previous) = capacity {
                assert_eq!(actual, previous);
            }
            capacity = Some(actual);
            assert_eq!(writer.path(PathId::NONE), super::NONE);
        }
    }

    #[test]
    fn opaque_cache_rows_reintern_declaration_and_arguments() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let owner = paths.item("app", "values", "make");
        let bound = pool.intern_ty(&TyData::TraitValue {
            def: paths.item("app", "values", "View"),
            args: pool.list(&[Ty::I32]),
            bindings: vec![],
        });
        let opaque = pool.intern_ty(&TyData::Opaque {
            owner,
            site: 17,
            borrows: true,
            args: pool.list(&[Ty::I32, Ty::STRING]),
            bound,
        });
        let mut tables = TableWriter::new(&pool, &paths, &syms);
        let row = tables.ty(opaque).expect("opaque row");
        let mut bytes = Writer::default();
        tables.write(&mut bytes);
        let (other, other_paths, other_syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        other_paths.item("unrelated", "earlier", "Path");
        let decoded = Tables::read(
            &mut Reader::new(&bytes.bytes),
            &other,
            &other_paths,
            &other_syms,
        )
        .expect("tables");
        let decoded_ty = decoded.ty(row).expect("opaque type");
        let TyData::Opaque {
            owner: decoded_owner,
            site,
            borrows,
            args,
            bound: decoded_bound,
        } = other.get(decoded_ty)
        else {
            panic!("lost opaque identity");
        };
        assert_eq!(decoded_owner, other_paths.item("app", "values", "make"));
        assert_eq!(site, 17);
        assert!(borrows);
        assert_eq!(other.list_items(args), &[Ty::I32, Ty::STRING]);
        assert!(
            matches!(other.get(decoded_bound), TyData::TraitValue { def, .. } if def == other_paths.item("app", "values", "View"))
        );
        let mut rewritten = TableWriter::new(&other, &other_paths, &other_syms);
        assert_eq!(rewritten.ty(decoded_ty).expect("rewritten opaque"), row);
        let mut output = Writer::default();
        rewritten.write(&mut output);
        assert_eq!(output.bytes, bytes.bytes);
    }

    /// A type nested 20,000 deep through every kind of part the writer
    /// nests through writes on a test thread's stack, reads back to the
    /// same type, and writes again to the same bytes.
    #[test]
    fn a_type_nested_twenty_thousand_deep_round_trips() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let list = paths.item("app", "values", "Box");
        let view = paths.item("app", "values", "View");
        let item = paths.item("app", "values", "Item");
        let mut t = Ty::I32;
        for level in 0..20_000 {
            let data = match level % 8 {
                0 => TyData::Adt(AdtId::Declared(list), pool.list(&[t])),
                1 => TyData::Adt(AdtId::Product { rest: false }, pool.list(&[Ty::BOOL, t])),
                2 => TyData::sum(pool.list(&[Ty::STRING, t])),
                3 => TyData::Ref {
                    inner: t,
                    mutable: level % 16 == 3,
                    counted: false,
                },
                4 => TyData::Fn {
                    params: pool.list(&[t]),
                    result: Ty::BOOL,
                    row: crate::pool::RowId::EMPTY,
                    suspends: false,
                    inputs: crate::pool::Inputs::Fixed,
                    deps: crate::pool::FnDeps::NONE,
                },
                5 => TyData::TraitValue {
                    def: view,
                    args: pool.list(&[t]),
                    bindings: vec![],
                },
                6 => TyData::Assoc {
                    assoc: item,
                    trait_: view,
                    self_ty: t,
                    args: crate::pool::TyList::EMPTY,
                },
                _ => TyData::Opaque {
                    owner: view,
                    site: 3,
                    borrows: false,
                    args: pool.list(&[t]),
                    bound: Ty::BOOL,
                },
            };
            t = pool.intern_ty(&data);
        }
        let mut tables = TableWriter::new(&pool, &paths, &syms);
        let row = tables.ty(t).expect("deep row");
        let mut bytes = Writer::default();
        tables.write(&mut bytes);
        let decoded =
            Tables::read(&mut Reader::new(&bytes.bytes), &pool, &paths, &syms).expect("tables");
        assert_eq!(decoded.ty(row), Some(t));
        let mut again = TableWriter::new(&pool, &paths, &syms);
        assert_eq!(again.ty(t).expect("deep row again"), row);
        let mut output = Writer::default();
        again.write(&mut output);
        assert_eq!(output.bytes, bytes.bytes);
    }

    /// #2423: a type's rows take the same native stack at any depth. A
    /// cache entry's type 64 levels deep took 672 bytes of stack per level
    /// (arm64, release), so a checking thread's 96 KiB lost 43 of them.
    #[test]
    fn a_type_sixty_four_deep_writes_on_a_small_stack() {
        // cost: one thread, writing one type of 64 levels.
        std::thread::Builder::new()
            .stack_size(32 << 10)
            .spawn(|| {
                let (pool, paths, syms) = (
                    InternPool::new(),
                    PathTable::new(),
                    ShardedInterner::default(),
                );
                let list = paths.item("app", "values", "List");
                let mut t = Ty::I32;
                for _ in 0..64 {
                    t = pool.intern_ty(&TyData::Adt(AdtId::Declared(list), pool.list(&[t])));
                }
                let mut tables = TableWriter::new(&pool, &paths, &syms);
                let row = tables.ty(t).expect("row");
                assert_eq!(row, 128, "each level is one list row and one ADT row");
            })
            .expect("thread")
            .join()
            .expect("no stack overflow");
    }

    /// Two programs that talk tell each level of a nest once, whichever of
    /// them names it first, and one that missed a table refuses the next.
    #[test]
    fn a_talk_tells_each_level_of_a_nest_once() {
        let (paths, syms) = (PathTable::new(), ShardedInterner::default());
        for depth in [8u32, 64] {
            let pools = [InternPool::new(), InternPool::new()];
            let mut told = [super::Told::default(), super::Told::default()];
            let mut level = Ty::STRING;
            let mut rows = 0;
            for turn in 0..depth as usize {
                let (from, to) = (turn % 2, 1 - turn % 2);
                let pair = pools[from].list(&[level, Ty::STRING]);
                let t = pools[from].intern_ty(&TyData::Adt(AdtId::Product { rest: false }, pair));
                let mut tables = TableWriter::new(&pools[from], &paths, &syms).telling(&told[from]);
                let row = tables.ty(t).expect("row");
                rows += tables.ty_rows();
                let (bytes, made) = tables.finish();
                told[from].learn(&made);
                let mut r = Reader::new(&bytes);
                let read = Tables::read_told(&mut r, &pools[to], &paths, &syms, &mut told[to]);
                level = read.and_then(|t| t.ty(row)).expect("the reader's type");
                let mut late = super::Told::default();
                let missed = Tables::read_told(
                    &mut Reader::new(&bytes),
                    &pools[to],
                    &paths,
                    &syms,
                    &mut late,
                );
                assert_eq!(missed.is_none(), turn > 0);
            }
            // A level is at most its type, its list, and the two it names.
            assert!(rows <= 4 * depth as usize, "{rows} rows at depth {depth}");
            assert_eq!(told[0].types().len(), told[1].types().len());
            let len = told[0].types().len();
            told[0].forget(1);
            assert_eq!((told[0].types().len(), len), (1, depth as usize + 1));
        }
    }

    /// #3342: an entry keyed on a type names that type's parts by
    /// position (`TableWriter::knowing`). A nest's entries, one per level,
    /// each holding the level below, write one row each at any depth,
    /// where each wrote its whole type before: 2 rows a level, quadratic
    /// over the nest. Each reads back to the type it wrote.
    #[test]
    fn a_nest_named_by_its_known_parts_writes_a_row_per_entry() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        for depth in [8, 32] {
            let mut levels = vec![Ty::STRING];
            for i in 0..depth {
                let pair = pool.list(&[levels[i], Ty::STRING]);
                levels.push(pool.intern_ty(&TyData::Adt(AdtId::Product { rest: false }, pair)));
            }
            let mut rows = 0;
            for level in levels.windows(2) {
                let (part, t) = (level[0], level[1]);
                let known = super::with_parts(&pool, t);
                let mut tables = TableWriter::new(&pool, &paths, &syms).knowing(&known);
                let row = tables.ty(part).expect("row");
                rows += tables.ty_rows();
                let mut w = Writer::default();
                tables.write(&mut w);
                let mut r = Reader::new(&w.bytes);
                let read = Tables::read_knowing(&mut r, &pool, &paths, &syms, &known);
                assert_eq!(read.and_then(|t| t.ty(row)), Some(part), "depth {depth}");
            }
            assert_eq!(rows, depth, "one row per entry at depth {depth}");
        }
    }

    use super::{TableWriter, Tables};
    use crate::pool::{InternPool, ParamRef, RowData, Ty, TyData};
    use hd_base::PathId;
    use hd_base::wire::{Reader, Writer};
    use hd_intern::{PathKind, PathTable, ShardedInterner};

    /// A row of two trait keys, written after interning the traits in the
    /// given order: the bytes depend on content only.
    fn row_bytes(flip: bool) -> Vec<u8> {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let names = if flip {
            ["Tag", "Clock"]
        } else {
            ["Clock", "Tag"]
        };
        let keys: Vec<Ty> = names
            .iter()
            .map(|n| {
                pool.intern_ty(&TyData::TraitValue {
                    def: paths.item("app", "keys", n),
                    args: crate::pool::TyList::EMPTY,
                    bindings: vec![],
                })
            })
            .collect();
        let row = pool.row(&RowData {
            keys,
            params: vec![],
        });
        let mut w = TableWriter::new(&pool, &paths, &syms);
        w.row_id(row).expect("row");
        let mut out = Writer::default();
        w.write(&mut out);
        out.bytes
    }

    #[test]
    fn row_bytes_ignore_interning_order() {
        assert_eq!(row_bytes(false), row_bytes(true));
    }

    #[test]
    fn nested_rows_match_the_shared_adt_wire_format() {
        use crate::pool::{Inputs, RowParamRef, TyList};
        use hd_base::{DefId, PathId};
        use hd_intern::PathKind;

        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let point = paths.item("app", "geo", "Point");
        let bound = paths.item("app", "geo", "Bound");
        let member = |name| {
            DefId::from_raw(
                paths
                    .intern(PathId::from_raw(bound.raw()), PathKind::Member, name)
                    .raw(),
            )
        };
        let (zulu, alpha) = (member("Zulu"), member("Alpha"));
        let symbol = syms.intern("noteλ");
        let optional = pool.reference(Ty::I32, false, false);
        let adt = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(point),
            pool.list(&[optional, Ty::BOOL]),
        ));
        let row = pool.row(&RowData {
            keys: vec![Ty::BOOL, Ty::I32],
            params: vec![RowParamRef {
                owner: point,
                index: 2,
            }],
        });
        let result = pool.product(pool.list(&[Ty::I32]), Some(adt));
        let function = pool.intern_ty(&TyData::Fn {
            params: pool.list(&[adt, optional]),
            result,
            row,
            suspends: true,
            inputs: Inputs::Fixed,
            deps: crate::pool::FnDeps::NONE,
        });
        let trait_value = pool.intern_ty(&TyData::TraitValue {
            def: bound,
            args: TyList::EMPTY,
            bindings: vec![(zulu, Ty::BOOL), (alpha, optional)],
        });
        let mut tables = TableWriter::new(&pool, &paths, &syms);
        assert_eq!(tables.sym(symbol), 0);
        assert_eq!(tables.ty(adt).expect("adt"), 4);
        assert_eq!(tables.row_id(row).expect("row"), 5);
        assert_eq!(tables.ty(function).expect("function"), 9);
        assert_eq!(tables.ty(trait_value).expect("trait"), 11);
        let mut actual = Writer::default();
        tables.write(&mut actual);

        // Hand-specified format: path records, symbols, then tagged
        // length-prefixed type words. No in-run ID or flat storage offset is written.
        let mut expected = Writer::default();
        expected.u32(6);
        for (parent, kind, segment) in [
            (u32::MAX, 0, "app"),
            (0, 1, "geo"),
            (1, 2, "Point"),
            (1, 2, "Bound"),
            (3, 3, "Alpha"),
            (3, 3, "Zulu"),
        ] {
            expected.u32(parent);
            expected.u8(kind);
            expected.str(segment);
        }
        expected.u32(1);
        expected.str("noteλ");
        let rows: &[(u8, &[u32])] = &[
            (0, &[2]),                  // i32
            (21, &[0]),                 // &i32
            (0, &[11]),                 // bool
            (9, &[1, 2]),               // type list
            (28, &[0, 2, 3]),           // declared Point[&i32, bool]
            (14, &[2, 0, 2, 2, 2]),     // sorted keys and row parameter
            (9, &[0, 4]),               // product members: fixed i32, rest Point
            (28, &[3, u32::MAX, 6]),    // anonymous product with a rest
            (9, &[4, 1]),               // function inputs, after every part
            (8, &[8, 7, 5, 1]),         // suspending function
            (9, &[]),                   // empty trait arguments
            (12, &[3, 10, 4, 1, 5, 2]), // bindings sorted Alpha, Zulu
        ];
        expected.len_of(rows);
        for (tag, words) in rows {
            expected.u8(*tag);
            expected.len_of(words);
            for word in *words {
                expected.u32(*word);
            }
        }
        assert_eq!(actual.bytes, expected.bytes);

        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.item("other", "primed", "Different");
        syms2.intern("other");
        let mut reader = Reader::new(&actual.bytes);
        let decoded = Tables::read(&mut reader, &pool2, &paths2, &syms2).expect("tables");
        assert!(reader.ok() && reader.at_end());
        assert_eq!(syms2.resolve(decoded.sym(0).expect("symbol")), "noteλ");
        let TyData::Fn {
            row: decoded_row, ..
        } = pool2.get(decoded.ty(9).expect("function"))
        else {
            panic!("function row");
        };
        let mut rewritten = TableWriter::new(&pool2, &paths2, &syms2);
        rewritten.sym(decoded.sym(0).expect("symbol"));
        rewritten.ty(decoded.ty(4).expect("adt")).expect("adt");
        rewritten.row_id(decoded_row).expect("row");
        rewritten
            .ty(decoded.ty(9).expect("function"))
            .expect("function");
        rewritten.ty(decoded.ty(11).expect("trait")).expect("trait");
        let mut output = Writer::default();
        rewritten.write(&mut output);
        assert_eq!(
            output.bytes, actual.bytes,
            "fresh IDs retain the exact format"
        );
    }

    #[test]
    fn ordered_nested_unions_round_trip_through_wire_tables() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let inner = pool.intern_ty(&TyData::sum(pool.list(&[Ty::I32, Ty::STRING])));
        let outer = pool.intern_ty(&TyData::sum(pool.list(&[inner, Ty::BOOL, Ty::BOOL])));
        let mut tables = TableWriter::new(&pool, &paths, &syms);
        let row = tables.ty(outer).expect("union");
        let mut bytes = Writer::default();
        tables.write(&mut bytes);

        let other = InternPool::new();
        let mut reader = Reader::new(&bytes.bytes);
        let decoded = Tables::read(&mut reader, &other, &paths, &syms).expect("tables");
        let union = decoded.ty(row).expect("union row");
        assert!(reader.ok() && reader.at_end());
        let inner = other.intern_ty(&TyData::sum(other.list(&[Ty::I32, Ty::STRING])));
        let expected = other.intern_ty(&TyData::sum(other.list(&[inner, Ty::BOOL, Ty::BOOL])));
        assert_eq!(union, expected, "{:?}", other.get(union));
    }

    #[test]
    fn anonymous_product_and_sum_identities_round_trip_without_a_declaration() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let args = pool.list(&[Ty::I32, Ty::STRING]);
        let types = [
            pool.intern_ty(&TyData::sum(args)),
            pool.product(args, None),
            pool.product(pool.list(&[Ty::I32]), Some(Ty::STRING)),
        ];
        let mut writer = TableWriter::new(&pool, &paths, &syms);
        let rows: Vec<_> = types
            .iter()
            .map(|&t| writer.ty(t).expect("type row"))
            .collect();
        let mut bytes = Writer::default();
        writer.write(&mut bytes);
        let other = InternPool::new();
        let decoded =
            Tables::read(&mut Reader::new(&bytes.bytes), &other, &paths, &syms).expect("tables");
        let args = other.list(&[Ty::I32, Ty::STRING]);
        let expected = [
            other.intern_ty(&TyData::sum(args)),
            other.product(args, None),
            other.product(other.list(&[Ty::I32]), Some(Ty::STRING)),
        ];
        for (row, want) in rows.into_iter().zip(expected) {
            assert_eq!(decoded.ty(row), Some(want));
            assert_eq!(other.adt(want), None);
        }
        assert_ne!(expected[0], expected[1]);
        assert_ne!(expected[1], expected[2]);
    }

    #[test]
    fn retired_adt_and_tuple_wire_tags_are_rejected_instead_of_reinterpreted() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let t = pool.product(pool.list(&[Ty::I32]), None);
        for retired in [3, 4, 11] {
            let mut writer = TableWriter::new(&pool, &paths, &syms);
            let row = writer.ty(t).expect("product row");
            writer.ty_rows[row as usize].0 = retired;
            let mut bytes = Writer::default();
            writer.write(&mut bytes);
            assert!(
                Tables::read(
                    &mut Reader::new(&bytes.bytes),
                    &InternPool::new(),
                    &paths,
                    &syms
                )
                .is_none()
            );
        }
    }

    #[test]
    fn const_values_keep_their_identity_across_a_fresh_run() {
        use crate::pool::{ConstValue, Prim};
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let int = |prim, bits| ConstValue::Int { prim, bits };
        let values = [
            int(Prim::Usize, 4),
            int(Prim::U32, 4),
            int(Prim::I8, u64::MAX),
            int(Prim::U64, u64::MAX),
            ConstValue::Bool(true),
            ConstValue::Char('\u{1F600}'),
            ConstValue::Str(paths.intern(PathId::NONE, PathKind::Text, "a \"name\"")),
        ];
        let tys: Vec<Ty> = values
            .iter()
            .map(|v| pool.intern_ty(&TyData::Const(*v)))
            .collect();
        // The value and its declared type are the identity
        // (`types.generic.const.identity`).
        assert_eq!(tys[0], pool.intern_ty(&TyData::Const(int(Prim::Usize, 4))));
        assert_ne!(tys[0], tys[1]);
        let mut w = TableWriter::new(&pool, &paths, &syms);
        let rows: Vec<u32> = tys.iter().map(|t| w.ty(*t).expect("const")).collect();
        let mut out = Writer::default();
        w.write(&mut out);
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.intern(PathId::NONE, PathKind::Text, "an earlier text");
        let t =
            Tables::read(&mut Reader::new(&out.bytes), &pool2, &paths2, &syms2).expect("tables");
        let read: Vec<ConstValue> = rows
            .iter()
            .map(|r| match pool2.get(t.ty(*r).expect("row")) {
                TyData::Const(v) => v,
                other => panic!("not a const: {other:?}"),
            })
            .collect();
        assert_eq!(read[..6], values[..6]);
        let ConstValue::Str(s) = read[6] else {
            panic!("not a string: {:?}", read[6]);
        };
        assert_eq!(paths2.segment(s), "a \"name\"");
    }

    #[test]
    fn rows_survive_a_fresh_run() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let point = paths.item("app", "geo.shapes", "Point");
        let adt = pool.intern_ty(&TyData::Adt(AdtId::Declared(point), pool.list(&[Ty::I32])));
        let param = pool.intern_ty(&TyData::Param(ParamRef {
            owner: point,
            index: 1,
        }));
        let mut w = TableWriter::new(&pool, &paths, &syms);
        let (a, p) = (w.ty(adt).expect("adt"), w.ty(param).expect("param"));
        let mut out = Writer::default();
        w.write(&mut out);
        let (pool2, paths2, syms2) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        paths2.item("other", "x", "Y");
        let t =
            Tables::read(&mut Reader::new(&out.bytes), &pool2, &paths2, &syms2).expect("tables");
        let point2 = paths2.item("app", "geo.shapes", "Point");
        assert_eq!(
            pool2.get(t.ty(a).expect("a")),
            TyData::Adt(AdtId::Declared(point2), pool2.list(&[Ty::I32]))
        );
        assert_eq!(
            pool2.get(t.ty(p).expect("p")),
            TyData::Param(ParamRef {
                owner: point2,
                index: 1
            })
        );
    }

    #[test]
    fn function_type_dependencies_survive_a_fresh_run() {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let user = paths.item("app", "users", "User");
        let r = |p: &InternPool| {
            let adt = p.intern_ty(&TyData::Adt(AdtId::Declared(user), crate::TyList::EMPTY));
            p.reference(adt, false, false)
        };
        let pick = |p: &InternPool, r: Ty| {
            // fn(&'a User, &User, &'a User) -> &'a User, renamed.
            let deps = p.types().fn_deps(&[7, 9, 7], &[7]);
            p.intern_ty(&TyData::Fn {
                params: p.list(&[r, r, r]),
                result: r,
                row: crate::RowId::EMPTY,
                suspends: false,
                inputs: crate::Inputs::Fixed,
                deps,
            })
        };
        let f = pick(&pool, r(&pool));
        assert_eq!(pool.types().fn_ty_deps(f), Some((&[1, 2, 1][..], &[1][..])));
        let mut w = TableWriter::new(&pool, &paths, &syms);
        let at = w.ty(f).expect("function");
        let mut out = Writer::default();
        w.write(&mut out);
        let pool2 = InternPool::new();
        let t = Tables::read(&mut Reader::new(&out.bytes), &pool2, &paths, &syms).expect("tables");
        assert_eq!(t.ty(at), Some(pick(&pool2, r(&pool2))));
        // An input lifetime the result does not have is no part of the map.
        assert_eq!(
            pool.types().fn_deps(&[3, 3, 4], &[4]),
            pool.types().fn_deps(&[5, 6, 4], &[4])
        );
        // An open map, of a result with no reference slot, round-trips
        // (`fn.type.lifetime.result.param`).
        let open = |p: &InternPool, r: Ty| {
            let t = p.product(crate::TyList::EMPTY, None);
            p.intern_ty(&TyData::Fn {
                params: p.list(&[r, r]),
                result: t,
                row: crate::RowId::EMPTY,
                suspends: false,
                inputs: crate::Inputs::Fixed,
                deps: p.types().fn_deps_open(&[true, false]),
            })
        };
        let g = open(&pool, r(&pool));
        let mut w = TableWriter::new(&pool, &paths, &syms);
        let at = w.ty(g).expect("function");
        let mut out = Writer::default();
        w.write(&mut out);
        let pool3 = InternPool::new();
        let t = Tables::read(&mut Reader::new(&out.bytes), &pool3, &paths, &syms).expect("tables");
        assert_eq!(t.ty(at), Some(open(&pool3, r(&pool3))));
    }

    /// These are corrupt cache bytes, not malformed in-memory pool records.
    /// Floats have no const-generic value representation; unknown/retired tags
    /// must turn the table read into a cache miss.
    #[test]
    fn corrupt_const_kinds_and_unknown_tags_are_cache_misses() {
        use super::tag;
        use crate::{ConstValue, Prim};

        let pool = InternPool::new();
        let paths = PathTable::new();
        let syms = ShardedInterner::default();
        let table = |row_tag, words: &[u32]| {
            let mut w = Writer::default();
            w.u32(0); // no paths
            w.u32(0); // no symbols
            w.u32(1); // one type row
            w.u8(row_tag);
            w.len_of(words);
            for &word in words {
                w.u32(word);
            }
            w.bytes
        };
        // A valid neighboring const row proves the prefix and row framing.
        let good = table(tag::CONST, &[Prim::Bool as u32, 1, 0]);
        let decoded = Tables::read(&mut Reader::new(&good), &pool, &paths, &syms)
            .expect("valid bool const table");
        assert_eq!(
            decoded.ty(0).map(|t| pool.get(t)),
            Some(TyData::Const(ConstValue::Bool(true)))
        );
        for prim in [Prim::F32, Prim::F64] {
            let bytes = table(tag::CONST, &[prim as u32, 0, 0]);
            assert!(Tables::read(&mut Reader::new(&bytes), &pool, &paths, &syms).is_none());
        }
        for retired_or_unknown in [5, 7, 10, 17, 18, 19, 20, u8::MAX] {
            let bytes = table(retired_or_unknown, &[]);
            assert!(Tables::read(&mut Reader::new(&bytes), &pool, &paths, &syms).is_none());
        }
        // Truncation is a cache miss at every prefix of the valid small table.
        for end in 0..good.len() {
            assert!(Tables::read(&mut Reader::new(&good[..end]), &pool, &paths, &syms).is_none());
        }
    }
}
