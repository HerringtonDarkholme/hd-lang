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
