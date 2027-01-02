mod tests {
    use hd_host::internals::runtime::reactor::{Done, Reactor};
    use hd_host::internals::workers::*;
    use std::sync::Mutex;

    /// A send that was cancelled before its turn is left out, and a thread that finds
    /// none counts no more.
    #[test]
    fn a_send_that_was_cancelled_is_not_taken() {
        let mut r = Reactor::new(None);
        let sends = Mutex::new(Sends::default());
        sends.lock().unwrap().running = 1;
        let mut ids = Vec::new();
        for n in 0..3 {
            let (h, answer) = r.answered(None, |reply: Option<Vec<u8>>| {
                Done::Test(u32::from(reply.is_some()))
            });
            ids.push(h);
            let frame = vec![n];
            (sends.lock().unwrap().waiting).push_back(Sent { frame, answer });
        }
        drop(r.remove(ids[0]));
        drop(r.remove(ids[2]));
        assert_eq!(next(&sends).map(|send| send.frame), Some(vec![1]));
        assert!(next(&sends).is_none());
        assert_eq!(sends.lock().unwrap().running, 0);
    }

    /// `cli.durable.step.failure`: a step instance's reply gives the
    /// payload of its `Ran`; a refusal, a reply that does not decode, and
    /// one with bytes after it are host failures.
    #[test]
    fn a_step_reply_gives_its_payload_or_a_host_failure() {
        use hd_host::internals::steps::{Ended, ran};
        assert_eq!(ran(&[0, 2, 7, 9]), Ok(vec![7, 9]));
        let failed = |why: &str| Err(Ended::Failed(why.into()));
        assert_eq!(ran(&[1, 3]), failed("refused its frame: WrongHome"));
        assert_eq!(ran(&[0, 3, 7]), failed("sent a reply that does not decode"));
        assert_eq!(ran(&[0, 0, 5]), failed("sent a reply that does not decode"));
        assert_eq!(ran(&[2]), failed("sent a reply that does not decode"));
    }
}
