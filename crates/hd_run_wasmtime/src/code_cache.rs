//! Compiled machine code reused across runs
//! (`docs/compiler/engines-and-test-runner.md` §18.2): Cranelift's
//! incremental compilation cache, kept in `clpack` entries of the
//! compiled cache, so a warm run compiles no function.
//!
//! Loading a precompiled module (`Module::deserialize`) is `unsafe`, so
//! this caches one step lower. wasmtime still parses the module and
//! validates all but its functions. It looks each function up by its Wasm
//! (`vendor/wasmtime-internal-cranelift`, `body_key.rs`), and one it does not
//! know it validates and translates to CLIF, which Cranelift looks up by its
//! own key. Either way the machine code of before comes through a safe decoder
//! that also checks Cranelift's version. An `hd` built from crates.io has
//! upstream's crate, which has the second lookup alone.
//!
//! - **One pack per module.** wasmtime asks for one function at a time,
//!   and a file per function costs more to publish and open than
//!   Cranelift spends on most functions. So one `clpack` entry holds
//!   every function of one module, keyed by the module's bytes and the
//!   engine's compilation settings
//!   (`Engine::precompile_compatibility_hash`: the target, Cranelift's
//!   flags, the tunables, the Wasm features and wasmtime's version).
//!   Inside a pack, Cranelift's key finds each function: a hash of its
//!   CLIF with the target and flags. The key of its Wasm finds that key and
//!   the functions it calls. A module that changed misses whole
//!   unless the caller supplies a stable artifact identity.
//! - **Test programs** use one pack per package and test chunk. The
//!   identity selects a set of candidates only: a function's key is of its
//!   current bytes. While the program is built, a thread reads the pack
//!   ([`read_ahead`]), and while its cases run, one writes it.
//! - **A release artifact's pack** ([`precompile_with`], #2826) is keyed
//!   by the artifact instead, its output path, so an edit's rebuild finds
//!   the pack of the build before and compiles only the functions whose
//!   CLIF changed. Release does not inline (`Inlining::No`, #2839), so a
//!   key covers one function's own body. What the key leaves out, callee
//!   indices and names and the base source location, is in
//!   `FunctionParameters`, which a hit applies afresh.
//! - **The open pack.** Scoped compiler workers inherit one shared session
//!   for the module being compiled. Separate compiles keep separate
//!   sessions, including when they share an engine. A mutex protects only
//!   a function lookup or insertion, never translation or compilation.
//! - **Stable keys.** Cranelift clears the state a pooled compiler context
//!   keeps from earlier work, so a function has one key on any number of
//!   threads; see [`configure_with`].
//! - **Native code.** A pack holds machine code that wasmtime runs, so it
//!   is a private entry: written owner-only and read only when the reader
//!   owns it alone (`DiskStore::get_private`). The pack's header repeats
//!   its key and the entry's checksum covers its bytes, so a moved or torn
//!   file is a miss. On Windows, ownership is the file's owner SID and
//!   DACL, in a directory checked the same way when the store is
//!   installed ([`windows`], #2569).
//! - **One store per process.** The engines are shared process-wide, so
//!   the store is too: [`install_code_cache`] sets it until its last
//!   [`CodeCache`] drops, which publishes the store's sizes and runs its
//!   bounded eviction under the cache's cap. An engine made while no store
//!   is installed never uses one.
//! - **hd's own modules whole.** A module hd built itself, the property
//!   engine (`Goal::Engine`), is kept as one serialized image beside its
//!   pack ([`compile_image`]), so a warm run translates none of it.

use hd_base::SliceSort as _;
use std::borrow::Cow;
use std::cell::RefCell;
use std::hash::{Hash as _, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::{Hash128, HashMap, StableHasher};
use hd_cache::{EntryKind, decode_entry, encode_entry};

#[cfg(any(windows, feature = "testing"))]
pub mod acl;
#[cfg(windows)]
pub mod windows;

/// The pack layout; a change misses instead of misreading.
const LAYOUT: u16 = 1;
/// How many writes of its pack a function may sit out before it is
/// dropped, so undoing a recent edit finds the code from before it.
pub const MAX_IDLE: u8 = 8;
/// The one section of a pack: its functions.
const FUNCTIONS: u16 = 1;
/// The one section of an image entry: a module wasmtime serialized whole.
const IMAGE: u16 = 2;

/// The bytes of Cranelift's key of a function. The key of its Wasm is longer.
const CLIF_KEY: usize = 32;

/// Where packs live: the compiled cache, or a test's memory.
pub trait Packs: Send + Sync {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>>;
    fn write(&self, key: &Hash128, bytes: &[u8]);
}

/// The compiled cache's private `clpack` entries of the running user.
#[cfg(unix)]
struct Private {
    store: hd_cache::DiskStore,
    owner: u32,
}

#[cfg(unix)]
impl Packs for Private {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>> {
        self.store.get_private(EntryKind::Clpack, key, self.owner)
    }
    fn write(&self, key: &Hash128, bytes: &[u8]) {
        self.store.put_private(EntryKind::Clpack, key, bytes);
    }
}

/// The compiled cache's private `clpack` entries of the running user, in
/// a directory that only the user can change (`install_code_cache`).
#[cfg(windows)]
struct Private {
    store: hd_cache::DiskStore,
    user: Vec<u8>,
}

#[cfg(windows)]
impl Packs for Private {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>> {
        let alone = |file: &std::fs::File| windows::owned_alone(file, &self.user);
        self.store.get_private(EntryKind::Clpack, key, alone)
    }
    fn write(&self, key: &Hash128, bytes: &[u8]) {
        let create = |tmp: &std::path::Path| windows::create_private(tmp, &self.user);
        self.store
            .put_private(EntryKind::Clpack, key, bytes, create);
    }
}

/// A test's packs in memory.
#[cfg(feature = "testing")]
impl Packs for hd_cache::MemoryStore {
    fn read(&self, key: &Hash128) -> Option<Arc<[u8]>> {
        hd_cache::CacheStore::get(self, EntryKind::Clpack, key)
    }
    fn write(&self, key: &Hash128, bytes: &[u8]) {
        hd_cache::CacheStore::put(self, EntryKind::Clpack, key, bytes);
    }
}

struct Installed {
    packs: Option<Arc<dyn Packs>>,
    holders: usize,
}

static INSTALLED: Mutex<Installed> = Mutex::new(Installed {
    packs: None,
    holders: 0,
});

static HITS: AtomicU64 = AtomicU64::new(0);
static KNOWN: AtomicU64 = AtomicU64::new(0);
static COMPILED: AtomicU64 = AtomicU64::new(0);

/// Keeps the code cache installed; the last one to drop removes it.
#[must_use = "the code cache stays installed only while this lives"]
pub struct CodeCache(());

impl Drop for CodeCache {
    fn drop(&mut self) {
        finish_writing();
        let removed = {
            let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
            installed.holders -= 1;
            if installed.holders == 0 {
                installed.packs.take()
            } else {
                None
            }
        };
        // The store settles outside the lock.
        drop(removed);
    }
}

/// Keeps compiled code in `store`'s `clpack` entries for the engines made
/// while the returned value lives. A store already installed stays, and
/// `store` is dropped. `None` where no pack is kept: on Windows when the
/// store's `clpack` directory is not the running user's alone (a miss, as
/// a refused entry is), and on a platform with neither check.
#[must_use]
pub fn install_code_cache(store: hd_cache::DiskStore) -> Option<CodeCache> {
    owned(store).map(install)
}

/// The packs of `store`, where only the running user can write one.
#[cfg_attr(
    unix,
    expect(clippy::unnecessary_wraps, reason = "Windows refuses some")
)]
pub(crate) fn owned(store: hd_cache::DiskStore) -> Option<Arc<dyn Packs>> {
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
        let dir = store.root().join(EntryKind::Clpack.as_str());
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
    /// Those of them that their Wasm found, which were not translated.
    pub known: u64,
    /// Functions Cranelift compiled while a pack was open.
    pub compiled: u64,
}

/// The code cache's counts so far in this process.
#[must_use]
pub fn code_cache_stats() -> CodeCacheStats {
    CodeCacheStats {
        hits: HITS.load(Ordering::Relaxed),
        known: KNOWN.load(Ordering::Relaxed),
        compiled: COMPILED.load(Ordering::Relaxed),
    }
}

/// Turns the code cache on for an engine made from `config` when a store
/// is installed; the engine's [`salt`] then goes to [`compile`].
pub(crate) fn configure(config: &mut wasmtime::Config) -> bool {
    installed().is_some() && configure_with(config).is_ok()
}

/// Turns Cranelift's function cache on in `config`, which keeps wasmtime's
/// default pipeline: each function is translated and compiled at once, in a
/// pooled context, so a compile holds the module's output and one function
/// per thread. (`Inlining::Intrinsics` instead holds the CLIF and the
/// compiler context of every function until the module is linked: past
/// 11 GB for the 25,000 functions of the compiler's own tests.) Cranelift
/// 0.139 (wasmtime#15398) clears the exception table a trampoline leaves in
/// its context, so the keys do not depend on what a thread compiled before.
pub fn configure_with(config: &mut wasmtime::Config) -> wasmtime::Result<()> {
    config.enable_incremental_compilation(Arc::new(OpenPack))?;
    Ok(())
}

/// The part of a pack key that stands for `engine`'s compilation settings.
#[must_use]
pub fn salt(engine: &wasmtime::Engine) -> Hash128 {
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
    let mut feed = Feed(StableHasher::new("wasmtime-engine"));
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

/// Compiles `wasm` on `engine`, an engine [`configure`] turned the cache
/// on for, with the installed store's pack of the module.
pub(crate) fn compile(
    engine: &wasmtime::Engine,
    salt: Hash128,
    wasm: &[u8],
    jobs: usize,
) -> wasmtime::Result<wasmtime::Module> {
    match installed() {
        Some(packs) => compile_with_jobs(&*packs, engine, salt, wasm, jobs).0,
        None => compile_module(engine, wasm, jobs),
    }
}

/// [`compile`] over `packs`, with this compile's counts.
#[cfg(feature = "testing")]
pub fn compile_with(
    packs: &dyn Packs,
    engine: &wasmtime::Engine,
    salt: Hash128,
    wasm: &[u8],
) -> (wasmtime::Result<wasmtime::Module>, CodeCacheStats) {
    compile_with_jobs(packs, engine, salt, wasm, 1)
}

/// [`compile_with`] with a caller's compiler-worker budget.
pub fn compile_with_jobs(
    packs: &dyn Packs,
    engine: &wasmtime::Engine,
    salt: Hash128,
    wasm: &[u8],
    jobs: usize,
) -> (wasmtime::Result<wasmtime::Module>, CodeCacheStats) {
    let key = pack_key("clpack", salt, wasm);
    with_pack(packs, key, salt, || compile_module(engine, wasm, jobs))
}

/// Like a release rebuild, use the previous test program's pack even
/// after an edit. The pack name has no say in whether a function hits.
///
/// With more than one job, a thread writes the changed pack while the
/// program runs ([`finish_writing`]).
pub fn compile_test_with(
    packs: &Arc<dyn Packs>,
    engine: &wasmtime::Engine,
    salt: Hash128,
    program: Hash128,
    wasm: &[u8],
    jobs: usize,
) -> (wasmtime::Result<wasmtime::Module>, CodeCacheStats) {
    let key = test_key(salt, program);
    let functions = ahead(key).or_else(|| read(&**packs, key));
    let session = Session::of(functions);
    let compiled = in_session(&session, || compile_module(engine, wasm, jobs));
    let stats = lock(&session).stats;
    if compiled.is_ok() && lock(&session).dirty {
        let packs = Arc::clone(packs);
        let write = move || write(&*packs, key, salt, &lock(&session));
        if jobs > 1 {
            // cost: one thread for each test program that got a function.
            lock(&WRITING).push(std::thread::spawn(write));
        } else {
            write();
        }
    }
    (compiled, stats)
}

fn test_key(salt: Hash128, program: Hash128) -> Hash128 {
    pack_key("test-program", salt, &program.0.to_le_bytes())
}

/// The threads that write a test program's pack.
static WRITING: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// Waits until the packs of the test programs compiled so far are written.
pub fn finish_writing() {
    let threads = std::mem::take(&mut *lock(&WRITING));
    for thread in threads {
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    }
}

/// A pack's functions, by key.
pub type Functions = HashMap<Box<[u8]>, Function>;

/// The pack that a thread reads before its program is built.
type Ahead = std::thread::JoinHandle<Option<(Hash128, Functions)>>;
static AHEAD: Mutex<Option<Ahead>> = Mutex::new(None);

/// Reads the pack of test program `program` on a thread, for an engine made
/// from `config`, whose compile then takes it. A hint: where it names another
/// pack than the compile does, that one reads its own.
pub(crate) fn read_ahead(
    packs: Arc<dyn Packs>,
    config: impl FnOnce() -> Option<wasmtime::Config> + Send + 'static,
    program: Hash128,
) {
    let read = move || {
        let engine = wasmtime::Engine::new(&config()?).ok()?;
        let key = test_key(salt(&engine), program);
        read(&*packs, key).map(|functions| (key, functions))
    };
    *lock(&AHEAD) = Some(std::thread::spawn(read));
}

/// The functions of pack `key`, when a thread read it ahead.
fn ahead(key: Hash128) -> Option<Functions> {
    let thread = lock(&AHEAD).take()?;
    let (of, functions) = thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
    (of == key).then_some(functions)
}

fn lock<T>(of: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The release image of `wasm` (`Engine::precompile_module`) on `engine`,
/// an engine [`configure_with`] turned the cache on for, over the pack
/// of `artifact`, with this compile's counts. The image is the one a
/// compile without packs makes: a hit is the machine code Cranelift
/// emitted for the same key.
pub fn precompile_with(
    packs: &dyn Packs,
    engine: &wasmtime::Engine,
    salt: Hash128,
    artifact: &[u8],
    wasm: &[u8],
    jobs: usize,
) -> (wasmtime::Result<Vec<u8>>, CodeCacheStats) {
    let key = pack_key("release", salt, artifact);
    with_pack(packs, key, salt, || {
        with_compiler_pool(jobs, || engine.precompile_module(wasm))
    })
}

/// Runs `compile` with pack `key` open, then writes the pack again if
/// Cranelift compiled any function and `compile` succeeded.
fn with_pack<T>(
    packs: &dyn Packs,
    key: Hash128,
    salt: Hash128,
    compile: impl FnOnce() -> wasmtime::Result<T>,
) -> (wasmtime::Result<T>, CodeCacheStats) {
    let session = Session::of(read(packs, key));
    let compiled = in_session(&session, compile);
    let session = lock(&session);
    if compiled.is_ok() && session.dirty {
        write(packs, key, salt, &session);
    }
    (compiled, session.stats)
}

fn read(packs: &dyn Packs, key: Hash128) -> Option<Functions> {
    decode(&packs.read(&key)?, key)
}

fn write(packs: &dyn Packs, key: Hash128, salt: Hash128, session: &Session) {
    packs.write(&key, &encode(key, salt, &session.functions));
}

/// Runs `compile` with `session` open, and adds its counts to the process's.
fn in_session<T>(session: &Arc<Mutex<Session>>, compile: impl FnOnce() -> T) -> T {
    let _scope = SessionScope::enter(Some(Arc::clone(session)));
    let compiled = compile();
    let stats = lock(session).stats;
    HITS.fetch_add(stats.hits, Ordering::Relaxed);
    KNOWN.fetch_add(stats.known, Ordering::Relaxed);
    COMPILED.fetch_add(stats.compiled, Ordering::Relaxed);
    compiled
}

/// [`compile`] for a module hd built itself (the property engine,
/// `Goal::Engine`): a warm run loads the whole module from its image, as
/// wasmtime's own module cache does (`CodeBuilder::compile_cached`), and
/// translates no function. A user's program never takes this path; its
/// native form is a `.cwasm` (#2385).
///
/// The image is native code, so it lives only where packs do: where
/// [`install_code_cache`] installs no store, the module compiles on every
/// run, as every module does there.
pub(crate) fn compile_image(
    engine: &wasmtime::Engine,
    salt: Option<Hash128>,
    wasm: &[u8],
    jobs: usize,
) -> wasmtime::Result<wasmtime::Module> {
    compile_image_with(installed().as_deref(), engine, salt, wasm, jobs).0
}

/// [`compile_image`] over `packs`, with this compile's counts: none on a
/// hit, which costs one hash of `wasm`, one read and a copy of the image
/// into code memory. A miss compiles through the pack and stores the image.
/// Without packs, or on an engine without the cache (`salt` is `None`), it
/// compiles and keeps nothing.
pub fn compile_image_with(
    packs: Option<&dyn Packs>,
    engine: &wasmtime::Engine,
    salt: Option<Hash128>,
    wasm: &[u8],
    jobs: usize,
) -> (wasmtime::Result<wasmtime::Module>, CodeCacheStats) {
    let (Some(packs), Some(salt)) = (packs, salt) else {
        return (
            compile_module(engine, wasm, jobs),
            CodeCacheStats::default(),
        );
    };
    let key = pack_key("image", salt, wasm);
    let loaded = packs.read(&key).and_then(|bytes| {
        let (header, sections) = decode_entry(&bytes).ok()?;
        let [(section, image)] = sections[..] else {
            return None;
        };
        (header.layout == LAYOUT && header.key == key && section.kind == IMAGE)
            .then(|| crate::precompiled::load_image(engine, image))?
    });
    if let Some(module) = loaded {
        return (Ok(module), CodeCacheStats::default());
    }
    let (compiled, stats) = compile_with_jobs(packs, engine, salt, wasm, jobs);
    if let Ok(Ok(image)) = compiled.as_ref().map(wasmtime::Module::serialize) {
        let sections = [(IMAGE, 1, &image[..])];
        packs.write(
            &key,
            &encode_entry(EntryKind::Clpack, LAYOUT, key, salt, 0, &sections),
        );
    }
    (compiled, stats)
}

/// One function's machine code, as Cranelift serialized it.
pub struct Function {
    pub code: Box<[u8]>,
    /// Looked up or compiled by this compile.
    pub used: bool,
    /// The writes of its pack since a compile last used it.
    pub idle: u8,
}

/// The pack of one module, shared only by that compile's workers.
#[derive(Default)]
struct Session {
    functions: Functions,
    /// The pack got a function: it is written again.
    dirty: bool,
    stats: CodeCacheStats,
}

impl Session {
    fn of(functions: Option<Functions>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            functions: functions.unwrap_or_default(),
            ..Self::default()
        }))
    }
}

thread_local! {
    static SESSION: RefCell<Option<Arc<Mutex<Session>>>> = const { RefCell::new(None) };
}

/// Restores the caller's session even if compilation unwinds.
struct SessionScope(Option<Arc<Mutex<Session>>>);

impl SessionScope {
    fn enter(session: Option<Arc<Mutex<Session>>>) -> Self {
        Self(SESSION.replace(session))
    }
}

impl Drop for SessionScope {
    fn drop(&mut self) {
        SESSION.set(self.0.take());
    }
}

/// Runs only after the in-process module cache misses. The serial path
/// never creates a Rayon pool. Wasmtime uses the current scoped pool,
/// whose workers inherit the same pack through Rayon's scoped-TLS pattern
/// (`ThreadPoolBuilder::build_scoped`), rather than the global pool.
pub(crate) fn compile_module(
    engine: &wasmtime::Engine,
    wasm: &[u8],
    jobs: usize,
) -> wasmtime::Result<wasmtime::Module> {
    let _trace = hd_base::trace::span("phase", || format!("wasmtime compile jobs={}", jobs.max(1)));
    with_compiler_pool(jobs, || wasmtime::Module::new(engine, wasm))
}

/// Runs `compile` on a pool of its own, of `jobs` workers.
///
/// A worker of another pool that waits for this one would run that pool's
/// other tasks meanwhile, on top of the locks its caller holds: the map that
/// parses files compiles the parser's image under one, which the next file
/// waits for. So a worker's call waits on a thread that is in no pool.
pub fn with_compiler_pool<T: Send>(
    jobs: usize,
    compile: impl FnOnce() -> wasmtime::Result<T> + Send,
) -> wasmtime::Result<T> {
    if jobs <= 1 {
        return compile();
    }
    let session = SESSION.with_borrow(Clone::clone);
    let run = || {
        rayon::ThreadPoolBuilder::new()
            .num_threads(jobs)
            .thread_name(|i| format!("hd-cranelift-{i}"))
            .build_scoped(
                |thread| {
                    let _scope = SessionScope::enter(session.clone());
                    thread.run();
                },
                |pool| pool.install(compile),
            )
            .map_err(wasmtime::Error::new)?
    };
    if rayon::current_thread_index().is_none() {
        return run();
    }
    // cost: one thread per module compiled, beside the pool's `jobs`.
    std::thread::scope(|scope| scope.spawn(run).join())
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// Cranelift's view of the pack: the function store wasmtime calls while
/// it compiles, on the compiling thread.
#[derive(Debug)]
struct OpenPack;

impl wasmtime::CacheStore for OpenPack {
    fn get(&self, key: &[u8]) -> Option<Cow<'_, [u8]>> {
        SESSION.with_borrow(|session| {
            let mut session = session
                .as_ref()?
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let code = {
                let function = session.functions.get_mut(key)?;
                function.used = true;
                function.code.to_vec()
            };
            if key.len() == CLIF_KEY {
                session.stats.hits += 1;
            } else {
                session.stats.known += 1;
            }
            Some(Cow::Owned(code))
        })
    }

    fn insert(&self, key: &[u8], value: Vec<u8>) -> bool {
        SESSION.with_borrow(|session| {
            let Some(session) = session.as_ref() else {
                return false;
            };
            let mut session = session.lock().unwrap_or_else(PoisonError::into_inner);
            session.stats.compiled += u64::from(key.len() == CLIF_KEY);
            session.dirty = true;
            session.functions.insert(
                key.into(),
                Function {
                    code: value.into(),
                    used: true,
                    idle: 0,
                },
            );
            true
        })
    }
}

/// A pack: its functions in key order, each as its idle count, key
/// length, key, code length and code. A function this compile did not use
/// ages by one write, and one idle for more than [`MAX_IDLE`] is dropped.
#[must_use]
pub fn encode(key: Hash128, salt: Hash128, functions: &Functions) -> Vec<u8> {
    let mut kept: Vec<_> = functions
        .iter()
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
    encode_entry(
        EntryKind::Clpack,
        LAYOUT,
        key,
        salt,
        0,
        &[(FUNCTIONS, rows, &body)],
    )
}

/// The functions of a pack stored under `key`; `None` for anything else,
/// which is a miss.
#[must_use]
pub fn decode(bytes: &[u8], key: Hash128) -> Option<Functions> {
    let (header, sections) = decode_entry(bytes).ok()?;
    if header.kind != EntryKind::Clpack || header.layout != LAYOUT || header.key != key {
        return None;
    }
    let [(section, mut body)] = sections[..] else {
        return None;
    };
    if section.kind != FUNCTIONS {
        return None;
    }
    let mut functions = HashMap::default();
    for _ in 0..section.rows {
        let [idle] = *take(&mut body, 1)? else {
            return None;
        };
        let k = take_part(&mut body)?;
        let code = take_part(&mut body)?;
        functions.insert(
            k.into(),
            Function {
                code: code.into(),
                used: false,
                idle,
            },
        );
    }
    Some(functions)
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
