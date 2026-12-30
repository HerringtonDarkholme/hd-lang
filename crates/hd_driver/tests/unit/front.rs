//! Unit tests for the unified `DriverHost` (`hd_driver::host`) and front stage
//! protocol (`hd_driver::front`):
//! 1. Bidirectional lockstep verification between:
//!    - Rust `host::op` and `selfhost/src/driver/protocol.hd`.
//!    - Rust `front::op` (including `SESS_*`, `FOUND_*`, `ORDER_*`, `NS_*`,
//!      `RUN_*`, `Project.flags`, `ASKS_*`, and `GOAL_*`) and
//!      `selfhost/src/front/protocol.hd`, `selfhost/src/graph/project.hd`, and
//!      `selfhost/src/graph/about.hd`.
//! 2. Every unknown opcode, unknown sub-opcode, malformed request, or
//!    out-of-context coordinator request records a stage bug and triggers
//!    `OP_SRC_STATUS` so the run stops immediately.
//! 3. `DriverHost` primitive invariants: `OP_BLOB_FREE` drops backing `Arc`,
//!    `OP_BLOB_GATHER(GATHER_BLOB_IF_CHANGED)` skips allocation when unchanged,
//!    and `ClaimGuard` resets unfinished claims on job drop.
//! 4. Partial or total worker thread spawn failure completes without hanging.
//! 5. Unreadable REPL `leaves` reports a stage bug instead of vanishing.
//! 6. One failed front instance reports once across subsequent callers.

use std::collections::{BTreeMap, BTreeSet};

use hd_base::Hash128;
use hd_base::wire::Writer;
use hd_cache::MemoryStore;
use hd_driver::testing::{
    front_op, host_op, probe_corrupt_leaves, probe_front_request, probe_host_primitives,
    probe_session_ended_by, with_front_spawn_limit,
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

/// Every `pub let` constant in `selfhost/src/driver/protocol.hd`,
/// `selfhost/src/front/protocol.hd`, `selfhost/src/graph/project.hd`, and
/// `selfhost/src/graph/about.hd` matches `hd_driver::host::op` and
/// `hd_driver::front::op` in name, type, value, and order.
#[test]
fn protocol_constants_match_selfhost_protocol_hd() {
    // 1. Unified `DriverHost` protocol (`selfhost/src/driver/protocol.hd`).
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
        "OP_", "GATHER_", "PIECE_", "KIND_", "CLAIM_", "SRC_", "RT_", "WORK_", "TASK_",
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
                        val > 0 && val < b' ',
                        "opcode `{name}` ({val}) must stay disjoint from ASCII text commands"
                    );
                }
            }
        }
        assert!(!seen.is_empty(), "missing constants for prefix `{prefix}`");
    }

    // 2. Front-specific wire constants (`selfhost/src/front/protocol.hd`).
    let front_src = include_str!("../../../../selfhost/src/front/protocol.hd");
    let front_proto = parse_pub_lets(front_src);
    assert_eq!(
        front_proto.u8s.as_slice(),
        front_op::ALL_U8,
        "selfhost/src/front/protocol.hd and hd_driver::front::op u8 constants drifted"
    );
    assert_eq!(
        front_proto.u32s.as_slice(),
        front_op::ALL_U32,
        "selfhost/src/front/protocol.hd and hd_driver::front::op u32 constants drifted"
    );

    for prefix in ["SESS_", "FOUND_", "ORDER_", "NS_"] {
        let mut seen = BTreeSet::new();
        for &(name, val) in front_op::ALL_U8 {
            if name.starts_with(prefix) {
                assert!(
                    seen.insert(val),
                    "duplicate value {val} for `{name}` in `{prefix}*`"
                );
            }
        }
        assert!(!seen.is_empty(), "missing constants for prefix `{prefix}`");
    }

    let mut run_bits = BTreeSet::new();
    for &(name, val) in front_op::ALL_U32 {
        if name.starts_with("RUN_") {
            assert!(
                val.is_power_of_two(),
                "flag `{name}` ({val}) must be a power of two"
            );
            assert!(run_bits.insert(val), "duplicate bit {val} for `{name}`");
        }
    }
    assert!(!run_bits.is_empty(), "missing RUN_* constants");

    // 3. `selfhost/src/graph/project.hd`: `Project.flags` and `ASKS_*`.
    let project_src = include_str!("../../../../selfhost/src/graph/project.hd");
    let (project_flags_section, _) = project_src
        .split_once("## What is true of a module")
        .expect("project.hd module flags marker");
    let proj_u32: BTreeMap<&str, u32> = parse_pub_lets(project_flags_section)
        .u32s
        .into_iter()
        .collect();
    let mut proj_bits = BTreeSet::new();
    for &(name, val) in front_op::project::ALL_U32 {
        assert_eq!(
            proj_u32.get(name).copied(),
            Some(val),
            "Project.flags `{name}` drifted between graph/project.hd and front::op::project"
        );
        assert!(val.is_power_of_two(), "Project flag `{name}` must be a bit");
        assert!(proj_bits.insert(val), "duplicate Project flag bit `{name}`");
    }

    let hd_asks: Vec<(&str, u8)> = parse_pub_lets(project_src)
        .u8s
        .into_iter()
        .filter(|(n, _)| n.starts_with("ASKS_"))
        .collect();
    assert_eq!(
        hd_asks.as_slice(),
        front_op::project::ALL_U8,
        "ASKS_* drifted between graph/project.hd and front::op::project"
    );

    // 4. `selfhost/src/graph/about.hd`: `GOAL_*`.
    let about_src = include_str!("../../../../selfhost/src/graph/about.hd");
    let hd_goals: Vec<(&str, u8)> = parse_pub_lets(about_src)
        .u8s
        .into_iter()
        .filter(|(n, _)| n.starts_with("GOAL_"))
        .collect();
    assert_eq!(
        hd_goals.as_slice(),
        front_op::goal::ALL_U8,
        "GOAL_* drifted between graph/about.hd and front::op::goal"
    );
}

/// Every unknown opcode, unknown sub-opcode, or out-of-context coordinator
/// request records a stage bug and triggers `OP_SRC_STATUS`.
#[test]
fn unknown_front_requests_record_stage_bug_and_stop() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);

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
    bad_claim_finish.blob(&[]);

    let mut bad_pool_send = Writer::default();
    bad_pool_send.u8(host_op::OP_POOL_SEND);
    bad_pool_send.u32(99);
    bad_pool_send.u32(0);
    bad_pool_send.u8(host_op::TASK_PARSE);
    bad_pool_send.str("Parse bad");
    bad_pool_send.blob(&[]);

    let mut bad_work_add = Writer::default();
    bad_work_add.u8(host_op::OP_RUNTIME);
    bad_work_add.u8(host_op::RT_WORK_ADD);
    bad_work_add.u8(99);
    bad_work_add.u64(1);

    let mut bad_task_begin = Writer::default();
    bad_task_begin.u8(host_op::OP_RUNTIME);
    bad_task_begin.u8(host_op::RT_TASK_BEGIN);
    bad_task_begin.u8(99);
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
            "unknown RT_WORK_ADD counter",
            bad_work_add.bytes,
            true,
            "unknown work counter 99",
        ),
        (
            "unknown RT_TASK_BEGIN task kind",
            bad_task_begin.bytes,
            true,
            "unknown task kind tag 99",
        ),
        (
            "unknown OP_EXT session sub-opcode",
            vec![host_op::OP_EXT, 99],
            true,
            "unknown OP_EXT session sub-opcode 99",
        ),
        (
            "out-of-range OP_POOL_SEND worker index",
            bad_pool_send.bytes,
            true,
            "out-of-range worker index 99",
        ),
    ];

    for (label, req, with_coord, expected) in cases {
        let (bug, stopped) = probe_front_request(&host, req, *with_coord);
        let msg = bug.unwrap_or_else(|| panic!("{label}: expected stage bug"));
        assert!(
            msg.contains(expected),
            "{label}: expected `{expected}` in `{msg}`"
        );
        assert!(stopped, "{label}: OP_SRC_STATUS did not signal stop");
    }
}

#[test]
fn driver_host_blob_free_gather_and_claim_raii() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    probe_host_primitives(&host);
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

/// An unreadable `leaves` blob from the front stage reports a stage bug
/// instead of silently dropping the REPL session.
#[test]
fn unreadable_leaves_reports_a_stage_bug() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let (rendered, go_on) = probe_corrupt_leaves(&host).expect("the header decodes");
    assert!(
        rendered.contains("what its inputs leave does not read"),
        "expected unreadable-leaves stage bug in `{rendered}`"
    );
    assert!(!go_on, "corrupt leaves must stop the run");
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
