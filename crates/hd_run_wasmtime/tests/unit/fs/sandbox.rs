mod timestamp_tests {
    #[cfg(unix)]
    use hd_run_wasmtime::internals::fs::sandbox::changed_time;
    use hd_run_wasmtime::internals::fs::sandbox::modified_time;
    use std::time::UNIX_EPOCH;
    use std::{io, time::Duration};

    // Windows tells no change time of a file.
    #[cfg(unix)]
    #[test]
    fn change_times_normalize_the_existing_millisecond_resolution() {
        for (seconds, nanos, expected) in [
            (0, 0, Some((0, 0))),
            (123, 456_789_000, Some((123, 456_000_000))),
            (-1, 999_999_999, Some((0, 0))),
            (-2, 500_000_000, Some((-2, 500_000_000))),
            (i64::MAX, 999_999_999, Some((i64::MAX, 999_000_000))),
            (i64::MIN, 0, Some((i64::MIN, 0))),
        ] {
            assert_eq!(changed_time(seconds, nanos), expected);
        }
        assert_eq!(changed_time(i64::MAX, 1_000_000_000), None);
    }

    #[test]
    fn modification_times_keep_milliseconds_in_normalized_records() {
        assert_eq!(modified_time(Ok(UNIX_EPOCH)), Some((0, 0)));
        assert_eq!(
            modified_time(Ok(UNIX_EPOCH + Duration::from_nanos(123_456_789))),
            Some((0, 123_000_000))
        );
        assert_eq!(
            modified_time(Ok(UNIX_EPOCH - Duration::from_nanos(1))),
            Some((0, 0))
        );
        assert_eq!(modified_time(Err(io::ErrorKind::Unsupported.into())), None);
        let edge = Duration::from_millis(i64::MAX.cast_unsigned() + 1);
        if let Some(time) = UNIX_EPOCH.checked_add(edge) {
            assert_eq!(
                modified_time(Ok(time)),
                Some((9_223_372_036_854_775, 808_000_000))
            );
        }
        if let Some(time) = UNIX_EPOCH.checked_sub(edge) {
            assert_eq!(
                modified_time(Ok(time)),
                Some((-9_223_372_036_854_776, 192_000_000))
            );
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
