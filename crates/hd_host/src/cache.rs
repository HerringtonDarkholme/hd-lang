//! Compiled-module caches for both engine paths.
//!
//! These caches compile identical bytes once: pending-first-poll fixtures and
//! test-harness cases load the same module twice.
//!
//! A module may only run on the engine that compiled it (`Engine::same` is
//! pointer equality), so sharing is engine-anchored: a cache belongs to one
//! engine and is only consulted with that engine. Hash collisions cannot alias modules: the map key is the source bytes
//! themselves, compared on every lookup.
//!
//! The on-demand engines are shared process-wide per configuration, and every
//! on-demand user shares one module cache per configuration. A `TestEngine`
//! has a cache of its own, which goes with it.
//!
//! These dev/test caches hold modules in process only. Their machine code
//! persists function by function when `code_cache.rs` is installed. Native
//! release artifacts use the separate `precompiled.rs` boundary and bypass
//! both caches.

use hd_base::HashMap;
#[cfg(feature = "compiler")]
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::EngineConfig;

/// Compiled modules for one engine, bound to a small LRU so a process
/// that loads many distinct modules (a future REPL reading one program
/// per input) cannot retain all of them. Lookups hash and compare the
/// source bytes; compilation happens outside the map lock so parallel
/// workers compiling distinct modules never serialize, and a lost race
/// compiles twice but still shares one winner.
///
/// Why an entry count, and why this size: adjacent repeats (the
/// pending-first-poll pairs, compiled twice in a row) hit with any bound
/// past one; 128 entries is about sixteen full rounds of eight workers,
/// so recurring modules (named children reused across cases) usually
/// survive the interleaving; and 128 artifacts bound our retention to
/// tens of megabytes worst case. Eviction drops only our reference:
/// live instances keep their code alive themselves.
#[cfg(feature = "compiler")]
#[derive(Default)]
pub(crate) struct ModuleCache {
    modules: OnceLock<Mutex<CacheState>>,
}

/// Fits in the suite's noise: the suite compiles about a thousand
/// distinct modules, so almost every load is a miss either way; the bound
/// pays off wherever bytes repeat.
#[cfg(feature = "compiler")]
pub const CAPACITY: usize = 128;

#[cfg(feature = "compiler")]
#[derive(Default)]
struct CacheState {
    map: HashMap<Arc<[u8]>, Arc<hd_engine::Module>>,
    /// Least-recently used first; every hit moves its key to the back.
    order: VecDeque<Arc<[u8]>>,
}

#[cfg(feature = "compiler")]
impl ModuleCache {
    pub(crate) fn get_or_compile(
        &self,
        engine: &hd_engine::Engine,
        wasm: &[u8],
    ) -> hd_engine::Result<Arc<hd_engine::Module>> {
        self.get_or_build(wasm, || crate::code_cache::compile(engine, wasm))
    }

    pub(crate) fn test_program(
        &self,
        engine: &hd_engine::Engine,
        wasm: &[u8],
        program: hd_base::Hash128,
    ) -> hd_engine::Result<Arc<hd_engine::Module>> {
        self.get_or_build(wasm, || {
            let Some(packs) = crate::code_cache::installed() else {
                return crate::code_cache::compile(engine, wasm);
            };
            let (module, stats) =
                crate::code_cache::compile_test_with(&*packs, engine, program, wasm);
            drop(hd_base::trace::span("phase", || {
                format!(
                    "native test: compiled {}, reused {}",
                    stats.compiled, stats.hits
                )
            }));
            module
        })
    }

    fn get_or_build(
        &self,
        wasm: &[u8],
        build: impl FnOnce() -> hd_engine::Result<hd_engine::Module>,
    ) -> hd_engine::Result<Arc<hd_engine::Module>> {
        let modules = self
            .modules
            .get_or_init(|| Mutex::new(CacheState::default()));
        {
            let mut state = modules.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(hit) = state.map.get(wasm).map(Arc::clone) {
                Self::touch(&mut state.order, wasm);
                return Ok(hit);
            }
        }
        let compiled = Arc::new(build()?);
        let mut state = modules.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = state.map.get(wasm).map(Arc::clone) {
            Self::touch(&mut state.order, wasm);
            return Ok(hit);
        }
        let key: Arc<[u8]> = wasm.into();
        state.map.insert(Arc::clone(&key), Arc::clone(&compiled));
        state.order.push_back(key);
        while state.map.len() > CAPACITY {
            if let Some(oldest) = state.order.pop_front() {
                state.map.remove(&oldest);
            } else {
                break;
            }
        }
        Ok(compiled)
    }

    fn touch(order: &mut VecDeque<Arc<[u8]>>, wasm: &[u8]) {
        if let Some(position) = order.iter().position(|key| &key[..] == wasm) {
            let key = order.remove(position).expect("found position");
            order.push_back(key);
        }
    }
}

/// One shared on-demand engine and its module cache.
pub(crate) struct Shared {
    pub(crate) engine: Arc<hd_engine::Engine>,
    #[cfg(feature = "compiler")]
    pub(crate) cache: ModuleCache,
}

static ON_DEMAND: OnceLock<Mutex<HashMap<EngineConfig, Arc<Shared>>>> = OnceLock::new();

fn on_demand_engines() -> &'static Mutex<HashMap<EngineConfig, Arc<Shared>>> {
    ON_DEMAND.get_or_init(|| Mutex::new(HashMap::default()))
}

fn build_shared(config: &EngineConfig) -> Result<Arc<Shared>, String> {
    let engine = hd_engine::Engine::new(&crate::engine_config(*config));
    let engine = Arc::new(engine.map_err(|e| format!("{e:#}"))?);
    Ok(Arc::new(Shared {
        #[cfg(feature = "compiler")]
        cache: ModuleCache::default(),
        engine,
    }))
}

/// The shared on-demand engine for `config`, creating it on first use.
///
/// The four standard configurations (`(epochs, metered)` with default stack,
/// one compilation thread, and no profiler) use a direct 4-slot `OnceLock`
/// array so precompiled loads pay zero `HashMap` or `Mutex` overhead; other
/// configurations share the same `Shared` representation in `ON_DEMAND`.
pub(crate) fn ondemand(config: &EngineConfig) -> Result<Arc<Shared>, String> {
    if config.profiler.is_none()
        && config.compilation_jobs == 1
        && !config.linked
        && config.max_wasm_stack == EngineConfig::default().max_wasm_stack
    {
        static FAST: [OnceLock<Result<Arc<Shared>, String>>; 4] = [
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
        ];
        let slot = (usize::from(config.epochs) << 1) | usize::from(config.metered);
        return FAST[slot]
            .get_or_init(|| build_shared(config))
            .as_ref()
            .map(Arc::clone)
            .map_err(Clone::clone);
    }
    if let Some(shared) = on_demand_engines()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(config)
    {
        return Ok(Arc::clone(shared));
    }
    let shared = build_shared(config)?;
    let mut engines = on_demand_engines()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(existing) = engines.get(config) {
        return Ok(Arc::clone(existing));
    }
    engines.insert(*config, Arc::clone(&shared));
    Ok(shared)
}
