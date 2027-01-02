//! Compiled machine code reused across runs
//! (`docs/compiler/engines-and-test-runner.md` §18.2), kept in `clpack`
//! entries of the compiled cache, so a warm run compiles no function.
//!
//! The engine asks for a function's code by a hash of all that the code
//! depends on (`crates/hd_engine/src/compile/units.rs`), and puts it at its
//! place in the module again on each compile. It also keeps what the last
//! module was linked of, so one that did not change is not even translated.
//!
//! - **One pack per program.** A file per function costs more to publish and
//!   open than most functions take to compile. So one `clpack` entry holds
//!   every function of one program, keyed by what names it over its edits and
//!   by the engine's version and settings
//!   (`Engine::precompile_compatibility_hash`): a run's sources and entry, a
//!   `.wasm` file's path, a test's package and chunk. The name selects a set
//!   of candidates only: the engine's key says on every edit whether the code
//!   is a function's. rustc's reuse of a codegen unit by its name and
//!   fingerprint does the same, for a unit of many functions.
//! - **A module that nothing names**, such as a REPL input, has a pack of its
//!   own bytes, which an edit misses whole.
//! - **A release artifact's pack** ([`precompile_with`], #2826) is keyed
//!   by the artifact instead, its output path, so an edit's rebuild finds
//!   the pack of the build before and compiles only the functions that
//!   changed, and those that a changed one's body is in.
//! - **Native code.** A pack holds machine code that the engine runs, so it
//!   is a private entry: written owner-only and read only when the reader
//!   owns it alone (`LooseStore::get_private`). The pack's header repeats
//!   its key and the entry's checksum covers its bytes, so a moved or torn
//!   file is a miss. On Windows, ownership is the file's owner SID and
//!   DACL, in a directory checked the same way when the store is
//!   installed ([`windows`], #2569).
//! - **One store per process.** [`install_code_cache`] sets it until its last
//!   [`CodeCache`] drops, which publishes the store's sizes and runs its
//!   bounded eviction under the cache's cap.
//! - **hd's own modules whole.** A module hd built itself, the property
//!   engine (`Goal::Engine`), is kept as one serialized image beside its
//!   pack ([`compile_image`]), so a warm run reads no other part of it.

use hd_base::SliceSort as _;
use std::hash::{Hash as _, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use crate::code_store::{self, LooseStore};
use hd_base::{Hash128, HashMap, StableHasher};

#[cfg(any(windows, feature = "testing"))]
pub mod acl;
#[cfg(windows)]
pub mod windows;

/// The pack layout; a change misses instead of misreading.
const LAYOUT: u16 = 2;
/// How many writes of its pack a function may sit out before it is
/// dropped, so undoing a recent edit finds the code from before it.
pub const MAX_IDLE: u8 = 8;
/// The section of a pack that has its functions.
const FUNCTIONS: u16 = 1;
/// The one section of an image entry: a module serialized whole.
const IMAGE: u16 = 2;
/// The section of a pack that has what its last module was linked of.
const LAST: u16 = 3;

/// Where packs live: the compiled cache, or a test's memory.
pub trait Packs: Send + Sync {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>>;
    fn write(&self, key: &Hash128, bytes: &[u8]);
}

/// The compiled cache's private `clpack` entries of the running user.
#[cfg(unix)]
struct Private {
    store: LooseStore,
    owner: u32,
}

#[cfg(unix)]
impl Packs for Private {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>> {
        self.store.get_private(key, self.owner)
    }
    fn write(&self, key: &Hash128, bytes: &[u8]) {
        self.store.put_private(key, bytes);
    }
}

/// The compiled cache's private `clpack` entries of the running user, in
/// a directory that only the user can change (`install_code_cache`).
#[cfg(windows)]
struct Private {
    store: LooseStore,
    user: Vec<u8>,
}

#[cfg(windows)]
impl Packs for Private {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>> {
        let alone = |file: &std::fs::File| windows::owned_alone(file, &self.user);
        self.store.get_private(key, alone)
    }
    fn write(&self, key: &Hash128, bytes: &[u8]) {
        let create = |tmp: &std::path::Path| windows::create_private(tmp, &self.user);
        self.store.put_private(key, bytes, create);
    }
}

/// A test's packs in memory.
#[cfg(feature = "testing")]
#[derive(Default)]
pub struct MemoryPacks {
    packs: Mutex<HashMap<Hash128, Arc<[u8]>>>,
    new: Mutex<Vec<Hash128>>,
}

#[cfg(feature = "testing")]
impl MemoryPacks {
    /// How many packs there are, each under a key of its own.
    pub fn count(&self) -> usize {
        let packs = self.packs.lock().unwrap_or_else(PoisonError::into_inner);
        packs.len()
    }
    /// The packs written since this was asked last, in the order of their writes.
    pub fn drain_new(&self) -> Vec<Hash128> {
        std::mem::take(&mut *self.new.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(feature = "testing")]
impl Packs for MemoryPacks {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>> {
        let packs = self.packs.lock().unwrap_or_else(PoisonError::into_inner);
        packs.get(key).cloned()
    }
    fn write(&self, key: &Hash128, bytes: &[u8]) {
        let mut packs = self.packs.lock().unwrap_or_else(PoisonError::into_inner);
        packs.insert(*key, Arc::from(bytes));
        drop(packs);
        let mut new = self.new.lock().unwrap_or_else(PoisonError::into_inner);
        new.push(*key);
    }
}

struct Installed {
    packs: Option<Arc<dyn Packs>>,
    holders: usize,
    /// The packs that reach the store while their programs run ([`compile`]).
    writes: Vec<JoinHandle<()>>,
}

static INSTALLED: Mutex<Installed> = Mutex::new(Installed {
    packs: None,
    holders: 0,
    writes: Vec::new(),
});

static HITS: AtomicU64 = AtomicU64::new(0);
static COMPILED: AtomicU64 = AtomicU64::new(0);
static TRANSLATED: AtomicU64 = AtomicU64::new(0);

/// Waits for the packs that are still written.
fn join(writes: Vec<JoinHandle<()>>) {
    for write in writes {
        if let Err(panic) = write.join() {
            std::panic::resume_unwind(panic);
        }
    }
}

/// Keeps the code cache installed; the last one to drop removes it, once it has
/// every pack.
#[must_use = "the code cache stays installed only while this lives"]
pub struct CodeCache(());

impl Drop for CodeCache {
    fn drop(&mut self) {
        let (removed, writes) = {
            let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
            installed.holders -= 1;
            if installed.holders == 0 {
                (
                    installed.packs.take(),
                    std::mem::take(&mut installed.writes),
                )
            } else {
                (None, Vec::new())
            }
        };
        // The store settles outside the lock.
        join(writes);
        drop(removed);
    }
}

/// Keeps compiled code in `store`'s `clpack` entries while the returned value
/// lives. A store already installed stays, and
/// `store` is dropped. `None` where no pack is kept: on Windows when the
/// store's `clpack` directory is not the running user's alone (a miss, as
/// a refused entry is), and on a platform with neither check.
#[must_use]
pub fn install_code_cache(store: LooseStore) -> Option<CodeCache> {
    owned(store).map(install)
}

/// The packs of `store`, where only the running user can write one: none where the
/// system or the directory does not keep others out.
pub fn owned(store: LooseStore) -> Option<Arc<dyn Packs>> {
    #[cfg(unix)]
    {
        Some(Arc::new(Private {
            store,
            owner: rustix::process::geteuid().as_raw(),
        }))
    }
    #[cfg(windows)]
    {
        // cost: one directory open and ACL read per command.
        let user = windows::user()?;
        let dir = store.root().join(code_store::FOLDER);
        windows::private_dir(&dir, &user)
            .then(|| Arc::new(Private { store, user }) as Arc<dyn Packs>)
    }
    #[cfg(not(any(unix, windows)))]
    {
        drop(store);
        None
    }
}

fn install(packs: Arc<dyn Packs>) -> CodeCache {
    let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    installed.holders += 1;
    if installed.packs.is_none() {
        installed.packs = Some(packs);
    }
    CodeCache(())
}

pub(crate) fn installed() -> Option<Arc<dyn Packs>> {
    INSTALLED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .packs
        .clone()
}

/// What the code cache did in this process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeCacheStats {
    /// Functions whose machine code came from a pack.
    pub hits: u64,
    /// Functions compiled while a pack was open.
    pub compiled: u64,
    /// Functions whose input of QBE was made, to look for them in a pack.
    pub translated: u64,
}

/// The code cache's counts so far in this process.
#[must_use]
pub fn code_cache_stats() -> CodeCacheStats {
    CodeCacheStats {
        hits: HITS.load(Ordering::Relaxed),
        compiled: COMPILED.load(Ordering::Relaxed),
        translated: TRANSLATED.load(Ordering::Relaxed),
    }
}

/// The part of a pack key that stands for `engine`'s compilation settings.
#[must_use]
pub fn salt(engine: &hd_engine::Engine) -> Hash128 {
    /// Feeds a `std::hash::Hash` into the stable hasher.
    struct Feed(StableHasher);
    impl Hasher for Feed {
        fn write(&mut self, bytes: &[u8]) {
            self.0.bytes(bytes);
        }
        fn finish(&self) -> u64 {
            unreachable!("only `StableHasher::finish` reads the hash")
        }
    }
    let mut feed = Feed(StableHasher::new("engine"));
    engine.precompile_compatibility_hash().hash(&mut feed);
    feed.0.finish()
}

fn pack_key(domain: &str, salt: Hash128, wasm: &[u8]) -> Hash128 {
    let mut h = StableHasher::new(domain);
    h.hash(salt);
    h.u64(wasm.len() as u64);
    h.bytes(wasm);
    h.finish()
}

/// Compiles `wasm` on `engine`, with the installed store's pack of `program`,
/// or of these very bytes when nothing names the program.
pub(crate) fn compile(
    engine: &hd_engine::Engine,
    program: Option<Hash128>,
    wasm: &[u8],
) -> hd_engine::Result<hd_engine::Module> {
    let Some(packs) = installed() else {
        return compile_module(engine, wasm, None);
    };
    // One pack is written at a time, and none that this compile may read.
    let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    let writes = std::mem::take(&mut installed.writes);
    drop(installed);
    join(writes);
    let (salt, key) = place_of(engine, program, wasm);
    let (module, pack) = with_pack(&*packs, key, |pack| {
        compile_module(engine, wasm, Some(pack))
    });
    let stats = pack.stats;
    if module.is_ok() && pack.dirty {
        write_behind(packs, key, salt, pack);
    }
    drop(hd_base::trace::span("phase", || {
        let CodeCacheStats {
            hits,
            compiled,
            translated,
        } = stats;
        format!("native: compiled {compiled}, reused {hits}, translated {translated}")
    }));
    module
}

/// Writes `pack` on a thread of its own, so that the program runs meanwhile, as
/// rustc's work products reach the disk beside its next work. A run that is
/// killed, or has no thread, loses the pack alone, and the next one compiles.
fn write_behind(packs: Arc<dyn Packs>, key: Hash128, salt: Hash128, pack: Pack) {
    // cost: one thread for each module that is compiled, one at a time.
    let thread = std::thread::Builder::new().name("code".to_owned());
    if let Ok(write) = thread.spawn(move || packs.write(&key, &pack.encode(key, salt))) {
        let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
        installed.writes.push(write);
    }
}

/// The salt and the key of the pack of `program`, or of `wasm`'s very bytes.
fn place_of(
    engine: &hd_engine::Engine,
    program: Option<Hash128>,
    wasm: &[u8],
) -> (Hash128, Hash128) {
    let salt = salt(engine);
    let key = match program {
        Some(program) => pack_key("program", salt, &program.0.to_le_bytes()),
        None => pack_key("clpack", salt, wasm),
    };
    (salt, key)
}

/// [`compile`] over `packs`, with this compile's counts. `program` has no say
/// in whether a function hits: it only says where to look.
pub fn compile_with(
    packs: &dyn Packs,
    engine: &hd_engine::Engine,
    program: Option<Hash128>,
    wasm: &[u8],
) -> (hd_engine::Result<hd_engine::Module>, CodeCacheStats) {
    let (salt, key) = place_of(engine, program, wasm);
    let (module, pack) = with_pack(packs, key, |pack| compile_module(engine, wasm, Some(pack)));
    if module.is_ok() && pack.dirty {
        packs.write(&key, &pack.encode(key, salt));
    }
    (module, pack.stats)
}

/// The release image of `wasm` on `engine`, over the pack of `artifact`, with
/// this compile's counts. The image is the one a compile without packs makes:
/// a hit is the machine code that the engine made of the same function.
pub fn precompile_with(
    packs: &dyn Packs,
    engine: &hd_engine::Engine,
    artifact: &[u8],
    wasm: &[u8],
) -> (hd_engine::Result<Vec<u8>>, CodeCacheStats) {
    let salt = salt(engine);
    let key = pack_key("release", salt, artifact);
    let (image, pack) = with_pack(packs, key, |pack| {
        hd_engine::Module::with_store(engine, wasm, pack)?.serialize()
    });
    if image.is_ok() && pack.dirty {
        packs.write(&key, &pack.encode(key, salt));
    }
    (image, pack.stats)
}

/// Runs `compile` with pack `key` open, which the caller writes again if it is
/// dirty.
fn with_pack<T>(
    packs: &dyn Packs,
    key: Hash128,
    compile: impl FnOnce(&mut Pack) -> hd_engine::Result<T>,
) -> (hd_engine::Result<T>, Pack) {
    let mut pack = (packs.read(&key))
        .and_then(|bytes| Pack::decode(&bytes, key))
        .unwrap_or_default();
    let compiled = compile(&mut pack);
    HITS.fetch_add(pack.stats.hits, Ordering::Relaxed);
    COMPILED.fetch_add(pack.stats.compiled, Ordering::Relaxed);
    TRANSLATED.fetch_add(pack.stats.translated, Ordering::Relaxed);
    (compiled, pack)
}

/// [`compile`] for a module hd built itself (the property engine,
/// `Goal::Engine`): a warm run loads the whole module from its image. A user's
/// program never takes this path; its native form is a `.native` (#2385).
///
/// The image is native code, so it lives only where packs do: where
/// [`install_code_cache`] installs no store, the module compiles on every
/// run, as every module does there.
pub(crate) fn compile_image(
    engine: &hd_engine::Engine,
    wasm: &[u8],
) -> hd_engine::Result<hd_engine::Module> {
    match installed() {
        Some(packs) => compile_image_with(&*packs, engine, wasm).0,
        None => compile_module(engine, wasm, None),
    }
}

/// [`compile_image`] over `packs`, with this compile's counts: none on a
/// hit, which costs one hash of `wasm`, one read and a copy of the image
/// into code memory. A miss compiles through the pack and stores the image.
pub fn compile_image_with(
    packs: &dyn Packs,
    engine: &hd_engine::Engine,
    wasm: &[u8],
) -> (hd_engine::Result<hd_engine::Module>, CodeCacheStats) {
    let salt = salt(engine);
    let key = pack_key("image", salt, wasm);
    let loaded = packs.read(&key).and_then(|bytes| {
        let sections = code_store::decode(&bytes, LAYOUT, key)?;
        let [(IMAGE, _, image)] = sections[..] else {
            return None;
        };
        crate::precompiled::load_image(engine, image)
    });
    if let Some(module) = loaded {
        return (Ok(module), CodeCacheStats::default());
    }
    let (compiled, stats) = compile_with(packs, engine, None, wasm);
    if let Ok(Ok(image)) = compiled.as_ref().map(hd_engine::Module::serialize) {
        let sections = [(IMAGE, 1, &image[..])];
        packs.write(&key, &code_store::encode(LAYOUT, key, salt, &sections));
    }
    (compiled, stats)
}

/// Runs only after the in-process module cache misses.
fn compile_module(
    engine: &hd_engine::Engine,
    wasm: &[u8],
    pack: Option<&mut Pack>,
) -> hd_engine::Result<hd_engine::Module> {
    let _trace = hd_base::trace::span("phase", || {
        format!("native compile jobs={}", engine.compile_threads())
    });
    match pack {
        Some(pack) => hd_engine::Module::with_store(engine, wasm, pack),
        None => hd_engine::Module::new(engine, wasm),
    }
}

/// One function's machine code, as the engine serialized it.
pub struct Function {
    pub code: Box<[u8]>,
    /// Looked up or compiled by this compile.
    pub used: bool,
    /// The writes of its pack since a compile last used it.
    pub idle: u8,
}

/// The pack of one module, which its compile alone has.
#[derive(Default)]
pub struct Pack {
    pub functions: HashMap<Box<[u8]>, Function>,
    /// What the last module was linked of.
    last: Option<Vec<u8>>,
    /// Whether the pack is to be written again.
    dirty: bool,
    stats: CodeCacheStats,
}

impl hd_engine::CodeStore for Pack {
    fn get(&mut self, key: &[u8]) -> Option<&[u8]> {
        let function = self.functions.get_mut(key)?;
        function.used = true;
        self.stats.hits += 1;
        Some(&function.code)
    }

    fn insert(&mut self, key: &[u8], code: Vec<u8>) {
        self.stats.compiled += 1;
        self.dirty = true;
        self.functions.insert(
            key.into(),
            Function {
                code: code.into(),
                used: true,
                idle: 0,
            },
        );
    }

    fn translated(&mut self, functions: usize) {
        self.stats.translated += functions as u64;
    }

    fn last(&self) -> Option<&[u8]> {
        self.last.as_deref()
    }

    fn set_last(&mut self, module: Vec<u8>) {
        self.dirty = true;
        self.last = Some(module);
    }
}

impl Pack {
    /// The entry of a pack: its functions in key order, each as its idle
    /// count, key length, key, code length and code, then its last module. A
    /// function this compile did not use ages by one write, and one idle for
    /// more than [`MAX_IDLE`] is dropped.
    #[must_use]
    pub fn encode(&self, key: Hash128, salt: Hash128) -> Vec<u8> {
        let mut kept: Vec<_> = (self.functions.iter())
            .filter_map(|(k, f)| {
                let idle = if f.used { 0 } else { f.idle.saturating_add(1) };
                (idle <= MAX_IDLE).then_some((k, f, idle))
            })
            .collect();
        kept.sort_stable_by(|a, b| a.0.cmp(b.0));
        let mut body = Vec::new();
        for (k, f, idle) in &kept {
            body.push(*idle);
            for part in [&k[..], &f.code[..]] {
                let len = u32::try_from(part.len()).expect("a function under 4 GiB");
                body.extend_from_slice(&len.to_le_bytes());
                body.extend_from_slice(part);
            }
        }
        let rows = u32::try_from(kept.len()).expect("under 4 Gi functions");
        let last = self.last.as_deref().unwrap_or_default();
        let sections = [(FUNCTIONS, rows, &body[..]), (LAST, 1, last)];
        code_store::encode(LAYOUT, key, salt, &sections)
    }

    /// The pack stored under `key`; `None` for anything else, which is a miss.
    #[must_use]
    pub fn decode(bytes: &[u8], key: Hash128) -> Option<Pack> {
        let sections = code_store::decode(bytes, LAYOUT, key)?;
        let [(FUNCTIONS, rows, mut body), (LAST, _, module)] = sections[..] else {
            return None;
        };
        let mut pack = Pack {
            last: Some(module.to_vec()),
            ..Pack::default()
        };
        for _ in 0..rows {
            let [idle] = *take(&mut body, 1)? else {
                return None;
            };
            let k = take_part(&mut body)?;
            let code = take_part(&mut body)?;
            pack.functions.insert(
                k.into(),
                Function {
                    code: code.into(),
                    used: false,
                    idle,
                },
            );
        }
        Some(pack)
    }
}

/// The next `n` bytes of `body`.
fn take<'a>(body: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = body.split_at_checked(n)?;
    *body = rest;
    Some(head)
}

/// The next length-prefixed part of `body`.
fn take_part<'a>(body: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = u32::from_le_bytes(take(body, 4)?.try_into().ok()?);
    take(body, usize::try_from(len).ok()?)
}
