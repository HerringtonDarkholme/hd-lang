mod tests {
    use hd_run_wasmtime::internals::checked_report::Report;
    #[test]
    fn shared_glue_ids_keep_their_kinds_and_full_width_counts() {
        let report = Report::decode(&[1, 1, 0, 0, 0, 1, 2, 0, 0, 0, 2]).unwrap();
        let mut counts = vec![0; 24];
        counts[8..16].copy_from_slice(&(1u64 << 40).to_le_bytes());
        counts[16..24].copy_from_slice(&3u64.to_le_bytes());
        assert_eq!(
            report.format(&counts).unwrap(),
            "cycles freed: 1099511627776 closure envs, 3 local cells, 0 frames, 0 waker/all nodes, 0 list/map buffers, 0 list/map headers, 0 objects\n"
        );
    }
    #[test]
    fn malformed_metadata_is_ignored() {
        for data in [
            &[2][..],
            &[1, 1][..],
            &[1, 0, 0, 0, 0, 1][..],
            &[1, 1, 0, 0, 0, 7][..],
            &[1, 1, 0, 0, 0, 1, 1, 0, 0, 0, 2][..],
        ] {
            assert!(Report::decode(data).is_none());
        }
        assert!(Report::read(b"\0asm\x01\0\0\0\0\xff").is_none());
    }
}
