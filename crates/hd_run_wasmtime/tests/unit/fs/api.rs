mod tests {
    use crate::fs::test_support::{assert_time_limit, error, limited, temp_dir, text_path};
    use hd_run::{Grants, Limit};
    use hd_run_wasmtime::internals::codec::{Dec, Enc};
    use hd_run_wasmtime::internals::fs::api::{Failure, call, call_until_at};
    use std::fs;
    use std::time::Instant;

    #[test]
    fn open_options_checks_each_requested_grant_before_creation_or_truncation() {
        use hd_run_wasmtime::internals::fs::Sandbox;
        use hd_run_wasmtime::internals::fs::api::{Start, start};
        hd_testkit::install_rules();
        let dir = temp_dir();
        let path = dir.join("file");
        fs::write(&path, b"preserve").unwrap();
        let open = |read: bool, write: bool, truncate: bool, create: bool, grants: &Grants| {
            let mut args = Enc::default();
            args.str("file");
            for flag in [read, write, false, truncate, create, false] {
                args.leb(u64::from(flag));
            }
            start(
                "FsWrite",
                "open_options",
                args.done(),
                grants,
                &Sandbox::default(),
                hd_run_wasmtime::internals::fs::api::How::default(),
                dir.path(),
            )
            .unwrap()
        };
        for denied in ["FsRead", "FsWrite"] {
            let grants = Grants::with_limits([(denied.into(), Limit::Deny)]);
            let Start::Ready(result) = open(true, true, true, true, &grants) else {
                panic!("a refused open touched the file");
            };
            assert_eq!(result.done(), error("file", 2).done());
            assert_eq!(fs::read(&path).unwrap(), b"preserve");
            fs::remove_file(&path).unwrap();
            assert!(matches!(
                open(true, true, false, true, &grants),
                Start::Ready(_)
            ));
            assert!(!path.exists());
            fs::write(&path, b"preserve").unwrap();
        }
        for (read, write, denied) in [(true, false, "FsWrite"), (false, true, "FsRead")] {
            let grants = Grants::with_limits([(denied.into(), Limit::Deny)]);
            assert!(matches!(
                open(read, write, false, false, &grants),
                Start::Opened(Ok(_), ..)
            ));
        }
        // Both scopes cover the target; exercise either relative scope as narrower.
        let scope = |path: &std::path::Path| {
            Limit::Entries(vec![
                hd_run::resolve_path(path).to_string_lossy().into_owned(),
            ])
        };
        for (read, write) in [
            (scope(dir.path()), scope(&path)),
            (scope(&path), scope(dir.path())),
        ] {
            let grants = Grants::with_limits([("FsRead".into(), read), ("FsWrite".into(), write)]);
            assert!(matches!(
                open(true, true, false, false, &grants),
                Start::Opened(Ok(_), ..)
            ));
        }
    }

    #[test]
    fn temporary_directory_creation_is_atomic_and_unpublished_owners_clean_up() {
        use hd_run_wasmtime::internals::fs::Sandbox;
        use hd_run_wasmtime::internals::fs::api::{Start, start};
        let cwd = std::env::current_dir().unwrap();
        let sandbox = Sandbox::default();
        let directories = std::thread::scope(|threads| {
            let started: Vec<_> = (0..16)
                .map(|_| {
                    let cwd = &cwd;
                    let sandbox = &sandbox;
                    threads.spawn(move || {
                        match start(
                            "FsWrite",
                            "create_temp_dir",
                            b"hd-owned-",
                            &Grants::default(),
                            sandbox,
                            hd_run_wasmtime::internals::fs::api::How::default(),
                            cwd,
                        )
                        .unwrap()
                        {
                            Start::Temporary(directory) => directory,
                            _ => panic!("temporary creation did not return its owner"),
                        }
                    })
                })
                .collect();
            started
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect::<Vec<_>>()
        });
        let paths: hd_base::HashSet<_> = directories
            .iter()
            .map(|directory| directory.path.clone())
            .collect();
        assert_eq!(paths.len(), 16);
        for path in &paths {
            fs::create_dir(path.join("nested")).unwrap();
            fs::write(path.join("nested/file"), b"contents").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o700
                );
            }
        }
        let outside = temp_dir();
        fs::write(outside.join("preserve"), b"outside").unwrap();
        #[cfg(unix)]
        for path in &paths {
            std::os::unix::fs::symlink(outside.path(), path.join("link")).unwrap();
        }
        drop(directories);
        assert!(paths.iter().all(|path| !path.exists()));
        assert_eq!(fs::read(outside.join("preserve")).unwrap(), b"outside");
    }

    // A chunked copy reads O(len / COPY_CHUNK + 1) times, not once per
    // 8 KiB (#2745): ten times the bytes take at most ten times the reads,
    // and every chunk is a full one but the last.
    #[test]
    fn copy_chunks_reads_grow_with_the_chunks_not_the_bytes() {
        use hd_run_wasmtime::internals::fs::api::{COPY_CHUNK, copy_chunks};
        struct Counting<R>(R, usize);
        impl<R: std::io::Read> std::io::Read for Counting<R> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.1 += 1;
                self.0.read(buf)
            }
        }
        let reads = |len: usize| {
            let bytes: Vec<u8> = (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let mut source = Counting(std::io::Cursor::new(&bytes), 0);
            let mut target = Vec::new();
            let copied = copy_chunks(&mut source, &mut target, len as u64).unwrap();
            assert_eq!(copied, len as u64);
            assert!(target == bytes, "length {len}");
            source.1
        };
        let small = 4 * COPY_CHUNK + 17;
        let (one, ten) = (reads(small), reads(10 * small));
        // One read per full chunk, one for the rest, one at the end.
        assert!(one <= small / COPY_CHUNK + 2, "{one} reads");
        assert!(ten <= 10 * small / COPY_CHUNK + 2, "{ten} reads");
        assert!(ten <= 10 * one, "{one} then {ten} reads");
    }

    // `copy` moves a file larger than one chunk whole, over a longer
    // target, and gives the target the source's mode (#2745).
    #[test]
    fn copy_moves_every_chunk_and_the_mode() {
        let dir = temp_dir();
        let source = dir.join("source");
        let target = dir.join("target");
        for len in [0, 1, 4096, (3 << 20) + 17] {
            let bytes: Vec<u8> = (0..len)
                .map(|i| u8::try_from(i * 31 % 251).unwrap())
                .collect();
            fs::write(&source, &bytes).unwrap();
            fs::write(&target, vec![7; len + 4096]).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&source, fs::Permissions::from_mode(0o640)).unwrap();
            }
            let mut args = Enc::default();
            args.str("source").str("target");
            let result = call_until_at(
                "FsWrite",
                "copy",
                args.done(),
                &Grants::default(),
                None,
                dir.path(),
            )
            .unwrap();
            assert_eq!(result.done(), [0], "length {len}");
            assert!(fs::read(&target).unwrap() == bytes, "length {len}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o640, "length {len}");
            }
        }
    }

    #[test]
    fn copy_uses_independent_endpoint_grants_and_preserves_opened_aliases() {
        hd_testkit::install_rules();
        let dir = temp_dir();
        let source = dir.join("source");
        let target = dir.join("target");
        fs::write(&source, [0, 255, 10]).unwrap();
        fs::write(&target, b"an old longer destination").unwrap();
        let entries = |path: &std::path::Path| {
            Limit::Entries(vec![
                hd_run::resolve_path(path).to_string_lossy().into_owned(),
            ])
        };
        let grants = |read: Limit, write: Limit| {
            Grants::with_limits([("FsRead".into(), read), ("FsWrite".into(), write)])
        };
        let invoke = |grants: &Grants| {
            let mut args = Enc::default();
            args.str("source").str("target");
            call_until_at("FsWrite", "copy", args.done(), grants, None, dir.path())
                .unwrap()
                .done()
                .to_vec()
        };
        let both = grants(entries(&source), entries(&target));
        assert_eq!(invoke(&both), [0]);
        assert_eq!(fs::read(&target).unwrap(), [0, 255, 10]);
        let no_read = grants(Limit::Deny, entries(&target));
        assert_eq!(invoke(&no_read), error("source", 2).done());
        let no_write = grants(entries(&source), Limit::Deny);
        assert_eq!(invoke(&no_write), error("target", 2).done());
        assert_eq!(fs::read(&target).unwrap(), [0, 255, 10]);
        fs::remove_file(&target).unwrap();
        fs::hard_link(&source, &target).unwrap();
        assert_eq!(invoke(&grants(entries(&source), entries(&target))), [0]);
        assert_eq!(fs::read(&source).unwrap(), [0, 255, 10]);
        assert_eq!(fs::read(&target).unwrap(), [0, 255, 10]);
    }

    // std-fs.link.errors: a scoped grant covers the link, never its
    // target, and the link is made at its own name under the grant's handle.
    // A link already there is `AlreadyExists`.
    #[cfg(unix)]
    #[test]
    fn symlink_checks_the_link_against_the_grant_and_stores_the_target() {
        hd_testkit::install_rules();
        let dir = temp_dir();
        let inside = dir.join("inside");
        fs::create_dir(&inside).unwrap();
        let grants = Grants::with_limits(vec![(
            "FsWrite".into(),
            Limit::Entries(vec![
                hd_run::resolve_path(&inside).to_string_lossy().into_owned(),
            ]),
        )]);
        let symlink = |target: &str, link: &std::path::Path| {
            let mut args = Enc::default();
            args.str(target).str(&link.to_string_lossy());
            call("FsWrite", "symlink", args.done(), &grants).unwrap()
        };
        let link = inside.join("to-outside");
        assert_eq!(symlink("/etc/outside-the-grant", &link).done(), &[0]);
        assert_eq!(
            fs::read_link(&link).unwrap(),
            std::path::Path::new("/etc/outside-the-grant")
        );
        fs::write(inside.join("file"), "x").unwrap();
        let near = inside.join("near");
        assert_eq!(symlink("file", &near).done(), &[0]);
        let again = symlink("x", &near);
        let mut again = Dec::new(again.done());
        assert_eq!((again.leb().unwrap(), again.leb().unwrap()), (1, 3)); // AlreadyExists
        let refused = symlink("inside", &dir.join("outside"));
        let mut refused = Dec::new(refused.done());
        assert_eq!((refused.leb().unwrap(), refused.leb().unwrap()), (1, 2)); // NotGranted
        assert!(fs::symlink_metadata(dir.join("outside")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn copy_refuses_final_links_replaced_after_scoped_resolution() {
        use hd_run_wasmtime::internals::fs::api::{Job, Sandbox};
        use std::os::unix::fs::symlink;
        hd_testkit::install_rules();
        let dir = temp_dir();
        for name in ["source", "target", "outside"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let source = dir.join("source");
        let target = dir.join("target");
        let outside = dir.join("outside");
        let grants = Grants::with_limits(vec![
            (
                "FsRead".into(),
                Limit::Entries(vec![
                    hd_run::resolve_path(&source).to_string_lossy().into_owned(),
                ]),
            ),
            (
                "FsWrite".into(),
                Limit::Entries(vec![
                    hd_run::resolve_path(&target).to_string_lossy().into_owned(),
                ]),
            ),
        ]);
        let sandbox = Sandbox::default();
        let place = |key, path| {
            let reach = grants.reach(key, path, &dir, true);
            sandbox.place(reach, path, false).unwrap()
        };
        let job = || {
            Box::new(Job {
                method: "copy".into(),
                path: "source".into(),
                to: Some("target".into()),
                place: place("FsRead", &source),
                to_place: Some(place("FsWrite", &target)),
                payload: None,
                options: None,
                cwd: dir.to_path_buf(),
                durable: false,
            })
        };
        let pending = job();
        fs::remove_file(&source).unwrap();
        symlink(&outside, &source).unwrap();
        let encoded = pending.run_blocking();
        let mut decoded = Dec::new(encoded.done());
        assert_eq!(decoded.leb().unwrap(), 1);
        assert_eq!(decoded.leb().unwrap(), 2); // NotGranted
        assert_eq!(fs::read(&target).unwrap(), b"target");
        fs::remove_file(&source).unwrap();
        fs::write(&source, b"source").unwrap();
        let pending = job();
        fs::remove_file(&target).unwrap();
        symlink(&outside, &target).unwrap();
        let encoded = pending.run_blocking();
        let mut decoded = Dec::new(encoded.done());
        assert_eq!(decoded.leb().unwrap(), 1);
        assert_eq!(decoded.leb().unwrap(), 2);
        assert_eq!(fs::read(&outside).unwrap(), b"outside");
    }

    #[test]
    fn concurrent_case_directories_do_not_change_process_cwd() {
        let before = std::env::current_dir().unwrap();
        let left = temp_dir();
        let right = temp_dir();
        std::thread::scope(|scope| {
            for (dir, payload) in [(&left, b"left".as_slice()), (&right, b"right".as_slice())] {
                scope.spawn(move || {
                    let mut args = Enc::default();
                    args.str("value").bytes(payload);
                    let result = call_until_at(
                        "FsWrite",
                        "write_bytes",
                        args.done(),
                        &Grants::default(),
                        None,
                        dir.path(),
                    )
                    .unwrap();
                    assert_eq!(result.done(), &[0]);
                    let mut args = Enc::default();
                    args.str("value");
                    let result = call_until_at(
                        "FsRead",
                        "read_bytes",
                        args.done(),
                        &Grants::default(),
                        None,
                        dir.path(),
                    )
                    .unwrap();
                    let mut dec = Dec::new(result.done());
                    assert_eq!(dec.leb().unwrap(), 0);
                    assert_eq!(dec.bytes().unwrap(), payload);
                });
            }
        });
        assert_eq!(std::env::current_dir().unwrap(), before);
        assert_eq!(fs::read(left.join("value")).unwrap(), b"left");
        assert_eq!(fs::read(right.join("value")).unwrap(), b"right");
    }
    #[test]
    fn case_directory_results_keep_guest_paths_and_grant_resolution() {
        hd_testkit::install_rules();
        let dir = temp_dir();
        fs::write(dir.join("item"), b"x").unwrap();
        let invoke = |key: &str, method: &str, path: &str, grants: &Grants| {
            let mut args = Enc::default();
            args.str(path);
            call_until_at(key, method, args.done(), grants, None, dir.path()).unwrap()
        };
        let result = invoke("FsRead", "list_dir", ".", &Grants::default());
        let mut dec = Dec::new(result.done());
        assert_eq!(dec.leb().unwrap(), 0);
        assert_eq!(dec.leb().unwrap(), 1);
        assert_eq!(dec.str().unwrap(), "./item");
        assert_eq!(dec.leb().unwrap(), 0);
        assert_eq!(dec.leb().unwrap(), 1);
        assert_eq!(
            invoke("FsRead", "read_text", "absent", &Grants::default()).done(),
            error("absent", 0).done()
        );
        let grants = Grants::with_limits(vec![(
            "FsRead".into(),
            Limit::Entries(vec![
                hd_run::resolve_path(&dir.join("item"))
                    .to_string_lossy()
                    .into_owned(),
            ]),
        )]);
        assert_eq!(
            invoke("FsRead", "read_text", "item", &grants).done(),
            Enc::default().leb(0).str("x").done()
        );
        assert_eq!(
            invoke("FsRead", "read_text", "../outside", &grants).done(),
            error("../outside", 2).done()
        );
        assert_eq!(
            invoke("FsWrite", "create_dir_all", "", &Grants::default()).done(),
            error("", 0).done()
        );
    }
    #[test]
    fn expired_deadline_prevents_filesystem_mutation_and_is_a_host_stop() {
        let dir = temp_dir();
        let path = text_path(&dir, "keep");
        fs::write(&path, b"original").unwrap();
        let expired = Instant::now();
        assert_time_limit(limited("write_bytes", &path, Some(b"replacement"), expired));
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_time_limit(limited(
            "create_dir_all",
            &text_path(&dir, "new/a/b"),
            None,
            expired,
        ));
        assert!(!std::path::Path::new(&text_path(&dir, "new")).exists());
        assert_time_limit(limited("remove", &path, None, expired));
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }
    #[test]
    fn grants_precede_validation_and_cover_both_rename_paths() {
        hd_testkit::install_rules();
        let denied = Grants::with_limits(vec![("FsWrite".into(), Limit::Deny)]);
        // Every argument decodes before the grant is checked: a missing
        // payload breaks the ABI even outside the grant.
        let mut args = Enc::default();
        args.str("bad\0path");
        let Err(err) = call("FsWrite", "write_text", args.done(), &denied) else {
            panic!("a call with no payload decodes");
        };
        assert_eq!(err.to_string(), "an argument does not decode");
        args.str("text");
        assert_eq!(
            call("FsWrite", "write_text", args.done(), &denied)
                .unwrap()
                .done(),
            error("bad\0path", 2).done()
        );
        let dir = temp_dir();
        // This is a plain absolute path, not an alias through the host's
        // temporary-directory symlink (such as /var -> /private/var).
        let allowed = hd_run::canonicalize(dir.path())
            .unwrap()
            .join("from")
            .to_string_lossy()
            .into_owned();
        let refused = format!("{allowed}-outside");
        fs::write(&allowed, "keep").unwrap();
        let grants = Grants::with_limits(vec![(
            "FsWrite".into(),
            Limit::Entries(vec![
                hd_run::canonicalize(&allowed)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            ]),
        )]);
        for (from, to, rejected) in [
            (&allowed, &refused, &refused),
            (&refused, &allowed, &refused),
        ] {
            let mut args = Enc::default();
            args.str(from).str(to);
            assert_eq!(
                call("FsWrite", "rename", args.done(), &grants)
                    .unwrap()
                    .done(),
                error(rejected, 2).done()
            );
        }
        assert_eq!(fs::read(&allowed).unwrap(), b"keep");
    }
    #[test]
    fn nul_paths_have_readable_validation_errors() {
        for (from, to, argument) in [
            ("a\0b", "to", "source path"),
            ("from", "a\0b", "destination path"),
        ] {
            let mut args = Enc::default();
            args.str(from).str(to);
            assert_eq!(
                call("FsWrite", "rename", args.done(), &Grants::default())
                    .unwrap()
                    .done(),
                error(&format!("{argument} contains a NUL byte"), 7).done()
            );
        }
    }
    #[test]
    fn other_errors_keep_native_messages_and_operation_paths() {
        for (method, syscall) in [
            ("read_bytes", "read"),
            ("write_text", "write"),
            ("rename", "rename"),
        ] {
            let native = std::io::Error::other("native failure");
            let failure = Failure::new(syscall, native);
            let paths = if method == "rename" {
                "\"from\" -> \"to\""
            } else {
                "\"to\""
            };
            assert_eq!(
                hd_run_wasmtime::internals::fs::api::failure("to", method, "from", &failure).done(),
                error(&format!("{syscall} {paths}: native failure"), 7).done()
            );
        }
    }
}
