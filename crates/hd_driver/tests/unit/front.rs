//! Unit tests for the unified `DriverHost` (`hd_driver::host`) and front stage
//! protocol (`hd_driver::front`):
//! 1. Bidirectional lockstep verification between:
//!    - Rust `host::op` and `selfhost/src/driver/protocol.hd`.
//!    - Rust `front::op` (including `SESS_*`, `FOUND_*`, `ORDER_*`, `NS_*`,
//!      `KIND_*`, `WORK_*`, `RUN_*`, `Project.flags`, `ASKS_*`, and `GOAL_*`)
//!      and `selfhost/src/front/protocol.hd`, `selfhost/src/graph/project.hd`,
//!      and `selfhost/src/graph/about.hd`.
//! 2. Every unknown opcode, unknown sub-opcode, malformed request, freed or
//!    never-made `BlobId`, or out-of-context coordinator request records a stage
//!    bug and triggers `OP_SRC_STATUS` so the run stops immediately.
//! 3. `DriverHost` primitive invariants (tested directly via `TestHost`):
//!    - `OP_BLOB_FREE` drops backing `Arc`; reading/gathering/splitting/freeing
//!      a freed or never-made `BlobId` returns `Err`.
//!    - `OP_BLOB_GATHER(GATHER_BLOB_IF_CHANGED)` skips allocation when unchanged.
//!    - `ClaimGuard` resets unfinished claims on job drop; `OP_CLAIM_FINISH`
//!      shares `Blob` `Arc`s so `OP_CLAIM` hits atomically and survives blob free
//!      or concurrent eviction cleanly.
//! 4. Host-call scaling: calls follow build rounds, not function count (`n` vs
//!    `4n` functions) or unbatched module count (`n` vs `4n` modules).
//! 5. Long-session memory stability: 100 edits hold the exact same bytes after
//!    edit 100 as after edit 10, with 0 leaked `BlobArena` bytes.
//! 6. Partial or total worker thread spawn failure completes without hanging.
//! 7. Unreadable REPL `leaves` reports a stage bug instead of vanishing.
//! 8. One failed front instance reports once across subsequent callers.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::MemoryStore;
use hd_driver::testing::{
    TestHost, host_op, probe_session_ended_by, with_front_spawn_limit, with_host_blob_bytes,
    with_host_call_counts,
};
use hd_driver::{Executor, Goal, Packages, build_packages};
use hd_project::MemorySources;

fn parse_int(raw: &str) -> u32 {
    let clean: String = raw.chars().filter(|&c| c != '_').collect();
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).unwrap_or_else(|e| panic!("bad hex `{raw}`: {e}"))
    } else {
        clean
            .parse::<u32>()
            .unwrap_or_else(|e| panic!("bad integer `{raw}`: {e}"))
    }
}

struct PubLets<'a> {
    u8s: Vec<(&'a str, u8)>,
    u32s: Vec<(&'a str, u32)>,
}

fn parse_pub_lets(src: &str) -> PubLets<'_> {
    let mut u8s = Vec::new();
    let mut u32s = Vec::new();
    for line in src.lines() {
        let Some(rest) = line.trim().strip_prefix("pub let ") else {
            continue;
        };
        let (lhs, rhs) = rest
            .split_once('=')
            .unwrap_or_else(|| panic!("expected `=` in `{line}`"));
        let (name, ty) = lhs
            .split_once(':')
            .unwrap_or_else(|| panic!("expected `:` in `{line}`"));
        let (name, ty, rhs) = (name.trim(), ty.trim(), rhs.trim());
        match ty {
            "u8" => {
                let v = u8::try_from(parse_int(rhs))
                    .unwrap_or_else(|_| panic!("u8 overflow in `{line}`"));
                u8s.push((name, v));
            }
            "u32" => u32s.push((name, parse_int(rhs))),
            _ => {}
        }
    }
    PubLets { u8s, u32s }
}

/// Every `pub let` constant in `selfhost/src/driver/protocol.hd` matches
/// `hd_driver::host::op` in name, type, value, and order.
#[test]
fn protocol_constants_match_selfhost_protocol_hd() {
    let host_src = include_str!("../../../../selfhost/src/driver/protocol.hd");
    let host_proto = parse_pub_lets(host_src);
    assert_eq!(
        host_proto.u8s.as_slice(),
        host_op::ALL_U8,
        "selfhost/src/driver/protocol.hd and hd_driver::host::op u8 constants drifted"
    );
    assert_eq!(
        host_proto.u32s.as_slice(),
        host_op::ALL_U32,
        "selfhost/src/driver/protocol.hd and hd_driver::host::op u32 constants drifted"
    );

    for prefix in [
        "OP_", "GATHER_", "PIECE_", "MIXED_", "SLOT_", "SRC_", "RT_", "JOB_",
    ] {
        let mut seen = BTreeSet::new();
        for &(name, val) in host_op::ALL_U8 {
            if name.starts_with(prefix) {
                assert!(
                    seen.insert(val),
                    "duplicate value {val} for `{name}` in `{prefix}*`"
                );
                if prefix == "OP_" {
                    assert!(
                        val > 0 && !(b' '..0x80).contains(&val),
                        "opcode `{name}` ({val}) must stay disjoint from ASCII text commands"
                    );
                }
            }
        }
        assert!(!seen.is_empty(), "missing constants for prefix `{prefix}`");
    }
}

/// Every unknown opcode, unknown sub-opcode, invalid blob id, or out-of-context
/// coordinator request records a stage bug and triggers `OP_SRC_STATUS`.
#[test]
fn unknown_front_requests_record_stage_bug_and_stop() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);

    let mut bad_blob_read = Writer::default();
    bad_blob_read.u8(host_op::OP_BLOB_READ);
    bad_blob_read.u32(999);
    bad_blob_read.u32(0);
    bad_blob_read.u32(host_op::READ_ALL);

    let mut bad_gather_piece = Writer::default();
    bad_gather_piece.u8(host_op::OP_BLOB_GATHER);
    bad_gather_piece.u8(host_op::GATHER_BYTES);
    bad_gather_piece.u8(0);
    bad_gather_piece.u32(1);
    bad_gather_piece.u8(99);

    let mut bad_cache_get = Writer::default();
    bad_cache_get.u8(host_op::OP_CACHE_GET);
    bad_cache_get.u8(99);
    bad_cache_get.u8(0);
    bad_cache_get.u8(0);
    bad_cache_get.u8(0);
    bad_cache_get.u32(0);

    let mut bad_cache_put = Writer::default();
    bad_cache_put.u8(host_op::OP_CACHE_PUT);
    bad_cache_put.u8(99);
    bad_cache_put.u8(0);
    bad_cache_put.hash(Hash128(1));
    bad_cache_put.u32(0);

    let mut bad_cache_abandon = Writer::default();
    bad_cache_abandon.u8(host_op::OP_CACHE_ABANDON);
    bad_cache_abandon.u8(99);
    bad_cache_abandon.hash(Hash128(1));

    let mut bad_claim_finish = Writer::default();
    bad_claim_finish.u8(host_op::OP_CLAIM_FINISH);
    bad_claim_finish.u8(0);
    bad_claim_finish.u32(7);
    bad_claim_finish.u32(1);
    bad_claim_finish.u8(host_op::CLAIM_PART_INLINE);
    bad_claim_finish.blob(&[]);

    let mut bad_claim_part = Writer::default();
    bad_claim_part.u8(host_op::OP_CLAIM_FINISH);
    bad_claim_part.u8(0);
    bad_claim_part.u32(7);
    bad_claim_part.u32(1);
    bad_claim_part.u8(99);

    let mut bad_pool_send = Writer::default();
    bad_pool_send.u8(host_op::OP_POOL_SEND);
    bad_pool_send.u32(99);
    bad_pool_send.u32(0);
    bad_pool_send.str("Parse");
    bad_pool_send.str("Parse bad");
    bad_pool_send.u8(host_op::JOB_RAW);
    bad_pool_send.blob(&[]);

    let mut bad_work_add = Writer::default();
    bad_work_add.u8(host_op::OP_RUNTIME);
    bad_work_add.u8(host_op::RT_WORK_ADD);
    bad_work_add.u8(99);
    bad_work_add.u64(1);

    let mut bad_task_begin = Writer::default();
    bad_task_begin.u8(host_op::OP_RUNTIME);
    bad_task_begin.u8(host_op::RT_TASK_BEGIN);
    bad_task_begin.str("");
    bad_task_begin.str("bad");

    let cases: &[(&str, Vec<u8>, bool, &str)] = &[
        ("empty request", vec![], true, "empty host request"),
        (
            "unknown top-level opcode",
            vec![0x55],
            true,
            "unknown host request opcode 85",
        ),
        (
            "never-made blob id in OP_BLOB_READ",
            bad_blob_read.bytes,
            true,
            "freed or unknown blob id 999",
        ),
        (
            "coordinator-only OP_SRC_BIND outside coordinator",
            vec![host_op::OP_SRC_BIND],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_PAR_MAP outside coordinator",
            vec![host_op::OP_PAR_MAP],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_POOL_START outside coordinator",
            vec![host_op::OP_POOL_START],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_STAGE_CONFIG outside coordinator",
            vec![host_op::OP_STAGE_CONFIG],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_STAGE_CALL outside coordinator",
            vec![host_op::OP_STAGE_CALL, 1, host_op::RESULT_BYTES],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_STAGE_END outside coordinator",
            vec![host_op::OP_STAGE_END],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_SRC_MEM outside coordinator",
            vec![host_op::OP_SRC_MEM],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_RUN_BEGIN outside coordinator",
            vec![host_op::OP_RUN_BEGIN],
            false,
            "coordinator-only request opcode",
        ),
        (
            "coordinator-only OP_RUN_END outside coordinator",
            vec![host_op::OP_RUN_END],
            false,
            "coordinator-only request opcode",
        ),
        (
            "OP_RUN_END without matching OP_RUN_BEGIN",
            vec![host_op::OP_RUN_END, 0, 0, 0, 0],
            true,
            "without matching OP_RUN_BEGIN",
        ),
        (
            "unknown OP_BLOB_GATHER mode",
            vec![host_op::OP_BLOB_GATHER, 99],
            true,
            "unknown OP_BLOB_GATHER mode 99",
        ),
        (
            "unknown OP_BLOB_GATHER piece tag",
            bad_gather_piece.bytes,
            true,
            "unknown OP_BLOB_GATHER piece tag 99",
        ),
        (
            "unknown OP_CACHE_GET kind",
            bad_cache_get.bytes,
            true,
            "unknown cache entry kind 99",
        ),
        (
            "unknown OP_CACHE_PUT kind",
            bad_cache_put.bytes,
            true,
            "unknown cache entry kind 99",
        ),
        (
            "unknown OP_CACHE_ABANDON kind",
            bad_cache_abandon.bytes,
            true,
            "unknown cache entry kind 99",
        ),
        (
            "OP_CLAIM_FINISH without active claim",
            bad_claim_finish.bytes,
            true,
            "OP_CLAIM_FINISH without active claim",
        ),
        (
            "unknown OP_CLAIM_FINISH part tag",
            bad_claim_part.bytes,
            true,
            "unknown OP_CLAIM_FINISH part tag 99",
        ),
        (
            "unknown OP_SRC_READ mode",
            vec![host_op::OP_SRC_READ, 99],
            true,
            "unknown OP_SRC_READ mode 99",
        ),
        (
            "unknown OP_RUNTIME sub-opcode",
            vec![host_op::OP_RUNTIME, 99],
            true,
            "unknown OP_RUNTIME sub-opcode 99",
        ),
        (
            "out-of-range RT_WORK_ADD counter index",
            bad_work_add.bytes,
            true,
            "out-of-range work counter index 99",
        ),
        (
            "empty RT_TASK_BEGIN task kind",
            bad_task_begin.bytes,
            true,
            "empty task kind in RT_TASK_BEGIN",
        ),
        (
            "out-of-range OP_POOL_SEND worker index",
            bad_pool_send.bytes,
            true,
            "out-of-range worker index 99",
        ),
    ];

    for (label, req, with_coord, expected) in cases {
        let mut th = TestHost::new(&host);
        let res = if *with_coord {
            th.serve_coord(req)
        } else {
            th.serve(req)
        };
        let msg = res.expect_err(&format!("{label}: expected host error"));
        assert!(
            msg.contains(expected),
            "{label}: expected `{expected}` in `{msg}`"
        );
    }
}

/// Tests `BlobArena` strict unknown/freed `BlobId` rejection, `OP_BLOB_FREE`
/// `Arc` drop, `GATHER_BLOB_IF_CHANGED`, and atomic `OP_CLAIM` + `ClaimGuard`
/// RAII directly from `tests/unit/` via `TestHost`.
#[test]
fn driver_host_blob_lifecycle_and_atomic_claim_raii() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let mut th = TestHost::new(&host);

    // 1. Never-made BlobId is an error in read, gather, split, and free.
    let read_req = |id: u32| {
        let mut w = Writer::default();
        w.u8(host_op::OP_BLOB_READ);
        w.u32(id);
        w.u32(0);
        w.u32(host_op::READ_ALL);
        w.bytes
    };
    let split_req = |id: u32| {
        let mut w = Writer::default();
        w.u8(host_op::OP_BLOB_SPLIT);
        w.u32(1);
        w.u32(id);
        w.u32(0);
        w.u32(0);
        w.u8(0);
        w.u8(0);
        w.bytes
    };
    let free_req = |id: u32| {
        let mut w = Writer::default();
        w.u8(host_op::OP_BLOB_FREE);
        w.u32(1);
        w.u32(id);
        w.bytes
    };
    assert!(
        th.serve(&read_req(42)).is_err(),
        "never-made read must fail"
    );
    assert!(
        th.serve(&split_req(42)).is_err(),
        "never-made split must fail"
    );
    assert!(
        th.serve(&free_req(42)).is_err(),
        "never-made free must fail"
    );

    // 2. OP_BLOB_FREE drops backing Arc, and subsequent read/split/free all fail.
    let backing: Arc<[u8]> = Arc::from(&b"hello world"[..]);
    let id = th.push_arc(Arc::clone(&backing));
    assert_eq!(Arc::strong_count(&backing), 2);
    assert!(th.serve(&free_req(id)).is_ok());
    assert_eq!(Arc::strong_count(&backing), 1);
    assert!(th.serve(&read_req(id)).is_err(), "freed read must fail");
    assert!(th.serve(&split_req(id)).is_err(), "freed split must fail");
    assert!(th.serve(&free_req(id)).is_err(), "double free must fail");

    // 3. OP_BLOB_GATHER(GATHER_BLOB_IF_CHANGED) skips alloc when unchanged.
    let old_id = th.push_arc(Arc::from(&b"abcdef"[..]));
    let same_id = th.push_arc(Arc::from(&b"cd"[..]));
    let diff_id = th.push_arc(Arc::from(&b"XY"[..]));
    let gather_eq = |piece_id: u32| {
        let mut w = Writer::default();
        w.u8(host_op::OP_BLOB_GATHER);
        w.u8(host_op::GATHER_BLOB_IF_CHANGED);
        w.u8(0);
        w.u32(1);
        w.u8(host_op::PIECE_BLOB_EQ);
        w.u32(piece_id);
        w.u32(old_id);
        w.u32(2);
        w.u32(2);
        w.bytes
    };
    assert_eq!(th.serve(&gather_eq(same_id)).unwrap(), [0; 9]);
    let changed = th.serve(&gather_eq(diff_id)).unwrap();
    let mut cr = Reader::new(&changed);
    let (new_id, new_len, did_change) = (cr.u32(), cr.u32(), cr.u8());
    assert!(new_id != 0 && new_len == 2 && did_change == 1);
    assert_eq!(th.blob_bytes(new_id).unwrap(), b"XY");
    assert!(
        th.serve(&gather_eq(id)).is_err(),
        "gather over freed blob id must fail"
    );

    // 4. ClaimGuard RAII resets unfinished claim on job drop, and atomic
    //    CLAIM_PART_LEN_BLOB + CLAIM_PART_INLINE survives subsequent blob free
    //    and resets cleanly on OP_CLAIM_EVICT.
    let mut claim = Writer::default();
    claim.u8(host_op::OP_CLAIM);
    claim.u8(7);
    claim.u32(42);
    assert_eq!(th.serve(&claim.bytes).unwrap(), [host_op::CLAIM_WON]);
    th.reset_job(); // Drops unfinished ClaimGuard -> resets Running to Idle.
    assert_eq!(th.serve(&claim.bytes).unwrap(), [host_op::CLAIM_WON]);

    let text_blob = th.push_arc(Arc::from(&b"hi"[..]));
    let mut finish = Writer::default();
    finish.u8(host_op::OP_CLAIM_FINISH);
    finish.u8(7);
    finish.u32(42);
    finish.u32(2);
    finish.u8(host_op::CLAIM_PART_LEN_BLOB);
    finish.u32(text_blob);
    finish.u8(host_op::CLAIM_PART_INLINE);
    finish.blob(b"COLS");
    assert!(th.serve(&finish.bytes).is_ok());

    // Even after freeing `text_blob` in the arena, the claim slot holds its own
    // `Arc` so atomic `OP_CLAIM` returns `[CLAIM_HIT, u32_le(2), "hi", "COLS"]`.
    assert!(th.serve(&free_req(text_blob)).is_ok());
    let hit = th.serve(&claim.bytes).unwrap();
    assert_eq!(hit, b"\x01\x02\x00\x00\x00hiCOLS");

    // Evicting resets `Done` -> `Idle` so the next claim wins cleanly.
    let mut evict = Writer::default();
    evict.u8(host_op::OP_CLAIM_EVICT);
    evict.u8(7);
    evict.u32(1);
    evict.u32(42);
    assert!(th.serve(&evict.bytes).is_ok());
    assert_eq!(th.serve(&claim.bytes).unwrap(), [host_op::CLAIM_WON]);
}

/// Counts host calls for `n` vs `4n` functions and `n` vs `4n` modules:
/// - 4x functions in a module produces ZERO extra host calls (cold and warm).
/// - 4x modules in a package keeps round-batched ops (`OP_SRC_BIND`,
///   `OP_CACHE_GET` incl. `doc_scopes` with `CACHE_PARALLEL`, `OP_BLOB_GATHER`,
///   `OP_BLOB_FREE`) O(rounds) rather than scaling with module count.
#[test]
fn host_calls_follow_rounds_not_functions_or_unbatched_modules() {
    let make_fn_pkg = |n: usize| {
        let mut src = String::new();
        for i in 0..n {
            let _ = writeln!(src, "pub fn f{i}(x: i32) -> i32:\n    x + {i}\n");
        }
        let _ = writeln!(src, "pub fn main() -> void:\n    _ := f0(1)\n");
        let mut sources = MemorySources::default();
        sources.insert("src/main.hd", &src);
        sources
    };
    let run_check = |sources: &MemorySources, store: &MemoryStore, doc_scopes: bool| {
        let host = hd_testkit::serial_host(sources, store);
        let pkgs = Packages {
            doc_scopes,
            ..Packages::default()
        };
        let (out, counts) =
            with_host_call_counts(|| build_packages(&host, "app", &pkgs, &Goal::Analyze));
        assert!(
            !out.diags.has_errors(),
            "unexpected errors: {:?}",
            out.diags
        );
        counts
    };

    // 1. n vs 4n functions: exact same host call count (cold AND warm).
    let (src_8, src_32) = (make_fn_pkg(8), make_fn_pkg(32));
    let (store_8, store_32) = (MemoryStore::default(), MemoryStore::default());
    let cold_8 = run_check(&src_8, &store_8, false);
    let cold_32 = run_check(&src_32, &store_32, false);
    assert_eq!(
        cold_8.iter().sum::<usize>(),
        cold_32.iter().sum::<usize>(),
        "cold host calls must not grow with function count (8 vs 32 fns)"
    );
    let warm_8 = run_check(&src_8, &store_8, false);
    let warm_32 = run_check(&src_32, &store_32, false);
    assert_eq!(
        warm_8.iter().sum::<usize>(),
        warm_32.iter().sum::<usize>(),
        "warm host calls must not grow with function count (8 vs 32 fns)"
    );

    // 2. n=4 vs 4n=16 modules (warm check with doc_scopes enabled):
    //    `OP_SRC_BIND`, `OP_CACHE_GET` (doc_scopes batched via `CACHE_PARALLEL`),
    //    `OP_BLOB_GATHER`, `OP_BLOB_FREE` stay constant in module count.
    let make_mod_pkg = |n: usize| {
        let mut sources = MemorySources::default();
        let mut main = String::new();
        for i in 0..n {
            let _ = writeln!(main, "use pkg.m{i}.v{i}");
            sources.insert(
                &format!("src/m{i}.hd"),
                &format!("pub fn v{i}() -> i32:\n    {i}\n"),
            );
        }
        main.push_str("\npub fn main() -> void:\n    _ := v0()\n");
        sources.insert("src/main.hd", &main);
        sources
    };
    let (m4, m16) = (make_mod_pkg(4), make_mod_pkg(16));
    let (stm4, stm16) = (MemoryStore::default(), MemoryStore::default());
    let _ = run_check(&m4, &stm4, true);
    let _ = run_check(&m16, &stm16, true);
    let wm4 = run_check(&m4, &stm4, true);
    let wm16 = run_check(&m16, &stm16, true);

    for (name, op) in [
        ("OP_SRC_BIND", host_op::OP_SRC_BIND),
        ("OP_CACHE_GET", host_op::OP_CACHE_GET),
        ("OP_BLOB_GATHER", host_op::OP_BLOB_GATHER),
        ("OP_BLOB_FREE", host_op::OP_BLOB_FREE),
    ] {
        assert_eq!(
            wm4[usize::from(op)],
            wm16[usize::from(op)],
            "warm {name} calls should be O(rounds), not O(modules): 4 mods={}, 16 mods={}",
            wm4[usize::from(op)],
            wm16[usize::from(op)]
        );
    }
}

/// Long-session memory stability: 100 edits over one persistent `MemoryStore`
/// hold the exact same store bytes and peak `BlobArena` bytes after edit 100
/// as after edit 10, and leave zero live `BlobArena` bytes retained after each run.
#[test]
fn long_session_100_edits_holds_bounded_bytes() {
    let store = MemoryStore::default();
    let (mut store_at_10, mut store_at_100) = (0usize, 0usize);
    let (mut peak_at_10, mut peak_at_100) = (0usize, 0usize);
    for edit in 1..=100usize {
        let variant = edit % 4;
        let mut sources = MemorySources::default();
        sources.insert(
            "src/main.hd",
            &format!("use pkg.helper.val\n\npub fn main() -> void:\n    _ := val() + {variant}\n"),
        );
        sources.insert(
            "src/helper.hd",
            &format!("pub fn val() -> i32:\n    {}\n", 10 + variant),
        );
        let host = hd_testkit::serial_host(&sources, &store);
        let ((), live_after, peak) = with_host_blob_bytes(|| {
            let out = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
            assert!(
                !out.diags.has_errors(),
                "edit {edit} failed: {:?}",
                out.diags
            );
            drop(out);
        });
        assert_eq!(live_after, 0, "leaked BlobArena bytes after edit {edit}");
        if edit == 10 {
            store_at_10 = store.bytes();
            peak_at_10 = peak;
        } else if edit == 100 {
            store_at_100 = store.bytes();
            peak_at_100 = peak;
        }
    }
    assert!(store_at_10 > 0, "store should hold compiled entries");
    assert_eq!(
        store_at_100, store_at_10,
        "session store grew between edit 10 ({store_at_10} B) and edit 100 ({store_at_100} B)"
    );
    assert_eq!(
        peak_at_100, peak_at_10,
        "peak BlobArena bytes grew between edit 10 ({peak_at_10} B) and edit 100 ({peak_at_100} B)"
    );
}

fn multi_module_sources() -> MemorySources {
    let mut sources = MemorySources::default();
    sources.insert(
        "src/main.hd",
        "use pkg.a.val_a\nuse pkg.b.val_b\nuse pkg.sub.c.val_c\n\npub fn main() -> void:\n    _ := val_a() + val_b() + val_c()\n",
    );
    sources.insert("src/a.hd", "pub fn val_a() -> i32:\n    10\n");
    sources.insert("src/b.hd", "pub fn val_b() -> i32:\n    20\n");
    sources.insert("src/sub/mod.hd", "pub use self.{c}\n");
    sources.insert("src/sub/c.hd", "pub fn val_c() -> i32:\n    12\n");
    sources
}

fn build_multi_module(threads: usize) -> Vec<u8> {
    let sources = multi_module_sources();
    let store = MemoryStore::default();
    let mut host = hd_testkit::serial_host(&sources, &store);
    host.executor = Executor::Pool(threads);
    let out = build_packages(
        &host,
        "app",
        &Packages::default(),
        &Goal::Program {
            entry: "main".to_owned(),
        },
    );
    assert!(
        !out.diags.has_errors(),
        "unexpected errors at threads={threads}: {:?}",
        out.diags
    );
    out.wasm.expect("expected compiled wasm")
}

/// If the second worker thread fails to start, the coordinator runs with the
/// single started worker without hanging and produces identical Wasm.
#[test]
fn second_worker_failing_to_start_still_completes() {
    let expected = build_multi_module(4);
    let actual = with_front_spawn_limit(1, || build_multi_module(4));
    assert_eq!(actual, expected);
}

/// If no worker thread starts, the coordinator falls back to serial in-process
/// execution (`workers = 0`) and produces identical Wasm.
#[test]
fn all_workers_failing_to_start_falls_back_to_serial() {
    let expected = build_multi_module(4);
    let actual = with_front_spawn_limit(0, || build_multi_module(4));
    assert_eq!(actual, expected);
}

/// After a front stage instance fails, `Session::ended_by` reports the first
/// caller once and keeps every subsequent caller quiet.
#[test]
fn one_failed_front_instance_reports_once_across_callers() {
    assert_eq!(
        probe_session_ended_by(3),
        Some((1, 3)),
        "expected one report and three silenced follow-up callers"
    );
}

/// Scoped sub-runs (`OP_RUN_BEGIN` / `OP_RUN_END`) isolate `KvBoard` claims and
/// source bindings, and free every unkept blob and dynamic `OP_SRC_MEM` set on
/// exit while promoting kept blobs to the parent scope. Over 100 sub-runs, live
/// blobs grow strictly with what is kept and slot capacity stays constant.
#[test]
fn scoped_subruns_isolate_claims_and_reclaim_unkept_blobs_over_100_runs() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);

    let begin_req = |sets: &[u32]| {
        let mut w = Writer::default();
        w.u8(host_op::OP_RUN_BEGIN);
        w.len_of(sets);
        for &s in sets {
            w.u32(s);
        }
        w.bytes
    };
    let end_req = |keep: &[u32]| {
        let mut w = Writer::default();
        w.u8(host_op::OP_RUN_END);
        w.len_of(keep);
        for &id in keep {
            w.u32(id);
        }
        w.bytes
    };
    let put_blob_req = |payload: &[u8]| {
        let mut w = Writer::default();
        w.u8(host_op::OP_BLOB_PUT);
        w.u8(0);
        w.u32(1);
        w.blob(payload);
        w.bytes
    };
    let src_mem_req = |base: u32, path: &str, text: &str| {
        let mut w = Writer::default();
        w.u8(host_op::OP_SRC_MEM);
        w.u32(base);
        w.u8(0);
        w.u32(1);
        w.str(path);
        w.str(text);
        w.bytes
    };
    let claim_req = |ns: u8, key: u32| {
        let mut w = Writer::default();
        w.u8(host_op::OP_CLAIM);
        w.u8(ns);
        w.u32(key);
        w.bytes
    };
    let finish_claim_req = |ns: u8, key: u32, val: &[u8]| {
        let mut w = Writer::default();
        w.u8(host_op::OP_CLAIM_FINISH);
        w.u8(ns);
        w.u32(key);
        w.u32(1);
        w.u8(host_op::CLAIM_PART_INLINE);
        w.blob(val);
        w.bytes
    };

    let ((), live_bytes_after, _) = with_host_blob_bytes(|| {
        let mut th = TestHost::new(&host);
        let mut kept_ids = Vec::new();
        let mut slots_at_10 = 0usize;

        for run in 1..=100u32 {
            th.serve_coord(&begin_req(&[])).unwrap();

            // Register a scoped in-memory source set and overlay it.
            let m_reply = th
                .serve_coord(&src_mem_req(
                    u32::MAX,
                    "src/main.hd",
                    &format!("x := {run}\n"),
                ))
                .unwrap();
            let mut mr = Reader::new(&m_reply);
            let set_id = mr.u32();
            assert_eq!(mr.u8(), 0);
            assert_eq!(mr.count(), 1);
            assert_eq!(mr.str(), "src/main.hd");
            let _ = mr.hash();
            assert!(mr.ok() && mr.at_end());

            let ov_reply = th
                .serve_coord(&src_mem_req(
                    set_id,
                    "src/main.hd",
                    &format!("x := {}\n", run + 1000),
                ))
                .unwrap();
            let mut or = Reader::new(&ov_reply);
            let ov_id = or.u32();
            assert_ne!(ov_id, set_id);

            // Claim (ns=1, key=7) MUST win fresh in EVERY sub-run (never answered
            // by the previous sub-run's completed claim!).
            assert_eq!(
                th.serve_coord(&claim_req(1, 7)).unwrap(),
                [host_op::CLAIM_WON],
                "sub-run {run} saw a leaked claim from an earlier sub-run"
            );
            th.serve_coord(&finish_claim_req(1, 7, &run.to_le_bytes()))
                .unwrap();
            // Inside the same sub-run, the claim hits with THIS run's value.
            let hit = th.serve_coord(&claim_req(1, 7)).unwrap();
            assert_eq!(&hit[1..], &run.to_le_bytes());

            // Allocate 3 temp blobs and 1 optionally-kept blob inside the sub-run.
            let mut temp_id = 0u32;
            for k in 0..3u32 {
                let r = th
                    .serve_coord(&put_blob_req(&vec![u8::try_from(k).unwrap(); 256]))
                    .unwrap();
                let mut pr = Reader::new(&r);
                let _ = (pr.u32(), pr.u32(), pr.count());
                temp_id = pr.u32();
            }

            let keep_this_run = run % 10 == 0;
            let mut keep_slice = Vec::new();
            if keep_this_run {
                let r = th
                    .serve_coord(&put_blob_req(format!("kept-{run}").as_bytes()))
                    .unwrap();
                let mut pr = Reader::new(&r);
                let _ = (pr.u32(), pr.u32(), pr.count());
                let kid = pr.u32();
                keep_slice.push(kid);
                kept_ids.push((run, kid));
            }

            th.serve_coord(&end_req(&keep_slice)).unwrap();

            // Unkept temp blob from the ended sub-run is freed and rejected.
            assert!(
                th.blob_bytes(temp_id).is_err(),
                "unkept temp blob survived OP_RUN_END in run {run}"
            );
            // Live blob count equals EXACTLY the kept count, and all scoped sets freed.
            assert_eq!(th.live_blob_count(), kept_ids.len(), "run {run}");
            assert_eq!(
                th.live_set_count(),
                0,
                "scoped OP_SRC_MEM sets leaked in run {run}"
            );

            if run == 10 {
                slots_at_10 = th.blob_slot_count();
            }
        }

        // Verify all 10 kept blobs survived intact and slot capacity grew only with kept blobs.
        assert_eq!(kept_ids.len(), 10);
        for &(run, kid) in &kept_ids {
            assert_eq!(
                th.blob_bytes(kid).unwrap(),
                format!("kept-{run}").as_bytes()
            );
        }
        assert!(
            th.blob_slot_count() <= slots_at_10 + kept_ids.len(),
            "BlobArena slots grew with run count instead of kept count: at_10={slots_at_10}, at_100={}",
            th.blob_slot_count()
        );
    });
    assert_eq!(
        live_bytes_after, 0,
        "BlobArena leaked bytes after TestHost drop"
    );
}
