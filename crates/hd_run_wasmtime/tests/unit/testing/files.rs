mod tests {
    use hd_run_wasmtime::internals::testing::files::{Files, load_regression, save_regression};
    use hd_run_wasmtime::internals::testing::{Snapshot, TestCase};
    use std::path::PathBuf;

    #[test]
    fn lazy_directories_are_unique_per_body_and_removed_on_cleanup() {
        let mut files = Files::new(&TestCase::default());
        let first = PathBuf::from(files.temp_dir().expect("temp directory"));
        assert!(first.is_absolute());
        assert!(first.is_dir());
        assert_eq!(
            PathBuf::from(files.temp_dir().expect("same directory")),
            first
        );
        files.begin(1, None);
        assert!(!first.exists());
        let second = PathBuf::from(files.temp_dir().expect("new body"));
        assert_ne!(first, second);
        drop(files);
        assert!(!second.exists());
    }

    #[test]
    fn snapshot_names_messages_updates_and_lossy_utf8_match_node() {
        let mut owner = Files::new(&TestCase::default());
        let root = PathBuf::from(owner.temp_dir().expect("root"));
        let snapshot = Snapshot {
            dir: root.join("snapshots"),
            shown: Some("__snapshots__/pkg".into()),
            slug: "a-test".into(),
            update: false,
        };
        let mut files = Files::new(&TestCase {
            snapshot: Some(snapshot.clone()),
            ..TestCase::default()
        });
        assert_eq!(
            files.snapshot_check("hi").expect("missing"),
            "the snapshot file __snapshots__/pkg/a-test-1.snap is missing; run `hd test --update` to record it"
        );
        let mut update = snapshot.clone();
        update.update = true;
        let mut files = Files::new(&TestCase {
            snapshot: Some(update),
            ..TestCase::default()
        });
        files.begin(0, Some(2));
        assert_eq!(files.snapshot_check("hi\n").expect("record"), "");
        assert_eq!(
            std::fs::read(root.join("snapshots/a-test.2-1.snap")).expect("saved"),
            b"hi\n"
        );
        let mut files = Files::new(&TestCase {
            snapshot: Some(snapshot),
            ..TestCase::default()
        });
        files.begin(0, Some(2));
        assert_eq!(files.snapshot_check("hi\n").expect("match"), "");
        files.begin(1, Some(2));
        assert_eq!(
            files.snapshot_check("other").expect("mismatch"),
            "the text differs from the snapshot file __snapshots__/pkg/a-test.2-1.snap: expected \"hi\\n\", actual \"other\"; run `hd test --update` to record it"
        );
        std::fs::write(root.join("snapshots/a-test.2-1.snap"), [0xff]).expect("malformed UTF-8");
        files.begin(2, Some(2));
        assert_eq!(files.snapshot_check("\u{fffd}").expect("lossy UTF-8"), "");
        let mut missing = Files::new(&TestCase::default());
        assert_eq!(
            missing.snapshot_check("x").expect("no configuration"),
            "no snapshot file: this run names no snapshot directory"
        );
    }

    /// `std-testing.prop.regression-format`, `.regression-unsupported`:
    /// typed nodes under a versioned header round-trip; a file with no
    /// header is no entry, only its notice; a malformed node is an error.
    #[test]
    fn regression_files_round_trip_typed_nodes_and_ignore_other_formats() {
        let mut owner = Files::new(&TestCase::default());
        let root = PathBuf::from(owner.temp_dir().expect("root"));
        let path = root.join("regressions/a-test");
        let absent = load_regression(Some(&path), None).expect("absent");
        assert!(absent.0.is_empty() && absent.1.is_none());
        let nodes = [1, i64::MIN, 257, -12, 2, 0x4009_21fb_5444_2d18];
        save_regression(&path, "assertion-failed", &nodes).expect("save");
        assert_eq!(
            std::fs::read_to_string(&path).expect("format"),
            "hd-choices 1 assertion-failed\ni 9223372036854775808\ni -12\nf 0x400921fb54442d18\n"
        );
        assert_eq!(
            load_regression(Some(&path), None).expect("load").0,
            [nodes.to_vec()]
        );
        std::fs::write(&path, "\u{feff}hd-choices 1\r\n\n i 2 \n").expect("whitespace");
        assert_eq!(
            load_regression(Some(&path), None).expect("trimmed").0,
            [vec![1, 2]]
        );
        for text in ["0\n7\n", "hd-choices 2 x\ni 1\n"] {
            std::fs::write(&path, text).expect("other format");
            let other = load_regression(Some(&path), None).expect("ignored");
            assert!(other.0.is_empty() && other.1.is_some(), "{text}");
        }
        for text in [
            "hd-choices 1\nbad\n",
            "hd-choices 1\ni 1.0\n",
            "hd-choices 1\nf 1.0\n",
        ] {
            std::fs::write(&path, text).expect("bad fixture");
            assert!(load_regression(Some(&path), None).is_err(), "{text}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn regression_persistence_replaces_a_fifo_without_opening_it() {
        let mut owner = Files::new(&TestCase::default());
        let path = PathBuf::from(owner.temp_dir().unwrap()).join("regression");
        crate::test_fifo::make(&path);
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            send.send(save_regression(&path, "assertion-failed", &[1, 8]))
                .unwrap();
        });
        let result = receive
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("regression persistence must not open the FIFO");
        worker.join().unwrap();
        result.unwrap();
        let path = PathBuf::from(owner.temp_dir().unwrap()).join("regression");
        assert!(path.is_file());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "hd-choices 1 assertion-failed\ni 8\n"
        );
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn failed_regression_rename_preserves_the_target_and_cleans_the_temporary() {
        let mut owner = Files::new(&TestCase::default());
        let root = PathBuf::from(owner.temp_dir().unwrap());
        let path = root.join("not-a-file");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("kept"), "original").unwrap();
        assert!(save_regression(&path, "assertion-failed", &[1, 8]).is_err());
        assert_eq!(
            std::fs::read_to_string(path.join("kept")).unwrap(),
            "original"
        );
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
    }
}
