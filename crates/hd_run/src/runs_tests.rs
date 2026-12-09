use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use super::{
    Identity, Listed, Os, RunConfig, RunError, RunFile, Status, Storage, cancel, id_text,
    latest_stopped, list, open, open_with, parse_id, publish, run_dir,
};
use crate::durable::{self, End, Event, Scope, Sink};
use crate::{Consent, GrantValue, Grants, Limit};

const ID: u128 = 0x00ab_cdef_0123_4567_89ab_cdef_0123_4567;

fn config() -> RunConfig {
    let mut grants = Grants::with_limits([
        ("Fs".to_owned(), Limit::Entries(vec!["/srv/data".into()])),
        ("Net".to_owned(), Limit::Deny),
    ]);
    grants.consent = Consent::new(
        &[
            ("pkg.Thumbs".to_owned(), GrantValue::All),
            ("pkg.Other".to_owned(), GrantValue::Deny),
        ],
        &[],
    );
    RunConfig {
        identity: Identity::current(vec!["pkg.Thumbs@1".into()]),
        program: "resize.hd".into(),
        profile: "default".into(),
        grants,
        time_limit_ms: Some(30_000),
        args: vec!["--size".into(), "64".into()],
        cwd: PathBuf::from("/srv"),
        package: Some(PathBuf::from("/srv/resize")),
        entry: Some("src/bin/resize.hd".into()),
        origin_ns: 1_765_000_000_000_000_000,
    }
}

const PROGRAM: &[u8] = b"\0asm\x01\0\0\0 the pinned program";

// ---------------------------------------------------------------------
// A file system model under fault injection: each directory's entries
// and each file's bytes are live, and durable as of their last sync. A
// crash keeps the durable state, or everything.

#[derive(Clone, Debug)]
enum Node {
    Dir {
        live: BTreeMap<String, usize>,
        durable: BTreeMap<String, usize>,
    },
    File {
        live: Vec<u8>,
        durable: Vec<u8>,
        locked: bool,
    },
}

#[derive(Debug, Default)]
struct World {
    nodes: Vec<Node>,
    /// Calls with an effect so far, and the one that fails.
    calls: usize,
    fail_at: Option<usize>,
    /// The bytes each append wrote, in order.
    appends: Vec<usize>,
}

#[derive(Clone, Debug)]
struct Model(Rc<RefCell<World>>);

#[derive(Debug)]
struct ModelFile(Model, usize);

#[derive(Debug)]
struct ModelLock(Model, usize);

impl Drop for ModelLock {
    fn drop(&mut self) {
        if let Node::File { locked, .. } = &mut self.0.0.borrow_mut().nodes[self.1] {
            *locked = false;
        }
    }
}

fn names(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

impl World {
    fn step(&mut self) -> io::Result<()> {
        self.calls += 1;
        if self.fail_at == Some(self.calls) {
            return Err(io::Error::other(format!(
                "injected failure at call {}",
                self.calls
            )));
        }
        Ok(())
    }

    fn find(&self, path: &Path) -> Option<usize> {
        names(path)
            .iter()
            .try_fold(0, |at, name| match &self.nodes[at] {
                Node::Dir { live, .. } => live.get(name).copied(),
                Node::File { .. } => None,
            })
    }

    /// The parent directory of `path` and its last name.
    fn parent(&self, path: &Path) -> io::Result<(usize, String)> {
        let mut parts = names(path);
        let last = parts.pop().ok_or_else(|| io::Error::other("the root"))?;
        let parent = self
            .find(&parts.iter().collect::<PathBuf>())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok((parent, last))
    }

    fn insert(&mut self, path: &Path, node: Node) -> io::Result<usize> {
        let (parent, name) = self.parent(path)?;
        let index = self.nodes.len();
        let Node::Dir { live, .. } = &mut self.nodes[parent] else {
            return Err(io::Error::other("not a directory"));
        };
        if live.contains_key(&name) {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        live.insert(name, index);
        self.nodes.push(node);
        Ok(index)
    }

    fn file(&mut self, node: usize) -> (&mut Vec<u8>, &mut Vec<u8>, &mut bool) {
        let Node::File {
            live,
            durable,
            locked,
        } = &mut self.nodes[node]
        else {
            unreachable!("a file handle names a file");
        };
        (live, durable, locked)
    }
}

impl Model {
    /// A file system holding the directory `/srv`, durably.
    fn new() -> Model {
        let srv = BTreeMap::from([("srv".to_owned(), 1)]);
        let world = World {
            nodes: vec![
                Node::Dir {
                    live: srv.clone(),
                    durable: srv,
                },
                Node::Dir {
                    live: BTreeMap::new(),
                    durable: BTreeMap::new(),
                },
            ],
            ..World::default()
        };
        Model(Rc::new(RefCell::new(world)))
    }

    fn fail_at(&self, call: Option<usize>) {
        self.0.borrow_mut().fail_at = call;
    }

    fn calls(&self) -> usize {
        self.0.borrow().calls
    }

    /// The file system after a crash: what was durable, or, with `all`,
    /// everything written. No lock survives its process.
    fn crash(&self, all: bool) -> Model {
        let nodes = self
            .0
            .borrow()
            .nodes
            .iter()
            .map(|node| match node {
                Node::Dir { live, durable } => {
                    let kept = if all { live } else { durable };
                    Node::Dir {
                        live: kept.clone(),
                        durable: kept.clone(),
                    }
                }
                Node::File { live, durable, .. } => {
                    let kept = if all { live } else { durable };
                    Node::File {
                        live: kept.clone(),
                        durable: kept.clone(),
                        locked: false,
                    }
                }
            })
            .collect();
        Model(Rc::new(RefCell::new(World {
            nodes,
            ..World::default()
        })))
    }
}

impl Storage for Model {
    type File = ModelFile;
    type Lock = ModelLock;

    fn exists(&mut self, path: &Path) -> bool {
        self.0.borrow().find(path).is_some()
    }

    fn create_dir(&mut self, path: &Path) -> io::Result<()> {
        let mut world = self.0.borrow_mut();
        world.step()?;
        let dir = Node::Dir {
            live: BTreeMap::new(),
            durable: BTreeMap::new(),
        };
        world.insert(path, dir).map(drop)
    }

    fn create_file(&mut self, path: &Path) -> io::Result<ModelFile> {
        let mut world = self.0.borrow_mut();
        world.step()?;
        let file = Node::File {
            live: Vec::new(),
            durable: Vec::new(),
            locked: false,
        };
        Ok(ModelFile(self.clone(), world.insert(path, file)?))
    }

    fn open_file(&mut self, path: &Path) -> io::Result<ModelFile> {
        let node = self
            .0
            .borrow()
            .find(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(ModelFile(self.clone(), node))
    }

    fn read(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        let mut world = self.0.borrow_mut();
        let node = world
            .find(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(world.file(node).0.clone())
    }

    fn sync_dir(&mut self, path: &Path) -> io::Result<()> {
        let mut world = self.0.borrow_mut();
        world.step()?;
        let node = world
            .find(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if let Node::Dir { live, durable } = &mut world.nodes[node] {
            durable.clone_from(live);
        }
        Ok(())
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let mut world = self.0.borrow_mut();
        world.step()?;
        let (source, name) = world.parent(from)?;
        let (target, new_name) = world.parent(to)?;
        let Node::Dir { live, .. } = &mut world.nodes[source] else {
            unreachable!("a parent is a directory")
        };
        let node = live
            .remove(&name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let Node::Dir { live, .. } = &mut world.nodes[target] else {
            unreachable!("a parent is a directory")
        };
        live.insert(new_name, node);
        Ok(())
    }

    fn list_dir(&mut self, path: &Path) -> io::Result<Vec<String>> {
        let world = self.0.borrow();
        let node = world
            .find(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        match &world.nodes[node] {
            Node::Dir { live, .. } => Ok(live.keys().cloned().collect()),
            Node::File { .. } => Err(io::Error::other("not a directory")),
        }
    }

    fn try_lock(&mut self, path: &Path, pid: u32) -> io::Result<Option<ModelLock>> {
        let mut world = self.0.borrow_mut();
        world.step()?;
        let node = world
            .find(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let (live, _, locked) = world.file(node);
        if *locked {
            return Ok(None);
        }
        *locked = true;
        *live = pid.to_string().into_bytes();
        Ok(Some(ModelLock(self.clone(), node)))
    }
}

impl Sink for ModelFile {
    /// A failing append writes half its bytes first: a torn write.
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut world = self.0.0.borrow_mut();
        let step = world.step();
        let kept = if step.is_ok() {
            bytes.len()
        } else {
            bytes.len() / 2
        };
        world.appends.push(kept);
        world.file(self.1).0.extend_from_slice(&bytes[..kept]);
        step
    }

    fn sync(&mut self) -> io::Result<()> {
        let mut world = self.0.0.borrow_mut();
        world.step()?;
        let (live, durable, _) = world.file(self.1);
        durable.clone_from(live);
        Ok(())
    }
}

impl RunFile for ModelFile {
    fn truncate(&mut self, len: u64) -> io::Result<()> {
        let mut world = self.0.0.borrow_mut();
        world.step()?;
        world
            .file(self.1)
            .0
            .truncate(usize::try_from(len).unwrap_or(usize::MAX));
        Ok(())
    }
}

fn serves() -> Identity {
    Identity::current(vec!["pkg.Thumbs@1".into(), "pkg.Other@2".into()])
}

// ---------------------------------------------------------------------

#[test]
fn a_published_run_opens_with_its_pinned_program_and_config() {
    let mut fs = Model::new();
    let root = Path::new("/srv");
    let run = publish(&mut fs, root, ID, PROGRAM, &config()).unwrap();
    assert_eq!(run.dir, Path::new("/srv/.hd/runs").join(id_text(ID)));
    drop(run);
    let resumed = open(&mut fs, root, ID, &serves()).unwrap();
    assert_eq!(resumed.program, PROGRAM);
    assert_eq!(resumed.run.config, config());
    assert_eq!(
        resumed.journal.events(),
        [Event::Header {
            format: durable::FORMAT,
            run: ID
        }]
    );
    assert_eq!(parse_id(&id_text(ID)), Some(ID));
    assert_eq!(parse_id(&format!(".tmp-{}", id_text(ID))), None);
    assert_eq!(parse_id(&id_text(ID).to_uppercase()), None);
}

/// A crash at every call of the publication: the run is absent, or whole
/// and unstarted. Once `publish` returns, the run survives power loss.
#[test]
fn a_crash_during_publication_leaves_no_run_or_a_whole_one() {
    let root = Path::new("/srv");
    let total = {
        let mut fs = Model::new();
        publish(&mut fs, root, ID, PROGRAM, &config()).unwrap();
        fs.calls()
    };
    for fail in 1..=total + 1 {
        let mut fs = Model::new();
        fs.fail_at(Some(fail));
        let published = publish(&mut fs, root, ID, PROGRAM, &config());
        assert_eq!(published.is_ok(), fail > total, "call {fail}");
        drop(published);
        for all in [false, true] {
            let mut after = fs.crash(all);
            match open(&mut after, root, ID, &serves()) {
                Ok(resumed) => {
                    assert_eq!(resumed.program, PROGRAM);
                    assert_eq!(resumed.journal.events().len(), 1, "unstarted");
                }
                Err(RunError::Missing) => {
                    assert!(fail <= total, "call {fail}: a published run was lost");
                }
                Err(e) => panic!("call {fail}, all {all}: a partial run: {e}"),
            }
        }
    }
}

/// A crash at every write and sync of the journal after publication: a
/// resume keeps every acknowledged row and cuts the rest. Each append
/// writes its row and nothing else.
#[test]
fn a_crash_while_appending_keeps_every_acknowledged_row() {
    let root = Path::new("/srv");
    for fail in 1..=24 {
        let mut fs = Model::new();
        let mut run = publish(&mut fs, root, ID, PROGRAM, &config()).unwrap();
        let start = fs.calls();
        let appended = fs.0.borrow().appends.len();
        fs.fail_at(Some(start + fail));
        let mut acknowledged = 1;
        for i in 0..4u8 {
            let Ok(op) = run
                .journal
                .intent(0, ("hd:Http", "send"), Scope::Main, &[i; 40], None)
            else {
                break;
            };
            acknowledged += 1;
            if run.journal.result(op, &[i; 100]).is_err() {
                break;
            }
            acknowledged += 1;
        }
        // An append is one row: 19 bytes of header, the payload, 4 of check,
        // and nothing else is written.
        let rows = fs.0.borrow().appends[appended..].to_vec();
        for (n, len) in rows.iter().enumerate() {
            let payload = if n % 2 == 0 {
                1 + 1 + 1 + 40 + 1
            } else {
                1 + 1 + 100
            };
            let named = if n == 0 { 1 + 7 + 1 + 4 } else { 0 };
            let row = 19 + payload + named + 4;
            // The failing append, if one failed, wrote half its row.
            let torn = n + 1 == rows.len() && *len == row / 2;
            assert!(*len == row || torn, "row {n}: {len} bytes");
        }
        drop(run);
        for all in [false, true] {
            let mut after = fs.crash(all);
            let resumed = open(&mut after, root, ID, &serves())
                .unwrap_or_else(|e| panic!("call {fail}: the run stays resumable: {e}"));
            let rows = resumed.journal.events().len();
            assert!(
                rows == acknowledged || (all && rows == acknowledged + 1),
                "call {fail}, all {all}: {rows} rows, {acknowledged} acknowledged"
            );
            // The cut is synced: a second resume finds no torn tail.
            drop(resumed);
            let mut again = after.crash(false);
            let reread = open(&mut again, root, ID, &serves()).unwrap();
            assert_eq!(reread.journal.events().len(), rows);
            assert_eq!(reread.journal.torn(), 0);
        }
    }
}

#[test]
fn a_held_run_is_refused_with_its_holder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let run = publish(&mut Os, root, ID, PROGRAM, &config()).unwrap();
    let pid = std::process::id();
    assert!(
        matches!(open(&mut Os, root, ID, &serves()), Err(RunError::Locked(Some(p))) if p == pid)
    );
    drop(run);
    let first = open(&mut Os, root, ID, &serves()).unwrap();
    assert!(
        matches!(open(&mut Os, root, ID, &serves()), Err(RunError::Locked(Some(p))) if p == pid)
    );
    drop(first);
    assert!(open(&mut Os, root, ID, &serves()).is_ok());
    assert!(matches!(
        open(&mut Os, root, ID + 1, &serves()),
        Err(RunError::Missing)
    ));
}

#[cfg(unix)]
#[test]
fn run_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let run = publish(&mut Os, dir.path(), ID, PROGRAM, &config()).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&run.dir), 0o700);
    for name in ["program.wasm", "run.json", "journal", "lock"] {
        assert_eq!(mode(&run.dir.join(name)), 0o600, "{name}");
    }
    assert_eq!(
        std::fs::read(run.dir.join("program.wasm")).unwrap(),
        PROGRAM
    );
}

#[test]
fn a_run_another_hd_needs_or_a_damaged_one_is_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = run_dir(root, ID);
    drop(publish(&mut Os, root, ID, PROGRAM, &config()).unwrap());
    let refuse = |serves: &Identity| match open(&mut Os, root, ID, serves) {
        Err(e @ (RunError::Mismatch(_) | RunError::Corrupt(_) | RunError::Finished)) => e,
        other => panic!("not refused: {other:?}"),
    };
    let mut other = serves();
    other.abi += 1;
    assert!(refuse(&other).to_string().contains("host ABI"));
    other = serves();
    other.journal += 1;
    assert!(refuse(&other).to_string().contains("journal format"));
    other = serves();
    other.providers.remove(0);
    assert!(refuse(&other).to_string().contains("pkg.Thumbs@1"));

    // Other program bytes.
    let program = path.join("program.wasm");
    std::fs::write(&program, b"\0asm edited").unwrap();
    assert!(refuse(&serves()).to_string().contains("program.wasm"));
    std::fs::write(&program, PROGRAM).unwrap();

    // A damaged `run.json`.
    let json = path.join("run.json");
    let text = std::fs::read(&json).unwrap();
    std::fs::write(&json, &text[..text.len() / 2]).unwrap();
    assert!(matches!(refuse(&serves()), RunError::Corrupt(_)));
    std::fs::write(&json, &text).unwrap();

    // A damaged interior row: refused, and the journal is untouched.
    let mut resumed = open(&mut Os, root, ID, &serves()).unwrap();
    let op = resumed
        .run
        .journal
        .intent(0, ("hd:Clock", "now"), Scope::Main, &[], None)
        .unwrap();
    resumed.run.journal.result(op, b"12").unwrap();
    drop(resumed);
    let journal = path.join("journal");
    let mut bytes = std::fs::read(&journal).unwrap();
    bytes[45] ^= 1;
    std::fs::write(&journal, &bytes).unwrap();
    assert!(matches!(refuse(&serves()), RunError::Corrupt(_)));
    assert_eq!(std::fs::read(&journal).unwrap(), bytes, "unchanged");
    bytes[45] ^= 1;
    std::fs::write(&journal, &bytes).unwrap();

    // A finished run.
    let mut resumed = open(&mut Os, root, ID, &serves()).unwrap();
    resumed.run.journal.end(&End::Exit(0)).unwrap();
    drop(resumed);
    assert!(matches!(refuse(&serves()), RunError::Finished));
}

/// A crash at every call of a cancel: the run is cancelled or still
/// stopped, never damaged, and a cancel that returned survives power
/// loss. A cancelled run is refused by a resume and by another cancel.
#[test]
fn a_resume_selects_the_providers_of_the_pinned_package_and_checks_them() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    drop(publish(&mut Os, root, ID, PROGRAM, &config()).unwrap());
    let journal = std::fs::read(run_dir(root, ID).join("journal")).unwrap();
    // The selection sees the pinned package and program, and serves the
    // pinned provider: the run opens.
    let mut asked = None;
    let resumed = open_with(&mut Os, root, ID, |config, program| {
        asked = Some((
            config.package.clone(),
            config.entry.clone(),
            program.to_vec(),
        ));
        Ok(serves())
    })
    .unwrap();
    assert_eq!(
        asked,
        Some((
            Some(PathBuf::from("/srv/resize")),
            Some("src/bin/resize.hd".into()),
            PROGRAM.to_vec()
        ))
    );
    drop(resumed);
    // A provider of another version, or none: refused, and unchanged.
    let other = |_: &RunConfig, _: &[u8]| Ok(Identity::current(vec!["pkg.Thumbs@2".into()]));
    let refused = open_with(&mut Os, root, ID, other).unwrap_err();
    assert!(refused.to_string().contains("pkg.Thumbs@1"), "{refused}");
    let failed = |_: &RunConfig, _: &[u8]| Err("no library provides pkg.Thumbs".to_owned());
    let refused = open_with(&mut Os, root, ID, failed).unwrap_err();
    assert!(matches!(&refused, RunError::Mismatch(m) if m.contains("no library")));
    // The list checks no provider: the run is stopped, not incompatible.
    let listed = list(&mut Os, root, &Identity::current(Vec::new())).unwrap();
    assert!(
        matches!(listed[0].status, Status::Stopped),
        "{:?}",
        listed[0].status
    );
    assert_eq!(
        std::fs::read(run_dir(root, ID).join("journal")).unwrap(),
        journal
    );
}

#[test]
fn a_cancel_is_whole_or_absent_after_any_crash() {
    let root = Path::new("/srv");
    let published = || {
        let mut fs = Model::new();
        drop(publish(&mut fs, root, ID, PROGRAM, &config()).unwrap());
        fs.crash(false)
    };
    let total = {
        let mut fs = published();
        let before = fs.calls();
        cancel(&mut fs, root, ID).unwrap();
        fs.calls() - before
    };
    for fail in 1..=total + 1 {
        let mut fs = published();
        fs.fail_at(Some(fs.calls() + fail));
        let cancelled = cancel(&mut fs, root, ID);
        assert_eq!(cancelled.is_ok(), fail > total, "call {fail}");
        for all in [false, true] {
            let mut after = fs.crash(all);
            match open(&mut after, root, ID, &serves()) {
                Err(RunError::Cancelled) => {}
                Ok(resumed) => {
                    assert!(fail <= total, "call {fail}: a returned cancel was lost");
                    assert_eq!(resumed.run.config, config(), "call {fail}");
                }
                Err(e) => panic!("call {fail}, all {all}: {e}"),
            }
            // A cancel after the crash finishes the job.
            let again = cancel(&mut after, root, ID);
            assert!(
                matches!(again, Ok(()) | Err(RunError::Cancelled)),
                "call {fail}: {again:?}"
            );
            assert!(matches!(
                open(&mut after, root, ID, &serves()),
                Err(RunError::Cancelled)
            ));
        }
    }
}

#[test]
fn a_cancel_needs_the_lock_and_a_run_that_has_not_ended() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let run = publish(&mut Os, root, ID, PROGRAM, &config()).unwrap();
    let pid = std::process::id();
    assert!(matches!(cancel(&mut Os, root, ID), Err(RunError::Locked(Some(p))) if p == pid));
    drop(run);
    let mut resumed = open(&mut Os, root, ID, &serves()).unwrap();
    resumed.run.journal.end(&End::Exit(0)).unwrap();
    drop(resumed);
    let json = run_dir(root, ID).join("run.json");
    let text = std::fs::read(&json).unwrap();
    assert!(matches!(cancel(&mut Os, root, ID), Err(RunError::Finished)));
    assert_eq!(std::fs::read(&json).unwrap(), text, "unchanged");
    assert!(matches!(
        cancel(&mut Os, root, ID + 1),
        Err(RunError::Missing)
    ));
}

#[test]
fn a_run_another_hd_made_is_cancelled_with_its_fields_kept() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    drop(publish(&mut Os, root, ID, PROGRAM, &config()).unwrap());
    let json = run_dir(root, ID).join("run.json");
    // A later format, with a field this hd does not know.
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
    value["format"] = 99.into();
    value["future"] = "kept".into();
    std::fs::write(&json, value.to_string()).unwrap();
    cancel(&mut Os, root, ID).unwrap();
    let after: serde_json::Value = serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
    assert_eq!(after["cancelled"], true);
    assert_eq!(after["future"], "kept");
    assert_eq!(after["format"], 99);
}

#[test]
fn the_list_shows_each_runs_status_and_the_latest_stopped_one() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(list(&mut Os, root, &serves()).unwrap(), []);
    let started = |n: u64| {
        let mut c = config();
        c.origin_ns += n;
        c
    };
    // Five runs, started in id order: stopped, running, finished,
    // cancelled, and one that needs another hd.
    drop(publish(&mut Os, root, 1, PROGRAM, &started(1)).unwrap());
    let running = publish(&mut Os, root, 2, PROGRAM, &started(2)).unwrap();
    let mut finished = publish(&mut Os, root, 3, PROGRAM, &started(3)).unwrap();
    finished.journal.end(&End::Exit(4)).unwrap();
    drop(finished);
    drop(publish(&mut Os, root, 4, PROGRAM, &started(4)).unwrap());
    cancel(&mut Os, root, 4).unwrap();
    let mut other = started(5);
    other.identity.abi += 1;
    drop(publish(&mut Os, root, 5, PROGRAM, &other).unwrap());
    // Not a run: skipped.
    std::fs::create_dir(root.join(super::RUNS).join(".tmp-x")).unwrap();
    let listed = list(&mut Os, root, &serves()).unwrap();
    let statuses: Vec<(u128, Status, usize)> = listed
        .iter()
        .map(|l| (l.id, l.status.clone(), l.rows))
        .collect();
    let pid = std::process::id();
    assert_eq!(statuses[0], (1, Status::Stopped, 1));
    assert_eq!(statuses[1], (2, Status::Running(Some(pid)), 1));
    assert_eq!(statuses[2], (3, Status::Finished(End::Exit(4)), 2));
    assert_eq!(statuses[3], (4, Status::Cancelled, 1));
    assert!(matches!(&statuses[4], (5, Status::Incompatible(m), 1) if m.contains("host ABI")));
    assert_eq!(
        listed[0],
        Listed {
            id: 1,
            program: "resize.hd".into(),
            started_ns: config().origin_ns + 1,
            status: Status::Stopped,
            rows: 1
        }
    );
    assert_eq!(latest_stopped(&listed), Some(1));
    // The list released each lock it took: the stopped run opens.
    drop(open(&mut Os, root, 1, &serves()).unwrap());
    drop(running);
    let listed = list(&mut Os, root, &serves()).unwrap();
    assert_eq!(latest_stopped(&listed), Some(2));
}
