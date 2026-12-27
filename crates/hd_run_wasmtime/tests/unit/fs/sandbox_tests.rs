//! The path sandbox (`cli.cap.scope.path.resolved`): under a grant with
//! scope entries, no file operation leaves the granted directories, by
//! `..`, by a symbolic link planted inside, or by one swapped in between
//! the grant check and the open.

use std::fs;
use std::path::{Path, PathBuf};

use hd_run::{Grants, Limit};

use crate::fs::test_support::{error, key, temp_dir};
use hd_run_wasmtime::internals::codec::Enc;
use hd_run_wasmtime::internals::fs::api::{Start, start};
use hd_run_wasmtime::internals::fs::sandbox::Sandbox;
use hd_testkit::Scratch;

/// `FsRead` and `FsWrite` both limited to `entries`.
fn grants(entries: &[PathBuf]) -> Grants {
    hd_testkit::install_rules();
    let list: Vec<String> = entries
        .iter()
        .map(|e| hd_run::resolve_path(e).to_string_lossy().into_owned())
        .collect();
    Grants::with_limits(vec![
        ("FsRead".into(), Limit::Entries(list.clone())),
        ("FsWrite".into(), Limit::Entries(list)),
    ])
}

/// A call as the host makes it, with `sandbox` kept across calls.
fn call(
    sandbox: &Sandbox,
    grants: &Grants,
    cwd: &Path,
    method: &str,
    path: &str,
    payload: Option<&[u8]>,
) -> Enc {
    let mut args = Enc::default();
    args.str(path);
    if let Some(bytes) = payload {
        args.bytes(bytes);
    }
    match start(
        key(method),
        method,
        args.done(),
        grants,
        sandbox,
        hd_run_wasmtime::internals::fs::api::How::default(),
        cwd,
    )
    .expect("host call")
    {
        Start::Ready(encoded) => encoded,
        Start::Run(_) => panic!("{method} of {path} was offloaded"),
        Start::Opened(..) => panic!("{method} of {path} opened a file"),
        Start::Temporary(_) => panic!("{method} of {path} created a temporary directory"),
    }
}

/// A call whose grant check and placement see the tree before `swap`
/// changes it, and whose operation runs after: the race a symbolic link
/// swapped between the check and the open makes, without its timing.
#[cfg(unix)]
fn after_swap(
    grants: &Grants,
    cwd: &Path,
    method: &str,
    path: &str,
    payload: Option<&[u8]>,
    swap: impl FnOnce(),
) -> Enc {
    use hd_run_wasmtime::internals::fs::api::failure;
    use hd_run_wasmtime::internals::fs::ops::{Env, run};
    let sandbox = Sandbox::default();
    let follow = !matches!(method, "stat" | "remove" | "rename");
    let reach = grants.reach(key(method), Path::new(path), cwd, follow);
    let place = sandbox
        .place(reach, &cwd.join(path), false)
        .expect("granted");
    swap();
    let env = Env {
        cwd,
        deadline: None,
        sandbox: Some(&sandbox),
        durable: false,
    };
    match run(method, path, &place, None, payload, env) {
        Ok(e) => e,
        Err(f) => failure(path, method, path, &f),
    }
}

fn ok_text(text: &str) -> Enc {
    let mut e = Enc::default();
    e.leb(0).str(text);
    e
}

/// A tree of `granted/` (with `sub/a.txt`) and `outside/a.txt`, granted
/// `granted/` alone.
fn tree() -> (Scratch, Grants) {
    let dir = temp_dir();
    fs::create_dir_all(dir.join("granted/sub")).unwrap();
    fs::create_dir(dir.join("outside")).unwrap();
    fs::write(dir.join("granted/sub/a.txt"), "inside").unwrap();
    fs::write(dir.join("outside/a.txt"), "secret").unwrap();
    let g = grants(&[dir.join("granted")]);
    (dir, g)
}

#[test]
fn hard_link_requires_both_paths_in_the_write_grant() {
    let (dir, g) = tree();
    let sandbox = Sandbox::default();
    for (source, destination, denied) in [
        ("outside/a.txt", "granted/from-outside", "outside/a.txt"),
        (
            "granted/sub/a.txt",
            "outside/from-inside",
            "outside/from-inside",
        ),
    ] {
        assert_eq!(
            call(
                &sandbox,
                &g,
                dir.path(),
                "hard_link",
                source,
                Some(destination.as_bytes())
            )
            .done(),
            error(denied, 2).done()
        );
        assert!(!dir.join(destination).exists());
    }
    assert_eq!(
        call(
            &sandbox,
            &g,
            dir.path(),
            "hard_link",
            "granted/sub/a.txt",
            Some(b"granted/alias")
        )
        .done(),
        &[0]
    );
    fs::write(dir.join("granted/alias"), "shared").unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("granted/sub/a.txt")).unwrap(),
        "shared"
    );
}

#[test]
fn dot_dot_cannot_leave_a_granted_directory() {
    let (dir, g) = tree();
    let sandbox = Sandbox::default();
    let call = |method: &str, path: &str, payload: Option<&[u8]>| {
        call(&sandbox, &g, dir.path(), method, path, payload)
    };
    for path in [
        "granted/../outside/a.txt",
        "granted/sub/../../outside/a.txt",
    ] {
        assert_eq!(call("read_text", path, None).done(), error(path, 2).done());
        assert_eq!(
            call("write_text", path, Some(b"x")).done(),
            error(path, 2).done()
        );
        assert_eq!(call("remove", path, None).done(), error(path, 2).done());
    }
    assert_eq!(
        call("read_text", "granted/sub/../sub/a.txt", None).done(),
        ok_text("inside").done()
    );
    assert_eq!(fs::read(dir.join("outside/a.txt")).unwrap(), b"secret");
}

/// A `..` after a name that is not an existing directory fails, under a
/// grant and by name alike, on every OS: Windows would resolve the `..` as
/// text and skip the missing name, so the sandbox checks it first
/// (`cli.engine.same-behavior`, #277).
#[test]
fn dot_dot_after_a_missing_name_is_not_found() {
    let (dir, g) = tree();
    let open = Grants::default();
    // NotFound (0) after a missing name, NotADirectory (4) after a file,
    // with and without a grant limit, on every OS.
    for (path, variant) in [
        ("granted/missing/../sub/a.txt", 0),
        ("granted/sub/a.txt/../a.txt", 4),
    ] {
        for grants in [&open, &g] {
            let got = call(
                &Sandbox::default(),
                grants,
                dir.path(),
                "read_text",
                path,
                None,
            );
            assert_eq!(got.done(), error(path, variant).done(), "{path}");
        }
    }
}

/// A granted directory removed and made again is opened afresh: the
/// handle of the removed one is forgotten.
#[test]
fn a_granted_directory_made_again_is_opened_again() {
    let dir = temp_dir();
    let out = dir.join("out");
    let g = grants(std::slice::from_ref(&out));
    let sandbox = Sandbox::default();
    let call = |method: &str, path: &str, payload: Option<&[u8]>| {
        call(&sandbox, &g, dir.path(), method, path, payload)
    };
    // Not there yet: made, with its parents, by `create_dir_all`.
    assert_eq!(call("create_dir_all", "out/a/b", None).done(), &[0]);
    assert_eq!(
        call("write_text", "out/a/b/c.txt", Some(b"one")).done(),
        &[0]
    );
    assert_eq!(call("remove", "out/a/b/c.txt", None).done(), &[0]);
    assert_eq!(call("remove", "out/a/b", None).done(), &[0]);
    assert_eq!(call("remove", "out/a", None).done(), &[0]);
    assert_eq!(call("remove", "out", None).done(), &[0]);
    assert!(!out.exists());
    assert_eq!(call("create_dir_all", "out", None).done(), &[0]);
    assert_eq!(call("write_text", "out/d.txt", Some(b"two")).done(), &[0]);
    assert_eq!(fs::read(out.join("d.txt")).unwrap(), b"two");
}

/// A link planted inside a grant that points outside is refused for every
/// operation that follows it, and the target is untouched.
#[cfg(unix)]
#[test]
fn a_planted_link_to_outside_is_refused() {
    use hd_run_wasmtime::internals::abi::{Entry, EntryKind, FsError};
    use hd_run_wasmtime::internals::codec::{Dec, Wire};
    use std::os::unix::fs::symlink;
    let (dir, g) = tree();
    symlink(dir.join("outside/a.txt"), dir.join("granted/file")).unwrap();
    symlink(dir.join("outside"), dir.join("granted/dir")).unwrap();
    let sandbox = Sandbox::default();
    let call = |method: &str, path: &str, payload: Option<&[u8]>| {
        call(&sandbox, &g, dir.path(), method, path, payload)
    };
    for (method, path, payload, resolved) in [
        ("read_text", "granted/file", None, "outside/a.txt"),
        (
            "write_text",
            "granted/file",
            Some(b"x".as_slice()),
            "outside/a.txt",
        ),
        (
            "append_text",
            "granted/file",
            Some(b"x".as_slice()),
            "outside/a.txt",
        ),
        ("read_text", "granted/dir/a.txt", None, "outside/a.txt"),
        (
            "write_text",
            "granted/dir/new.txt",
            Some(b"x".as_slice()),
            "outside/new.txt",
        ),
        ("list_dir", "granted/dir", None, "outside"),
        ("create_dir_all", "granted/dir/new", None, "outside/new"),
        ("remove", "granted/dir/a.txt", None, "outside/a.txt"),
    ] {
        assert_eq!(
            call(method, path, payload).done(),
            error(resolved, 2).done(),
            "{method} {path}"
        );
    }
    assert_eq!(fs::read(dir.join("outside/a.txt")).unwrap(), b"secret");
    assert_eq!(fs::read_dir(dir.join("outside")).unwrap().count(), 1);
    // `link/..` goes up from where the link leads, as the OS resolves it
    // (`cli.cap.scope.path.access`): `outside/a.txt`, which no entry
    // covers, not `granted/outside/a.txt` by its text.
    let through = "granted/dir/../outside/a.txt";
    assert_eq!(
        call("read_text", through, None).done(),
        error("outside/a.txt", 2).done()
    );
    // A link inside that points inside is followed, and `lstat` and
    // `remove` act on the link itself.
    symlink("sub/a.txt", dir.join("granted/near")).unwrap();
    assert_eq!(
        call("read_text", "granted/near", None).done(),
        ok_text("inside").done()
    );
    let actual = call("lstat", "granted/near", None);
    let link = Result::<Option<Entry>, FsError>::dec(&mut Dec::new(actual.done()))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(link.path.0, "granted/near");
    assert_eq!(link.name, "near");
    assert_eq!(link.kind, EntryKind::Symlink);
    assert_eq!(link.size, 9);
    assert_eq!(call("remove", "granted/near", None).done(), &[0]);
    assert!(dir.join("granted/sub/a.txt").exists());
}

/// A link outside every grant that points inside one is the path a
/// `remove` or a `rename` would act on, so they refuse it.
#[cfg(unix)]
#[test]
fn a_link_outside_the_grant_is_not_removed_or_renamed() {
    use std::os::unix::fs::symlink;
    let (dir, g) = tree();
    symlink(dir.join("granted/sub/a.txt"), dir.join("outside/in")).unwrap();
    let sandbox = Sandbox::default();
    assert_eq!(
        call(&sandbox, &g, dir.path(), "remove", "outside/in", None).done(),
        error("outside/in", 2).done()
    );
    let mut args = Enc::default();
    args.str("outside/in").str("granted/moved");
    let Start::Ready(renamed) = start(
        "FsWrite",
        "rename",
        args.done(),
        &g,
        &sandbox,
        hd_run_wasmtime::internals::fs::api::How::default(),
        dir.path(),
    )
    .unwrap() else {
        panic!("a rename was offloaded");
    };
    assert_eq!(renamed.done(), error("outside/in", 2).done());
    assert!(fs::symlink_metadata(dir.join("outside/in")).is_ok());
    assert!(!dir.join("granted/moved").exists());
}

/// A directory inside the grant swapped for a link to outside after the
/// check: the operation refuses, and nothing outside changes.
#[cfg(unix)]
#[test]
fn a_link_swapped_in_after_the_check_is_refused() {
    use std::os::unix::fs::symlink;
    for target in ["../outside", "/"] {
        let (dir, g) = tree();
        let outside = dir.join("outside");
        let swap = || {
            fs::rename(dir.join("granted/sub"), dir.join("granted/old")).unwrap();
            let to = if target == "/" {
                outside.clone()
            } else {
                PathBuf::from(target)
            };
            symlink(to, dir.join("granted/sub")).unwrap();
        };
        let read = after_swap(&g, dir.path(), "read_text", "granted/sub/a.txt", None, swap);
        assert_eq!(
            read.done(),
            error("granted/sub/a.txt", 2).done(),
            "{target}"
        );
        fs::remove_file(dir.join("granted/sub")).unwrap();
        fs::rename(dir.join("granted/old"), dir.join("granted/sub")).unwrap();
        let wrote = after_swap(
            &g,
            dir.path(),
            "write_text",
            "granted/sub/a.txt",
            Some(b"x"),
            swap,
        );
        assert_eq!(
            wrote.done(),
            error("granted/sub/a.txt", 2).done(),
            "{target}"
        );
        assert_eq!(fs::read(outside.join("a.txt")).unwrap(), b"secret");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    }
}

/// A granted file swapped for a link after the check: the link at the
/// entry's own name is not followed.
#[cfg(unix)]
#[test]
fn a_granted_file_swapped_for_a_link_is_refused() {
    use std::os::unix::fs::symlink;
    let (dir, _) = tree();
    let file = dir.join("granted/file.txt");
    fs::write(&file, "mine").unwrap();
    let g = grants(std::slice::from_ref(&file));
    let swap = || {
        fs::remove_file(&file).unwrap();
        symlink(dir.join("outside/a.txt"), &file).unwrap();
    };
    let path = "granted/file.txt";
    let wrote = after_swap(&g, dir.path(), "write_text", path, Some(b"x"), swap);
    assert_eq!(wrote.done(), error(path, 2).done());
    assert_eq!(fs::read(dir.join("outside/a.txt")).unwrap(), b"secret");
    fs::remove_file(&file).unwrap();
    fs::write(&file, "mine").unwrap();
    let read = after_swap(&g, dir.path(), "read_text", path, None, swap);
    assert_eq!(read.done(), error(path, 2).done());
}

/// The granted directory itself replaced by a link after its handle was
/// opened: the operation stays in the directory that was opened.
#[cfg(unix)]
#[test]
fn a_granted_directory_swapped_after_opening_keeps_its_handle() {
    use std::os::unix::fs::symlink;
    let (dir, g) = tree();
    let wrote = after_swap(
        &g,
        dir.path(),
        "write_text",
        "granted/sub/b.txt",
        Some(b"kept"),
        || {
            fs::rename(dir.join("granted"), dir.join("moved")).unwrap();
            symlink(dir.join("outside"), dir.join("granted")).unwrap();
        },
    );
    assert_eq!(wrote.done(), &[0]);
    assert_eq!(fs::read(dir.join("moved/sub/b.txt")).unwrap(), b"kept");
    assert_eq!(fs::read_dir(dir.join("outside")).unwrap().count(), 1);
}

#[test]
#[cfg(unix)]
fn owned_temporary_cleanup_restores_permissions_without_touching_link_targets() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("owned");
    let outside = root.path().join("outside");
    fs::create_dir_all(tree.join("nested")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel"), b"preserve").unwrap();
    fs::write(tree.join("nested/file"), b"owned").unwrap();
    symlink(&outside, tree.join("nested/link")).unwrap();
    let original = fs::metadata(&outside).unwrap().permissions().mode();
    fs::set_permissions(tree.join("nested"), fs::Permissions::from_mode(0o0)).unwrap();
    fs::set_permissions(&tree, fs::Permissions::from_mode(0o500)).unwrap();
    let sandbox = Sandbox::default();
    let granted = grants(&[root.path().to_owned()]);
    let result = call(
        &sandbox,
        &granted,
        root.path(),
        "remove_temp_dir",
        "owned",
        None,
    );
    assert_eq!(result.done(), vec![0]);
    assert!(!tree.exists());
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"preserve");
    assert_eq!(
        fs::metadata(outside).unwrap().permissions().mode(),
        original
    );
}
