//! Loads from data the program builds once and never changes (#3007).
//!
//! A call of a body of kind `Handle` (`annot.handle.constants`) returns
//! the same read-only counted reference every time: the body stores one
//! record in a cell of static data and returns `*T` to it, and nothing
//! may write through a `*T` (`types.mut.no-upgrade.v2`). A read through
//! that reference of a field the body built from a constant, an item's
//! function or a closure literal with no captures therefore always gives
//! that value. [`Statics::leaf`] finds it, so a caller reads the constant
//! itself, calls the item directly, or copies the closure's code in place
//! of a call through the field.
//!
//! A top-level binding only its statement stores is such data too: one
//! bound with `:=` (`expr.bind.one-name`), or with a plain `let` that no
//! statement or function of its module reassigns, which the checker's
//! init summary records (#3026). Nothing changes either in place
//! (`ref.place.writable.top-level`), so a read of its fields gives what
//! that store's record holds wherever it runs (`module.init.definite`).
//! This is LLVM `GlobalOpt`'s `processInternalGlobal`: a global whose
//! only store is its initializer's is marked `constant`, and a
//! stored-once value is forwarded to the loads the store dominates
//! (`forwardStoredOnceStore`). Where LLVM scans the global's uses, and
//! gives up on one it cannot read, hd reads the one reassignment form
//! the checker saw; and the init's store precedes every read by
//! `module.init.definite`, so the value reaches loads in any function,
//! where LLVM forwards only within the storing function.
//!
//! This is LLVM's folding of a load from a constant global's initializer
//! (`ConstantFoldLoadFromConstPtr`, which `GlobalOpt` and `SCCP` apply),
//! followed by its devirtualization of a call through the loaded function
//! pointer, which the inliner's CGSCC walk then revisits as a direct call.
//!
//! cost: per body, one pass over its instructions and locals
//! ([`Statics::new`]); each place resolves in at most [`MAX_LINKS`] links
//! of the caller and as many of the source; each source body is fetched
//! once per body that reads it, and indexed through its locals only
//! when a value resolves through one; a module's init body and the
//! values of its bindings are made once per run ([`stored_globals`]).

use std::sync::Arc;

use hd_base::{DefId, Hash128, HashMap};
use hd_tir::ir::{Body, Callee, LocalStores, Place, PlaceRoot, Proj, Ref, Tag, local_flags};
use hd_types::{InternPool, Prim, Ty, TyData, TyList};

use crate::inline::value_sets;

/// The built-once body of an item at its type arguments, with its hash
/// (`crate::inline::InlineEnv::once_body`).
pub type OnceBodies<'e> = &'e dyn Fn(DefId, TyList) -> Option<(Arc<Body>, Hash128)>;

/// The init body that stores a constant binding, by the binding
/// (`crate::inline::InlineEnv::constant_global`).
pub type ConstantGlobals<'e> = &'e dyn Fn(DefId) -> Option<Constant>;

/// A constant binding's source: its module's init body at its instance,
/// with its hash, and the value the binding's one store gives.
#[derive(Clone)]
pub struct Constant {
    pub body: Arc<Body>,
    pub hash: Hash128,
    pub value: u32,
}

/// The top-level bindings init body `body` stores once, whole, and
/// writes no other way: per binding, the value its store gives. One pass
/// over the body's instructions.
#[must_use]
pub fn stored_globals(body: &Body) -> HashMap<DefId, u32> {
    let mut stored: HashMap<DefId, Option<u32>> = HashMap::default();
    for i in 0..body.len() {
        charge();
        let write = match body.tags[i] {
            Tag::Store => true,
            Tag::Ref => body.data[i][1] & hd_tir::ir::ref_word::MUT != 0,
            Tag::Read => body.data[i][1] == hd_tir::ir::ReadMode::Move as u32,
            _ => false,
        };
        if !write {
            continue;
        }
        let Some(place) = body.decode_place(body.data[i][0]) else {
            continue;
        };
        let PlaceRoot::Global(def, _) = place.root else {
            continue;
        };
        let whole = body.tags[i] == Tag::Store && place.proj.is_empty();
        stored
            .entry(def)
            .and_modify(|v| *v = None)
            .or_insert(whole.then_some(body.data[i][1]));
    }
    stored
        .into_iter()
        .filter_map(|(def, v)| Some((def, v?)))
        .collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    /// Links followed and sources fetched on this thread, for the counted
    /// tests.
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn charge() {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + 1));
}

/// How many value links one resolution follows in a body: locals stored
/// once, same-value coercions and references to places. A longer chain
/// stays a load; the generator's handles need three.
const MAX_LINKS: u8 = 16;

/// What a read of built-once data always gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaf {
    /// A constant of a scalar type: its type and bits.
    Const { source: usize, ty: Ty, bits: u64 },
    /// An item's function value: the source's `ItemRef` row.
    Item { source: usize, row: u32 },
    /// A closure literal with no captures: the source and its sub-body.
    Code { source: usize, sub: u32 },
}

/// A body built-once data comes from, with its own per-local stores.
pub struct Source {
    pub body: Arc<Body>,
    pub hash: Hash128,
    /// The body's locals stored once ([`value_sets`]), indexed on the
    /// first resolution through a local.
    sets: std::cell::OnceCell<Vec<Option<u32>>>,
    /// The value of the record the body's result refers to.
    record: Option<u32>,
    /// Whether building the record runs no code a caller could see: the
    /// root calls nothing (a closure it builds runs only when called).
    pub inert: bool,
    /// Whether the body is a module's init, the source of constant
    /// bindings.
    binding: bool,
}

/// Resolution state for one caller body.
pub struct Statics<'e> {
    pool: &'e InternPool,
    once: OnceBodies<'e>,
    globals: ConstantGlobals<'e>,
    sets: Vec<Option<u32>>,
    pub sources: Vec<Source>,
    by_item: HashMap<(DefId, TyList), Option<usize>>,
    /// Per constant binding read: its source and stored value.
    by_global: HashMap<DefId, Option<(usize, u32)>>,
    /// Per init body, by its hash: its source, shared by its bindings.
    by_init: HashMap<Hash128, usize>,
}

impl<'e> Statics<'e> {
    /// Indexes `body`'s locals stored once ([`value_sets`]).
    #[must_use]
    pub fn new(
        pool: &'e InternPool,
        once: OnceBodies<'e>,
        globals: ConstantGlobals<'e>,
        body: &Body,
    ) -> Self {
        Self {
            pool,
            once,
            globals,
            sets: value_sets(body),
            sources: Vec::new(),
            by_item: HashMap::default(),
            by_global: HashMap::default(),
            by_init: HashMap::default(),
        }
    }

    /// What a read of `place` in `body` always gives, if the place lies in
    /// built-once data: a dereference of a built-once reference followed
    /// by fields only.
    pub fn leaf(&mut self, body: &Body, place: &Place) -> Option<Leaf> {
        let (source, value) = self.object(body, place.root, &place.proj, MAX_LINKS)?;
        match self.field_leaf(source, value)? {
            // A binding's number stays a read: the bounds prover relates a
            // list's length to the value that sized it, not to a constant
            // (`n := N; flags := [for _ in 0..n => true]` then `j < n`).
            Leaf::Const { .. } if self.sources[source].binding => None,
            leaf => Some(leaf),
        }
    }

    /// Indexes `body` again after a change to its rows, keeping the
    /// sources already fetched.
    pub fn refresh(&mut self, body: &Body) {
        self.sets = value_sets(body);
    }

    /// Per row of `body`, whether it is a call of a built-once body whose
    /// building runs no code a caller could see ([`Source::inert`]), which
    /// may go when nothing uses its result; and the sources it asked.
    pub fn inert_calls(&mut self, body: &Body) -> (Vec<bool>, Vec<usize>) {
        let mut inert = vec![false; body.len()];
        let mut asked = Vec::new();
        for (i, flag) in inert.iter_mut().enumerate() {
            if body.tags[i] != Tag::Call {
                continue;
            }
            let Some(Callee::Item { def, targs }) = body.callee(i) else {
                continue;
            };
            if let Some(source) = self.source(def, targs) {
                *flag = self.sources[source].inert;
                asked.push(source);
            }
        }
        hd_base::SliceSort::sort_stable(&mut asked[..]);
        asked.dedup();
        (inert, asked)
    }

    /// Whether reference `value` of `body` refers into built-once data,
    /// which nothing writes, so a loan on it never meets a write.
    pub fn built_once(&mut self, body: &Body, value: u32) -> bool {
        self.object(
            body,
            PlaceRoot::Value(Ref(value)),
            &[Proj::Deref],
            MAX_LINKS,
        )
        .is_some()
    }

    /// The source and value of the object `root` and `proj` name: a
    /// dereference of a built-once reference, then fields.
    fn object(
        &mut self,
        body: &Body,
        root: PlaceRoot,
        proj: &[Proj],
        links: u8,
    ) -> Option<(usize, u32)> {
        let links = links.checked_sub(1)?;
        charge();
        let v = match root {
            PlaceRoot::Value(Ref(v)) => v,
            PlaceRoot::Local(l) => self.sets.get(l.idx()).copied().flatten()?,
            // `G.f.g` of a constant binding: fields of the value its
            // store gives.
            PlaceRoot::Global(def, _) => {
                let (source, mut value) = self.global(def)?;
                for p in proj {
                    let Proj::Field(k) = *p else {
                        return None;
                    };
                    value = self.field(source, value, k)?;
                }
                return Some((source, value));
            }
            PlaceRoot::Ptr(_) => return None,
        };
        let i = Ref(v).as_inst()?.0 as usize;
        match body.tags.get(i)? {
            // `*(&p).rest` is `p.rest`.
            Tag::Ref if proj.first() == Some(&Proj::Deref) => {
                let mut inner = body.decode_place(body.data[i][0])?;
                inner.proj.extend_from_slice(&proj[1..]);
                self.object(body, inner.root, &inner.proj, links)
            }
            Tag::Read if body.local_read(i).is_some() => {
                let l = body.local_read(i)?;
                let value = self.sets.get(l.idx()).copied().flatten()?;
                self.object(body, PlaceRoot::Value(Ref(value)), proj, links)
            }
            Tag::Coerce if body.same_value_coercion(i) => {
                self.object(body, PlaceRoot::Value(Ref(body.data[i][0])), proj, links)
            }
            Tag::Call if proj.first() == Some(&Proj::Deref) => {
                let Some(Callee::Item { def, targs }) = body.callee(i) else {
                    return None;
                };
                let source = self.source(def, targs)?;
                let mut value = self.sources[source].record?;
                for p in &proj[1..] {
                    let Proj::Field(k) = *p else {
                        return None;
                    };
                    value = self.field(source, value, k)?;
                }
                Some((source, value))
            }
            _ => None,
        }
    }

    /// The source and stored value of constant binding `def`, fetched once;
    /// the bindings of one init body share its source.
    fn global(&mut self, def: DefId) -> Option<(usize, u32)> {
        if let Some(&known) = self.by_global.get(&def) {
            return known;
        }
        charge();
        let made = (self.globals)(def).map(|c| {
            let at = *self.by_init.entry(c.hash).or_insert_with(|| {
                self.sources.push(Source {
                    body: c.body,
                    hash: c.hash,
                    sets: std::cell::OnceCell::new(),
                    record: None,
                    inert: false,
                    binding: true,
                });
                self.sources.len() - 1
            });
            (at, c.value)
        });
        self.by_global.insert(def, made);
        made
    }

    /// The source of built-once item `def` at `targs`, fetched once.
    fn source(&mut self, def: DefId, targs: TyList) -> Option<usize> {
        if let Some(&known) = self.by_item.get(&(def, targs)) {
            return known;
        }
        charge();
        let made = (self.once)(def, targs).map(|(body, hash)| {
            let topo = hd_tir::ir::Topology::new(&body);
            let inert = !(0..body.len()).any(|i| {
                topo.sub[i] == 0
                    && matches!(
                        body.tags[i],
                        Tag::Call
                            | Tag::CallValue
                            | Tag::DefaultCall
                            | Tag::Intrinsic
                            | Tag::Await
                            | Tag::AwaitValue
                            | Tag::AwaitAll
                    )
            });
            let mut source = Source {
                body,
                hash,
                sets: std::cell::OnceCell::new(),
                record: None,
                inert,
                binding: false,
            };
            source.record = record_of(self.pool, &source);
            let at = self.sources.len();
            self.sources.push(source);
            at
        });
        self.by_item.insert((def, targs), made);
        made
    }

    /// Field `k` of the struct literal `value` of `source` stands for.
    fn field(&self, source: usize, value: u32, k: u32) -> Option<u32> {
        let s = &self.sources[source];
        let made = resolve(s, value)?;
        let i = Ref(made).as_inst()?.0 as usize;
        (s.body.tags[i] == Tag::NewStruct)
            .then(|| s.body.record(s.body.data[i][1]).get(k as usize).copied())
            .flatten()
    }

    /// What `value` of `source` is when it is a leaf ([`Leaf`]).
    fn field_leaf(&self, source: usize, value: u32) -> Option<Leaf> {
        let s = &self.sources[source];
        let made = resolve(s, value)?;
        let Some(i) = Ref(made).as_inst() else {
            let (ty, bits) = *s.body.consts.get((made & !Ref::CONST_BIT) as usize)?;
            return scalar(self.pool, ty).then_some(Leaf::Const { source, ty, bits });
        };
        let i = i.0 as usize;
        match s.body.tags[i] {
            Tag::ItemRef => Some(Leaf::Item {
                source,
                row: hd_tir::ir::u32_of(i),
            }),
            // A closure with no captures and no instance arguments of its
            // own: its code is the whole of its value.
            Tag::Closure
                if !s.body.is_instantiation(i)
                    && s.body.record(s.body.data[i][1]).get(1) == Some(&0) =>
            {
                Some(Leaf::Code {
                    source,
                    sub: s.body.data[i][0],
                })
            }
            _ => None,
        }
    }
}

/// The value `value` of `s` stands for: through locals stored once and
/// same-value coercions, at most [`MAX_LINKS`] links.
fn resolve(s: &Source, mut value: u32) -> Option<u32> {
    for _ in 0..MAX_LINKS {
        charge();
        let Some(i) = Ref(value).as_inst() else {
            return Some(value);
        };
        let i = i.0 as usize;
        value = if let Some(l) = s.body.local_read(i) {
            let sets = s.sets.get_or_init(|| value_sets(&s.body));
            sets.get(l.idx()).copied().flatten()?
        } else if s.body.same_value_coercion(i) {
            s.body.data[i][0]
        } else {
            return Some(value);
        };
    }
    None
}

/// The record a built-once body returns a reference to: its root's
/// value is a read-only counted reference (`*T`) to a local it stores
/// once, whole, and only ever lends read-only, so the record never
/// changes. The value the store gives it.
fn record_of(pool: &InternPool, s: &Source) -> Option<u32> {
    let b = &s.body;
    let root = *b.sub_root.first()? as usize;
    if b.tags.get(root) != Some(&Tag::Block) {
        return None;
    }
    let tail = resolve(s, b.data[root][1])?;
    let r = Ref(tail).as_inst()?.0 as usize;
    if b.tags[r] != Tag::Ref || !read_only(pool, b.ty[r]) {
        return None;
    }
    let place = b.decode_place(b.data[r][0])?;
    let (PlaceRoot::Local(l), true) = (place.root, place.proj.is_empty()) else {
        return None;
    };
    if b.local_flags[l.idx()] & local_flags::PARAM != 0 {
        return None;
    }
    // Every other reference to the local is read-only too.
    let lent_mutably = (0..b.len()).any(|i| {
        b.tags[i] == Tag::Ref
            && b.local_in_place(b.data[i][0]) == Some(l)
            && !read_only(pool, b.ty[i])
    });
    if lent_mutably {
        return None;
    }
    LocalStores::new(b).unique(l.idx())
}

/// Whether `ty` is a reference no write goes through: `*T` or `&T`.
fn read_only(pool: &InternPool, ty: Ty) -> bool {
    matches!(pool.get(ty), TyData::Ref { mutable: false, .. })
}

/// Whether a constant of `ty` is the whole of its value: a number, a
/// `bool` or a `char`, which a caller may hold as its own constant.
fn scalar(pool: &InternPool, ty: Ty) -> bool {
    matches!(pool.get(ty), TyData::Prim(p) if p != Prim::String)
}
