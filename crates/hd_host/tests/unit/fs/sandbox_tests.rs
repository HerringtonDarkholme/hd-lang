//! The path sandbox (`cli.cap.scope.path.resolved`): under a grant with
//! scope entries, no file operation leaves the granted directories, by
//! `..`, by a symbolic link planted inside, or by one swapped in between
//! the grant check and the open.

use std::fs;
use std::path::{Path, PathBuf};

use hd_run::{Grants, Limit};

use crate::fs::test_support::{error, key, temp_dir};
use hd_host::internals::codec::Enc;
use hd_host::internals::fs::sandbox::Sandbox;
use hd_testkit::Scratch;

/// `FsRead` and `FsWrite` both limited to `entries`.
fn grants(entries: &[PathBuf]) -> Grants {
    let list: Vec<String> = entries
        .iter()
        .map(|e| hd_run::resolve_path(e).to_string_lossy().into_owned())
        .collect();
    Grants::with_limits(vec![
        ("FsRead".into(), Limit::Entries(list.clone())),
        ("FsWrite".into(), Limit::Entries(list)),
    ])
}

/// A call whose grant check and placement see the tree before `swap`
/// changes it, and whose operation runs after: the race a symbolic link
/// swapped between the check and the open makes, without its timing.
fn after_swap(
    grants: &Grants,
    cwd: &Path,
    method: &str,
    path: &str,
    payload: Option<&[u8]>,
    swap: impl FnOnce(),
) -> Enc {
    use hd_host::internals::fs::api::failure;
    use hd_host::internals::fs::ops::{Env, run};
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

/// A directory inside the grant swapped for a link to outside after the
/// check: the operation refuses, and nothing outside changes.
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

/// A durable call under a grant with entries syncs the directory of each name
/// that it makes or takes away, in the granted directory and below it.
#[cfg(unix)]
#[test]
fn a_durable_call_below_a_granted_directory_syncs_what_holds_its_name() {
    use hd_host::internals::fs::api::failure;
    use hd_host::internals::fs::ops::{Env, run};
    let (dir, g) = tree();
    let sandbox = Sandbox::default();
    let call = |method: &str, path: &str, payload: Option<&[u8]>| {
        let reach = g.reach(key(method), Path::new(path), dir.path(), false);
        let place = sandbox
            .place(reach, &dir.join(path), false)
            .expect("granted");
        let env = Env {
            cwd: dir.path(),
            deadline: None,
            sandbox: Some(&sandbox),
            durable: true,
        };
        let (ran, synced) =
            hd_host::internals::fs::trace(|| run(method, path, &place, None, payload, env));
        let answer = ran.unwrap_or_else(|f| failure(path, method, path, &f));
        assert_eq!(answer.done()[0], 0, "{method} {path}");
        synced.len()
    };
    for path in ["granted/new.txt", "granted/sub/new.txt"] {
        assert_eq!(call("write_text", path, Some(b"kept")), 2, "{path}");
        assert_eq!(call("remove_file", path, None), 1, "{path}");
    }
}

/// The granted directory itself replaced by a link after its handle was
/// opened: the operation stays in the directory that was opened.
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
