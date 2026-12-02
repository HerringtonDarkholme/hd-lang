mod timestamp_tests {
    use hd_run_wasmtime::internals::fs::sandbox::{changed_millis, modified_millis};
    use std::time::UNIX_EPOCH;
    use std::{io, time::Duration};

    #[test]
    fn change_times_combine_signed_seconds_and_nanos_before_truncation() {
        assert_eq!(changed_millis(0, 0), Some(0));
        assert_eq!(changed_millis(123, 456_789_000), Some(123_456));
        assert_eq!(changed_millis(-1, 999_999_999), Some(0));
        assert_eq!(changed_millis(-1, 999_000_000), Some(-1));
        assert_eq!(changed_millis(-2, 500_000_000), Some(-1500));
        assert_eq!(changed_millis(i64::MAX, 0), None);
        assert_eq!(changed_millis(i64::MIN, 0), None);
        assert_eq!(
            changed_millis(9_223_372_036_854_775, 807_000_000),
            Some(i64::MAX)
        );
        assert_eq!(
            changed_millis(-9_223_372_036_854_776, 192_000_000),
            Some(i64::MIN)
        );
    }

    #[test]
    fn modification_times_are_signed_whole_milliseconds_or_absent() {
        assert_eq!(modified_millis(Ok(UNIX_EPOCH)), Some(0));
        assert_eq!(
            modified_millis(Ok(UNIX_EPOCH + Duration::from_millis(123))),
            Some(123)
        );
        assert_eq!(
            modified_millis(Ok(UNIX_EPOCH - Duration::from_millis(123))),
            Some(-123)
        );
        assert_eq!(
            modified_millis(Ok(UNIX_EPOCH - Duration::from_nanos(1))),
            Some(0)
        );
        assert_eq!(
            modified_millis(Err(io::ErrorKind::Unsupported.into())),
            None
        );
        if let Some(time) =
            UNIX_EPOCH.checked_add(Duration::from_millis(i64::MAX.cast_unsigned() + 1))
        {
            assert_eq!(modified_millis(Ok(time)), None);
        }
        let edge = Duration::from_millis(i64::MAX.cast_unsigned() + 1);
        if let Some(time) = UNIX_EPOCH.checked_sub(edge) {
            assert_eq!(modified_millis(Ok(time)), Some(i64::MIN));
        }
        if let Some(time) = UNIX_EPOCH.checked_sub(edge + Duration::from_millis(1)) {
            assert_eq!(modified_millis(Ok(time)), None);
        }
    }
}
