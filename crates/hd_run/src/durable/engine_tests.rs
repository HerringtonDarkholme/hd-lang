use super::*;
use crate::durable::{Event, Unfinished, read};

/// A host with nothing to probe: these calls need no probe.
struct NoProbe;

impl Probe for NoProbe {
    fn probe(&mut self, module: &str, name: &str, _: &[u8]) -> io::Result<Vec<u8>> {
        panic!("no probe expected: {module} {name}")
    }
}

const RUN: u128 = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef;

fn engine() -> Tier1<Vec<u8>> {
    Tier1::new(Writer::create(Vec::new(), RUN).unwrap())
}

fn call<'a>(
    import: usize,
    module: &'a str,
    name: &'a str,
    part: Part,
    request: &'a [u8],
) -> Call<'a> {
    Call {
        import,
        module,
        name,
        part,
        request,
    }
}

fn events(engine: &Tier1<Vec<u8>>) -> Vec<Event> {
    read(engine.journal().sink(), RUN).unwrap().events()[1..].to_vec()
}

fn ticket(before: Before) -> Ticket {
    match before {
        Before::Dispatch(ticket) => ticket,
        other => panic!("not dispatched: {other:?}"),
    }
}

/// A reply of these integer results, then `bytes`.
fn reply(ints: &[u64], bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for &v in ints {
        leb::put(&mut out, v);
    }
    out.extend_from_slice(bytes);
    out
}

#[test]
fn a_call_is_an_intent_before_dispatch_and_a_result_before_delivery() {
    let mut e = engine();
    let c = call(3, "hd:pkg:cell", "get", Part::Call, b"\x07req");
    let t = ticket(e.before(&c, &mut NoProbe).unwrap());
    // The intent is durable before the call is dispatched.
    assert_eq!(
        events(&e),
        [Event::Intent {
            scope: Scope::Main,
            import: 0,
            request: b"\x07req".to_vec(),
            probes: None,
        }]
    );
    e.after(&c, t, &reply(&[4], b"data")).unwrap();
    assert_eq!(
        events(&e)[1],
        Event::Result {
            op: Op(1),
            reply: reply(&[4], b"data"),
        }
    );
    let journal = read(e.journal().sink(), RUN).unwrap();
    assert_eq!(journal.import(0), Some(("hd:pkg:cell", "get")));
    assert_eq!(journal.unfinished().count(), 0);
}

#[test]
fn a_pending_call_ends_with_its_finish_or_its_abort() {
    let mut e = engine();
    let start = call(0, "hd:Http", "send.start", Part::Start, b"GET");
    let t = ticket(e.before(&start, &mut NoProbe).unwrap());
    // Pending on handle 9: no result yet, but the handle is durable
    // before the guest holds it.
    e.after(&start, t, &reply(&[1, 9], b"")).unwrap();
    assert_eq!(
        events(&e)[1],
        Event::Pending {
            op: Op(1),
            handle: 9
        }
    );
    let journal = read(e.journal().sink(), RUN).unwrap();
    assert_eq!(journal.pending_handle(Op(1)), Some(9));
    assert_eq!(journal.handle_end(), 10);
    assert_eq!(
        journal.unfinished().collect::<Vec<_>>(),
        [Unfinished::Intent(Op(1))]
    );
    e.poll();
    e.wake(&[9]).unwrap();
    let finish = call(
        1,
        "hd:Http",
        "send.finish",
        Part::Finish { handle: 9 },
        b"\x09",
    );
    let t = ticket(e.before(&finish, &mut NoProbe).unwrap());
    assert_eq!(t, Ticket(1), "the finish settles the start's op");
    e.after(&finish, t, &reply(&[2], b"ok")).unwrap();
    // A second start on the reused handle 9, then aborted.
    let t = ticket(e.before(&start, &mut NoProbe).unwrap());
    e.after(&start, t, &reply(&[1, 9], b"")).unwrap();
    let abort = call(2, "hd:rt", "abort", Part::Abort { handle: 9 }, b"\x09");
    assert_eq!(e.before(&abort, &mut NoProbe).unwrap(), Before::Pass);
    // A finish of a handle no op is pending on passes.
    assert_eq!(e.before(&finish, &mut NoProbe).unwrap(), Before::Pass);
    assert_eq!(
        events(&e)[2..],
        [
            Event::Wake {
                scope: Scope::Main,
                poll: 1,
                handles: vec![9],
            },
            Event::Result {
                op: Op(1),
                reply: reply(&[2], b"ok"),
            },
            Event::Intent {
                scope: Scope::Main,
                import: 0,
                request: b"GET".to_vec(),
                probes: None,
            },
            Event::Pending {
                op: Op(5),
                handle: 9
            },
            Event::Abort { op: Op(5) },
        ]
    );
    let journal = read(e.journal().sink(), RUN).unwrap();
    assert_eq!(journal.unfinished().count(), 0);
}

#[test]
fn a_ready_start_has_its_result_at_once() {
    let mut e = engine();
    let start = call(0, "hd:FsRead", "read_text.start", Part::Start, b"a.txt");
    let t = ticket(e.before(&start, &mut NoProbe).unwrap());
    e.after(&start, t, &reply(&[0, 2], b"hi")).unwrap();
    assert_eq!(
        events(&e)[1],
        Event::Result {
            op: Op(1),
            reply: reply(&[0, 2], b"hi"),
        }
    );
}

#[test]
fn a_wait_is_a_wake_of_its_ready_handles() {
    let mut e = engine();
    let wait = call(0, "hd:rt", "block", Part::Wait, b"");
    let t = ticket(e.before(&wait, &mut NoProbe).unwrap());
    e.poll();
    e.poll();
    let mut handles = Vec::new();
    for h in [3u32, 5] {
        handles.extend_from_slice(&h.to_le_bytes());
    }
    e.after(&wait, t, &reply(&[2], &handles)).unwrap();
    e.cancel().unwrap();
    e.end(&End::Exit(0)).unwrap();
    assert_eq!(
        events(&e),
        [
            Event::Wake {
                scope: Scope::Main,
                poll: 2,
                handles: vec![3, 5],
            },
            Event::Cancel {
                scope: Scope::Main,
                poll: 2,
            },
            Event::End(End::Exit(0)),
        ]
    );
    // A batch that is not whole handles stops the run.
    let mut e = engine();
    let t = ticket(e.before(&wait, &mut NoProbe).unwrap());
    assert!(e.after(&wait, t, &reply(&[1], b"\x01\x02")).is_err());
}

#[test]
fn output_pure_calls_and_pinned_arguments_are_not_operations() {
    let mut e = engine();
    for (module, name) in [
        ("hd:prim", "string_lower"),
        ("hd:Args", "list"),
        ("hd:rt", "stdout"),
        ("hd:rt", "stderr"),
        ("hd:rt", "panic"),
        ("hd:rt", "fact"),
        ("hd:Console", "write_sync"),
    ] {
        let c = call(0, module, name, Part::Call, b"x");
        assert_eq!(
            e.before(&c, &mut NoProbe).unwrap(),
            Before::Pass,
            "{module} {name}"
        );
    }
    // A package handle's release runs no provider.
    let release = call(0, "hd:pkg:cell", "$release", Part::Release, b"\x01");
    assert_eq!(e.before(&release, &mut NoProbe).unwrap(), Before::Pass);
    assert!(events(&e).is_empty());
    // Facts of the run are recorded.
    for (module, name) in [
        ("hd:Console", "is_terminal"),
        // A `Write` handle's write can wait on a handle a wake names.
        ("hd:Console", "Write.write.start"),
        ("hd:rt", "hash_seed"),
        ("hd:Random", "bytes"),
        ("hd:Env", "get"),
    ] {
        let c = call(0, module, name, Part::Call, b"");
        assert!(
            matches!(e.before(&c, &mut NoProbe).unwrap(), Before::Dispatch(_)),
            "{module} {name}"
        );
    }
}

#[test]
fn threads_workers_and_listen_are_refused_outside_a_step_and_write_nothing() {
    let mut e = engine();
    for (module, name, what) in [
        ("hd:rt", "thread_spawn", "start a thread"),
        ("hd:Workers", "send.start", "use a worker"),
        ("hd:WorkerPort", "next", "use a worker"),
        ("hd:HttpServer", "start.start", "listen as a server"),
    ] {
        let c = call(0, module, name, Part::Start, b"");
        assert_eq!(
            e.before(&c, &mut NoProbe).unwrap(),
            Before::Refuse(format!(
                "a durable run cannot {what} outside a step (`{module}` `{name}`)"
            ))
        );
    }
    // A server's other calls and a TCP listener are not refused.
    for (module, name) in [
        ("hd:HttpServer", "accept.start"),
        ("hd:Net", "listen.start"),
    ] {
        let c = call(0, module, name, Part::Start, b"");
        assert!(matches!(
            e.before(&c, &mut NoProbe).unwrap(),
            Before::Dispatch(_)
        ));
    }
    assert_eq!(events(&e).len(), 2);
}

#[test]
fn an_interrupted_call_is_unfinished() {
    let mut e = engine();
    let c = call(0, "hd:FsWrite", "append_text.start", Part::Start, b"log");
    ticket(e.before(&c, &mut NoProbe).unwrap());
    let journal = read(e.journal().sink(), RUN).unwrap();
    assert_eq!(
        journal.unfinished().collect::<Vec<_>>(),
        [Unfinished::Intent(Op(1))]
    );
}
