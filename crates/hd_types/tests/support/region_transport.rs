//! Internal proof transport, replay, work-count and destruction tests.
use super::*;
use crate::InternPool;

#[test]
fn deep_shared_proofs_drop_iteratively_with_concurrent_last_owners() -> Result<(), &'static str> {
    let global = InternPool::new();
    let pool = global.types();
    let mut proof = RegionObligations::new(pool, None, TyList::EMPTY, Vec::new());
    for _ in 0..10_000 {
        proof = RegionObligations::new(
            pool,
            Some(ImplRef {
                module: ModuleId::from_raw(0),
                row: 0,
            }),
            TyList::EMPTY,
            vec![(0, proof)],
        );
    }
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let spawn = |proof, barrier: std::sync::Arc<std::sync::Barrier>| {
        std::thread::Builder::new()
            .stack_size(64 * 1024)
            .spawn(move || {
                barrier.wait();
                drop(proof);
            })
    };
    let a = spawn(proof.clone(), barrier.clone()).map_err(|_| "start first worker")?;
    let b = spawn(proof, barrier).map_err(|_| "start second worker")?;
    a.join().map_err(|_| "first worker failed")?;
    b.join().map_err(|_| "second worker failed")?;
    Ok(())
}
