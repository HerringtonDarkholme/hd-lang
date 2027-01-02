//! Epoch checks (#2881): a plain run's code, and a release image, have
//! none; a run with a time limit or sampling has one at the head of each loop,
//! which runs every round. A function that calls no other and has no loop ends
//! by itself, so its entry has none.

use hd_host::EngineConfig;
use hd_host::internals::{engine_config, load_image};

use crate::guest::{Code, Guest, ValType};

/// A program with `count(n)`, a loop that runs `n` rounds and returns 0.
fn counting_loop() -> Vec<u8> {
    let one = &[ValType::I32];
    Guest {
        more: Some(("count", one, one, Code::count_down())),
        ..Guest::default()
    }
    .file()
}

/// The epoch checks one call of `count(rounds)` runs: each one that runs
/// calls the deadline callback, as a deadline that is always due makes it.
fn checks(engine: &hd_engine::Engine, module: &hd_engine::Module, rounds: i32) -> u32 {
    let mut store = hd_engine::Store::new(engine, 0_u32);
    store.epoch_deadline_callback(|mut cx| {
        *cx.data_mut() += 1;
        Ok(hd_engine::UpdateDeadline::Continue(0))
    });
    store.set_epoch_deadline(0);
    let instance = hd_engine::Instance::new(&mut store, module, &[]).expect("instance");
    let count = instance
        .get_typed_func::<i32, i32>(&mut store, "count")
        .expect("count");
    assert_eq!(count.call(&mut store, rounds).expect("count runs"), 0);
    *store.data()
}

fn compiled(config: EngineConfig) -> (hd_engine::Engine, hd_engine::Module) {
    let engine = hd_engine::Engine::new(&engine_config(config)).expect("engine");
    let module = hd_engine::Module::new(&engine, counting_loop()).expect("module");
    (engine, module)
}

#[test]
fn a_plain_release_run_has_no_epoch_check() {
    let (engine, module) = compiled(EngineConfig::run(None, false));
    assert_eq!(checks(&engine, &module, 1000), 0);
}

#[test]
fn a_time_limit_or_sampling_checks_each_round() {
    for (wall_ms, sampling) in [(Some(1000), false), (None, true)] {
        let config = EngineConfig::run(wall_ms, sampling);
        let (engine, module) = compiled(config);
        assert_eq!(
            checks(&engine, &module, 1000),
            1000,
            "{wall_ms:?} {sampling}"
        );
    }
}

#[test]
fn the_release_image_has_no_epoch_check_and_loads_into_no_engine_with_them() {
    let image = hd_host::precompile(&counting_loop(), 1, false).expect("precompile");
    let plain =
        hd_engine::Engine::new(&engine_config(EngineConfig::run(None, false))).expect("engine");
    let module = load_image(&plain, &image).expect("the plain engine loads the image");
    assert_eq!(checks(&plain, &module, 1000), 0);
    let checked = hd_engine::Engine::new(&engine_config(EngineConfig::run(Some(1000), false)))
        .expect("engine");
    assert!(load_image(&checked, &image).is_none());
}
