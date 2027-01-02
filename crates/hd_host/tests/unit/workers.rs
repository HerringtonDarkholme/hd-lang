mod tests {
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
