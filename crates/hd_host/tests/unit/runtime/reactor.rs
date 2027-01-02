mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use hd_host::internals::host::Host;
    use hd_host::internals::runtime::reactor::{Done, Reactor, Work};

    /// Waits until `due` completes something, and returns it.
    fn next_due(r: &mut Reactor) -> Vec<i32> {
        loop {
            assert!(r.wait(), "an operation is pending");
            let done = r.due();
            if !done.is_empty() {
                return done;
            }
        }
    }

    /// A native pending call of an `i64`, whose hook counts into `aborts`.
    fn native_call(
        aborts: &std::rc::Rc<std::cell::Cell<usize>>,
    ) -> (
        hd_host::internals::native::Suspension,
        hd_host::internals::native::Completion<i64>,
    ) {
        let hook = std::rc::Rc::clone(aborts);
        let (call, completion) =
            hd_host::internals::native::pending(move || hook.set(hook.get() + 1));
        let encode: hd_host::internals::native::Encode<i64> =
            |value, _| Ok(value.to_le_bytes().to_vec());
        (
            hd_host::internals::native::Suspension::new(call, encode),
            completion,
        )
    }

    #[test]
    fn a_native_completion_wakes_only_the_reactor_that_registered_it() {
        // Two instances' reactors number their operations alike, so both
        // calls get one handle number; the closed one's completion lands
        // nowhere (`cli.host.package.native-late-completion`).
        let aborts = std::rc::Rc::default();
        let (mut old, mut new) = (Reactor::new(None), Reactor::new(None));
        let (first, late) = native_call(&aborts);
        let (second, completion) = native_call(&aborts);
        let h = old.native(first, (0, 2)).unwrap();
        assert_eq!(new.native(second, (0, 2)), Some(h));
        old.drop_all();
        assert_eq!(aborts.get(), 1, "closing aborts the pending call");
        late.complete(Ok(7));
        assert!(old.due().is_empty() && !old.waiting());
        assert!(new.inbox.queue.lock().unwrap().is_empty(), "no wake");
        assert!(new.due().is_empty() && new.waiting());
        assert_eq!(
            new.finish_native(
                h,
                (0, 2),
                &mut hd_host::internals::native::Handles::default()
            ),
            None,
            "not completed"
        );
        // cost: one thread, the completion's sender.
        std::thread::spawn(move || completion.complete(Ok(9)))
            .join()
            .unwrap();
        assert_eq!(next_due(&mut new), [h]);
        assert_eq!(
            new.finish_native(
                h,
                (0, 1),
                &mut hd_host::internals::native::Handles::default()
            ),
            None,
            "another method's"
        );
        assert_eq!(
            new.finish_native(
                h,
                (0, 2),
                &mut hd_host::internals::native::Handles::default()
            ),
            Some(Ok(9_i64.to_le_bytes().to_vec()))
        );
        assert_eq!(
            new.finish_native(
                h,
                (0, 2),
                &mut hd_host::internals::native::Handles::default()
            ),
            None,
            "delivered once"
        );
        drop(new);
        assert_eq!(aborts.get(), 1, "a delivered call has no abort");
    }

    #[test]
    fn a_native_call_completed_before_registration_is_due_at_once() {
        let aborts = std::rc::Rc::default();
        let mut r = Reactor::new(None);
        let (call, completion) = native_call(&aborts);
        completion.complete(Ok(3));
        let h = r.native(call, (0, 0)).unwrap();
        // Which thread is first does not show in what a run allocates.
        let queued = !r.inbox.queue.lock().unwrap().is_empty();
        assert!(queued, "queued as a later completion is");
        assert_eq!(r.due(), [h]);
        assert_eq!(
            r.finish_native(
                h,
                (0, 0),
                &mut hd_host::internals::native::Handles::default()
            ),
            Some(Ok(3_i64.to_le_bytes().to_vec()))
        );
        // A call its provider aborted before returning it never completes,
        // so it is not registered.
        let (mut pending, _completion) = hd_host::internals::native::pending::<i64>(|| {});
        pending.abort();
        let encode: hd_host::internals::native::Encode<i64> = |_, _| Ok(Vec::new());
        let aborted = hd_host::internals::native::Suspension::new(pending, encode);
        assert_eq!(r.native(aborted, (0, 0)), None);
        assert!(!r.waiting());
        assert_eq!(aborts.get(), 0);
    }

    /// The `.finish` of offloaded operation `h`: the result it delivered.
    fn finish(r: &mut Reactor, h: i32) -> u32 {
        match r.remove(h).map(|op| op.work) {
            Some(Work::Offloaded(Some(Done::Test(n)))) => n,
            _ => panic!("operation {h} has no result"),
        }
    }

    /// An operation that `work` ends, on another thread.
    fn blocks(r: &mut Reactor, work: impl FnOnce() -> u32 + Send + 'static) -> i32 {
        r.block(None, move || Done::Test(work()), || Done::Test(u32::MAX))
            .expect("a thread")
    }

    /// An offloaded operation that never completes, and the flag its task
    /// sets when it is dropped, as an abort drops it.
    #[cfg(windows)]
    fn pending_task() -> (impl Future<Output = Done> + Send + 'static, Arc<AtomicBool>) {
        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = Dropped(Arc::clone(&dropped));
        let work = async move {
            let _guard = guard;
            std::future::pending::<Done>().await
        };
        (work, dropped)
    }

    /// Whether `flag` is set within a generous bound: an abort reaches the
    /// task on the `hd-io` thread.
    #[cfg(windows)]
    fn eventually(flag: &AtomicBool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if flag.load(Ordering::SeqCst) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }

    #[test]
    fn offloaded_ops_complete_out_of_order_with_their_own_results() {
        let mut r = Reactor::new(None);
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let slow = blocks(&mut r, move || {
            let _ = gate.recv();
            1
        });
        let fast = blocks(&mut r, || 2);
        assert_eq!(next_due(&mut r), [fast], "the later op completes first");
        assert!(r.waiting(), "the earlier op is still pending");
        release.send(()).expect("the slow op waits");
        assert_eq!(next_due(&mut r), [slow]);
        assert_eq!(finish(&mut r, fast), 2);
        assert_eq!(finish(&mut r, slow), 1);
        assert!(!r.waiting(), "nothing pending");
    }

    #[test]
    fn an_aborted_ops_late_result_is_dropped() {
        let mut r = Reactor::new(None);
        let h = blocks(&mut r, || 1);
        // The task delivers, and the op is aborted before `due` takes it.
        while r.inbox.queue.lock().expect("inbox").done.is_empty() {
            assert!(r.wait());
        }
        assert!(
            matches!(
                r.remove(h).map(|op| op.work),
                Some(Work::Offloaded(Some(Done::Test(1))))
            ),
            "the abort ends the op and hands back its result"
        );
        assert!(!r.waiting());

        assert!(r.due().is_empty(), "the late result completes nothing");
        assert!(
            r.inbox.queue.lock().expect("inbox").done.is_empty(),
            "the late result is dropped"
        );
        let next = blocks(&mut r, || 2);
        assert_eq!(next_due(&mut r), [next]);
        assert_eq!(finish(&mut r, next), 2, "a later op gets its own result");
    }

    /// Who has the answer learns that an operation has ended, and its answer, or its
    /// loss, ends no other.
    #[test]
    fn an_answer_is_wanted_until_its_operation_ends() {
        let mut host = Host::placeholder();
        let r = &mut host.reactor;
        let mut asks = || r.answered(None, |n| Done::Test(n.unwrap_or(7)));
        let [
            (given, give),
            (dropped, unanswered),
            (aborted, late),
            (_, left),
        ] = std::array::from_fn(|_| asks());
        give.give(5);
        drop(unanswered);
        let mut ended = Vec::new();
        while ended.len() < 2 {
            ended.extend(next_due(r));
        }
        assert_eq!(ended, [given, dropped]);
        assert_eq!((finish(r, given), finish(r, dropped)), (5, 7));
        assert!(late.is_wanted() && left.is_wanted());
        host.abort(aborted);
        assert!(!late.is_wanted() && left.is_wanted());
        late.give(6);
        let r = &mut host.reactor;
        assert!(r.due().is_empty(), "nobody waits for it");
        assert!(r.drop_all().is_empty(), "nothing was delivered");
        assert!(!left.is_wanted() && !r.waiting());
        let (_, left) = r.answered(None, |n| Done::Test(n.unwrap_or(7)));
        drop(host);
        assert!(!left.is_wanted());
    }

    /// Calls that wait for each other all run, and one that panics ends alone.
    #[test]
    fn calls_that_block_do_not_keep_others_from_running() {
        const CALLS: usize = 40;
        let mut r = Reactor::new(None);
        let all = Arc::new(std::sync::Barrier::new(CALLS));
        for _round in 0..2 {
            let mut waits: Vec<i32> = (0..CALLS)
                .map(|_| {
                    let all = Arc::clone(&all);
                    blocks(&mut r, move || u32::from(all.wait().is_leader()))
                })
                .collect();
            while !waits.is_empty() {
                let ended = next_due(&mut r);
                waits.retain(|h| !ended.contains(h));
                for h in ended {
                    assert!(finish(&mut r, h) <= 1);
                }
            }
        }
        let fails = blocks(&mut r, || panic!("a call that fails"));
        assert_eq!(next_due(&mut r), [fails]);
        assert_eq!(finish(&mut r, fails), u32::MAX);
    }

    #[test]
    fn a_stop_wakes_the_wait_while_an_op_is_pending() {
        let mut r = Reactor::new(None);
        let (h, _answer) = r.answered(None, |n| Done::Test(n.unwrap_or(0)));
        let flag = Arc::new(AtomicBool::new(false));
        let stopper = {
            let (flag, waker) = (Arc::clone(&flag), r.waker());
            // As a session's `Stopper` does, once the wait sleeps.
            std::thread::spawn(move || {
                while !waker.parked() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                flag.store(true, Ordering::Relaxed);
                waker.wake();
            })
        };
        let started = Instant::now();
        while !flag.load(Ordering::Relaxed) {
            assert!(r.wait_until(None, Some(&flag)));
        }
        stopper.join().expect("the stopper ends");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(r.waiting(), "the op is still pending");

        assert!(r.due().is_empty(), "the wake completes nothing");
        r.remove(h);
    }

    /// A program that waits for its own files hears of a delivery by one
    /// write, which says how much there was, and of nothing that ended.
    #[cfg(unix)]
    #[test]
    fn a_delivery_ends_the_programs_own_wait_once() {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        let (mut heard, watch) = std::io::pipe().expect("a pipe");
        let watch = watch.as_raw_fd();
        let mut r = Reactor::new(None);
        assert_eq!(r.idle(watch, None, None), -1, "no deadline");
        let sleep = r.sleep(60_000_000_000);
        let left = r.idle(watch, None, None);
        assert!((1..=60_000_000_000).contains(&left), "{left}");
        let soon = Instant::now() + Duration::from_secs(1);
        assert!((1..=1_000_000_000).contains(&r.idle(watch, Some(soon), None)));
        assert_eq!(r.idle(watch, Some(Instant::now()), None), 0);
        let stopped = AtomicBool::new(true);
        assert_eq!(r.idle(watch, None, Some(&stopped)), 0);

        // Two deliveries after one call write once.
        assert!(r.idle(watch, None, None) > 0);
        let ends: Vec<_> = (0..2).map(|n| blocks(&mut r, move || n)).collect();
        let mut bytes = [0; 16];
        assert_eq!(heard.read(&mut bytes).expect("a write"), 8);
        while r.inbox.queue.lock().expect("inbox").done.len() < 2 {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(r.idle(watch, None, None), 0, "both are there");

        // What nobody waits for any more is nothing.
        for h in ends {
            r.remove(h);
        }
        assert!(r.idle(watch, None, None) > 0);
        let late = blocks(&mut r, || 3);
        assert_eq!(heard.read(&mut bytes).expect("a write"), 8);
        r.remove(late);
        assert!(r.idle(watch, None, None) > 0);

        r.remove(sleep);
        assert_eq!(r.idle(watch, None, None), -1);
    }

    #[cfg(windows)]
    #[test]
    fn control_abort_aborts_a_pending_task() {
        let mut host = Host::placeholder();
        let (work, dropped) = pending_task();
        let h = host.reactor.offload(work).expect("offloads");
        host.abort(h);
        assert!(eventually(&dropped), "the task is aborted");
        assert!(!host.waiting(), "nothing pending");
    }

    #[cfg(windows)]
    #[test]
    fn drop_all_aborts_every_pending_task() {
        let mut r = Reactor::new(None);
        let (first, first_dropped) = pending_task();
        let (second, second_dropped) = pending_task();
        r.offload(first).expect("offloads");
        r.offload(second).expect("offloads");
        r.sleep(60_000_000_000);
        assert!(r.drop_all().is_empty(), "no task delivered");
        assert!(!r.waiting(), "nothing pending");
        assert!(eventually(&first_dropped) && eventually(&second_dropped));
    }

    #[cfg(windows)]
    #[test]
    fn an_instances_end_aborts_its_tasks() {
        let mut r = Reactor::new(None);
        let (work, dropped) = pending_task();
        r.offload(work).expect("offloads");
        drop(r);
        assert!(eventually(&dropped), "the task is aborted");
    }

    #[test]
    fn reads_complete_in_order_and_an_aborted_read_loses_no_line() {
        let input: &'static [u8] = b"a\nb\r\nc";
        let mut r = Reactor::new(Some(Box::new(input)));
        let first = r.read_line();
        let second = r.read_line();
        r.remove(first);

        let mut done = Vec::new();
        while done.is_empty() {
            assert!(r.wait());
            done = r.due();
        }
        assert_eq!(done, [second]);
        let Some(op) = r.remove(second) else {
            panic!("the read is gone");
        };
        // The aborted read took no line: the next read gets the first, and
        // the line read for it is kept for the read after.
        assert!(matches!(op.work, Work::Read(Some(Ok(Some(ref l)))) if l == b"a"));
        let third = r.read_line();
        let mut done = Vec::new();
        while done.is_empty() {
            assert!(r.wait());
            done = r.due();
        }
        assert_eq!(done, [third]);
        let op = r.remove(third).expect("read");
        assert!(matches!(op.work, Work::Read(Some(Ok(Some(ref l)))) if l == b"b"));
        assert!(!r.wait(), "nothing pending");
    }

    #[test]
    fn read_all_joins_the_rest_after_a_line() {
        let input: &'static [u8] = b"a\r\nb\r\n\nc\n";
        let mut r = Reactor::new(Some(Box::new(input)));
        let first = r.read_line();
        let rest = r.read_all();
        let again = r.read_all();

        let mut done = Vec::new();
        while done.len() < 3 {
            assert!(r.wait());
            done.extend(r.due());
        }
        let text = |r: &mut Reactor, h| match r.remove(h).map(|op| op.work) {
            Some(Work::Read(Some(Ok(text)))) => text,
            _ => panic!("read {h} has no result"),
        };
        assert_eq!(text(&mut r, first).as_deref(), Some(&b"a"[..]));
        assert_eq!(text(&mut r, rest).as_deref(), Some(&b"b\r\n\nc\n"[..]));
        assert_eq!(text(&mut r, again).as_deref(), Some(&b""[..]));
    }

    #[test]
    fn read_all_keeps_the_line_structure() {
        for (input, want) in [
            (&b"a\nb\n"[..], "a\nb\n"),
            (b"a\nb", "a\nb"),
            (b"\n", "\n"),
            (b"a\r\nb\r\n", "a\r\nb\r\n"),
            (b"a\r\nb\r", "a\r\nb\r"),
            (b"a\r", "a\r"),
            (b"", ""),
        ] {
            let mut r = Reactor::new(Some(Box::new(input)));
            let h = r.read_all();

            while r.due().is_empty() {
                assert!(r.wait());
            }
            let Some(Work::Read(Some(Ok(Some(got))))) = r.remove(h).map(|op| op.work) else {
                panic!("no result");
            };
            assert_eq!(got, want.as_bytes(), "{input:?}");
        }
    }

    /// `StdinHandle.read`: each read takes the buffered bytes exactly as
    /// read, at most `max`, sharing the input with line reads; an empty
    /// result is the end, and `max` 0 takes nothing at once
    /// (`std-console.stdin.exact`, `std-console.stdin.shared`).
    #[test]
    fn byte_reads_take_the_bytes_as_read() {
        let input: &'static [u8] = b"a\r\nb\r\n\xffc";
        let mut r = Reactor::new(Some(Box::new(input)));
        let line = r.read_line();
        let none = r.read_bytes(0);
        let two = r.read_bytes(2);
        let rest = r.read_bytes(64);
        let end = r.read_bytes(64);
        let mut done = Vec::new();
        while done.len() < 5 {
            assert!(r.wait());
            done.extend(r.due());
        }
        let bytes = |r: &mut Reactor, h| match r.remove(h).map(|op| op.work) {
            Some(Work::Read(Some(Ok(bytes)))) => bytes,
            _ => panic!("read {h} has no result"),
        };
        assert_eq!(bytes(&mut r, line).as_deref(), Some(&b"a"[..]));
        assert_eq!(bytes(&mut r, none).as_deref(), Some(&b""[..]));
        assert_eq!(bytes(&mut r, two).as_deref(), Some(&b"b\r"[..]));
        assert_eq!(bytes(&mut r, rest).as_deref(), Some(&b"\n\xffc"[..]));
        assert_eq!(bytes(&mut r, end).as_deref(), Some(&b""[..]));
    }

    #[test]
    fn a_failed_input_preserves_its_numeric_host_code() {
        struct Failed;
        impl std::io::Read for Failed {
            fn read(&mut self, _bytes: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from_raw_os_error(5))
            }
        }
        impl std::io::BufRead for Failed {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                Err(std::io::Error::from_raw_os_error(5))
            }
            fn consume(&mut self, _amount: usize) {}
        }

        let mut r = Reactor::new(Some(Box::new(Failed)));
        let h = r.read_line();
        while r.due().is_empty() {
            assert!(r.wait());
        }
        let Some(Work::Read(Some(Err(code)))) = r.remove(h).map(|op| op.work) else {
            panic!("no failed read result");
        };
        assert_eq!(code, 5);
    }

    /// Input that says which thread reads it, a few bytes at a time.
    struct Told {
        rest: &'static [u8],
        most: usize,
        by: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    }

    impl std::io::Read for Told {
        fn read(&mut self, _bytes: &mut [u8]) -> std::io::Result<usize> {
            unreachable!("the reactor reads by chunks")
        }
    }

    impl std::io::BufRead for Told {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            self.by.lock().unwrap().push(std::thread::current().id());
            Ok(&self.rest[..self.rest.len().min(self.most)])
        }
        fn consume(&mut self, amount: usize) {
            self.rest = &self.rest[amount..];
        }
    }

    fn line(r: &mut Reactor, h: i32) -> Option<Vec<u8>> {
        match r.remove(h).map(|op| op.work) {
            Some(Work::Read(Some(Ok(line)))) => line,
            _ => panic!("read {h} has no result"),
        }
    }

    /// A wait that only input can end reads it on the program's own thread,
    /// so a program that answers lines starts no other. With a timer beside
    /// it, the reader thread reads, and the timer ends the wait.
    #[test]
    fn a_wait_for_input_alone_starts_no_thread() {
        let by = Arc::default();
        let input = Told {
            rest: b"one\ntwo\nthree\n",
            most: 6,
            by: Arc::clone(&by),
        };
        let mut r = Reactor::new(Some(Box::new(input)));
        for want in ["one", "two"] {
            let h = r.read_line();
            assert_eq!(next_due(&mut r), [h]);
            assert_eq!(line(&mut r, h).as_deref(), Some(want.as_bytes()));
        }
        let here = std::thread::current().id();
        assert!(by.lock().unwrap().iter().all(|by| *by == here));
        let before = by.lock().unwrap().len();

        // An hour: the line comes first.
        let timer = r.sleep(3_600_000_000_000);
        let h = r.read_line();
        assert_eq!(next_due(&mut r), [h]);
        assert_eq!(line(&mut r, h).as_deref(), Some(&b"three"[..]));
        assert!(by.lock().unwrap()[before..].iter().all(|by| *by != here));
        r.remove(timer);

        // The reader thread has the input from now on.
        let h = r.read_line();
        assert_eq!(next_due(&mut r), [h]);
        assert_eq!(line(&mut r, h), None, "the end");
    }

    /// However the chunks cut the lines, and with reads of bytes between them.
    #[test]
    fn lines_are_whole_over_chunks_of_any_size() {
        let input = b"a\n\nbcd\r\nlonger than a chunk\r\n\r\nlast\r";
        let want: [&[u8]; 6] = [b"a", b"", b"bcd", b"longer than a chunk", b"", b"last\r"];
        for most in 1..=input.len() {
            let mut r = Reactor::new(Some(Box::new(Told {
                rest: input,
                most,
                by: Arc::default(),
            })));
            for want in want {
                let h = r.read_line();
                assert_eq!(next_due(&mut r), [h]);
                assert_eq!(line(&mut r, h).as_deref(), Some(want), "{most} at once");
            }
            let h = r.read_line();
            assert_eq!(next_due(&mut r), [h]);
            assert_eq!(line(&mut r, h), None, "{most} at once");

            let mut r = Reactor::new(Some(Box::new(Told {
                rest: input,
                most,
                by: Arc::default(),
            })));
            let (one, two, next) = (r.read_line(), r.read_bytes(1), r.read_line());
            let mut done = 0;
            while done < 3 {
                done += next_due(&mut r).len();
            }
            assert_eq!(line(&mut r, one).as_deref(), Some(&b"a"[..]));
            assert_eq!(line(&mut r, two).as_deref(), Some(&b"\n"[..]));
            assert_eq!(line(&mut r, next).as_deref(), Some(&b"bcd"[..]));
        }
    }

    #[test]
    fn a_closed_input_ends_at_once() {
        let mut r = Reactor::new(None);
        let h = r.read_line();

        assert!(r.wait());
        assert_eq!(r.due(), [h]);
    }

    #[test]
    fn a_given_call_that_never_ends_stays_pending_until_its_cancel_drops_it() {
        let mut r = Reactor::new(None);
        let h = r.given(vec![7], false);
        assert!(r.waiting(), "the wait is pending");

        assert!(r.due().is_empty(), "the wait never completes");
        assert!(r.waiting(), "still pending");
        let op = r.remove(h).expect("the cancel drops the wait");
        assert!(matches!(op.work, Work::Given(params) if params == [7]));
        assert!(!r.waiting(), "nothing pending");
    }
}
