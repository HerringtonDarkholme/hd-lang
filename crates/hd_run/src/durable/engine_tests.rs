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

/// The engine that resumes the journal `w` wrote, and the journal.
fn resumed(w: &Writer<Vec<u8>>) -> (Tier1<Vec<u8>>, crate::durable::Journal) {
    let bytes = w.sink().clone();
    let journal = read(&bytes, RUN).unwrap();
    let writer = Writer::resume(bytes, RUN, &journal).unwrap();
    (
        Tier1::resume(&journal, writer, std::time::SystemTime::now()).unwrap(),
        journal,
    )
}

#[test]
fn a_lost_open_in_flight_is_settled_at_its_finish_with_its_error() {
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    let open = ("hd:FsRead", "open.start");
    let op = w.intent(0, open, Scope::Main, b"path", None).unwrap();
    w.pending(op, 4).unwrap();
    let (mut e, _) = resumed(&w);
    // The open made a handle no resume can rebuild: its `.finish` fails.
    let repairs = e.resume(&mut NoProbe).unwrap();
    assert_eq!(
        repairs,
        Repairs {
            handle_end: 5,
            repairs: vec![Repair::Settled {
                handle: 4,
                woken: false
            }],
            lost: Vec::new(),
        }
    );
    // The replay serves the start its pending handle; the journal ends
    // there, so the finish is live.
    assert!(e.replaying());
    let start = call(0, open.0, open.1, Part::Start, b"path");
    assert_eq!(
        e.before(&start, &mut NoProbe).unwrap(),
        Before::Serve(reply(&[1, 4], b""))
    );
    assert!(!e.replaying());
    let finish = call(1, open.0, "open.finish", Part::Finish { handle: 4 }, b"");
    let lost = crate::durable::lost_reply(open.0, open.1).unwrap();
    assert_eq!(
        e.before(&finish, &mut NoProbe).unwrap(),
        Before::Serve(lost.clone())
    );
    assert_eq!(events(&e)[2..], [Event::Result { op, reply: lost }]);
}

#[test]
fn a_woken_sleep_in_flight_is_sent_again_for_its_time_left_on_its_handle() {
    let sleep = ("hd:Clock", "sleep.start");
    let mut request = Vec::new();
    crate::journal::put_int_arg(&mut request, 3_600_000_000_000);
    let probes = crate::durable::probes(
        sleep.0,
        sleep.1,
        &request,
        std::time::SystemTime::now(),
        &mut NoProbe,
    )
    .unwrap();
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    let op = w
        .intent(0, sleep, Scope::Main, &request, probes.as_deref())
        .unwrap();
    w.pending(op, 2).unwrap();
    w.wake(Scope::Main, 1, &[2]).unwrap();
    let start = call(0, sleep.0, sleep.1, Part::Start, b"");
    // The resend must take the handle the program holds.
    let (mut e, _) = resumed(&w);
    e.resume(&mut NoProbe).unwrap();
    let t = match e.before(&start, &mut NoProbe).unwrap() {
        Before::Resend(t, _) => t,
        other => panic!("not a resend: {other:?}"),
    };
    assert!(e.after(&start, t, &reply(&[1, 3], b"")).is_err());

    let (mut e, _) = resumed(&w);
    let repairs = e.resume(&mut NoProbe).unwrap();
    assert_eq!(
        repairs.repairs,
        [Repair::Resend {
            module: sleep.0.into(),
            name: sleep.1.into(),
            handle: 2,
            woken: true
        }]
    );
    // The host's resend goes out under the op, for what is left of the
    // hour, and adopts handle 2.
    let (t, left) = match e.before(&start, &mut NoProbe).unwrap() {
        Before::Resend(t, left) => (t, left),
        other => panic!("not a resend: {other:?}"),
    };
    assert_eq!(t.0, op.0);
    let mut at = 0;
    let nanos = hd_base::leb::get(&left, &mut at, 64).unwrap().cast_signed();
    assert!((1..=3_600_000_000_000).contains(&nanos), "{nanos}");
    e.after(&start, t, &reply(&[1, 2], b"")).unwrap();
    // The replay: the start, then the wake after the first poll.
    let replayed = call(0, sleep.0, sleep.1, Part::Start, &request);
    assert_eq!(
        e.before(&replayed, &mut NoProbe).unwrap(),
        Before::Serve(reply(&[1, 2], b""))
    );
    e.poll();
    assert_eq!(e.waited(), Ok(Waited::Wake(vec![2])));
    e.wake(&[2]).unwrap();
    assert!(!e.replaying());
    // Live: the finish waits on the resent sleep, and its result is the
    // journal's next row; the replayed wake wrote none.
    let finish = call(1, sleep.0, "sleep.finish", Part::Finish { handle: 2 }, b"");
    assert_eq!(
        e.before(&finish, &mut NoProbe).unwrap(),
        Before::Dispatch(Ticket(op.0))
    );
    e.after(&finish, Ticket(op.0), &reply(&[0], b"")).unwrap();
    assert_eq!(
        events(&e)[3..],
        [Event::Result {
            op,
            reply: reply(&[0], b"")
        }]
    );
}

#[test]
fn a_resume_loses_every_handle_a_completed_call_made() {
    use hd_host_abi::wire::types::{FsError, NetError};
    use hd_host_abi::wire::{Handle, encode};
    let payload = |bytes: Vec<u8>| {
        let mut out = Vec::new();
        leb::put(&mut out, bytes.len() as u64);
        out.extend_from_slice(&bytes);
        out
    };
    let ready = |bytes: Vec<u8>| [vec![0], payload(bytes)].concat();
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    // An open that was ready at once: its `.start` reply has the file.
    let open = w
        .intent(0, ("hd:FsRead", "open.start"), Scope::Main, b"a", None)
        .unwrap();
    let file = encode(&Ok::<Handle, FsError>(Handle(5))).into_bytes();
    w.result(open, &ready(file)).unwrap();
    // A connect that went pending: its `.finish` reply has the stream.
    let connect = w
        .intent(1, ("hd:Net", "connect.start"), Scope::Main, b"b", None)
        .unwrap();
    w.pending(connect, 3).unwrap();
    let stream = encode(&Ok::<Handle, NetError>(Handle(2))).into_bytes();
    w.result(connect, &payload(stream)).unwrap();
    // An open that failed, and a call whose result holds no handle.
    let failed = w
        .intent(0, ("hd:FsRead", "open.start"), Scope::Main, b"c", None)
        .unwrap();
    let error = encode(&Err::<Handle, _>(FsError::Other {
        message: "no".into(),
    }))
    .into_bytes();
    w.result(failed, &ready(error)).unwrap();
    let read = w
        .intent(2, ("hd:FsRead", "File.read.start"), Scope::Main, b"d", None)
        .unwrap();
    w.result(read, &ready(vec![0, 0])).unwrap();
    // A pipe taken at once, by a call that never waits.
    let take = w
        .intent(
            3,
            ("hd:Process", "ChildProcess.take_stdout"),
            Scope::Main,
            b"e",
            None,
        )
        .unwrap();
    w.result(take, &payload(vec![1, 9])).unwrap();
    let (mut e, _) = resumed(&w);
    assert_eq!(
        e.resume(&mut NoProbe).unwrap().lost,
        [("File", 5), ("TcpStream", 2), ("ChildOutput", 9)]
    );
}

/// A step's `.start` and `.finish` calls, on handle `handle`.
fn step_calls(request: &[u8], handle: u32) -> (Call<'_>, Call<'_>) {
    (
        call(5, "hd:rt", "step.start", Part::Start, request),
        call(6, "hd:rt", "step.finish", Part::Finish { handle }, b""),
    )
}

/// The main engine, shared as a host shares it with a step's engine.
fn shared() -> Arc<Mutex<Tier1<Vec<u8>>>> {
    Arc::new(Mutex::new(engine()))
}

fn shared_events(e: &Arc<Mutex<Tier1<Vec<u8>>>>) -> Vec<Event> {
    events(&e.lock().unwrap())
}

#[test]
fn a_step_is_a_step_begin_its_pending_row_and_a_step_end_with_its_value() {
    let main = shared();
    let request = step_request_of("charge", b"cap");
    let (start, finish) = step_calls(&request, 3);
    let t = ticket(main.lock().unwrap().before(&start, &mut NoProbe).unwrap());
    // Its identity: the attempt's scope, and the key the step reads.
    let (scope, key) = main.lock().unwrap().step(t).unwrap();
    assert_eq!(
        scope,
        Scope::Step {
            step: Op(1),
            attempt: 0
        }
    );
    assert_eq!(key, format!("{RUN:032x}/charge/0"));
    main.lock()
        .unwrap()
        .after(&start, t, &reply(&[1, 3], b""))
        .unwrap();
    // The step's instance records its own calls under its scope.
    let wrapped: Arc<Mutex<dyn Engine>> = main.clone();
    let mut inner = InStep::new(wrapped, scope);
    let get = call(0, "hd:pkg:cell", "get", Part::Call, b"k");
    let ti = ticket(inner.before(&get, &mut NoProbe).unwrap());
    inner.after(&get, ti, &reply(&[2], b"v")).unwrap();
    // Not served, and not the main instance's: its port passes.
    let port = call(1, "hd:WorkerPort", "send", Part::Call, b"x");
    assert_eq!(inner.before(&port, &mut NoProbe).unwrap(), Before::Pass);
    let tf = ticket(main.lock().unwrap().before(&finish, &mut NoProbe).unwrap());
    assert_eq!(tf, t, "the finish settles the step's op");
    main.lock()
        .unwrap()
        .after(&finish, tf, b"\x05value")
        .unwrap();
    assert_eq!(
        shared_events(&main),
        [
            Event::StepBegin {
                step: Op(1),
                attempt: 0,
                name: Some("charge".into()),
                captures: b"cap".to_vec(),
            },
            Event::Pending {
                op: Op(1),
                handle: 3
            },
            Event::Intent {
                scope,
                import: 0,
                request: b"k".to_vec(),
                probes: None,
            },
            Event::Result {
                op: Op(3),
                reply: reply(&[2], b"v"),
            },
            Event::StepEnd {
                step: Op(1),
                attempt: 0,
                outcome: StepOutcome::Returned(b"\x05value".to_vec()),
            },
        ]
    );
    // A second step of that name counts on.
    let t = ticket(main.lock().unwrap().before(&start, &mut NoProbe).unwrap());
    let (_, key) = main.lock().unwrap().step(t).unwrap();
    assert_eq!(key, format!("{RUN:032x}/charge/1"));
    let journal = read(main.lock().unwrap().journal().sink(), RUN).unwrap();
    assert_eq!(journal.handle_end(), 4);
}

#[test]
fn a_steps_panic_is_its_end_and_a_time_limit_writes_nothing() {
    let mut e = engine();
    let request = step_request_of("pay", b"");
    let (start, finish) = step_calls(&request, 2);
    let t = ticket(e.before(&start, &mut NoProbe).unwrap());
    e.after(&start, t, &reply(&[1, 2], b"")).unwrap();
    let limit = Panic {
        category: "time-limit".into(),
        message: "the run passed its time limit".into(),
    };
    e.panicked(&finish, t, &limit).unwrap();
    assert_eq!(events(&e).len(), 2, "a stopped step stays unfinished");
    let gone = Panic {
        category: "explicit-panic".into(),
        message: "the card is gone".into(),
    };
    e.panicked(&finish, t, &gone).unwrap();
    assert_eq!(
        events(&e)[2],
        Event::StepEnd {
            step: Op(1),
            attempt: 0,
            outcome: StepOutcome::Panic(gone),
        }
    );
}

#[test]
fn a_resume_runs_an_unfinished_step_again_as_its_next_attempt_with_its_key() {
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    let op = w.step_begin("charge", b"cap").unwrap();
    w.pending(op, 3).unwrap();
    let old = Scope::Step {
        step: op,
        attempt: 0,
    };
    w.intent(0, ("hd:pkg:cell", "set"), old, b"k=v", None)
        .unwrap();
    let (mut e, _) = resumed(&w);
    let repairs = e.resume(&mut NoProbe).unwrap();
    assert_eq!(
        repairs.repairs,
        [Repair::Resend {
            module: "hd:rt".into(),
            name: "step.start".into(),
            handle: 3,
            woken: false,
        }]
    );
    let request = step_request_of("charge", b"cap");
    let (start, finish) = step_calls(&request, 3);
    // The host sends the step again from its request, as attempt 1.
    assert_eq!(
        e.before(&start, &mut NoProbe).unwrap(),
        Before::Resend(Ticket(op.0), request.clone())
    );
    let (scope, key) = e.step(Ticket(op.0)).unwrap();
    assert_eq!(
        scope,
        Scope::Step {
            step: op,
            attempt: 1
        }
    );
    assert_eq!(key, format!("{RUN:032x}/charge/0"), "a retry keeps its key");
    e.after(&start, Ticket(op.0), &reply(&[1, 3], b"")).unwrap();
    // The first attempt's instance writes nothing more.
    let call = call(0, "hd:pkg:cell", "set", Part::Call, b"k=w");
    assert_eq!(e.step_row(old, StepRow::Intent(&call)).unwrap(), None);
    // The program starts the step again; the replay passes over the old
    // attempt's rows, and its `.finish` is live.
    assert_eq!(
        e.before(&start, &mut NoProbe).unwrap(),
        Before::Serve(reply(&[1, 3], b""))
    );
    assert!(!e.replaying());
    let t = ticket(e.before(&finish, &mut NoProbe).unwrap());
    e.after(&finish, t, b"done").unwrap();
    assert_eq!(
        events(&e)[3..],
        [
            Event::StepBegin {
                step: op,
                attempt: 1,
                name: None,
                captures: b"cap".to_vec(),
            },
            Event::StepEnd {
                step: op,
                attempt: 1,
                outcome: StepOutcome::Returned(b"done".to_vec()),
            },
        ]
    );
}

#[test]
fn a_finished_step_is_served_its_value_and_never_runs_again() {
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    let op = w.step_begin("quick", b"").unwrap();
    w.pending(op, 1).unwrap();
    let scope = Scope::Step {
        step: op,
        attempt: 0,
    };
    let inner = w
        .intent(0, ("hd:pkg:cell", "get"), scope, b"k", None)
        .unwrap();
    w.result(inner, b"v").unwrap();
    w.step_end(op, 0, &StepOutcome::Returned(b"40".to_vec()))
        .unwrap();
    let (mut e, _) = resumed(&w);
    assert!(e.resume(&mut NoProbe).unwrap().repairs.is_empty());
    let request = step_request_of("quick", b"");
    let (start, finish) = step_calls(&request, 1);
    assert_eq!(
        e.before(&start, &mut NoProbe).unwrap(),
        Before::Serve(reply(&[1, 1], b""))
    );
    assert_eq!(
        e.before(&finish, &mut NoProbe).unwrap(),
        Before::Serve(b"40".to_vec())
    );
    assert!(!e.replaying());
    // Another name or captures diverges.
    let (mut e, _) = resumed(&w);
    e.resume(&mut NoProbe).unwrap();
    let other = step_request_of("quick", b"\x01");
    let (start, _) = step_calls(&other, 1);
    assert!(matches!(
        e.before(&start, &mut NoProbe).unwrap(),
        Before::Diverged(_)
    ));
}

#[test]
fn a_step_whose_start_has_no_answer_starts_again_at_its_call() {
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    let op = w.step_begin("slow", b"").unwrap();
    let (mut e, _) = resumed(&w);
    assert!(e.resume(&mut NoProbe).unwrap().repairs.is_empty());
    let request = step_request_of("slow", b"");
    let (start, _) = step_calls(&request, 1);
    assert_eq!(
        e.before(&start, &mut NoProbe).unwrap(),
        Before::Dispatch(Ticket(op.0))
    );
    assert_eq!(
        e.step(Ticket(op.0)).unwrap().0,
        Scope::Step {
            step: op,
            attempt: 1
        }
    );
    e.after(&start, Ticket(op.0), &reply(&[1, 1], b"")).unwrap();
    assert_eq!(events(&e)[2], Event::Pending { op, handle: 1 });
}

#[test]
fn an_aborted_steps_instance_writes_nothing_more() {
    let main = shared();
    let request = step_request_of("pay", b"");
    let (start, _) = step_calls(&request, 4);
    let t = ticket(main.lock().unwrap().before(&start, &mut NoProbe).unwrap());
    main.lock()
        .unwrap()
        .after(&start, t, &reply(&[1, 4], b""))
        .unwrap();
    let (scope, _) = main.lock().unwrap().step(t).unwrap();
    let abort = call(2, "hd:rt", "abort", Part::Abort { handle: 4 }, b"\x04");
    assert_eq!(
        main.lock().unwrap().before(&abort, &mut NoProbe).unwrap(),
        Before::Pass
    );
    let wrapped: Arc<Mutex<dyn Engine>> = main.clone();
    let mut inner = InStep::new(wrapped, scope);
    let get = call(0, "hd:pkg:cell", "get", Part::Call, b"k");
    assert_eq!(inner.before(&get, &mut NoProbe).unwrap(), Before::Pass);
    assert_eq!(shared_events(&main)[2], Event::Abort { op: Op(1) });
    assert_eq!(shared_events(&main).len(), 3);
    let journal = read(main.lock().unwrap().journal().sink(), RUN).unwrap();
    assert_eq!(journal.unfinished().count(), 0);
}

#[test]
fn a_panicked_step_replays_its_panic_at_its_finish() {
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    let op = w.step_begin("pay", b"").unwrap();
    w.pending(op, 1).unwrap();
    let gone = Panic {
        category: "explicit-panic".into(),
        message: "the card is gone".into(),
    };
    w.step_end(op, 0, &StepOutcome::Panic(gone.clone()))
        .unwrap();
    let (mut e, _) = resumed(&w);
    e.resume(&mut NoProbe).unwrap();
    let request = step_request_of("pay", b"");
    let (start, finish) = step_calls(&request, 1);
    e.before(&start, &mut NoProbe).unwrap();
    assert_eq!(
        e.before(&finish, &mut NoProbe).unwrap(),
        Before::Panicked(gone)
    );
}
