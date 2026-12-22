//! The dev link's object cache (#3342): each function's [`Object`], and
//! what the per-function steps leave of the function besides, kept from
//! one link to the next and reused while the function's input is
//! unchanged, as Cranelift's incremental cache
//! (`cranelift_codegen::incremental_cache`) reuses a function's compiled
//! code under a key of its IR and the ISA's settings, its relocations
//! naming other functions by name.
//!
//! A function's key ([`Cache::start`]) holds:
//! - the link's settings: the store's fingerprint, the runtimes, and the
//!   whole-program choices the per-function steps read (cancellation, the
//!   acyclic releases, the masks);
//! - its input: for a stored unit's body, which the link starts from,
//!   what the unit's emission read, its key and the answers
//!   ([`Module::unit_emissions`]), a suspending instance's parts with it,
//!   and the data the body names, by content; for a body the link built,
//!   or rewrote with a whole-program step (an init, a folded binding's
//!   read, a masked glue: [`Module::link_touched`]), its code, each name
//!   in it by content, as the release memo keys a function
//!   ([`super::memo`]). A folded read is keyed by the code the fold left,
//!   not by the init behind the binding: the fold reads every writer of
//!   the binding, so the code is the narrower key;
//! - its marks (`@cold`, `@inline(.Never)`), which its callers' steps
//!   read;
//! - each callee's key, and each vtable's content: the steps read a
//!   callee's signature (wide lowering, tail calls) and copy a leaf's
//!   body, so the key is a Merkle hash over the call graph, each strongly
//!   connected component hashed as one.
//!
//! An entry holds the object, its symbols, globals, signatures, data and
//! vtables named by content, as a stored unit names them; the function's
//! signature and data as the steps leave them; and its leaf and forward
//! ([`Known`]) for its callers' inlining. A hit's function gets those
//! before the per-function steps, and loses its code, so they pass it by.
//!
//! The entries of one program's link lie in one store entry, a pack, as
//! rustc's on-disk query cache keeps a session's results in one file with
//! an index by key (`OnDiskCache`): a lookup is a probe of that index,
//! not a read of the store, which costs an entry's location and its
//! frame. Each link writes the pack again with this link's entries, a
//! hit's bytes copied as they were. The pack's key names the program,
//! not its content, so the reader checks each entry's key against the
//! function's: a stale pack costs misses, never a wrong object.
//!
//! Where hd differs from Cranelift: Cranelift keys a function on its own
//! IR, as its code reads no other function; hd's link copies a leaf into
//! its callers and lowers a call by its callee's signature, so the key
//! holds the callees' keys too. A build that verifies its cache hits
//! ([`crate::UnitStore::verify`]) makes every object again and compares
//! each stored entry with it, as rustc's `-Z incremental-verify-ich`
//! does: a stale entry fails the link.
//!
//! A function the per-function steps make (a bulk memory helper) has no
//! key and is made each link.
//!
//! Cost per link: the keys take one pass over the functions and their
//! callee edges, O(F + E) (Tarjan's algorithm on an explicit stack), and
//! hash each body keyed by its code once, O(its length); the pack is read
//! once and written once, O(its size); a hit costs its entry's size to
//! decode, and a miss its steps and its entry's size to write.

use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap, NotImplemented, SliceSort as _, StableHasher, Stage, StageResult};
use hd_layout::Val;

use super::memo::{Idents, Local, sym_content};
use super::object::{Kind, Object, Pos, Reloc};
use super::wire::{In, Out, Wire, put_func};
use super::{
    DataAddr, Edge, Func, Global, Ins, LOCAL, Leaf, Module, Remap, Sym, SymId, Symbols, remapped,
};
use crate::work::{ObjectRead, forgets};

/// The version of the pack's and the entries' form: a pack of another is
/// empty.
const VERSION: u32 = 1;

/// What a function's callers read of it when they inline
/// ([`Module::inline_leaves`]): its body as a leaf, and a forwarder's last
/// callee.
#[derive(Clone, Default)]
pub(super) struct Known {
    pub(super) leaf: Option<Leaf>,
    pub(super) forward: Option<SymId>,
}

/// A function taken from the pack: what the per-function steps leave of
/// it but its code, its object, and what its callers read of it.
struct Hit {
    params: Vec<Val>,
    results: Vec<Val>,
    data_refs: Vec<DataAddr>,
    /// Its object, until the link takes it ([`Cache::take_object`]).
    object: Option<Object>,
    known: Known,
}

/// The pack the last link of the program left: its bytes, and where each
/// entry lies in them, by key.
#[derive(Default)]
struct Pack {
    bytes: Vec<u8>,
    at: HashMap<Hash128, (usize, usize)>,
}

impl Pack {
    /// The pack in `bytes`; empty when it is of another version or torn.
    fn read(bytes: Vec<u8>) -> Self {
        let mut r = Reader::new(&bytes);
        if r.u32() != VERSION {
            return Self::default();
        }
        let n = r.count();
        let mut index = Vec::with_capacity(n);
        for _ in 0..n {
            index.push((r.hash(), r.u32() as usize, r.u32() as usize));
        }
        let start = r.pos();
        let ends = index.iter().all(|&(_, from, len)| {
            start
                .checked_add(from)
                .and_then(|at| at.checked_add(len))
                .is_some_and(|end| end <= bytes.len())
        });
        if !r.ok() || !ends {
            return Self::default();
        }
        let at = (index.into_iter())
            .map(|(key, from, len)| (key, (start + from, len)))
            .collect();
        Self { bytes, at }
    }

    fn entry(&self, key: Hash128) -> Option<&[u8]> {
        let &(from, len) = self.at.get(&key)?;
        self.bytes.get(from..from + len)
    }
}

/// One link's object cache.
pub(super) struct Cache<'a> {
    store: &'a dyn crate::UnitStore,
    idents: Idents,
    /// The pack's key: the program's, by its settings and exports.
    pack_key: Hash128,
    pack: Pack,
    /// Each function's key, by symbol.
    keys: Vec<Option<Hash128>>,
    hits: Vec<Option<Box<Hit>>>,
    /// Whether the link makes every object again and compares each with
    /// its entry ([`crate::UnitStore::verify`]).
    verify: bool,
}

fn sym_id(k: usize) -> SymId {
    // ruled out: the symbol table numbers each function with a `u32`.
    SymId(u32::try_from(k).expect("symbol"))
}

fn offset(n: usize) -> u32 {
    // ruled out: the store keeps no entry of 4 GiB.
    u32::try_from(n).expect("pack offset")
}

/// The link's settings that the per-function steps read.
fn settings(m: &Module, store: &dyn crate::UnitStore, original: &crate::Runtime) -> Hash128 {
    let mut h = StableHasher::new("dev-objects");
    h.u32(VERSION);
    if forgets(ObjectRead::Settings) {
        return h.finish();
    }
    h.hash(store.fingerprint());
    h.str(&format!("{:?}", m.runtime));
    h.str(&format!("{original:?}"));
    h.str(&format!("{:?}", m.masks));
    for flag in [
        m.cancellable,
        m.acyclic,
        m.fixed_allocations,
        m.wakers,
        m.idle,
        m.threads,
        m.counts_lowered,
    ] {
        h.u8(u8::from(flag));
    }
    // The retains a call goes to directly, when defined
    // ([`Module::call_retains_directly`]).
    for key in [m.runtime.retain_known, m.runtime.retain] {
        let defined = (m.symbols.find(&Sym::Inst(key)))
            .is_some_and(|id| m.funcs.get(id.idx()).is_some_and(Option::is_some));
        h.u8(u8::from(defined));
    }
    h.finish()
}

/// The pack's key: the program's, by its identity across runs
/// ([`crate::UnitStore::program`]), the store's fingerprint and the link's
/// exports. Keyed by the exports alone, every `main` program shared one
/// pack, and two that alternated in a store replaced each other's, so
/// each warm link lost its hits (#3342). `None` when an export has no
/// content.
fn pack_key(m: &Module, store: &dyn crate::UnitStore) -> Option<Hash128> {
    let mut h = StableHasher::new("dev-object-pack");
    h.u32(VERSION);
    h.hash(store.program());
    h.hash(store.fingerprint());
    for (name, id) in &m.exports {
        h.str(name);
        h.hash(sym_content(&m.symbols.get(*id))?);
    }
    Some(h.finish())
}

/// What a caller's steps read of function `s` by its symbol: whether it
/// is `@cold` or `@inline(.Never)`.
fn marks(m: &Module, s: &Sym) -> u8 {
    match s {
        Sym::Inst(key) => {
            u8::from(m.cold_insts.contains(key)) | u8::from(m.never_insts.contains(key)) << 1
        }
        _ => 0,
    }
}

/// Function `id`'s code, each name in it by content, as the release memo
/// keys a function; `None` when a name has no content.
fn content(symbols: &Symbols, idents: &Idents, id: SymId, f: &Func) -> Option<Hash128> {
    let mut l = Local::default();
    let g = l.func(f);
    let mut o = Out::default();
    o.w.hash(sym_content(&symbols.get(id))?);
    put_func(&g, &mut o);
    for s in l.syms() {
        o.w.hash(sym_content(&symbols.get(*s))?);
    }
    l.tables(symbols, idents, &mut o)?;
    crate::work::object_keys(f.body.len());
    let mut h = StableHasher::default();
    h.bytes(&o.w.bytes);
    (!o.unstorable && !l.unstorable() && o.tys.is_empty()).then(|| h.finish())
}

/// The strongly connected components of the graph `edges` gives over
/// `0..n`, each a callee's before its callers', by Tarjan's algorithm on
/// an explicit stack. Cost: O(n + edges).
fn components(n: usize, edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const NONE: usize = usize::MAX;
    let (mut index, mut low) = (vec![NONE; n], vec![0; n]);
    let mut on = vec![false; n];
    let (mut stack, mut calls, mut out) = (Vec::new(), Vec::<(usize, usize)>::new(), Vec::new());
    let mut next = 0;
    for root in 0..n {
        if index[root] != NONE {
            continue;
        }
        let mut enter = Some(root);
        loop {
            if let Some(v) = enter.take() {
                (index[v], low[v], on[v]) = (next, next, true);
                next += 1;
                stack.push(v);
                calls.push((v, 0));
            }
            let Some(&mut (v, ref mut at)) = calls.last_mut() else {
                break;
            };
            if let Some(&w) = edges[v].get(*at) {
                *at += 1;
                if index[w] == NONE {
                    enter = Some(w);
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(u, _)) = calls.last() {
                low[u] = low[u].min(low[v]);
            }
            if low[v] == index[v] {
                let mut component = Vec::new();
                while let Some(w) = stack.pop() {
                    on[w] = false;
                    component.push(w);
                    if w == v {
                        break;
                    }
                }
                out.push(component);
            }
        }
    }
    out
}

impl<'a> Cache<'a> {
    /// The cache over `m`'s functions as the per-function steps start:
    /// each one's key, and its entry when the program's pack has one. In
    /// a build that verifies its hits, no entry is used: each is compared
    /// with the link's own. `None` when the program has no pack key.
    pub(super) fn start(
        m: &Module,
        store: &'a dyn crate::UnitStore,
        original: &crate::Runtime,
    ) -> Option<Self> {
        let pack_key = pack_key(m, store)?;
        let settings = settings(m, store, original);
        let idents = Idents::new(m);
        let symbols = &m.symbols;
        let n = m.funcs.len();
        let mut touched = vec![false; n];
        if !forgets(ObjectRead::Rewritten) {
            for &k in &m.link_touched {
                if let Some(t) = touched.get_mut(k) {
                    *t = true;
                }
            }
        }
        // Each function's input: its unit's key and the data it names, or
        // its code.
        let input: Vec<Option<Hash128>> = (0..n)
            .map(|k| {
                let f = m.funcs[k].as_ref()?;
                let sym = symbols.get(sym_id(k));
                // A suspending instance's parts are its unit's too.
                let unit = match &*sym {
                    Sym::Inst(key) | Sym::Part(key, _) if !touched[k] => {
                        m.unit_emissions.get(key).copied()
                    }
                    _ => None,
                };
                let mut h = StableHasher::default();
                h.u8(marks(m, &sym));
                if let Sym::Part(_, part) = &*sym {
                    h.u8(1 + *part as u8);
                }
                drop(sym);
                if let Some(unit) = unit {
                    h.u8(0);
                    if !forgets(ObjectRead::Unit) {
                        h.hash(unit);
                    }
                    if !forgets(ObjectRead::Data) {
                        for at in &f.data_refs {
                            h.hash(idents.addr_name(*at));
                            h.u32(at.offset);
                        }
                    }
                    crate::work::object_keys(1);
                } else {
                    h.u8(1);
                    h.hash(content(symbols, &idents, sym_id(k), f)?);
                }
                Some(h.finish())
            })
            .collect();
        // The call graph over the defined functions.
        let defined = |c: SymId| m.funcs.get(c.idx()).is_some_and(Option::is_some);
        let edges: Vec<Vec<usize>> = (m.funcs.iter())
            .map(|f| {
                f.iter()
                    .flat_map(|f| &f.callees)
                    .filter_map(|e| match e {
                        Edge::Function(c) if defined(*c) => Some(c.idx()),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        let mut keys: Vec<Option<Hash128>> = vec![None; n];
        let mut component_of = vec![usize::MAX; n];
        let mut named: HashMap<SymId, Option<Hash128>> = HashMap::default();
        let mut parts: Vec<u8> = Vec::new();
        for (c, members) in components(n, &edges).into_iter().enumerate() {
            for &v in &members {
                component_of[v] = c;
            }
            // Each member's input and what it reads of its callees, whose
            // own inputs hold their marks.
            let own: Option<Vec<Hash128>> = (members.iter())
                .map(|&v| {
                    let f = m.funcs[v].as_ref()?;
                    parts.clear();
                    parts.extend_from_slice(&input[v]?.0.to_le_bytes());
                    crate::work::object_keys(f.callees.len());
                    for e in &f.callees {
                        let part = match *e {
                            Edge::Function(s) if defined(s) => {
                                let w = s.idx();
                                if component_of[w] == c {
                                    input[w]
                                } else {
                                    keys[w]
                                }?
                            }
                            Edge::Function(s) => {
                                (*named
                                    .entry(s)
                                    .or_insert_with(|| sym_content(&symbols.get(s))))?
                            }
                            Edge::VTable(k) => idents.vtable_name(k)?,
                        };
                        if !forgets(ObjectRead::Callees) {
                            parts.extend_from_slice(&part.0.to_le_bytes());
                        }
                    }
                    let mut h = StableHasher::default();
                    h.bytes(&parts);
                    Some(h.finish())
                })
                .collect();
            let Some(own) = own else { continue };
            let single = members.len() == 1 && !edges[members[0]].contains(&members[0]);
            let mut whole = StableHasher::new("object-key");
            whole.hash(settings);
            if !single {
                let mut sorted = own.clone();
                sorted.sort_stable();
                for h in sorted {
                    whole.hash(h);
                }
            }
            for (&v, h) in members.iter().zip(own) {
                let mut k = whole.clone();
                k.hash(h);
                keys[v] = Some(k.finish());
            }
        }
        let pack = store
            .finished(pack_key)
            .map_or_else(Pack::default, Pack::read);
        let verify = store.verify();
        let mut hits: Vec<Option<Box<Hit>>> = (0..n).map(|_| None).collect();
        if !verify {
            for k in 0..n {
                if let Some(key) = keys[k]
                    && m.funcs[k].as_ref().is_some_and(|f| f.raw.is_none())
                    && let Some(entry) = pack.entry(key)
                {
                    hits[k] = read(entry, symbols, &idents).map(Box::new);
                }
            }
        }
        Some(Self {
            store,
            idents,
            pack_key,
            pack,
            keys,
            hits,
            verify,
        })
    }

    /// Gives each hit's function, as the link starts the per-function
    /// steps on it, what they would leave of it but its code: its
    /// signature, its data and the callees its object names. Its code
    /// goes, so the steps pass it by; a step changes no other field of a
    /// function. Gives which are hits.
    pub(super) fn install(&mut self, funcs: &mut [Option<Func>]) -> Vec<bool> {
        let mut done = vec![false; funcs.len()];
        for (k, hit) in self.hits.iter_mut().enumerate() {
            let (Some(hit), Some(Some(f))) = (hit, funcs.get_mut(k)) else {
                continue;
            };
            let Some(o) = &hit.object else { continue };
            f.body = Vec::new();
            f.labels = Vec::new();
            f.locals = Vec::new();
            f.params = std::mem::take(&mut hit.params);
            f.results = std::mem::take(&mut hit.results);
            f.data_refs = std::mem::take(&mut hit.data_refs);
            f.callees = (o.relocs.iter())
                .filter_map(|r| match r.kind {
                    Kind::Call { to, .. }
                    | Kind::Glue { to, .. }
                    | Kind::TableSlot { to, .. }
                    | Kind::Descriptor { to, .. } => Some(Edge::Function(to)),
                    Kind::VTable(k) => Some(Edge::VTable(k)),
                    _ => None,
                })
                .chain(o.drains.iter().map(|&s| Edge::Function(s)))
                .collect();
            done[k] = true;
        }
        done
    }

    /// What function `k`'s callers read of it, when it is a hit.
    pub(super) fn known(&self, k: usize) -> Option<&Known> {
        Some(&self.hits.get(k)?.as_ref()?.known)
    }

    /// Function `k`'s object, when it is a hit.
    pub(super) fn take_object(&mut self, k: usize) -> Option<Object> {
        self.hits.get_mut(k)?.as_mut()?.object.take()
    }

    /// Writes the program's pack again with the entry of each function
    /// the link keyed: a hit's as it was, a miss's from its object and
    /// what its callers read of it (`leaves`, `forwards`). In a build that
    /// verifies its hits, a stored entry must equal the link's own. Then
    /// reports what the link made and reused.
    pub(super) fn finish(
        self,
        m: &Module,
        objects: &[Option<Object>],
        (leaves, forwards): (&HashMap<SymId, Leaf>, &HashMap<SymId, SymId>),
    ) -> StageResult<()> {
        let (mut made, mut reused) = (Vec::new(), 0);
        let (mut index, mut entries) = (Vec::new(), Vec::new());
        for (k, (f, o)) in m.funcs.iter().zip(objects).enumerate() {
            let (Some(f), Some(o)) = (f, o) else { continue };
            if f.raw.is_some() {
                continue;
            }
            let key = self.keys.get(k).copied().flatten();
            let old = key.and_then(|key| self.pack.entry(key));
            if self.hits.get(k).is_some_and(Option::is_some) {
                reused += 1;
                if let (Some(key), Some(old)) = (key, old) {
                    index.push((key, entries.len(), old.len()));
                    entries.extend_from_slice(old);
                }
                continue;
            }
            made.push(f.name.clone());
            let Some(key) = key else { continue };
            let id = sym_id(k);
            let known = Known {
                leaf: leaves.get(&id).cloned(),
                forward: forwards.get(&id).copied(),
            };
            let Some(bytes) = write(&m.symbols, &self.idents, f, o, &known) else {
                continue;
            };
            if self.verify
                && let Some(old) = old
                && old != bytes.as_slice()
            {
                return Err(NotImplemented::bug(
                    Stage::Link,
                    format!(
                        "the stored object of {} differs from its link again: its key leaves \
                         out an input the link reads",
                        f.name
                    ),
                ));
            }
            index.push((key, entries.len(), bytes.len()));
            entries.extend_from_slice(&bytes);
        }
        // The same entries as the pack holds: nothing to write.
        if made.is_empty() && index.len() == self.pack.at.len() {
            index.clear();
        }
        if !index.is_empty() {
            let mut w = hd_base::wire::Writer::default();
            w.u32(VERSION);
            w.len_of(&index);
            for &(key, at, len) in &index {
                w.hash(key);
                w.u32(offset(at));
                w.u32(offset(len));
            }
            w.bytes.extend_from_slice(&entries);
            self.store.put_object_pack(self.pack_key, &w.bytes);
        }
        drop(hd_base::trace::span("phase", || {
            format!("link: objects made {}, reused {reused}", made.len())
        }));
        self.store.report_objects(made, reused);
        Ok(())
    }
}

/// The entry of function `f` with object `o`: its tables, then its
/// signature and data, the object, and what callers read of it, which
/// name the tables by local number. `None` when it names a symbol
/// without content.
fn write(
    symbols: &Symbols,
    idents: &Idents,
    f: &Func,
    o: &Object,
    known: &Known,
) -> Option<Vec<u8>> {
    let mut l = Local::default();
    let mut out = Out::default();
    f.params.put(&mut out);
    f.results.put(&mut out);
    let data_refs: Vec<DataAddr> = f.data_refs.iter().map(|at| l.addr(*at)).collect();
    data_refs.put(&mut out);
    out.w.blob(&o.bytes);
    let relocs: Vec<Reloc> = (o.relocs.iter())
        .map(|r| Reloc {
            at: r.at,
            kind: l.reloc(r.kind),
        })
        .collect();
    relocs.put(&mut out);
    o.rows.put(&mut out);
    let drains: Vec<SymId> = o.drains.iter().map(|s| l.sym(*s)).collect();
    drains.put(&mut out);
    let leaf = known.leaf.as_ref().map(|(body, refs, _)| {
        let mut body = body.clone();
        for i in &mut body {
            l.ins(i);
        }
        let refs: Vec<DataAddr> = refs.iter().map(|at| l.addr(*at)).collect();
        (body, refs)
    });
    leaf.put(&mut out);
    known.forward.map(|s| l.sym(s)).put(&mut out);
    let mut t = Out::default();
    let syms: Vec<Sym> = l.syms().iter().map(|s| symbols.get(*s).clone()).collect();
    syms.put(&mut t);
    l.tables(symbols, idents, &mut t)?;
    if l.unstorable() || out.unstorable || t.unstorable || !out.tys.is_empty() || !t.tys.is_empty()
    {
        return None;
    }
    let mut bytes = t.w.bytes;
    bytes.extend_from_slice(&out.w.bytes);
    Some(bytes)
}

/// Entry `bytes` in the link's numbers, interning its symbols, globals
/// and signatures; `None` when it is torn or names data or a vtable the
/// link lacks.
fn read(bytes: &[u8], symbols: &Symbols, idents: &Idents) -> Option<Hit> {
    let i = &mut In {
        r: Reader::new(bytes),
        tys: &[],
    };
    let syms: Vec<Sym> = Wire::get(i)?;
    let globals: Vec<Global> = Wire::get(i)?;
    let signatures: Vec<(Vec<Val>, Vec<Val>)> = Wire::get(i)?;
    let data: Vec<Hash128> = Wire::get(i)?;
    let vtables: Vec<Hash128> = Wire::get(i)?;
    let params: Vec<Val> = Wire::get(i)?;
    let results: Vec<Val> = Wire::get(i)?;
    let data_refs: Vec<DataAddr> = Wire::get(i)?;
    let code = i.r.blob().to_vec();
    let relocs: Vec<Reloc> = Wire::get(i)?;
    let rows: Vec<(Pos, u32)> = Wire::get(i)?;
    let drains: Vec<SymId> = Wire::get(i)?;
    let leaf: Option<(Vec<Ins>, Vec<DataAddr>)> = Wire::get(i)?;
    let forward: Option<SymId> = Wire::get(i)?;
    if !i.r.ok() || !i.r.at_end() {
        return None;
    }
    let data = (data.iter())
        .map(|h| idents.data_named(*h))
        .collect::<Option<_>>()?;
    let vtables = (vtables.iter())
        .map(|h| idents.vtable_named(*h))
        .collect::<Option<_>>()?;
    let r = Remap {
        syms: syms.into_iter().map(|s| symbols.intern(s)).collect(),
        globals: globals
            .into_iter()
            .map(|g| symbols.intern_global(g))
            .collect(),
        signatures: (signatures.into_iter())
            .map(|(p, r)| symbols.intern_signature(p, r))
            .collect(),
        data,
        vtables,
    };
    let relocs = (relocs.into_iter())
        .map(|x| Reloc {
            at: x.at,
            kind: kind(&r, x.kind),
        })
        .collect();
    let leaf = leaf.map(|(mut body, refs)| {
        for i in &mut body {
            r.ins(i);
        }
        let refs = refs.into_iter().map(|at| r.addr(at)).collect();
        (body, refs, None)
    });
    Some(Hit {
        params,
        results,
        data_refs: data_refs.into_iter().map(|at| r.addr(at)).collect(),
        object: Some(Object {
            bytes: code,
            relocs,
            rows,
            mapped: Vec::new(),
            counts: Vec::new(),
            drains: drains.into_iter().map(|s| r.sym(s)).collect(),
        }),
        known: Known {
            leaf,
            forward: forward.map(|s| r.sym(s)),
        },
    })
}

/// Vtable `k` of an entry in the link's numbers.
fn vtable(r: &Remap, k: usize) -> usize {
    if k & LOCAL as usize == 0 {
        k
    } else {
        r.vtables[k & !(LOCAL as usize)]
    }
}

/// Relocation `k` of an entry in the link's numbers.
fn kind(r: &Remap, k: Kind) -> Kind {
    match k {
        Kind::Call { to, count, site } => Kind::Call {
            to: r.sym(to),
            count,
            site,
        },
        Kind::GlobalGet(g) => Kind::GlobalGet(remapped(&r.globals, g.0, g)),
        Kind::GlobalSet(g) => Kind::GlobalSet(remapped(&r.globals, g.0, g)),
        Kind::Glue { to, plus } => Kind::Glue {
            to: r.sym(to),
            plus,
        },
        Kind::TableSlot { to, plus } => Kind::TableSlot {
            to: r.sym(to),
            plus,
        },
        Kind::Descriptor { to, key, plus } => Kind::Descriptor {
            to: r.sym(to),
            key,
            plus,
        },
        Kind::Static(at) => Kind::Static(r.addr(at)),
        Kind::Static64(words) => Kind::Static64(words.map(|at| r.addr(at))),
        Kind::Indirect { sig, site } => Kind::Indirect {
            sig: remapped(&r.signatures, sig.0, sig),
            site,
        },
        Kind::VTable(k) => Kind::VTable(vtable(r, k)),
    }
}
