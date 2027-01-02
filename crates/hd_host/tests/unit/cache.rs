mod tests {
    use std::sync::Arc;

    use hd_host::internals::ModuleExt;
    use hd_host::{EngineConfig, NativeEngine};

    use crate::guest::Guest;

    /// A program of its own for each number.
    fn numbered(n: u32) -> Vec<u8> {
        Guest {
            status: n.cast_signed(),
            ..Guest::default()
        }
        .file()
    }

    #[test]
    fn identical_bytes_compile_once_across_wrappers() {
        let bytes = numbered(0);
        // Two separate wrappers, one shared engine: one compilation.
        let config = EngineConfig {
            compilation_jobs: 2,
            ..Default::default()
        };
        let first = NativeEngine::new(config).unwrap();
        let second = NativeEngine::new(config).unwrap();
        let a = first.load(&bytes).unwrap();
        let b = second.load(&bytes).unwrap();
        assert!(Arc::ptr_eq(a.code(), b.code()));
        // Different bytes still compile separately.
        let other = first.load(&numbered(1)).unwrap();
        assert!(!Arc::ptr_eq(a.code(), other.code()));
    }

    #[test]
    fn distinct_configs_compile_separately() {
        // A different engine config must not alias the default's artifact.
        let bytes = numbered(0);
        let default_engine = NativeEngine::new(EngineConfig::default()).unwrap();
        let release_engine = NativeEngine::new(EngineConfig::run(None, false)).unwrap();
        let a = default_engine.load(&bytes).unwrap();
        let b = release_engine.load(&bytes).unwrap();
        assert!(!Arc::ptr_eq(a.code(), b.code()));
    }

    #[test]
    fn entries_past_the_bound_evict_oldest_first() {
        const EXTRA: u32 = 8;
        let total = u32::try_from(hd_host::internals::cache::CAPACITY).unwrap() + EXTRA;
        let engine = NativeEngine::new(EngineConfig::default()).unwrap();
        // Fill past the bound with distinct modules, hitting each once.
        let first = engine.load(&numbered(0)).unwrap();
        for n in 1..total {
            engine.load(&numbered(n)).unwrap();
        }
        // The oldest entry evicted: reloading recompiles.
        let recompiled = engine.load(&numbered(0)).unwrap();
        assert!(!Arc::ptr_eq(first.code(), recompiled.code()));
        // A recent entry still hits the shared compilation, twice in a row.
        let last = total - 1;
        let kept = engine.load(&numbered(last)).unwrap();
        assert!(Arc::ptr_eq(
            kept.code(),
            engine.load(&numbered(last)).unwrap().code()
        ));
    }
}
