//! The heap that a program's threads share never moves, so it has room to
//! grow only within its reservation.
use hd_run_wasmtime::EngineConfig;
use hd_run_wasmtime::internals::wasmtime_config;
use wasmtime::{Engine, MemoryTypeBuilder, SharedMemory};

#[test]
fn a_shared_wasm64_heap_grows_to_all_it_declares() -> Result<(), Box<dyn std::error::Error>> {
    let engine = Engine::new(&wasmtime_config(EngineConfig::default()))?;
    // `hd_driver::wasm::shared_heap_pages(WasmTarget::Wasm64)`: 16 GiB.
    let most = 0x40000;
    let ty = MemoryTypeBuilder::new()
        .memory64(true)
        .shared(true)
        .min(1)
        .max(Some(most))
        .build()?;
    // cost: address space alone, since no page is touched.
    let heap = SharedMemory::new(&engine, ty)?;
    assert_eq!(heap.grow(most - 1)?, 1);
    assert_eq!(heap.size(), most);
    assert!(heap.grow(1).is_err(), "no page past what it declares");
    Ok(())
}
