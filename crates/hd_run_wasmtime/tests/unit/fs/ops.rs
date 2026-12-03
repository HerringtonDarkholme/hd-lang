mod tests {
    use crate::fs::test_support::{error, invoke, temp_dir, text_path};
    use hd_run_wasmtime::internals::codec::Enc;
    use std::fs;

    #[test]
    fn entries_carry_the_provider_name_in_lists_and_metadata() {
        use hd_run_wasmtime::internals::abi::{Entry, FsError};
        use hd_run_wasmtime::internals::codec::{Dec, Wire};
        let dir = temp_dir();
        let name = if cfg!(windows) {
            "entry.txt"
        } else {
            "a\\b.txt"
        };
        let path = text_path(&dir, name);
        fs::write(&path, "seed").unwrap();
        let listed = invoke("list_dir", &dir.to_string_lossy(), None);
        let listed = Result::<Vec<Entry>, FsError>::dec(&mut Dec::new(listed.done()))
            .unwrap()
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, name);
        assert_eq!(
            listed[0].path.0,
            format!("{}/{name}", dir.to_string_lossy())
        );
        for method in ["stat", "lstat"] {
            let result = invoke(method, &path, None);
            let entry = Result::<Option<Entry>, FsError>::dec(&mut Dec::new(result.done()))
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(entry.name, name);
            assert_eq!(entry.path.0, path);
        }
    }

    #[test]
    fn metadata_change_time_survives_backdated_modification_time() {
        use hd_run_wasmtime::internals::abi::{Entry, FsError};
        use hd_run_wasmtime::internals::codec::{Dec, Wire};
        use std::time::{Duration, UNIX_EPOCH};
        let dir = temp_dir();
        let path = text_path(&dir, "time.txt");
        fs::write(&path, "seed").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1)))
            .unwrap();
        for method in ["stat", "lstat"] {
            let result = invoke(method, &path, None);
            let entry = Result::<Option<Entry>, FsError>::dec(&mut Dec::new(result.done()))
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(entry.modified.as_ref().map(|t| t.millis), Some(1000));
            #[cfg(unix)]
            {
                let changed = entry.changed.unwrap().millis;
                assert!(changed > 3100);
                let deadline = changed.max(1000) + 2100;
                assert_eq!(deadline - changed, 2100);
                assert_eq!(deadline - (changed + 2100), 0);
            }
            #[cfg(not(unix))]
            assert_eq!(entry.changed, None);
        }
        let listed = invoke("list_dir", &dir.to_string_lossy(), None);
        let entries = Result::<Vec<Entry>, FsError>::dec(&mut Dec::new(listed.done()))
            .unwrap()
            .unwrap();
        #[cfg(unix)]
        assert!(entries[0].changed.is_some());
        #[cfg(not(unix))]
        assert_eq!(entries[0].changed, None);
    }

    #[test]
    fn hard_links_share_identity_and_writes_but_independent_files_do_not() {
        use hd_run_wasmtime::internals::abi::{Entry, FsError};
        use hd_run_wasmtime::internals::codec::{Dec, Wire};
        let dir = temp_dir();
        let source = text_path(&dir, "first");
        let alias = text_path(&dir, "alias");
        let other = text_path(&dir, "independent");
        fs::write(&source, "same").unwrap();
        fs::write(&other, "same").unwrap();
        assert_eq!(
            invoke("hard_link", &source, Some(alias.as_bytes())).done(),
            &[0]
        );
        let stat = |path: &str, method| {
            let result = invoke(method, path, None);
            Result::<Option<Entry>, FsError>::dec(&mut Dec::new(result.done()))
                .unwrap()
                .unwrap()
                .unwrap()
        };
        let original = stat(&source, "stat").file_id;
        #[cfg(any(unix, windows))]
        assert!(original.is_some());
        assert_eq!(stat(&alias, "stat").file_id, original);
        assert_ne!(stat(&other, "stat").file_id, original);
        assert_eq!(invoke("write_text", &alias, Some(b"changed")).done(), &[0]);
        assert_eq!(fs::read_to_string(&source).unwrap(), "changed");
        assert_eq!(stat(&source, "stat").file_id, original);
        let listed = invoke("list_dir", &dir.to_string_lossy(), None);
        let entries = Result::<Vec<Entry>, FsError>::dec(&mut Dec::new(listed.done()))
            .unwrap()
            .unwrap();
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.file_id == original)
                .count(),
            2
        );
        #[cfg(unix)]
        {
            let symbol = text_path(&dir, "symbol");
            std::os::unix::fs::symlink(&source, &symbol).unwrap();
            assert_ne!(stat(&symbol, "lstat").file_id, original);
            assert_eq!(stat(&symbol, "stat").file_id, original);
        }
        let failed = invoke("hard_link", &source, Some(other.as_bytes()));
        assert!(matches!(
            Result::<(), FsError>::dec(&mut Dec::new(failed.done())).unwrap(),
            Err(FsError::AlreadyExists { .. })
        ));
        assert_eq!(fs::read_to_string(&other).unwrap(), "same");
    }

    #[test]
    fn reads_text_strictly_and_preserves_every_bom() {
        let dir = temp_dir();
        let path = text_path(&dir, "text");
        fs::write(&path, "\u{feff}\u{feff}hé").unwrap();
        let actual = invoke("read_text", &path, None);
        let mut expected = Enc::default();
        expected.leb(0).str("\u{feff}\u{feff}hé");
        assert_eq!(actual.done(), expected.done());
        for bytes in [&[0xc0, 0xaf][..], &[0xed, 0xa0, 0x80], &[0xe2, 0x82]] {
            fs::write(&path, bytes).unwrap();
            assert_eq!(
                invoke("read_text", &path, None).done(),
                error(&path, 6).done()
            );
            let mut expected = Enc::default();
            expected.leb(0).bytes(bytes);
            assert_eq!(invoke("read_bytes", &path, None).done(), expected.done());
        }
    }
    #[cfg(unix)]
    #[test]
    fn rejects_oversized_regular_files_before_reading_them() {
        let dir = temp_dir();
        let path = text_path(&dir, "sparse");
        fs::File::create(&path)
            .unwrap()
            .set_len(0x8000_0000)
            .unwrap();
        let expected = error("File size (2147483648) is greater than 2 GiB", 7);
        for method in ["read_text", "read_bytes"] {
            assert_eq!(invoke(method, &path, None).done(), expected.done());
        }
    }
    /// A directory used as a file is `IsADirectory` on every OS, whatever
    /// code the OS gives (Windows: "Incorrect function" on read, "The
    /// parameter is incorrect" on a write-open).
    #[test]
    fn a_directory_read_or_written_as_a_file_is_a_directory_error() {
        let dir = temp_dir();
        let path = dir.to_string_lossy().into_owned();
        for method in ["read_text", "read_bytes"] {
            assert_eq!(
                invoke(method, &path, None).done(),
                error(&path, 5).done(),
                "{method}"
            );
        }
        for method in ["write_bytes", "write_text", "append_text"] {
            assert_eq!(
                invoke(method, &path, Some(b"no")).done(),
                error(&path, 5).done(),
                "{method}"
            );
        }
    }
    /// A path below a file is `NotADirectory` on every OS, as Node reports
    /// it (Windows says "path not found" for the open).
    #[test]
    fn a_path_below_a_file_is_a_not_a_directory_error() {
        let dir = temp_dir();
        let file = text_path(&dir, "file");
        fs::write(&file, "hello").unwrap();
        let below = format!("{file}/child");
        for method in ["read_bytes", "read_text"] {
            assert_eq!(
                invoke(method, &below, None).done(),
                error(&below, 4).done(),
                "{method}"
            );
        }
        assert_eq!(
            invoke("write_text", &below, Some(b"no")).done(),
            error(&below, 4).done()
        );
        assert_eq!(
            invoke("list_dir", &below, None).done(),
            error(&below, 4).done()
        );
    }
    #[test]
    fn recursive_mkdir_and_stat_have_node_edge_behavior() {
        let dir = temp_dir();
        let path = text_path(&dir, "a/b/c");
        assert_eq!(invoke("create_dir_all", &path, None).done(), &[0]);
        assert_eq!(invoke("create_dir_all", &path, None).done(), &[0]);
        assert_eq!(
            invoke("create_dir_all", "", None).done(),
            error("", 0).done()
        );
        let file = text_path(&dir, "file");
        fs::write(&file, "hello").unwrap();
        assert_eq!(
            invoke("create_dir_all", &file, None).done(),
            error(&file, 4).done()
        );
        assert_eq!(
            invoke("stat", &format!("{file}/child"), None).done(),
            &[0, 0]
        );
        assert_eq!(
            invoke("stat", &text_path(&dir, "absent"), None).done(),
            &[0, 0]
        );
    }
    #[cfg(unix)]
    #[test]
    fn lists_byte_order_and_reports_symlink_and_directory_sizes() {
        use hd_run_wasmtime::internals::codec::Dec;
        use std::os::unix::fs::symlink;
        let dir = temp_dir();
        fs::write(text_path(&dir, "é"), "hello").unwrap();
        fs::write(text_path(&dir, "z"), "z").unwrap();
        fs::create_dir(text_path(&dir, "a")).unwrap();
        symlink("é", text_path(&dir, "link")).unwrap();
        let path = dir.to_string_lossy();
        let actual = invoke("list_dir", &path, None);
        let mut d = Dec::new(actual.done());
        assert_eq!(d.leb().unwrap(), 0);
        assert_eq!(d.leb().unwrap(), 4);
        for (name, kind, size) in [("a", 1, 0), ("link", 2, 2), ("z", 0, 1), ("é", 0, 5)] {
            assert_eq!(d.str().unwrap(), format!("{path}/{name}"));
            assert_eq!(d.leb().unwrap(), kind);
            assert_eq!(d.leb().unwrap(), size);
            assert_eq!(d.leb().unwrap(), 1);
            let _: i64 = hd_run_wasmtime::internals::codec::Wire::dec(&mut d).unwrap();
            let _: Option<u32> = hd_run_wasmtime::internals::codec::Wire::dec(&mut d).unwrap();
            assert_eq!(d.str().unwrap(), name);
            let changed: Option<hd_run_wasmtime::internals::abi::Timestamp> =
                hd_run_wasmtime::internals::codec::Wire::dec(&mut d).unwrap();
            assert!(changed.is_some());
            let id: Option<hd_run_wasmtime::internals::abi::FileId> =
                hd_run_wasmtime::internals::codec::Wire::dec(&mut d).unwrap();
            assert!(id.is_some());
        }
        let link = text_path(&dir, "link");
        let mut expected = Enc::default();
        expected.leb(0).leb(1).str(&link).leb(2).leb(2);
        crate::fs::test_support::modified(&mut expected, &link);
        crate::fs::test_support::mode(&mut expected, &link);
        expected.str("link");
        crate::fs::test_support::changed(&mut expected, &link);
        crate::fs::test_support::file_id(&mut expected, &link);
        assert_eq!(invoke("lstat", &link, None).done(), expected.done());
        assert_eq!(invoke("remove", &link, None).done(), &[0]);
        assert!(fs::metadata(text_path(&dir, "é")).is_ok());
        let dangling = text_path(&dir, "dangling");
        symlink("missing", &dangling).unwrap();
        assert_eq!(
            invoke("create_dir_all", &dangling, None).done(),
            error(&dangling, 0).done()
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn write_errors_keep_the_native_message_and_path() {
        let native = std::io::Error::from_raw_os_error(rustix::io::Errno::NOSPC.raw_os_error());
        assert_eq!(
            invoke("write_text", "/dev/full", Some(b"x")).done(),
            error(&format!("write \"/dev/full\": {native}"), 7).done()
        );
    }
}
