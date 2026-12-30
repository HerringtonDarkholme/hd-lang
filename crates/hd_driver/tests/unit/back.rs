//! Unit tests for the back-half (`opt` + `code`) host protocol
//! (`hd_driver::opt_answers::back_op`):
//! 1. Bidirectional lockstep verification between Rust `back_op` and
//!    `selfhost/src/program/protocol.hd`, `selfhost/src/link/host.hd`, and
//!    `selfhost/src/link/program.hd`.
//! 2. Unreadable, unknown, or coordinator-only requests sent by a worker are
//!    rejected with an explicit stage-bug error rather than silently answered.

use std::collections::BTreeSet;

use hd_driver::testing::{back_op, probe_back_request};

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

struct Lets<'a> {
    u8s: Vec<(&'a str, u8)>,
    u32s: Vec<(&'a str, u32)>,
}

fn parse_lets(src: &str, only_pub: bool) -> Lets<'_> {
    let mut u8s = Vec::new();
    let mut u32s = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim();
        let rest = if let Some(r) = trimmed.strip_prefix("pub let ") {
            r
        } else if !only_pub {
            let Some(r) = trimmed.strip_prefix("let ") else {
                continue;
            };
            r
        } else {
            continue;
        };
        let Some((lhs, rhs)) = rest.split_once('=') else {
            continue;
        };
        let Some((name, ty)) = lhs.split_once(':') else {
            continue;
        };
        let (name, ty, rhs) = (name.trim(), ty.trim(), rhs.trim());
        match ty {
            "u8" => {
                if let Ok(v) = u8::try_from(parse_int(rhs)) {
                    u8s.push((name, v));
                }
            }
            "u32" => u32s.push((name, parse_int(rhs))),
            _ => {}
        }
    }
    Lets { u8s, u32s }
}

/// Every `pub let` constant in `selfhost/src/program/protocol.hd` matches
/// `hd_driver::opt_answers::back_op` in name, type, value, and order, and
/// matches `selfhost/src/link/host.hd` and `selfhost/src/link/program.hd` for
/// the shared link host/flag constants.
#[test]
fn protocol_constants_match_selfhost_back_protocol_hd() {
    let protocol_src = include_str!("../../../../selfhost/src/program/protocol.hd");
    let protocol = parse_lets(protocol_src, true);
    assert_eq!(
        protocol.u8s.as_slice(),
        back_op::ALL_U8,
        "selfhost/src/program/protocol.hd and hd_driver::opt_answers::back_op u8 constants drifted"
    );
    assert_eq!(
        protocol.u32s.as_slice(),
        back_op::ALL_U32,
        "selfhost/src/program/protocol.hd and hd_driver::opt_answers::back_op u32 constants drifted"
    );

    // No duplicate values within each u8 namespace.
    for prefix in [
        "JOB_", "KIND_", "CG_", "GOAL_", "BUILD_", "STOP_", "SPAN_", "LH_", "WHY_",
    ] {
        let mut seen = BTreeSet::new();
        for &(name, val) in back_op::ALL_U8 {
            if name.starts_with(prefix) {
                assert!(
                    seen.insert(val),
                    "duplicate back_op value {val} in namespace {prefix} ({name})"
                );
            }
        }
    }

    // Cross-check `LH_*` against `selfhost/src/link/host.hd`.
    let link_host_src = include_str!("../../../../selfhost/src/link/host.hd");
    let link_host = parse_lets(link_host_src, true);
    let expected_lh: Vec<(String, u8)> = link_host
        .u8s
        .iter()
        .map(|&(name, val)| (format!("LH_{name}"), val))
        .collect();
    let actual_lh: Vec<(String, u8)> = back_op::ALL_U8
        .iter()
        .filter(|&&(name, _)| name.starts_with("LH_"))
        .map(|&(name, val)| (name.to_owned(), val))
        .collect();
    assert_eq!(
        expected_lh, actual_lh,
        "selfhost/src/link/host.hd and back_op::LH_* drifted"
    );

    // Cross-check `LINK_JOB_VERSION` and `LINK_*` flags against `selfhost/src/link/program.hd`.
    let link_prog_src = include_str!("../../../../selfhost/src/link/program.hd");
    let link_prog = parse_lets(link_prog_src, false);
    let find_prog = |want: &str| {
        link_prog
            .u32s
            .iter()
            .find(|&&(n, _)| n == want)
            .map_or_else(
                || panic!("missing `{want}` in selfhost/src/link/program.hd"),
                |&(_, v)| v,
            )
    };
    assert_eq!(find_prog("VERSION"), back_op::LINK_JOB_VERSION);
    let emit_request = parse_lets(
        include_str!("../../../../selfhost/src/emit/request.hd"),
        false,
    );
    assert!(
        emit_request
            .u32s
            .contains(&("VERSION", back_op::LINK_REQUEST_VERSION)),
        "selfhost/src/emit/request.hd `VERSION` is not back_op::LINK_REQUEST_VERSION"
    );
    for (hd_name, rust_val) in [
        ("OPEN", back_op::LINK_OPEN),
        ("TOOLS", back_op::LINK_TOOLS),
        ("AUDITS", back_op::LINK_AUDITS),
        ("INPUT", back_op::LINK_INPUT),
        ("NATIVE", back_op::LINK_NATIVE),
        ("STORES", back_op::LINK_STORES),
        ("COMPARES", back_op::LINK_COMPARES),
    ] {
        assert_eq!(
            find_prog(hd_name),
            rust_val,
            "selfhost/src/link/program.hd `{hd_name}` drifted from back_op"
        );
    }
}

/// Unknown, unreadable, or unauthorized back-half host requests are rejected
/// with a descriptive error rather than silently answered.
#[test]
fn unknown_or_unauthorized_back_requests_are_rejected() {
    let err =
        probe_back_request(b"no_space_framing", false).expect_err("unframed request must fail");
    assert!(err.contains("unreadable"), "unexpected error: {err}");

    let err = probe_back_request(b"totally_unknown ", true).expect_err("unknown request must fail");
    assert!(
        err.contains("unknown host request"),
        "unexpected error: {err}"
    );

    for coord_op in [
        "par_opt_batch",
        "set_summaries",
        "set_decls",
        "set_entry_roots",
        "blobs_paths",
        "link_programs",
        "render_own",
        "note_prices",
    ] {
        let req = format!("{coord_op} ");
        let err = probe_back_request(req.as_bytes(), false)
            .expect_err("worker calling coordinator-only op must fail");
        assert!(
            err.contains("coordinator-only"),
            "unexpected error for `{coord_op}`: {err}"
        );
        probe_back_request(req.as_bytes(), true)
            .unwrap_or_else(|e| panic!("coordinator should be allowed `{coord_op}`: {e}"));
    }

    for worker_op in [
        "section",
        "docs",
        "body",
        "guards",
        "loan",
        "sole_caller",
        "constant",
        "sources",
        "item",
        "untyped",
        "impls",
        "plans",
        "start",
        "c_hosts",
        "c_build",
        "c_sections",
        "c_owned",
    ] {
        let req = format!("{worker_op} ");
        probe_back_request(req.as_bytes(), false)
            .unwrap_or_else(|e| panic!("worker should be allowed `{worker_op}`: {e}"));
    }
}
