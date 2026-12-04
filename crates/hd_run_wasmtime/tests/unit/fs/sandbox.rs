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

#[test]
fn tree_removal_visits_wide_and_deep_entries_once() -> std::io::Result<()> {
    use cap_std::{ambient_authority, fs::Dir};
    use hd_run_wasmtime::internals::fs::sandbox::remove_tree_counted;
    for owned in [false, true] {
        for width in [100, 1000] {
            let root = tempfile::tempdir()?;
            let tree = root.path().join("tree");
            std::fs::create_dir(&tree)?;
            for n in 0..width {
                std::fs::write(tree.join(n.to_string()), b"x")?;
            }
            let mut at = tree.clone();
            for _ in 0..20 {
                at.push("nested");
                std::fs::create_dir(&at)?;
            }
            let parent = Dir::open_ambient_dir(root.path(), ambient_authority())?;
            assert_eq!(
                remove_tree_counted(parent, std::path::Path::new("tree"), owned)?,
                width + 21
            );
            assert!(!tree.exists());
        }
    }
    Ok(())
}
