mod tests {
    use hd_run_wasmtime::internals::workers::*;
    use std::sync::mpsc;
    use tokio::sync::oneshot;

    /// A cancelled send's frame is skipped, and the next open one is taken.
    #[test]
    fn a_frame_whose_send_was_cancelled_is_not_taken() {
        let (tx, rx) = mpsc::channel();
        let mut port: Port = (rx, None);
        let (cancelled, gone) = oneshot::channel();
        let (open, mut waits) = oneshot::channel();
        tx.send((vec![1], cancelled)).unwrap();
        tx.send((vec![2], open)).unwrap();
        drop((tx, gone));
        assert_eq!(take(&mut port), Some(vec![2]));
        port.1.take().unwrap().send(vec![4]).unwrap();
        assert_eq!(waits.try_recv(), Ok(vec![4]));
        assert_eq!(take(&mut port), None, "a closed channel has no frame");
    }

    /// A cancelled wait for a thread's end wakes its waiter and blocks
    /// until the waiter has left the wait, with no spin: one notify, and
    /// one more per millisecond only while a loaded machine has yet to
    /// wake the waiter.
    #[test]
    fn a_cancelled_watch_notifies_its_waiter_once() {
        use hd_run_wasmtime::EngineConfig;
        use hd_run_wasmtime::internals::wasmtime_config;
        use std::sync::atomic::Ordering::SeqCst;
        let engine = wasmtime::Engine::new(&wasmtime_config(EngineConfig::default())).unwrap();
        let heap =
            wasmtime::SharedMemory::new(&engine, wasmtime::MemoryType::shared(1, 1).unwrap())
                .unwrap();
        let call = watch(heap, 0, 0).unwrap();
        // The waiter is asleep in its wait well before this.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let before = WATCH_NOTIFIES.load(SeqCst);
        let started = std::time::Instant::now();
        drop(call);
        let waited_ms = started.elapsed().as_millis();
        let notifies = WATCH_NOTIFIES.load(SeqCst) - before;
        assert!(
            notifies >= 1 && notifies as u128 <= waited_ms + 1,
            "{notifies} notifies in {waited_ms} ms"
        );
    }
}
