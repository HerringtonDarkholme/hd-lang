mod tests {
    use hd_run_wasmtime::internals::testing::property::{Trial, shrink};

    #[test]
    fn shrinking_keeps_failing_recorded_streams_and_respects_budget() {
        let mut tried = Vec::new();
        let best = shrink(vec![10_i64], 100, Vec::as_slice, |stream| {
            tried.push(stream.to_vec());
            Ok(if stream.len() == 1 && stream[0] >= 3 {
                Trial::Candidate(stream.to_vec())
            } else {
                Trial::NotFailed
            })
        })
        .expect("shrink");
        assert_eq!(best, [3]);
        assert!(tried.len() <= 100);
        assert_eq!(tried.first(), Some(&Vec::new()));
        let mut attempts = 0;
        let unchanged = shrink(vec![9_i64; 4], 2, Vec::as_slice, |_| {
            attempts += 1;
            Ok(Trial::NotFailed)
        })
        .expect("bounded shrink");
        assert_eq!(attempts, 2);
        assert_eq!(unchanged, [9; 4]);
        assert_eq!(
            shrink(vec![5_i64], 0, Vec::as_slice, |_| panic!(
                "zero budget never runs"
            ))
            .expect("zero"),
            [5]
        );
    }
}
