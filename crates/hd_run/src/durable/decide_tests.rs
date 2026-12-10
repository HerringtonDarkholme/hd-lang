use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use hd_host_abi::wire::types::{FileId, WireRequest};

use super::*;

/// A file system the probes read: each path's kind, identity, bytes and
/// link target.
#[derive(Clone, Debug, Default)]
struct Disk {
    entries: BTreeMap<String, Node>,
    next_id: u64,
    /// Entries report no identity, as a provider that cannot.
    anonymous: bool,
    /// The names drawn or reserved for the next `create_temp_dir`s.
    temp_names: Vec<String>,
}

#[derive(Clone, Debug)]
struct Node {
    kind: EntryKind,
    id: u64,
    bytes: Vec<u8>,
    target: String,
}

impl Disk {
    fn put(&mut self, path: &str, kind: EntryKind, bytes: &[u8]) -> u64 {
        self.next_id += 1;
        self.entries.insert(
            path.into(),
            Node {
                kind,
                id: self.next_id,
                bytes: bytes.to_vec(),
                target: String::new(),
            },
        );
        self.next_id
    }
    fn file(&mut self, path: &str, bytes: &[u8]) -> u64 {
        self.put(path, EntryKind::File, bytes)
    }
    fn dir(&mut self, path: &str) -> u64 {
        self.put(path, EntryKind::Directory, b"")
    }
    fn link(&mut self, path: &str, target: &str) {
        self.put(path, EntryKind::Symlink, b"");
        self.entries.get_mut(path).unwrap().target = target.into();
    }
    fn remove(&mut self, path: &str) {
        self.entries.remove(path);
    }
    fn append(&mut self, path: &str, bytes: &[u8]) {
        self.entries
            .get_mut(path)
            .unwrap()
            .bytes
            .extend_from_slice(bytes);
    }
    fn rename(&mut self, from: &str, to: &str) {
        let node = self.entries.remove(from).unwrap();
        self.entries.insert(to.into(), node);
    }
    fn hard_link(&mut self, from: &str, to: &str) {
        let node = self.entries[from].clone();
        self.entries.insert(to.into(), node);
    }

    fn entry(&self, path: &str, node: &Node) -> Entry {
        Entry {
            path: Path(path.into()),
            kind: node.kind.clone(),
            size: node.bytes.len() as u64,
            modified: None,
            mode: None,
            name: path.into(),
            changed: None,
            file_id: (!self.anonymous).then_some(FileId {
                volume: 1,
                index: node.id,
            }),
            accessed: None,
            created: None,
            readonly: false,
        }
    }
}

impl Probe for Disk {
    fn probe(&mut self, module: &str, name: &str, args: &[u8]) -> io::Result<Vec<u8>> {
        if (module, name) == ("hd:FsWrite", TEMP_NAME) {
            let (prefix, recorded) = <(String, Option<Path>)>::dec(&mut Dec::new(args)).unwrap();
            let drawn = recorded.map_or_else(
                || format!("tmp/{prefix}{}", self.temp_names.len()),
                |Path(p)| p,
            );
            self.temp_names.push(drawn.clone());
            return Ok(encode(&Path(drawn)).into_bytes());
        }
        assert_eq!(module, "hd:FsRead");
        let Path(path) = Path::dec(&mut Dec::new(args)).unwrap();
        let node = self.entries.get(&path);
        let missing = || FsError::NotFound {
            path: Path(path.clone()),
        };
        Ok(match name {
            "lstat" => encode(&Ok::<_, FsError>(node.map(|n| self.entry(&path, n)))),
            "read_bytes" => encode(&node.map(|n| n.bytes.clone()).ok_or_else(missing)),
            // As a host answers (`std-fs.read.read-link`): `.None` where
            // nothing is.
            "read_link" => encode(&Ok::<_, FsError>(node.map(|n| Path(n.target.clone())))),
            _ => panic!("no probe {name}"),
        }
        .into_bytes())
    }
}

fn request(paths: &[&str], data: Option<&[u8]>) -> Vec<u8> {
    let mut e = hd_host_abi::wire::Enc::default();
    for path in paths {
        Path((*path).into()).enc(&mut e);
    }
    if let Some(data) = data {
        data.to_vec().enc(&mut e);
    }
    e.into_bytes()
}

/// The call `name` with `request`, probed on `disk`; then `change` runs
/// on the disk, as the crash left it, and the call is decided.
fn decided(
    disk: &mut Disk,
    name: &str,
    request: &[u8],
    change: impl FnOnce(&mut Disk),
) -> Decision {
    let start = format!("{name}.start");
    let probes = probes("hd:FsWrite", &start, request, SystemTime::now(), disk).unwrap();
    change(disk);
    let call = Unsettled {
        module: "hd:FsWrite",
        name: &start,
        request,
        probes: probes.as_deref(),
    };
    decide(&call, disk).unwrap()
}

/// What a decision delivers: `Ok(())`, or the `FsError.Other` message.
fn outcome(decision: &Decision) -> Result<&'static str, String> {
    let (reply, failed) = match decision {
        Decision::Resend => return Ok("resend"),
        Decision::Lost => return Ok("lost"),
        Decision::Deliver(reply) => (reply, false),
        Decision::Fail(reply) => (reply, true),
    };
    let mut d = Dec::new(reply);
    assert_eq!(d.leb().unwrap(), 0, "a ready start");
    let len = d.leb().unwrap();
    assert_eq!(usize::try_from(len).unwrap(), d.rest());
    match Result::<(), FsError>::dec(&mut d).unwrap() {
        Ok(()) => {
            assert!(!failed);
            Ok("done")
        }
        Err(FsError::Other { message }) => {
            assert!(failed);
            Err(message)
        }
        Err(other) => panic!("{other:?}"),
    }
}

fn changed(path: &str) -> Result<&'static str, String> {
    Err(format!("{path} changed while the durable run was stopped"))
}

#[test]
fn an_append_is_done_untouched_or_changed_by_its_file_and_bytes() {
    let req = request(&["log"], Some(b"abc"));
    let check = |setup: &dyn Fn(&mut Disk), change: &dyn Fn(&mut Disk)| {
        let mut disk = Disk::default();
        setup(&mut disk);
        outcome(&decided(&mut disk, "append_text", &req, change))
    };
    let existing = |d: &mut Disk| {
        d.file("log", b"12");
    };
    // Same file, length L + n, and the bytes after L are the request's.
    assert_eq!(check(&existing, &|d| d.append("log", b"abc")), Ok("done"));
    // Same file, length L.
    assert_eq!(check(&existing, &|_| {}), Ok("resend"));
    // Another writer's bytes fail the comparison.
    assert_eq!(
        check(&existing, &|d| d.append("log", b"xyz")),
        changed("log")
    );
    // A partial write is neither.
    assert_eq!(check(&existing, &|d| d.append("log", b"a")), changed("log"));
    // Another file at the path.
    assert_eq!(
        check(&existing, &|d| {
            d.remove("log");
            d.file("log", b"12abc");
        }),
        changed("log")
    );
    // Absent: a file holding exactly the request, or still absent.
    assert_eq!(
        check(&|_| {}, &|d| {
            d.file("log", b"abc");
        }),
        Ok("done")
    );
    assert_eq!(check(&|_| {}, &|_| {}), Ok("resend"));
    // A new file shorter than the request is a partial write.
    assert_eq!(
        check(&|_| {}, &|d| {
            d.file("log", b"ab");
        }),
        changed("log")
    );
    // An empty append is always sent again.
    let mut disk = Disk::default();
    disk.file("log", b"12");
    let empty = request(&["log"], Some(b""));
    assert_eq!(
        decided(&mut disk, "append_bytes", &empty, |_| {}),
        Decision::Resend
    );
}

#[test]
fn a_file_without_an_identity_proves_nothing() {
    let mut disk = Disk {
        anonymous: true,
        ..Disk::default()
    };
    disk.file("log", b"12");
    let req = request(&["log"], Some(b"abc"));
    let decision = decided(&mut disk, "append_text", &req, |_| {});
    assert_eq!(outcome(&decision), changed("log"));
}

#[test]
fn a_rename_is_done_when_the_source_is_gone_and_the_target_has_its_identity() {
    let req = request(&["a", "b"], None);
    let run = |change: &dyn Fn(&mut Disk)| {
        let mut disk = Disk::default();
        disk.file("a", b"x");
        outcome(&decided(&mut disk, "rename", &req, change))
    };
    assert_eq!(run(&|d| d.rename("a", "b")), Ok("done"));
    assert_eq!(run(&|_| {}), Ok("resend"));
    // Another file reached `b`.
    assert_eq!(
        run(&|d| {
            d.file("b", b"x");
        }),
        changed("a")
    );
    // `a` is gone, but `b` is another file.
    assert_eq!(
        run(&|d| {
            d.remove("a");
            d.file("b", b"x");
        }),
        changed("a")
    );
}

#[test]
fn a_remove_is_done_when_its_path_is_gone() {
    for name in ["remove_file", "remove_dir", "remove"] {
        let req = request(&["p"], None);
        let run = |present: bool, change: &dyn Fn(&mut Disk)| {
            let mut disk = Disk::default();
            if present {
                disk.file("p", b"x");
            }
            outcome(&decided(&mut disk, name, &req, change))
        };
        assert_eq!(run(true, &|d| d.remove("p")), Ok("done"), "{name}");
        assert_eq!(run(true, &|_| {}), Ok("resend"), "{name}");
        // Absent as recorded: sent again, it keeps its `NotFound`.
        assert_eq!(run(false, &|_| {}), Ok("resend"), "{name}");
        assert_eq!(
            run(true, &|d| {
                d.remove("p");
                d.file("p", b"y");
            }),
            changed("p"),
            "{name}"
        );
    }
}

#[test]
fn a_recursive_remove_is_sent_again_while_anything_is_left() {
    for name in ["remove_dir_all", "remove_temp_dir"] {
        let req = request(&["d"], None);
        let run = |present: bool, change: &dyn Fn(&mut Disk)| {
            let mut disk = Disk::default();
            if present {
                disk.dir("d");
            }
            outcome(&decided(&mut disk, name, &req, change))
        };
        assert_eq!(run(true, &|d| d.remove("d")), Ok("done"), "{name}");
        assert_eq!(run(true, &|_| {}), Ok("resend"), "{name}");
        // A part was removed and the rest is left, as another directory.
        assert_eq!(
            run(true, &|d| {
                d.remove("d");
                d.dir("d");
            }),
            Ok("resend"),
            "{name}"
        );
        assert_eq!(run(false, &|_| {}), Ok("resend"), "{name}");
        assert_eq!(
            run(false, &|d| {
                d.dir("d");
            }),
            changed("d"),
            "{name}"
        );
    }
}

#[test]
fn a_create_dir_is_done_when_the_absent_path_is_a_directory() {
    let req = request(&["d"], None);
    let run = |present: bool, change: &dyn Fn(&mut Disk)| {
        let mut disk = Disk::default();
        if present {
            disk.dir("d");
        }
        outcome(&decided(&mut disk, "create_dir", &req, change))
    };
    assert_eq!(
        run(false, &|d| {
            d.dir("d");
        }),
        Ok("done")
    );
    assert_eq!(run(false, &|_| {}), Ok("resend"));
    // Already there: sent again, it keeps its `AlreadyExists`.
    assert_eq!(run(true, &|_| {}), Ok("resend"));
    assert_eq!(
        run(false, &|d| {
            d.file("d", b"");
        }),
        changed("d")
    );
}

#[test]
fn a_temporary_directory_is_checked_by_the_name_its_intent_recorded() {
    let req = b"job-".to_vec();
    let run = |change: &dyn Fn(&mut Disk)| {
        let mut disk = Disk::default();
        let decision = decided(&mut disk, "create_temp_dir", &req, change);
        (decision, disk.temp_names)
    };
    // The intent drew `tmp/job-0` before the call.
    let (made, names) = run(&|d| {
        d.dir("tmp/job-0");
    });
    let Decision::Deliver(reply) = made else {
        panic!("{made:?}")
    };
    let mut d = Dec::new(&reply);
    let (_, _) = (d.leb().unwrap(), d.leb().unwrap());
    assert_eq!(
        Result::<Path, FsError>::dec(&mut d).unwrap(),
        Ok(Path("tmp/job-0".into()))
    );
    assert_eq!(names, ["tmp/job-0"]);
    // Not made: sent again, with the same name reserved for it.
    let (untouched, names) = run(&|_| {});
    assert_eq!(untouched, Decision::Resend);
    assert_eq!(names, ["tmp/job-0", "tmp/job-0"]);
    let (taken, _) = run(&|d| {
        d.file("tmp/job-0", b"");
    });
    assert_eq!(outcome(&taken), changed("tmp/job-0"));
}

#[test]
fn a_temporary_directory_with_no_recorded_name_cannot_be_proved() {
    let mut disk = Disk::default();
    let call = Unsettled {
        module: "hd:FsWrite",
        name: "create_temp_dir.start",
        request: b"job-",
        probes: None,
    };
    assert_eq!(
        outcome(&decide(&call, &mut disk).unwrap()),
        Err("the durable run cannot tell whether `create_temp_dir` ran before it stopped".into())
    );
}

#[test]
fn a_hard_link_is_done_when_the_absent_link_has_the_sources_identity() {
    let req = request(&["a", "b"], None);
    let run = |change: &dyn Fn(&mut Disk)| {
        let mut disk = Disk::default();
        disk.file("a", b"x");
        outcome(&decided(&mut disk, "hard_link", &req, change))
    };
    assert_eq!(run(&|d| d.hard_link("a", "b")), Ok("done"));
    assert_eq!(run(&|_| {}), Ok("resend"));
    assert_eq!(
        run(&|d| {
            d.file("b", b"x");
        }),
        changed("b")
    );
}

#[test]
fn a_symlink_is_done_when_the_absent_link_reads_its_target() {
    let req = request(&["t", "l"], None);
    let run = |change: &dyn Fn(&mut Disk)| {
        let mut disk = Disk::default();
        outcome(&decided(&mut disk, "symlink", &req, change))
    };
    assert_eq!(run(&|d| d.link("l", "t")), Ok("done"));
    assert_eq!(run(&|_| {}), Ok("resend"));
    assert_eq!(run(&|d| d.link("l", "elsewhere")), changed("l"));
}

#[test]
fn a_handle_is_lost_and_every_other_call_is_sent_again() {
    let mut disk = Disk::default();
    let call = |module, name| Unsettled {
        module,
        name,
        request: b"",
        probes: None,
    };
    for (module, name, expected) in [
        ("hd:FsRead", "open.start", Decision::Lost),
        ("hd:Net", "connect.start", Decision::Lost),
        ("hd:Process", "spawn.start", Decision::Lost),
        ("hd:FsWrite", "write_text.start", Decision::Resend),
        ("hd:Http", "send.start", Decision::Resend),
        ("hd:Clock", "sleep.start", Decision::Resend),
        ("hd:Random", "next_u64", Decision::Resend),
        ("hd:pkg:payments", "charge", Decision::Resend),
    ] {
        assert_eq!(
            decide(&call(module, name), &mut disk).unwrap(),
            expected,
            "{module} {name}"
        );
    }
}

fn http(method: Method, headers: &[(&str, &str)]) -> Vec<u8> {
    encode(&WireRequest {
        method,
        url: "https://example.org/".into(),
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
        body: Vec::new(),
        redirects: 0,
        dns_servers: None,
        tls_roots: Vec::new(),
        tls_identity: None,
        connect_timeout: None,
        tls_handshake_timeout: None,
        response_header_timeout: None,
        body_read_timeout: None,
    })
    .into_bytes()
}

#[test]
fn http_idempotency_is_read_from_the_request() {
    let send = |request: &[u8]| idempotent("hd:Http", "send.start", request);
    for method in [
        Method::Get,
        Method::Head,
        Method::Options,
        Method::Put,
        Method::Delete,
        Method::Other {
            name: "TRACE".into(),
        },
    ] {
        assert_eq!(send(&http(method.clone(), &[])), Some(true), "{method:?}");
    }
    for method in [
        Method::Post,
        Method::Patch,
        Method::Other {
            name: "trace".into(),
        },
    ] {
        assert_eq!(send(&http(method.clone(), &[])), Some(false), "{method:?}");
    }
    let keyed = http(Method::Post, &[("Idempotency-Key", "8e03978e")]);
    assert_eq!(send(&keyed), Some(true));
    // A server handler's client takes its handle first.
    let mut handled = vec![5];
    handled.extend(http(Method::Get, &[]));
    assert_eq!(
        idempotent("hd:HttpServer", "Http.send.start", &handled),
        Some(true)
    );
    assert_eq!(idempotent("hd:FsWrite", "append_text.start", b""), None);
}

/// A test engine's `decide`: tier 1's, except that an HTTP request is
/// sent again only when it is idempotent. It needs no protocol or
/// provider change.
fn resend_only_idempotent(call: &Unsettled<'_>, probe: &mut dyn Probe) -> Decision {
    match idempotent(call.module, call.name, call.request) {
        Some(false) => Decision::Fail(b"not idempotent".to_vec()),
        _ => decide(call, probe).unwrap(),
    }
}

#[test]
fn an_engine_that_resends_only_idempotent_requests_resends_a_get_and_fails_a_post() {
    let mut disk = Disk::default();
    let get = http(Method::Get, &[]);
    let post = http(Method::Post, &[]);
    let call = |request| Unsettled {
        module: "hd:Http",
        name: "send.start",
        request,
        probes: None,
    };
    assert_eq!(
        resend_only_idempotent(&call(&get), &mut disk),
        Decision::Resend
    );
    assert!(matches!(
        resend_only_idempotent(&call(&post), &mut disk),
        Decision::Fail(_)
    ));
}

#[test]
fn a_sleep_records_its_deadline_and_resumes_for_what_remains() {
    let second = 1_000_000_000_i64;
    let mut request = Vec::new();
    hd_base::leb::put(&mut request, (10 * second).cast_unsigned());
    let before = SystemTime::now();
    let mut nothing = Disk::default();
    let recorded = probes(
        "hd:Clock",
        "sleep.start",
        &request,
        SystemTime::now(),
        &mut nothing,
    )
    .unwrap()
    .expect("a sleep records its deadline");
    let after = SystemTime::now();
    let call = Unsettled {
        module: "hd:Clock",
        name: "sleep.start",
        request: &request,
        probes: Some(&recorded),
    };
    assert_eq!(decide(&call, &mut nothing).unwrap(), Decision::Resend);
    let left = |now| sleep_remaining(&call, now).unwrap();
    // The deadline is the request's duration after the intent, which
    // ran between `before` and `after`.
    let span = i64::try_from(after.duration_since(before).unwrap().as_nanos()).unwrap();
    assert!((10 * second..=10 * second + span).contains(&left(before)));
    let later = after + Duration::from_secs(4);
    assert!((6 * second - span..=6 * second).contains(&left(later)));
    assert_eq!(left(after + Duration::from_secs(11)), 0);
    // A server handler's clock is the same sleep.
    let served = Unsettled {
        module: "hd:HttpServer",
        name: "Clock.sleep.start",
        ..call
    };
    assert!(sleep_remaining(&served, before).is_some());
    // No deadline recorded, or not a sleep.
    assert_eq!(
        sleep_remaining(
            &Unsettled {
                probes: None,
                ..call
            },
            before
        ),
        None
    );
    let other = Unsettled {
        module: "hd:Clock",
        name: "now",
        ..call
    };
    assert_eq!(sleep_remaining(&other, before), None);
}

#[test]
fn a_made_handle_is_found_in_every_result_that_holds_one() {
    use hd_host_abi::wire::Handle;
    for t in TABLE.iter().chain(HANDLES) {
        for m in t.methods.iter().filter(|m| returns_handle(m)) {
            let Codec::Buffer(result) = m.result else {
                unreachable!("ruled out: a handle is in a buffer")
            };
            assert!(handle_path(result).is_some(), "{} {result}", m.name);
        }
    }
    let ok = encode(&Ok::<Option<Handle>, FsError>(Some(Handle(7)))).into_bytes();
    assert_eq!(
        made_handle("hd:FsWrite", "create.start", &ok),
        Some(("FileWriter", 7))
    );
    let none = encode(&Ok::<Option<Handle>, FsError>(None)).into_bytes();
    assert_eq!(made_handle("hd:FsWrite", "create.start", &none), None);
    let some = encode(&Some(Handle(3))).into_bytes();
    assert_eq!(
        made_handle("hd:Process", "ChildProcess.take_stdin", &some),
        Some(("ChildStdin", 3))
    );
    let error = encode(&Err::<Handle, _>(NetError::Closed)).into_bytes();
    assert_eq!(made_handle("hd:Net", "connect.finish", &error), None);
    // A call whose result holds no handle makes none.
    assert_eq!(made_handle("hd:FsRead", "read_text.start", &ok), None);
}
