//! How a link's instances split into requests to the emitter.

use hd_wasm::testing::emission::{BATCH, batches};

/// Every instance is in one part, in order, and no part is far above an
/// equal share.
#[test]
fn batches_split_the_instances_by_weight() {
    let weights: Vec<usize> = (0..10_000).map(|k| 1 + k * 7919 % 400).collect();
    let total: usize = weights.iter().sum();
    for threads in [1, 2, 4, 16] {
        let parts = batches(weights.iter().copied(), threads);
        assert!(parts.len() <= if threads == 1 { 1 } else { 2 * threads });
        let mut next = 0;
        for part in &parts {
            assert_eq!(part.start, next);
            next = part.end;
            let held: usize = weights[part.clone()].iter().sum();
            assert!(threads == 1 || held <= total / threads);
        }
        assert_eq!(next, weights.len());
    }
    let one = batches([BATCH / 2, BATCH / 4].into_iter(), 8);
    assert_eq!((one.len(), &one[0]), (1, &(0..2)));
    assert!(batches(std::iter::empty(), 8).is_empty());
}
