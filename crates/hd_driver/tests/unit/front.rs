//! Unit tests for the front stage host protocol (`hd_driver::front`):
//! 1. Bidirectional lockstep verification between Rust `front::op` and
//!    `selfhost/src/front/protocol.hd`.
//! 2. Every unknown opcode or sub-opcode records a stage bug and triggers
//!    `OP_STOP_CHECK` so the run stops immediately instead of reading as
//!    "no entry".

use std::collections::BTreeSet;

use hd_base::Hash128;
use hd_base::wire::Writer;
use hd_cache::MemoryStore;
use hd_driver::testing::{front_op as op, probe_front_request};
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

/// Every `pub let` constant in `selfhost/src/front/protocol.hd` matches
/// `hd_driver::front::op` in name, type, value, and order, with no duplicates
/// within each namespace.
#[test]
fn protocol_constants_match_selfhost_protocol_hd() {
    let src = include_str!("../../../../selfhost/src/front/protocol.hd");
    let mut hd_u8: Vec<(&str, u8)> = Vec::new();
    let mut hd_u32: Vec<(&str, u32)> = Vec::new();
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
                hd_u8.push((name, v));
            }
            "u32" => hd_u32.push((name, parse_int(rhs))),
            other => panic!("unexpected protocol constant type `{other}` in `{line}`"),
        }
    }
    assert_eq!(
        hd_u8.as_slice(),
        op::ALL_U8,
        "selfhost/src/front/protocol.hd and hd_driver::front::op u8 constants drifted"
    );
    assert_eq!(
        hd_u32.as_slice(),
        op::ALL_U32,
        "selfhost/src/front/protocol.hd and hd_driver::front::op u32 constants drifted"
    );

    for prefix in [
        "OP_",
        "KIND_",
        "WORK_",
        "PB_",
        "FS_",
        "SESS_",
        "W_",
        "PART_",
        "SKIM_MODE_",
        "REC_",
        "FOUND_",
    ] {
        let mut seen = BTreeSet::new();
        for &(name, val) in op::ALL_U8 {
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
}

/// Every unknown opcode, unknown sub-opcode, or out-of-context coordinator
/// request records a stage bug and triggers `OP_STOP_CHECK`.
#[test]
fn unknown_front_requests_record_stage_bug_and_stop() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);

    let mut bad_record = Writer::default();
    bad_record.u8(op::OP_RECORD_WRITE);
    bad_record.hash(Hash128(1));
    bad_record.u32(0);
    bad_record.u32(0);
    bad_record.u8(0);
    bad_record.blob(&[]);
    bad_record.u32(1);
    bad_record.u8(99);

    let mut bad_worker_idx = Writer::default();
    bad_worker_idx.u8(op::OP_START_JOB);
    bad_worker_idx.u32(99);
    bad_worker_idx.u32(0);
    bad_worker_idx.str("Parse bad");
    bad_worker_idx.blob(&[]);

    let cases: &[(&str, Vec<u8>, bool, &str)] = &[
        ("empty request", vec![], true, "empty host request"),
        (
            "unknown top-level opcode",
            vec![0x55],
            true,
            "unknown host request opcode 85",
        ),
        (
            "coordinator-only opcode outside coordinator",
            vec![op::OP_INIT_SOURCES],
            false,
            "coordinator-only request opcode",
        ),
        (
            "unknown OP_CACHE_GET kind",
            vec![op::OP_CACHE_GET, 99],
            true,
            "unknown cache entry kind 99",
        ),
        (
            "unknown OP_CACHE_PUT kind",
            vec![op::OP_CACHE_PUT, 99],
            true,
            "unknown cache entry kind 99",
        ),
        (
            "unknown OP_WORK_ADD counter",
            vec![op::OP_WORK_ADD, 99, 1, 0, 0, 0, 0, 0, 0, 0],
            true,
            "unknown work counter 99",
        ),
        (
            "unknown OP_HOST_FS sub-opcode",
            vec![op::OP_HOST_FS, 99],
            true,
            "unknown OP_HOST_FS sub-opcode 99",
        ),
        (
            "unknown OP_SESSION sub-opcode",
            vec![op::OP_SESSION, 99],
            true,
            "unknown OP_SESSION sub-opcode 99",
        ),
        (
            "unknown OP_PUBLISH_BATCH tag",
            vec![op::OP_PUBLISH_BATCH, 99],
            true,
            "unknown OP_PUBLISH_BATCH tag 99",
        ),
        (
            "unknown OP_WORKER_GET sub-opcode",
            vec![op::OP_WORKER_GET, 99],
            true,
            "unknown OP_WORKER_GET sub-opcode 99",
        ),
        (
            "unknown OP_WORKER_GET check-part slot",
            vec![op::OP_WORKER_GET, op::W_CHECK_PART, 0, 0, 0, 0, 99],
            true,
            "check-part slot 99",
        ),
        (
            "unknown OP_RECORD_WRITE piece tag",
            bad_record.bytes,
            true,
            "unknown OP_RECORD_WRITE piece tag 99",
        ),
        (
            "out-of-range OP_START_JOB worker index",
            bad_worker_idx.bytes,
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
        assert!(stopped, "{label}: OP_STOP_CHECK did not signal stop");
    }
}
