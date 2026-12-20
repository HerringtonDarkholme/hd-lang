mod tests {
    use hd_run_wasmtime::internals::testing::files::{Files, read_regression, save_regression};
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
            root: root.clone(),
            folder: "__snapshots__/pkg".into(),
            slug: "a-test".into(),
            ..Snapshot::default()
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
            std::fs::read(root.join("__snapshots__/pkg/a-test.2-1.snap")).expect("saved"),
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
        std::fs::write(root.join("__snapshots__/pkg/a-test.2-1.snap"), [0xff])
            .expect("malformed UTF-8");
        files.begin(2, Some(2));
        assert_eq!(files.snapshot_check("\u{fffd}").expect("lossy UTF-8"), "");
        let mut missing = Files::new(&TestCase::default());
        assert_eq!(
            missing.snapshot_check("x").expect("no configuration"),
            "no snapshot file: this run names no snapshot directory"
        );
    }

    /// The host reads a regression file's text and writes the engine's
    /// (`std.testing.engine` reads and writes the format).
    #[test]
    fn regression_files_are_read_and_written_as_text() {
        let mut owner = Files::new(&TestCase::default());
        let root = PathBuf::from(owner.temp_dir().expect("root"));
        let path = root.join("regressions/a-test");
        assert_eq!(read_regression(Some(&path), None).expect("absent"), None);
        save_regression(&path, "hd-choices 2 failure\ni 3\n").expect("save");
        assert_eq!(
            read_regression(Some(&path), None).expect("read").as_deref(),
            Some("hd-choices 2 failure\ni 3\n")
        );
    }

    #[cfg(unix)]
    #[test]
    fn regression_persistence_replaces_a_fifo_without_opening_it() {
        let mut owner = Files::new(&TestCase::default());
        let path = PathBuf::from(owner.temp_dir().unwrap()).join("regression");
        crate::test_fifo::make(&path);
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            send.send(save_regression(
                &path,
                "hd-choices 2 assertion-failed\ni 8\n",
            ))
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
            "hd-choices 2 assertion-failed\ni 8\n"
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
        assert!(save_regression(&path, "hd-choices 2 assertion-failed\ni 8\n").is_err());
        assert_eq!(
            std::fs::read_to_string(path.join("kept")).unwrap(),
            "original"
        );
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
    }
}
