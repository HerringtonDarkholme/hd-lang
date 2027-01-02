/// The files themselves.
mod store {
    use hd_base::Hash128;
    #[cfg(windows)]
    use hd_host::internals::code_store::windows;
    use hd_host::{LockFile, LooseStore};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    /// What `store` has for `key`, of this user's own.
    fn get(store: &LooseStore, key: &Hash128) -> Option<Arc<[u8]>> {
        #[cfg(unix)]
        return store.get_private(key, rustix::process::geteuid().as_raw());
        #[cfg(windows)]
        {
            let user = windows::user()?;
            store.get_private(key, |file| windows::owned_alone(file, &user))
        }
    }

    fn put(store: &LooseStore, key: &Hash128, bytes: &[u8]) {
        #[cfg(unix)]
        store.put_private(key, bytes);
        #[cfg(windows)]
        {
            let user = windows::user().expect("this user");
            store.put_private(key, bytes, |path| windows::create_private(path, &user));
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/hd_host-tests"
        ))
        .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// A key in shard `shard`, told apart by `n`.
    fn key(shard: u8, n: u128) -> Hash128 {
        Hash128((u128::from(shard) << 120) | n)
    }

    /// A child any thread spawns shares each open file from its fork to
    /// its exec, as the copy made here does; a dropped `LockFile` frees
    /// its lock while that copy lives, for each of the four ways to take
    /// it (#2055).
    #[test]
    fn a_dropped_lock_is_free_while_a_copy_of_its_file_lives() {
        let root = scratch("lock-copy");
        let path = root.join("lock");
        let takes: [fn(&LockFile) -> bool; 4] = [
            |f| f.lock().is_ok(),
            |f| f.lock_shared().is_ok(),
            |f| f.try_lock().is_ok(),
            |f| f.try_lock_shared().is_ok(),
        ];
        for take in takes {
            let file = LockFile::from(std::fs::File::create(&path).unwrap());
            assert!(take(&file));
            let copy = file.try_clone().unwrap();
            let probe = LockFile::from(std::fs::File::open(&path).unwrap());
            assert!(probe.try_lock().is_err(), "the lock is held");
            // A lock file says who has it, to whoever finds it locked.
            std::io::Write::write_all(&mut &*file, b"12").unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"12");
            drop(file);
            assert!(probe.try_lock().is_ok(), "the copy keeps no lock");
            drop((probe, copy));
        }
    }

    #[test]
    fn replacement_and_lost_publication_keep_the_committed_entry() -> std::io::Result<()> {
        let root = scratch("replacement");
        let store = LooseStore::new(root.clone());
        let k = key(5, 1);
        for size in [100, 300, 40, 40] {
            put(&store, &k, &vec![0; size]);
            assert_eq!(std::fs::metadata(store.path(&k))?.len(), size as u64);
        }
        // An open temporary can disappear while its bytes are written.
        // The existing destination makes this a lost publication race.
        store.publish(&k, &[0; 800], |tmp| {
            let file = std::fs::File::create(tmp)?;
            std::fs::remove_file(tmp)?;
            Ok(file)
        });
        assert_eq!(std::fs::metadata(store.path(&k))?.len(), 40);
        drop(store);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn private_publication_lands_through_a_selected_root_alias() -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt as _;
        let base = scratch("selected-root-alias");
        let root = base.join("objects");
        let alias = base.join("alias");
        std::fs::create_dir(&root)?;
        std::os::unix::fs::symlink(&root, &alias)?;
        let store = LooseStore::new(alias);
        let k = key(5, 1);
        put(&store, &k, b"native code");
        assert_eq!(
            std::fs::metadata(root.join(format!("clpack/05/{:032x}", k.0)))?.len(),
            11
        );
        let owner = std::fs::metadata(store.path(&k))?.uid();
        assert_eq!(
            store.get_private(&k, owner).as_deref(),
            Some(&b"native code"[..])
        );
        drop(store);
        std::fs::remove_dir_all(base)?;
        Ok(())
    }

    #[test]
    fn a_recent_entry_keeps_its_mtime_on_a_hit() {
        let root = scratch("mark");
        let store = LooseStore::new(root.clone());
        let k = key(1, 1);
        put(&store, &k, b"x");
        let path = store.path(&k);
        let set = SystemTime::now() - Duration::from_mins(1);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("entry")
            .set_modified(set)
            .expect("mtime");
        assert!(get(&store, &k).is_some());
        let now = std::fs::metadata(&path).and_then(|m| m.modified());
        assert_eq!(now.expect("mtime"), set);
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_vanished_entry_is_a_miss() {
        let root = scratch("vanish");
        let store = LooseStore::new(root.clone());
        let k = key(2, 9);
        put(&store, &k, b"bytes");
        std::fs::remove_file(store.path(&k)).expect("remove");
        assert!(get(&store, &k).is_none());
        assert!(!store.path(&k).exists());
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn readers_racing_eviction_see_whole_entries_or_misses() {
        let root = scratch("race");
        let store = LooseStore::new(root.clone());
        let keys: Vec<Hash128> = (0..64).map(|n| key(n, u128::from(n) + 1)).collect();
        let body: Vec<u8> = (0..=255).cycle().take(16 * 1024).collect();
        std::thread::scope(|s| {
            // cost: a fixed number of threads, for this test.
            s.spawn(|| {
                for _ in 0..10 {
                    for k in &keys {
                        put(&store, k, &body);
                    }
                    for k in &keys {
                        std::fs::remove_file(store.path(k)).expect("evict");
                    }
                }
            });
            // cost: a fixed number of threads, for this test.
            s.spawn(|| {
                for _ in 0..200 {
                    for k in &keys {
                        if let Some(got) = get(&store, k) {
                            assert_eq!(&got[..], &body[..]);
                        }
                    }
                }
            });
        });
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn threads_writing_one_key_publish_whole_entries() {
        let root = scratch("same-key");
        let store = LooseStore::new(root.clone());
        let k = key(4, 1);
        let body: Vec<u8> = (0..64 * 1024_u32)
            .map(|i| u8::try_from(i % 251).expect("byte"))
            .collect();
        std::thread::scope(|s| {
            for _ in 0..4 {
                // cost: a fixed number of threads, for this test.
                s.spawn(|| {
                    for _ in 0..50 {
                        put(&store, &k, &body);
                    }
                });
            }
        });
        assert_eq!(get(&store, &k).as_deref(), Some(&body[..]));
        let dir = store.path(&k);
        // cost: the entries of one shard.
        let left = std::fs::read_dir(dir.parent().expect("shard"))
            .expect("shard")
            .count();
        assert_eq!(left, 1, "no temporary file is left behind");
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_private_entry_is_read_only_when_its_owner_alone_can_use_it() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let root = scratch("private");
        let store = LooseStore::new(root.clone());
        let k = key(9, 1);
        put(&store, &k, b"code");
        let path = store.path(&k);
        let meta = std::fs::metadata(&path).expect("entry");
        assert_eq!(meta.mode() & 0o777, 0o600);
        let me = meta.uid();
        assert_eq!(store.get_private(&k, me).as_deref(), Some(&b"code"[..]));
        // Another owner, or a looser mode, is a miss.
        assert!(store.get_private(&k, me.wrapping_add(1)).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        assert!(store.get_private(&k, me).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        // A second link to the file is a miss.
        let other = root.join("other");
        std::fs::hard_link(&path, &other).expect("link");
        assert!(store.get_private(&k, me).is_none());
        std::fs::remove_file(&other).expect("unlink");
        assert!(store.get_private(&k, me).is_some());
        // A symbolic link at the entry's path is a miss, even to an entry
        // the reader owns.
        let k2 = key(9, 2);
        put(&store, &k2, b"other code");
        std::fs::remove_file(&path).expect("remove");
        std::os::unix::fs::symlink(store.path(&k2), &path).expect("symlink");
        assert!(store.get_private(&k, me).is_none());
        // An ordinary entry, made with the default mode, is a miss too.
        let k3 = key(9, 3);
        store.publish(&k3, b"code", |path| std::fs::File::create(path));
        let loose = std::fs::metadata(store.path(&k3)).expect("entry");
        if loose.mode() & 0o777 != 0o600 {
            assert!(store.get_private(&k3, me).is_none());
        }
        drop(store);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// The Windows ownership rule (`code_store/acl.rs`, #2569) over SIDs and
/// ACLs laid out by hand, so it runs on every platform.
mod acl {
    use hd_host::internals::code_store::acl::{dacl, owned_alone};

    /// `FILE_ALL_ACCESS`.
    const FULL: u32 = 0x001F_01FF;
    /// `FILE_GENERIC_READ`.
    const READ: u32 = 0x0012_0089;
    /// Read and execute, file-specific and generic: all another trustee
    /// may hold.
    const READ_EXECUTE: u32 = 0x0012_00A9 | 0xA000_0000;

    fn le16(n: usize) -> [u8; 2] {
        u16::try_from(n)
            .expect("ruled out: test ACLs are short")
            .to_le_bytes()
    }

    /// `S-1-<authority>-<subs>`.
    fn sid(authority: u8, subs: &[u32]) -> Vec<u8> {
        let mut sid = vec![1, le16(subs.len())[0], 0, 0, 0, 0, 0, authority];
        sid.extend(subs.iter().flat_map(|s| s.to_le_bytes()));
        sid
    }

    /// An ACL of `(type, flags, mask, trustee)` ACEs.
    fn acl(aces: &[(u8, u8, u32, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for &(kind, flags, mask, trustee) in aces {
            body.extend([kind, flags].into_iter().chain(le16(8 + trustee.len())));
            body.extend(
                mask.to_le_bytes()
                    .into_iter()
                    .chain(trustee.iter().copied()),
            );
        }
        let mut acl = vec![2, 0];
        acl.extend(le16(8 + body.len()).into_iter().chain(le16(aces.len())));
        acl.extend([0, 0].into_iter().chain(body));
        acl
    }

    fn me() -> Vec<u8> {
        sid(5, &[21, 7, 8, 9, 1001])
    }

    /// Everyone, Users, Authenticated Users and another user.
    fn others() -> [Vec<u8>; 4] {
        let other_user = sid(5, &[21, 7, 8, 9, 1002]);
        [sid(1, &[0]), sid(5, &[32, 545]), sid(5, &[11]), other_user]
    }

    #[test]
    fn an_owner_only_dacl_is_the_users_alone() {
        let me = me();
        for (inherit, flags) in [(false, 0), (true, 0x3)] {
            let made = dacl(&me, inherit).expect("dacl");
            assert_eq!(made, acl(&[(0, flags, FULL, &me)]), "the Win32 layout");
            assert!(owned_alone(&me, Some(&made), &me));
        }
        // Others may read, and a deny ACE only takes rights away.
        for other in others() {
            let aces = [
                (0, 0, FULL, &me[..]),
                (0, 0, READ, &other),
                (1, 0, FULL, &other),
            ];
            assert!(owned_alone(&me, Some(&acl(&aces)), &me));
        }
    }

    #[test]
    fn another_owner_is_refused() {
        let me = me();
        let made = dacl(&me, false).expect("dacl");
        for other in others() {
            assert!(!owned_alone(&other, Some(&made), &me));
        }
    }

    /// Everyone, Users, Authenticated Users or another user holding any
    /// right beyond reading: write or append data, delete, change the
    /// DACL or owner, generic write or all.
    #[test]
    fn a_right_to_change_it_for_another_trustee_is_refused() {
        let me = me();
        let rights = (0..32).map(|bit| 1u32 << bit);
        for right in rights.filter(|right| right & READ_EXECUTE == 0) {
            for other in others() {
                // On the object, and inherited only by what is made in it.
                for flags in [0, 0x3, 0xB] {
                    let aces = [(0, 0, FULL, &me[..]), (0, flags, READ | right, &other)];
                    let refused = !owned_alone(&me, Some(&acl(&aces)), &me);
                    assert!(refused, "{other:?} {right:#x} {flags:#x}");
                }
            }
        }
    }

    #[test]
    fn a_missing_dacl_or_an_unread_ace_type_is_refused() {
        let me = me();
        assert!(!owned_alone(&me, None, &me), "a null DACL grants all");
        // Object, callback and callback-object allowed ACEs, even the user's.
        for kind in [5, 9, 11] {
            assert!(!owned_alone(&me, Some(&acl(&[(kind, 0, FULL, &me)])), &me));
        }
    }

    #[test]
    fn truncated_bytes_are_refused() {
        let me = me();
        let made = dacl(&me, true).expect("dacl");
        for len in 0..made.len() {
            assert!(
                !owned_alone(&me, Some(&made[..len]), &me),
                "ACL cut at {len}"
            );
        }
        for len in 0..me.len() {
            assert!(
                !owned_alone(&me[..len], Some(&made), &me),
                "owner cut at {len}"
            );
        }
        // An ACE whose size is shorter than its own header.
        let mut short = made;
        short[10] = 4;
        assert!(!owned_alone(&me, Some(&short), &me));
    }
}

/// The Win32 side on a real directory (#2569).
#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::path::Path;

    use hd_host::internals::code_store::windows::{create_private, owned_alone, private_dir, user};

    /// Grants Everyone write on `path` with `icacls`.
    fn grant_everyone(path: &Path, grant: &str) {
        let mut icacls = std::process::Command::new("icacls");
        icacls.arg(path).args(["/grant", grant]);
        assert!(
            icacls.status().is_ok_and(|s| s.success()),
            "{}",
            path.display()
        );
    }

    #[test]
    fn a_directory_or_entry_everyone_can_write_is_refused() -> std::io::Result<()> {
        let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
        let me = user().expect("the token's user");
        let dir = root.path().join("clpack");
        assert!(private_dir(&dir, &me), "a new directory is made private");
        assert!(private_dir(&dir, &me), "an existing private one is used");
        let entry = dir.join("entry");
        drop(create_private(&entry, &me)?);
        assert!(owned_alone(&File::open(&entry)?, &me));
        grant_everyone(&entry, "*S-1-1-0:(W)");
        assert!(!owned_alone(&File::open(&entry)?, &me), "Everyone writes");
        grant_everyone(&dir, "*S-1-1-0:(OI)(CI)(W)");
        assert!(!private_dir(&dir, &me), "Everyone writes in it");
        Ok(())
    }
}
