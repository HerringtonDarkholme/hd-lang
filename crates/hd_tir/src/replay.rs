//! A recorder of the passes' work, body by body: the self-hosted passes'
//! equivalence check (#3384, `selfhost/src/bin/passes.hd`).
//!
//! With [`record_passes`] on, each run of a pass at a recording site
//! ([`pass`], [`Rec::stage`]) writes down the body it takes in the wire
//! form ([`crate::wire`]), every question it asks of the program with its
//! answer, and the body and the value it gives. A replay runs the ported
//! pass on the input, answers its questions from the recording, and
//! compares the output byte for byte. LLVM tests a pass the same way,
//! `opt -passes=NAME` over a serialized function, but reads the facts
//! from the module; here they are the driver's, so the recording holds
//! them.
//!
//! **Adding a pass** takes one call at its call site: `pass(names,
//! "NAME", body, |b, rec| ...)`, or `rec.stage("NAME", b, |b| ...)` for a
//! part of a recorded pass. A closure the pass reads the program through
//! is wrapped in [`Rec::ask`], and an input that is no body is written
//! with [`Rec::given`]. A pass that reads an environment trait takes a
//! context that answers through `ask` ([`crate::own`]'s `Asked`).
//!
//! A recording, in `hd_base::wire`'s little-endian form:
//!
//! ```text
//! str   the body's item, and str the pass
//! u8    the Wasm target's address width, 32 or 64
//! blob  the input body
//! blob  the questions: the tables of every id they name, a count of
//!       names and each name, a count of words and the words, a count of
//!       the bodies they hold and each as a blob
//! u8    whether the pass changed the body
//! blob  the output body, empty when unchanged
//! ```
//!
//! The words are rows `[name, n, m, n argument words, m answer words]`,
//! each question once, with its first answer, or for a pass recorded in
//! order ([`Rec::in_order`]) every question as it was asked; the row named `result` holds
//! what the pass returned, a refusal's text included. [`Put`] says how each
//! value is written.
//!
//! The hook is compiled only with the `test-utils` feature: without it
//! [`Rec`] is empty and [`pass`] is a call of its closure. With it, a run
//! that does not record pays one relaxed load per pass and one branch per
//! question (`tests/pass_replay_off.rs` counts its allocations).

use hd_base::{DefId, Hash128, Symbol};
use hd_intern::{PathTable, ShardedInterner};
use hd_types::{InternPool, Ty, TyList};

use crate::ir::{Body, Callee, ChoiceKind, Proj, Root};

/// The run's tables, which name a recording's ids.
pub type Names<'p> = (&'p InternPool, &'p PathTable, &'p ShardedInterner);

#[cfg(feature = "test-utils")]
pub use on::{Kept, Rec, Sink, key, record_passes, recording, take_recorded};

/// Where the words of a question go: nowhere without the feature.
#[cfg(not(feature = "test-utils"))]
#[derive(Debug)]
pub struct Sink<'p>(std::marker::PhantomData<&'p ()>);

#[cfg(not(feature = "test-utils"))]
impl Sink<'_> {
    pub fn word(&mut self, _: u32) {}
    pub fn ty(&mut self, _: Ty) {}
    pub fn list(&mut self, _: TyList) {}
    pub fn def(&mut self, _: DefId) {}
    pub fn sym(&mut self, _: Symbol) {}
    pub fn text(&mut self, _: &str) {}
    pub fn body(&mut self, _: &Body) {}
}

/// Whether a pass run now is recorded: never without the feature.
#[cfg(not(feature = "test-utils"))]
#[must_use]
pub const fn recording() -> bool {
    false
}

/// The recorder a pass asks its questions through: empty without the
/// feature.
#[cfg(not(feature = "test-utils"))]
#[derive(Debug)]
pub struct Rec<'p>(std::marker::PhantomData<&'p ()>);

#[cfg(not(feature = "test-utils"))]
impl Rec<'_> {
    /// Whether the recorder records.
    #[must_use]
    pub const fn on(&self) -> bool {
        false
    }
    #[inline]
    pub fn ask<A: Put, R: Put>(&self, _: &'static str, _: A, answer: impl FnOnce() -> R) -> R {
        answer()
    }
    #[inline]
    pub fn given<A: Put>(&self, _: &'static str, _: A) {}
    pub fn in_order(&self) {}
    pub fn refuse(&self, _: &'static str) {}
    #[inline]
    pub fn stage<R: Put>(
        &self,
        _: &'static str,
        b: &mut Body,
        run: impl FnOnce(&mut Body) -> R,
    ) -> R {
        run(b)
    }
}

/// Runs pass `name` over `b`, recorded when recording is on. `names` gives
/// the run's tables; a caller without them records nothing.
#[inline]
pub fn pass<'p, R: Put>(
    names: impl FnOnce() -> Option<Names<'p>>,
    name: &'static str,
    b: &mut Body,
    run: impl FnOnce(&mut Body, &Rec<'p>) -> R,
) -> R {
    #[cfg(not(feature = "test-utils"))]
    {
        let _ = (names, name);
        run(b, &Rec(std::marker::PhantomData))
    }
    #[cfg(feature = "test-utils")]
    {
        let names = if recording() { names() } else { None };
        let rec = Rec::new(names);
        rec.stage(name, b, |b| run(b, &rec))
    }
}

/// [`pass`] over a body that `run` only reads.
#[inline]
pub fn observe<'p, R: Put>(
    names: impl FnOnce() -> Option<Names<'p>>,
    name: &'static str,
    b: &Body,
    run: impl FnOnce(&Body, &Rec<'p>) -> R,
) -> R {
    #[cfg(not(feature = "test-utils"))]
    {
        let _ = (names, name);
        run(b, &Rec(std::marker::PhantomData))
    }
    #[cfg(feature = "test-utils")]
    {
        if recording() {
            pass(names, name, &mut b.clone(), |_, rec| run(b, rec))
        } else {
            run(b, &Rec::new(None))
        }
    }
}

/// [`pass`] over a body that `run` makes another one from, or none: the
/// recording's output is the body made, and its value whether one was.
#[inline]
pub fn remade<'p>(
    names: impl FnOnce() -> Option<Names<'p>>,
    name: &'static str,
    b: &Body,
    run: impl FnOnce(&Body, &Rec<'p>) -> Option<Body>,
) -> Option<Body> {
    #[cfg(not(feature = "test-utils"))]
    {
        let _ = (names, name);
        run(b, &Rec(std::marker::PhantomData))
    }
    #[cfg(feature = "test-utils")]
    {
        if !recording() {
            return run(b, &Rec::new(None));
        }
        let mut out = b.clone();
        let made = pass(names, name, &mut out, |out, rec| {
            let made = run(b, rec);
            let some = made.is_some();
            if let Some(made) = made {
                *out = made;
            }
            some
        });
        made.then_some(out)
    }
}

/// A value a recording writes, as words. An id is a row of the
/// recording's tables: a type's, a type list's, a definition's path row, a
/// symbol's row, a text as a symbol. A `u64` is its low word, then its
/// high one; a body is a row of the recording's bodies. An option is 0, or 1 and the value; a sequence is its length,
/// then its items; a tuple is its parts; a result is 1 and the value, or 0
/// and the error; an enumeration is its variant's index.
pub trait Put {
    fn put(&self, s: &mut Sink<'_>);
}

impl<T: Put + ?Sized> Put for &T {
    fn put(&self, s: &mut Sink<'_>) {
        (**self).put(s);
    }
}

impl Put for () {
    fn put(&self, _: &mut Sink<'_>) {}
}

macro_rules! put_tuple {
    ($($t:ident $k:tt),*) => {
        impl<$($t: Put),*> Put for ($($t,)*) {
            fn put(&self, s: &mut Sink<'_>) {
                $(self.$k.put(s);)*
            }
        }
    };
}
put_tuple!(A 0);
put_tuple!(A 0, B 1);
put_tuple!(A 0, B 1, C 2);
put_tuple!(A 0, B 1, C 2, D 3);
put_tuple!(A 0, B 1, C 2, D 3, E 4);
put_tuple!(A 0, B 1, C 2, D 3, E 4, F 5);

macro_rules! put_word {
    ($($t:ty),*) => {$(
        impl Put for $t {
            fn put(&self, s: &mut Sink<'_>) {
                s.word(u32::from(*self));
            }
        }
    )*};
}
put_word!(bool, u8, u16, u32);

impl Put for usize {
    fn put(&self, s: &mut Sink<'_>) {
        s.word(crate::ir::u32_of(*self));
    }
}

impl Put for u64 {
    fn put(&self, s: &mut Sink<'_>) {
        let [a, b, c, d, e, f, g, h] = self.to_le_bytes();
        s.word(u32::from_le_bytes([a, b, c, d]));
        s.word(u32::from_le_bytes([e, f, g, h]));
    }
}

impl Put for Hash128 {
    fn put(&self, s: &mut Sink<'_>) {
        for part in self.0.to_le_bytes().as_chunks::<4>().0 {
            s.word(u32::from_le_bytes(*part));
        }
    }
}

impl Put for Ty {
    fn put(&self, s: &mut Sink<'_>) {
        s.ty(*self);
    }
}

impl Put for TyList {
    fn put(&self, s: &mut Sink<'_>) {
        s.list(*self);
    }
}

impl Put for DefId {
    fn put(&self, s: &mut Sink<'_>) {
        s.def(*self);
    }
}

impl Put for Symbol {
    fn put(&self, s: &mut Sink<'_>) {
        s.sym(*self);
    }
}

impl Put for hd_base::BuildProfile {
    fn put(&self, s: &mut Sink<'_>) {
        s.word(*self as u32);
    }
}

/// 0 and the impl, or 1 and the builtin's number.
impl Put for crate::inline::Chosen {
    fn put(&self, s: &mut Sink<'_>) {
        match *self {
            Self::Impl(def) => (0u32, def).put(s),
            Self::Builtin(number) => (1u32, number).put(s),
        }
    }
}

/// The relation's index and its argument, 0 where it has none.
impl Put for crate::own::CallMemory {
    fn put(&self, s: &mut Sink<'_>) {
        let (kind, k) = match *self {
            Self::None => (0, 0),
            Self::Allocate => (1, 0),
            Self::Derive(k) => (2, k),
            Self::Write(k) => (3, k),
            Self::Load(k) => (4, k),
            Self::Address(k) => (5, k),
        };
        s.word(kind);
        s.word(u32::from(k));
    }
}

/// A row of the recording's bodies, each in the wire form.
impl Put for Body {
    fn put(&self, s: &mut Sink<'_>) {
        s.body(self);
    }
}

impl Put for str {
    fn put(&self, s: &mut Sink<'_>) {
        s.text(self);
    }
}

impl Put for String {
    fn put(&self, s: &mut Sink<'_>) {
        s.text(self);
    }
}

impl<T: Put> Put for Option<T> {
    fn put(&self, s: &mut Sink<'_>) {
        s.word(u32::from(self.is_some()));
        if let Some(x) = self {
            x.put(s);
        }
    }
}

impl<T: Put, E: Put> Put for Result<T, E> {
    fn put(&self, s: &mut Sink<'_>) {
        s.word(u32::from(self.is_ok()));
        match self {
            Ok(x) => x.put(s),
            Err(e) => e.put(s),
        }
    }
}

impl<T: Put> Put for [T] {
    fn put(&self, s: &mut Sink<'_>) {
        s.word(crate::ir::u32_of(self.len()));
        for x in self {
            x.put(s);
        }
    }
}

impl<T: Put, const N: usize> Put for [T; N] {
    fn put(&self, s: &mut Sink<'_>) {
        self.as_slice().put(s);
    }
}

impl<T: Put + ?Sized> Put for std::sync::Arc<T> {
    fn put(&self, s: &mut Sink<'_>) {
        (**self).put(s);
    }
}

impl<T: Put> Put for Vec<T> {
    fn put(&self, s: &mut Sink<'_>) {
        self.as_slice().put(s);
    }
}

/// A callee as its record's words: 0, the item and its arguments; or 1,
/// the trait, the method, the self type, the arguments and the choice.
impl Put for Callee {
    fn put(&self, s: &mut Sink<'_>) {
        match *self {
            Callee::Item { def, targs } => {
                s.word(0);
                s.def(def);
                s.list(targs);
            }
            Callee::TraitMethod {
                trait_,
                method,
                self_ty,
                targs,
                choice: (kind, at),
            } => {
                s.word(1);
                s.def(trait_);
                s.def(method);
                s.ty(self_ty);
                s.list(targs);
                s.word(kind as u32);
                if matches!(kind, ChoiceKind::Impl | ChoiceKind::TraitValue) {
                    s.def(DefId::from_raw(at));
                } else {
                    s.word(at);
                }
            }
        }
    }
}

/// Place word `.1` of body `.0`, by what a fact of a place may read: the
/// root's kind (0 a local, 1 a value, 2 a constant, 3 a global, 4 a
/// pointer's target, 5 other) and its type, then the count of projections
/// and each as two words (0 and the field, 1 and 0 for a dereference, 2
/// and the variant). A pass makes and renumbers places as it runs, so
/// neither the word nor the root's number names one.
#[derive(Clone, Copy, Debug)]
pub struct PlaceAt<'b>(pub &'b Body, pub u32);

impl Put for PlaceAt<'_> {
    fn put(&self, s: &mut Sink<'_>) {
        let PlaceAt(b, word) = *self;
        let view = b.view(word);
        let (kind, ty) = match view.root {
            Root::Local(l) => (0, b.local_ty.get(l as usize).copied()),
            Root::Value(v) => (1, b.value_ty(v)),
            Root::Const(c) => (2, b.value_ty(c)),
            Root::Global(_, t) => (3, Some(t)),
            Root::Ptr(v) => (4, b.value_ty(v)),
            Root::Other => (5, None),
        };
        s.word(kind);
        ty.put(s);
        let steps: Vec<Proj> = view.steps(b).collect();
        s.word(crate::ir::u32_of(steps.len()));
        for step in steps {
            let (kind, at) = match step {
                Proj::Field(k) => (0, k),
                Proj::Deref => (1, 0),
                Proj::Variant(v) => (2, v),
            };
            s.word(kind);
            s.word(at);
        }
    }
}

#[cfg(feature = "test-utils")]
mod on {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use hd_base::wire::Writer;
    use hd_base::{DefId, HashMap, HashSet, PathId, Symbol, hash128};
    use hd_types::wire::TableWriter;
    use hd_types::{Ty, TyList};

    use super::{Names, Put};
    use crate::ir::Body;

    /// The words of rows a recording holds.
    const ROWS: usize = 1 << 20;

    /// The hash a recording is known and sampled by: of its input body and
    /// of the questions with their answers.
    #[must_use]
    pub fn key(input: &[u8], questions: &[u8]) -> u128 {
        let mut both = [0; 32];
        both[..16].copy_from_slice(&hash128(input).0.to_le_bytes());
        both[16..].copy_from_slice(&hash128(questions).0.to_le_bytes());
        hash128(&both).0
    }

    static ON: AtomicBool = AtomicBool::new(false);
    static STORE: Mutex<Option<Store>> = Mutex::new(None);

    /// One pass's recordings kept: a uniform sample, the recordings of the
    /// lowest hashes, bounded in bytes on each side. The unchanged
    /// bodies have a sample of their own, so the many a pass leaves alone
    /// crowd out none it rewrites.
    #[derive(Debug, Default)]
    pub struct Kept {
        /// By the hash of the input and of what the run was told: the same
        /// body with other answers is another recording.
        pub changed: BTreeMap<u128, Vec<u8>>,
        pub same: BTreeMap<u128, Vec<u8>>,
        bytes: [usize; 2],
        /// The distinct recordings met: changed, unchanged.
        pub met: [usize; 2],
        /// How many of them have an input that another one has.
        pub variants: usize,
        /// The runs not written, each reason with its count.
        pub skipped: BTreeMap<String, usize>,
    }

    /// The recordings of a process, and the inputs it met.
    struct Store {
        /// The bytes of changed and of unchanged bodies kept per pass.
        limits: [usize; 2],
        seen: HashSet<(&'static str, u128)>,
        /// The inputs of those met.
        inputs: HashSet<(&'static str, u128)>,
        kept: BTreeMap<&'static str, Kept>,
    }

    fn store() -> MutexGuard<'static, Option<Store>> {
        STORE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Turns recording on, to keep at most `limits` bytes per pass of
    /// bodies it changes and of bodies it leaves alone, or off.
    pub fn record_passes(limits: Option<[usize; 2]>) {
        ON.store(limits.is_some(), Ordering::Relaxed);
        if let Some(limits) = limits {
            *store() = Some(Store {
                limits,
                seen: HashSet::default(),
                inputs: HashSet::default(),
                kept: BTreeMap::new(),
            });
        }
    }

    /// Whether a pass run now is recorded: one relaxed load.
    #[must_use]
    pub fn recording() -> bool {
        ON.load(Ordering::Relaxed)
    }

    /// Hands out the recordings kept so far, by pass.
    #[must_use]
    pub fn take_recorded() -> BTreeMap<&'static str, Kept> {
        store().take().map_or_else(BTreeMap::new, |s| s.kept)
    }

    impl Kept {
        /// Keeps `bytes` under `hash` when it is in the sample. Amortized
        /// one removal per insertion.
        fn add(&mut self, side: usize, limit: usize, hash: u128, bytes: Vec<u8>) {
            self.met[side] += 1;
            let map = if side == 0 {
                &mut self.changed
            } else {
                &mut self.same
            };
            self.bytes[side] += bytes.len();
            map.insert(hash, bytes);
            while self.bytes[side] > limit {
                let Some((_, last)) = map.pop_last() else {
                    break;
                };
                self.bytes[side] -= last.len();
            }
        }
    }

    /// Where the words of a question go: a recording's tables and rows.
    pub struct Sink<'p> {
        tables: TableWriter<'p>,
        names: Names<'p>,
        words: Vec<u32>,
        /// The bodies the words name, each once, and their rows by hash.
        bodies: Vec<Vec<u8>>,
        rows: HashMap<u128, u32>,
        /// Whether a type had no wire form.
        refused: bool,
    }

    impl Sink<'_> {
        pub fn word(&mut self, w: u32) {
            self.words.push(w);
        }
        pub fn ty(&mut self, t: Ty) {
            let row = self.tables.ty(t);
            self.refused |= row.is_err();
            self.words.push(row.unwrap_or(crate::ir::NONE));
        }
        pub fn list(&mut self, l: TyList) {
            let row = self.tables.list(l);
            self.refused |= row.is_err();
            self.words.push(row.unwrap_or(crate::ir::NONE));
        }
        pub fn def(&mut self, d: DefId) {
            let row = self.tables.def(d);
            self.words.push(row);
        }
        pub fn sym(&mut self, s: Symbol) {
            let row = self.tables.sym(s);
            self.words.push(row);
        }
        pub fn text(&mut self, s: &str) {
            self.sym(self.names.2.intern(s));
        }
        pub fn body(&mut self, b: &Body) {
            let (pool, paths, syms) = self.names;
            let Ok(bytes) = crate::wire::write_body(b, pool, paths, syms) else {
                self.refused = true;
                return;
            };
            let next = crate::ir::u32_of(self.bodies.len());
            let row = *self.rows.entry(hash128(&bytes).0).or_insert(next);
            if row == next {
                self.bodies.push(bytes);
            }
            self.words.push(row);
        }
    }

    /// One pass run in progress.
    struct Frame<'p> {
        sink: Sink<'p>,
        names: Vec<&'static str>,
        /// Each question's words, with where its answer lies.
        asked: HashMap<Vec<u32>, std::ops::Range<usize>>,
        /// Whether the rows are every question in the order asked, rather
        /// than each question once.
        in_order: bool,
        /// Why the run cannot be replayed.
        refused: Option<String>,
    }

    impl<'p> Frame<'p> {
        fn new(names @ (pool, paths, syms): Names<'p>) -> Self {
            Self {
                sink: Sink {
                    tables: TableWriter::new(pool, paths, syms),
                    names,
                    words: Vec::new(),
                    bodies: Vec::new(),
                    rows: HashMap::default(),
                    refused: false,
                },
                names: Vec::new(),
                asked: HashMap::default(),
                in_order: false,
                refused: None,
            }
        }

        /// Adds the row of one question, once. Cost: its words, one probe.
        fn row(&mut self, name: &'static str, args: &dyn Put, answer: &dyn Put) {
            if self.refused.is_some() {
                return;
            }
            if self.sink.words.len() > ROWS {
                self.refused = Some("more questions than a recording holds".to_owned());
                return;
            }
            let id = self
                .names
                .iter()
                .position(|n| *n == name)
                .unwrap_or_else(|| {
                    self.names.push(name);
                    self.names.len() - 1
                });
            let start = self.sink.words.len();
            self.sink
                .words
                .extend_from_slice(&[crate::ir::u32_of(id), 0, 0]);
            args.put(&mut self.sink);
            let mid = self.sink.words.len();
            answer.put(&mut self.sink);
            let words = &mut self.sink.words;
            if self.in_order {
                words[start + 1] = crate::ir::u32_of(mid - start - 3);
                words[start + 2] = crate::ir::u32_of(words.len() - mid);
                return;
            }
            let mut key = words[start + 3..mid].to_vec();
            key.push(crate::ir::u32_of(id));
            if let Some(first) = self.asked.get(&key) {
                if words[first.clone()] != words[mid..] {
                    self.refused
                        .get_or_insert_with(|| format!("`{name}` was answered two ways"));
                }
                words.truncate(start);
                return;
            }
            words[start + 1] = crate::ir::u32_of(mid - start - 3);
            words[start + 2] = crate::ir::u32_of(words.len() - mid);
            self.asked.insert(key, mid..words.len());
        }

        fn bytes(&self) -> Vec<u8> {
            let mut w = Writer::default();
            self.sink.tables.write(&mut w);
            w.len_of(&self.names);
            for name in &self.names {
                w.str(name);
            }
            w.len_of(&self.sink.words);
            for &x in &self.sink.words {
                w.u32(x);
            }
            w.len_of(&self.sink.bodies);
            for b in &self.sink.bodies {
                w.blob(b);
            }
            w.bytes
        }
    }

    /// The recorder a pass asks its questions through, with the runs open
    /// on it, the innermost last: a stage's question is its pass's too.
    pub struct Rec<'p> {
        names: Option<Names<'p>>,
        open: RefCell<Vec<Frame<'p>>>,
    }

    impl<'p> Rec<'p> {
        /// A recorder over the run's tables, or one that records nothing.
        #[must_use]
        pub fn new(names: Option<Names<'p>>) -> Self {
            Self {
                names,
                open: RefCell::new(Vec::new()),
            }
        }

        /// Whether the recorder records.
        #[must_use]
        pub fn on(&self) -> bool {
            self.names.is_some()
        }

        /// The answer to question `name` about `args`, written into each
        /// open run. A question `answer` asks in turn is not written: it
        /// goes to the environment, not to this recorder.
        #[inline]
        pub fn ask<A: Put, R: Put>(
            &self,
            name: &'static str,
            args: A,
            answer: impl FnOnce() -> R,
        ) -> R {
            let out = answer();
            if self.on() {
                for frame in self.open.borrow_mut().iter_mut() {
                    frame.row(name, &args, &out);
                }
            }
            out
        }

        /// Writes an input of the innermost run that is no body: a
        /// question with no argument.
        #[inline]
        pub fn given<A: Put>(&self, name: &'static str, value: A) {
            if self.on()
                && let Some(frame) = self.open.borrow_mut().last_mut()
            {
                frame.row(name, &(), &value);
            }
        }

        /// Writes every question of the innermost run from here on, in the
        /// order asked, for a pass whose questions are about bodies it is
        /// changing: the same words may then have two answers.
        pub fn in_order(&self) {
            if let Some(frame) = self.open.borrow_mut().last_mut() {
                frame.in_order = true;
            }
        }

        /// Leaves the innermost run out, counted under `why`.
        pub fn refuse(&self, why: &'static str) {
            if let Some(frame) = self.open.borrow_mut().last_mut() {
                frame.refused.get_or_insert_with(|| why.to_owned());
            }
        }

        /// Runs `run` over `b` as pass `name`, recorded when this recorder
        /// records and no run of the pass took the same body and was told
        /// the same.
        #[inline]
        pub fn stage<R: Put>(
            &self,
            name: &'static str,
            b: &mut Body,
            run: impl FnOnce(&mut Body) -> R,
        ) -> R {
            match self.names {
                None => run(b),
                Some(names) => self.recorded(names, name, b, run),
            }
        }

        fn recorded<R: Put>(
            &self,
            names @ (pool, paths, syms): Names<'p>,
            name: &'static str,
            b: &mut Body,
            run: impl FnOnce(&mut Body) -> R,
        ) -> R {
            let skip = |why: String| {
                if let Some(s) = &mut *store() {
                    *s.kept
                        .entry(name)
                        .or_default()
                        .skipped
                        .entry(why)
                        .or_default() += 1;
                }
            };
            let input = crate::wire::write_body(b, pool, paths, syms)
                .map_err(|e| skip(format!("input: {e:?}")))
                .unwrap_or_default();
            self.open.borrow_mut().push(Frame::new(names));
            let out = run(b);
            let Some(mut frame) = self.open.borrow_mut().pop() else {
                return out;
            };
            if input.is_empty() {
                return out;
            }
            frame.row("result", &(), &out);
            if let Some(why) = frame.refused {
                skip(why);
                return out;
            }
            if frame.sink.refused {
                skip("a question names a type with no wire form".to_owned());
                return out;
            }
            let questions = frame.bytes();
            let hash = key(&input, &questions);
            let mut fresh = false;
            if let Some(s) = &mut *store()
                && s.seen.insert((name, hash))
            {
                fresh = true;
                if !s.inputs.insert((name, hash128(&input).0)) {
                    s.kept.entry(name).or_default().variants += 1;
                }
            }
            if !fresh {
                return out;
            }
            let output = match crate::wire::write_body(b, pool, paths, syms) {
                Ok(output) => output,
                Err(e) => {
                    skip(format!("output: {e:?}"));
                    return out;
                }
            };
            let changed = output != input;
            let mut w = Writer::default();
            w.str(&paths.display(PathId::from_raw(b.item.raw())).to_string());
            w.str(name);
            w.u8(match pool.target() {
                hd_base::WasmTarget::Wasm32 => 32,
                hd_base::WasmTarget::Wasm64 => 64,
            });
            w.blob(&input);
            w.blob(&questions);
            w.u8(u8::from(changed));
            w.blob(if changed { &output } else { &[] });
            if let Some(s) = &mut *store() {
                let side = usize::from(!changed);
                let limit = s.limits[side];
                let kept = s.kept.entry(name).or_default();
                kept.add(side, limit, hash, w.bytes);
            }
            out
        }
    }
}
