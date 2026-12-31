//! Unit tests for `DriverHost`'s Phase 3a domain-agnostic extensions:
//! 1. `OP_STAGE_CALL` fails with a clear error when a slot is not configured
//!    (both unknown slot and registered-but-unconfigured slot).
//! 2. `OP_STAGE_CALL` fails with a clear error when nesting exceeds `MAX_STAGE_DEPTH` (3),
//!    while depth `<= 3` succeeds.
//! 3. `OP_POOL_*` persistent workers + `JobSpec::Holes` worker-side blob-hole
//!    splicing (replacing deleted `Crew::run` and `UnitBytes`).
//! 4. `OP_PAR_MAP` with `JobSpec::{Raw, Blob, Holes}` and `RESULT_BLOBS`
//!    zero-copy `BlobArena` outputs (plus `OP_CACHE_PUT` `MIXED_SLICE`).

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_cache::MemoryStore;
use hd_driver::selfhost::{Front, UnitColumns};
use hd_driver::testing::{TestHost, host_op, with_host_blob_bytes};
use hd_driver::{Executor, Host};
use hd_project::MemorySources;

/// Stateless worker stage that echoes incoming bytes verbatim.
struct StatelessEcho;

impl Front for StatelessEcho {
    fn run(
        &mut self,
        job: Vec<u8>,
        _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        let mut cols = UnitColumns::default();
        cols[0] = Some(job);
        Ok(cols)
    }
}

/// Stateful worker stage that appends each incoming job to its persistent
/// buffer and echoes the accumulated bytes (mirroring `wasm_opt/parts.hd`).
struct StickyEcho(Vec<u8>);

impl Front for StickyEcho {
    fn run(
        &mut self,
        job: Vec<u8>,
        _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        self.0.extend_from_slice(&job);
        let mut cols = UnitColumns::default();
        cols[0] = Some(self.0.clone());
        Ok(cols)
    }
}

/// Recursive stage: given `[slot, remaining]`, if `remaining > 0` makes a
/// synchronous `OP_STAGE_CALL` on `slot` with `[slot, remaining - 1]`.
struct NestedStage;

impl Front for NestedStage {
    fn run(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        let mut cols = UnitColumns::default();
        if job.len() != 2 {
            return Err("expected [slot, remaining]".to_owned());
        }
        let (slot, rem) = (job[0], job[1]);
        if rem == 0 {
            cols[0] = Some(vec![0]);
            return Ok(cols);
        }
        let mut req = Writer::default();
        req.u8(host_op::OP_STAGE_CALL);
        req.u8(slot);
        req.u8(host_op::RESULT_BYTES);
        req.u8(host_op::JOB_RAW);
        req.blob(&[slot, rem - 1]);
        let reply = serve(&req.bytes);
        if reply.first() != Some(&1) {
            cols[0] = Some(vec![0xFF]);
            return Ok(cols);
        }
        let mut out = vec![rem];
        out.extend_from_slice(&reply[1..]);
        cols[0] = Some(out);
        Ok(cols)
    }
}

/// Coordinator stage driving `OP_POOL_START` / `OP_POOL_SEND(JOB_HOLES)` /
/// `OP_POOL_WAIT` / `OP_POOL_END` over `slot` and verifying persistent state.
struct PoolDriver;

impl Front for PoolDriver {
    fn run(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        let mut r = Reader::new(&job);
        let slot = r.u8();
        let blob_id = r.u32();

        // Start 2 persistent workers on `slot`.
        let mut start = Writer::default();
        start.u8(host_op::OP_POOL_START);
        start.u8(slot);
        start.u32(2);
        let started = Reader::new(&serve(&start.bytes)).u32();
        assert_eq!(started, 2, "expected 2 pool workers");

        // Round 1: worker 0 splices `ad` + `_bc_e`[1..3] + `_bc_e`[4..5] => `abcde`;
        // worker 1 splices empty hole => `x-`.
        let send_holes = |w: u32, key: u32, base: &[u8], holes: &[[u32; 4]]| {
            let mut req = Writer::default();
            req.u8(host_op::OP_POOL_SEND);
            req.u32(w);
            req.u32(key);
            req.str("LinkPart");
            req.str("part");
            req.u8(host_op::JOB_HOLES);
            req.blob(base);
            req.len_of(holes);
            for &[at, bid, off, len] in holes {
                req.u32(at);
                req.u32(bid);
                req.u32(off);
                req.u32(len);
            }
            req.bytes
        };
        let _ = serve(&send_holes(
            0,
            0,
            b"ad",
            &[[1, blob_id, 1, 2], [2, blob_id, 4, 1]],
        ));
        let _ = serve(&send_holes(1, 1, b"x-", &[[0, 0, 0, 0]]));
        let round1 = collect_wait(serve, 2);

        // Round 2: raw follow-ups prove each worker kept its persistent state.
        for (w, payload) in [(0u32, &b"1"[..]), (1u32, &b"2"[..])] {
            let mut req = Writer::default();
            req.u8(host_op::OP_POOL_SEND);
            req.u32(w);
            req.u32(w);
            req.str("LinkPart");
            req.str("part2");
            req.u8(host_op::JOB_RAW);
            req.blob(payload);
            let _ = serve(&req.bytes);
        }
        let round2 = collect_wait(serve, 2);

        let _ = serve(&[host_op::OP_POOL_END]);
        let mut out = Writer::default();
        for b in round1.into_iter().chain(round2) {
            out.blob(&b);
        }
        let mut cols = UnitColumns::default();
        cols[0] = Some(out.bytes);
        Ok(cols)
    }
}

fn collect_wait(serve: &mut dyn FnMut(&[u8]) -> Vec<u8>, n: usize) -> Vec<Vec<u8>> {
    let mut answers = vec![Vec::new(); n];
    let mut left = n;
    while left > 0 {
        let rep = serve(&[host_op::OP_POOL_WAIT]);
        assert!(!rep.is_empty(), "pool stopped unexpectedly");
        let mut r = Reader::new(&rep);
        while !r.at_end() {
            let k = r.u32() as usize;
            answers[k] = r.blob().to_vec();
            left -= 1;
        }
    }
    answers
}

/// `OP_STAGE_CALL` must fail with a clear error message when the target slot
/// has never been registered or has been registered but not yet configured via
/// `OP_STAGE_CONFIG`.
#[test]
fn stage_call_fails_when_slot_is_not_configured() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let mut th = TestHost::new(&host);

    let call_slot = |slot: u8| {
        let mut w = Writer::default();
        w.u8(host_op::OP_STAGE_CALL);
        w.u8(slot);
        w.u8(host_op::RESULT_BYTES);
        w.u8(host_op::JOB_RAW);
        w.blob(b"ping");
        w.bytes
    };

    // 1. Unknown slot 5 fails clearly.
    let err = th
        .serve_coord(&call_slot(5))
        .expect_err("unregistered slot must fail");
    assert!(
        err.contains("stage slot 5 is not configured"),
        "unexpected error: {err}"
    );

    // 2. Registered slot 1 before `OP_STAGE_CONFIG` also fails clearly.
    th.register_slot(1, Arc::new(|init| Ok(Box::new(StickyEcho(init.to_vec())))));
    let err = th
        .serve_coord(&call_slot(1))
        .expect_err("registered-but-unconfigured slot must fail");
    assert!(
        err.contains("stage slot 1 is not configured"),
        "unexpected error: {err}"
    );

    // 3. Configuring slot 1 with `OP_STAGE_CONFIG` enables `OP_STAGE_CALL`.
    let mut cfg = Writer::default();
    cfg.u8(host_op::OP_STAGE_CONFIG);
    cfg.u8(1);
    cfg.blob(b"init:");
    th.serve_coord(&cfg.bytes).expect("OP_STAGE_CONFIG");
    let reply = th.serve_coord(&call_slot(1)).expect("OP_STAGE_CALL");
    assert_eq!(reply, b"\x01init:ping");
}

/// `OP_STAGE_CALL` allows nested calls up to `MAX_STAGE_DEPTH` (3) and fails
/// with a clear error message as soon as nesting exceeds the bound.
#[test]
fn stage_call_fails_when_nesting_exceeds_bound() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let mut th = TestHost::new(&host);

    th.register_slot(1, Arc::new(|_| Ok(Box::new(NestedStage))));
    let mut cfg = Writer::default();
    cfg.u8(host_op::OP_STAGE_CONFIG);
    cfg.u8(1);
    cfg.blob(&[]);
    th.serve_coord(&cfg.bytes).expect("OP_STAGE_CONFIG");

    // Depth 0 -> 1 -> 2 -> 3 (3 nested `OP_STAGE_CALL` hops) succeeds.
    let ok = th
        .run_slot_coordinator(1, vec![1, 3])
        .expect("depth 3 nesting must succeed");
    assert_eq!(ok, vec![3, 2, 1, 0]);

    // Depth 0 -> 1 -> 2 -> 3 -> 4 (4th `OP_STAGE_CALL` exceeds bound 3) fails clearly.
    let err = th
        .run_slot_coordinator(1, vec![1, 4])
        .expect_err("depth 4 nesting must fail");
    assert!(
        err.contains("OP_STAGE_CALL nesting depth limit (3) exceeded"),
        "unexpected nesting error: {err}"
    );
}

/// Persistent `OP_POOL_*` workers splice `JobSpec::Holes` on worker threads
/// from `BlobArena` and preserve per-worker state across steps.
#[test]
fn pool_workers_splice_blob_holes_and_keep_state() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = Host {
        executor: Executor::Pool(2),
        ..hd_testkit::serial_host(&sources, &store)
    };
    let mut th = TestHost::new(&host);
    th.register_slot(1, Arc::new(|_| Ok(Box::new(StickyEcho(Vec::new())))));
    th.register_slot(2, Arc::new(|_| Ok(Box::new(PoolDriver))));
    for slot in [1u8, 2u8] {
        let mut cfg = Writer::default();
        cfg.u8(host_op::OP_STAGE_CONFIG);
        cfg.u8(slot);
        cfg.blob(&[]);
        th.serve_coord(&cfg.bytes).expect("OP_STAGE_CONFIG");
    }

    let blob_id = th.push_arc(Arc::from(&b"_bc_e"[..]));
    let mut start = Writer::default();
    start.u8(1);
    start.u32(blob_id);
    let reply = th
        .run_slot_coordinator(2, start.bytes)
        .expect("pool driver succeeds");
    let mut r = Reader::new(&reply);
    assert_eq!(r.blob(), b"abcde");
    assert_eq!(r.blob(), b"x-");
    assert_eq!(r.blob(), b"abcde1");
    assert_eq!(r.blob(), b"x-2");
    assert!(r.ok() && r.at_end());
}

/// `OP_PAR_MAP` splices `JobSpec::{Raw, Blob, Holes}` (including `READ_ALL`
/// and `READ_LEN_PREFIXED`), stores outputs straight into `BlobArena` under
/// `RESULT_BLOBS`, rejects malformed holes, and leaks zero bytes after free.
#[test]
fn par_map_job_spec_holes_and_result_blobs() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = Host {
        executor: Executor::Pool(2),
        ..hd_testkit::serial_host(&sources, &store)
    };
    let ((), end_live, _peak) = with_host_blob_bytes(|| {
        let mut th = TestHost::new(&host);
        th.register_slot(1, Arc::new(|_| Ok(Box::new(StatelessEcho))));
        let mut cfg = Writer::default();
        cfg.u8(host_op::OP_STAGE_CONFIG);
        cfg.u8(1);
        cfg.blob(&[]);
        th.serve_coord(&cfg.bytes).expect("OP_STAGE_CONFIG");

        let b1 = th.push_arc(Arc::from(&b"_bc_e"[..]));
        let b2 = th.push_arc(Arc::from(&b"hello"[..]));

        let mut req = Writer::default();
        req.u8(host_op::OP_PAR_MAP);
        req.u8(1);
        req.u8(host_op::RESULT_BLOBS);
        req.u32(3);
        // Job 0: raw
        req.u8(host_op::JOB_RAW);
        req.blob(b"raw!");
        // Job 1: whole blob
        req.u8(host_op::JOB_BLOB);
        req.u32(b2);
        // Job 2: holes (exact slice + READ_LEN_PREFIXED + READ_ALL)
        req.u8(host_op::JOB_HOLES);
        req.blob(b"[]");
        req.u32(3);
        req.u32(1);
        req.u32(b1);
        req.u32(1);
        req.u32(2);
        req.u32(1);
        req.u32(b2);
        req.u32(0);
        req.u32(host_op::READ_LEN_PREFIXED);
        req.u32(2);
        req.u32(b1);
        req.u32(4);
        req.u32(host_op::READ_ALL);

        let rep = th.serve_coord(&req.bytes).expect("OP_PAR_MAP RESULT_BLOBS");
        let mut r = Reader::new(&rep);
        assert_eq!(r.u8(), 1);
        assert_eq!(r.count(), 3);
        let out0 = (r.u32(), r.u32());
        let out1 = (r.u32(), r.u32());
        let out2 = (r.u32(), r.u32());
        assert!(r.ok() && r.at_end());

        assert_eq!(th.blob_bytes(out0.0).unwrap(), b"raw!");
        assert_eq!(th.blob_bytes(out1.0).unwrap(), b"hello");
        assert_eq!(
            th.blob_bytes(out2.0).unwrap(),
            b"[bc\x05\x00\x00\x00hello]e"
        );

        // Bad holes (past end, out-of-order, out-of-range slice) fail via OP_STAGE_CALL.
        for bad_holes in [
            &[[3u32, b1, 0, 1]][..],
            &[[2, b1, 0, 1], [1, b1, 0, 1]][..],
            &[[1, b1, 4, 2]][..],
        ] {
            let mut bad = Writer::default();
            bad.u8(host_op::OP_STAGE_CALL);
            bad.u8(1);
            bad.u8(host_op::RESULT_BYTES);
            bad.u8(host_op::JOB_HOLES);
            bad.blob(b"ad");
            bad.len_of(bad_holes);
            for &[at, bid, off, len] in bad_holes {
                bad.u32(at);
                bad.u32(bid);
                bad.u32(off);
                bad.u32(len);
            }
            assert!(
                th.serve_coord(&bad.bytes).is_err(),
                "invalid hole {bad_holes:?} must fail"
            );
        }

        // Free all created blobs; drop TestHost and confirm 0 live bytes.
        let mut free = Writer::default();
        free.u8(host_op::OP_BLOB_FREE);
        free.u32(5);
        for id in [b1, b2, out0.0, out1.0, out2.0] {
            free.u32(id);
        }
        th.serve_coord(&free.bytes).expect("OP_BLOB_FREE");
    });
    assert_eq!(end_live, 0, "BlobArena leaked {end_live} bytes");
}

/// `OP_CACHE_GET` with `CACHE_INLINE | CACHE_INLINE_MASK` returns all sections
/// inline while registering masked sections in `BlobArena` under a single lock,
/// avoiding a second `OP_BLOB_GATHER` round-trip.
#[test]
fn cache_get_inline_and_keep_returns_bytes_and_blobs_in_one_rpc() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let ((), end_live, _) = with_host_blob_bytes(|| {
        let mut th = TestHost::new(&host);
        let key = hd_base::Hash128(0xABCD_1234);

        // Store a 4-section entry (kind = 7 / EntryKind::Unit).
        let mut put = Writer::default();
        put.u8(host_op::OP_CACHE_PUT);
        put.u8(7);
        put.u8(host_op::PUT_INLINE);
        put.hash(key);
        put.u32(4);
        put.blob(b"s0");
        put.blob(b"s1");
        put.blob(b"unit-payload");
        put.blob(b"s3");
        th.serve(&put.bytes).expect("OP_CACHE_PUT");

        // Fetch inline AND keep section 2 (`keep_mask = 0b0100`) in BlobArena.
        let mut get = Writer::default();
        get.u8(host_op::OP_CACHE_GET);
        get.u8(7);
        get.u8(host_op::CACHE_INLINE | host_op::CACHE_INLINE_MASK);
        get.bytes.extend_from_slice(&0b0100u16.to_le_bytes());
        get.u32(2);
        get.hash(key);
        get.hash(hd_base::Hash128(0xDEAD));
        let rep = th.serve(&get.bytes).expect("OP_CACHE_GET inline+keep");
        let mut r = Reader::new(&rep);
        assert_eq!(r.u8(), 1);
        assert_eq!(r.count(), 4);
        assert_eq!(r.blob(), b"s0");
        assert_eq!(r.blob(), b"s1");
        assert_eq!(r.blob(), b"unit-payload");
        assert_eq!(r.blob(), b"s3");
        assert_eq!(r.u8(), 0);
        // Trailing kept blob ids + count.
        let kept_id = r.u32();
        assert_ne!(kept_id, 0);
        assert_eq!(r.u32(), 1);
        assert!(r.ok() && r.at_end());
        assert_eq!(th.blob_bytes(kept_id).unwrap(), b"unit-payload");

        let mut free = Writer::default();
        free.u8(host_op::OP_BLOB_FREE);
        free.u32(1);
        free.u32(kept_id);
        th.serve(&free.bytes).expect("OP_BLOB_FREE");
    });
    assert_eq!(end_live, 0, "BlobArena leaked {end_live} bytes");
}

/// `RT_SPAN_BEGIN` / `RT_SPAN_END` open and close general `"phase"` spans on
/// the calling thread and reject malformed payloads.
#[test]
fn runtime_span_begin_and_end_validate_and_balance() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let mut th = TestHost::new(&host);

    let mut begin = Writer::default();
    begin.u8(host_op::OP_RUNTIME);
    begin.u8(host_op::RT_SPAN_BEGIN);
    begin.str("test: phase");
    th.serve(&begin.bytes).expect("RT_SPAN_BEGIN");
    th.serve(&[host_op::OP_RUNTIME, host_op::RT_SPAN_END])
        .expect("RT_SPAN_END");
    // Extra trailing bytes are rejected.
    assert!(
        th.serve(&[host_op::OP_RUNTIME, host_op::RT_SPAN_END, 0])
            .is_err()
    );
    // Truncated RT_SPAN_BEGIN is rejected.
    assert!(
        th.serve(&[host_op::OP_RUNTIME, host_op::RT_SPAN_BEGIN, 5])
            .is_err()
    );
}
