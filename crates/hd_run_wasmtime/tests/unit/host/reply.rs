use hd_run_wasmtime::EngineConfig;
use hd_run_wasmtime::internals::host::heap_bytes;
use hd_run_wasmtime::internals::wasmtime_config;
use wasm_encoder::{ConstExpr, DataSection, EntityType, ImportSection, MemoryType, Module};

/// A one-page shared heap whose bytes 8..12 are 1, 2, 3, 4, as a threaded
/// program's guest writes them: by a module that imports it.
fn shared_heap() -> (wasmtime::Store<()>, wasmtime::Extern) {
    let engine = wasmtime::Engine::new(&wasmtime_config(EngineConfig::default())).unwrap();
    let ty = MemoryType {
        minimum: 1,
        maximum: Some(1),
        memory64: false,
        shared: true,
        page_size_log2: None,
    };
    let mut imports = ImportSection::new();
    imports.import("hd:rt", "heap", EntityType::Memory(ty));
    let mut data = DataSection::new();
    data.active(0, &ConstExpr::i32_const(8), [1, 2, 3, 4]);
    let mut wasm = Module::new();
    wasm.section(&imports).section(&data);
    let module = wasmtime::Module::new(&engine, wasm.finish()).unwrap();
    let heap =
        wasmtime::SharedMemory::new(&engine, wasmtime::MemoryType::shared(1, 1).unwrap()).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    store.set_epoch_deadline(1);
    wasmtime::Instance::new(&mut store, &module, &[heap.clone().into()]).unwrap();
    (store, heap.into())
}

/// A threaded program's draw buffer is read from its shared heap
/// (`std-testing.runner.buffer`), and a read past the heap's end is none.
#[test]
fn a_shared_heap_is_read_within_its_bounds() {
    let (store, heap) = shared_heap();
    let read = |address, length| heap_bytes(&store, Some(&heap), address, length);
    assert_eq!(read(8, 4), Some(vec![1, 2, 3, 4]));
    assert_eq!(read(6, 3), Some(vec![0, 0, 1]));
    assert_eq!(read(0, 0), Some(vec![]));
    assert_eq!(read(65_532, 4), Some(vec![0; 4]), "the last bytes");
    assert_eq!(read(65_533, 4), None, "one byte past the end");
    assert_eq!(read(65_536, 0), Some(vec![]), "empty at the end");
    assert_eq!(read(65_537, 0), None, "past the end");
    assert_eq!(read(usize::MAX, usize::MAX), None, "an overflowing end");
}
