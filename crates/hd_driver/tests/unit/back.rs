//! Unit tests for the back-half (`opt` + `code`) host protocol over the
//! unified `DriverHost` (`hd_driver::back::op`, `hd_driver::host::op`):
//! 1. Bidirectional lockstep verification between Rust `back::op` and
//!    `selfhost/src/program/protocol.hd`, `selfhost/src/link/host.hd`,
//!    `selfhost/src/link/program.hd`, and `selfhost/src/emit/request.hd`.
//! 2. New domain-agnostic `DriverHost` primitives (`OP_BLOB_HASH`,
//!    `OP_BLOB_SCAN`, `OP_HKV_GET`/`PUT`, `OP_KV_SLOT`, `CACHE_INLINE_MASK`,
//!    `PUT_BATCH | PUT_MIXED`, `RT_CACHE_COUNT`) including freed-blob errors.
//! 3. Back-half host-call scaling (`n` vs `4n` functions) and zero leaked
//!    `BlobArena` bytes after a full `Goal::Program` build.
//! 4. Runtime/std memory invariants (`ROOM_BYTES`, `shared_pages`).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore, EntryKind, MemoryStore, decode_entry, encode_entry};
use hd_driver::testing::{TestHost, host_op, with_host_blob_bytes, with_host_call_counts};
use hd_driver::{Executor, Goal, Host, Packages, build_packages};
use hd_project::MemorySources;

const KIND_OWNED: u8 = 9;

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

/// Every `pub let` constant in `selfhost/src/program/protocol.hd` is unique
/// within its namespace and matches `selfhost/src/link/program.hd`,
/// `selfhost/src/emit/request.hd`, and `selfhost/src/driver/slots.hd`.
#[test]
fn protocol_constants_match_selfhost_back_protocol_hd() {
    let protocol_src = include_str!("../../../../selfhost/src/program/protocol.hd");
    let protocol = parse_lets(protocol_src, true);

    // No duplicate values within each u8 namespace.
    let slots_src = include_str!("../../../../selfhost/src/driver/slots.hd");
    let slots = parse_lets(slots_src, true);
    for (lets, prefix) in [
        (&slots, "SLOT_"),
        (&slots, "NS_"),
        (&protocol, "JOB_"),
        (&protocol, "CODE_"),
        (&protocol, "NS_"),
        (&protocol, "KIND_"),
        (&protocol, "WORK_"),
        (&protocol, "GOAL_"),
        (&protocol, "BUILD_"),
        (&protocol, "STOP_"),
        (&protocol, "SPAN_"),
        (&protocol, "WHY_"),
    ] {
        let mut seen = BTreeSet::new();
        for &(name, val) in &lets.u8s {
            if name.starts_with(prefix) {
                assert!(
                    seen.insert(val),
                    "duplicate constant value {val} in namespace {prefix} ({name})"
                );
            }
        }
        assert!(!seen.is_empty(), "missing constants for prefix `{prefix}`");
    }

    let find_u32 = |lets: &Lets<'_>, want: &str, file: &str| {
        lets.u32s
            .iter()
            .find(|&&(n, _)| n == want)
            .map_or_else(|| panic!("missing `{want}` in {file}"), |&(_, v)| v)
    };
    // Cross-check `LINK_JOB_VERSION` and `LINK_*` flags against `selfhost/src/link/program.hd`.
    let link_prog_src = include_str!("../../../../selfhost/src/link/program.hd");
    let link_prog = parse_lets(link_prog_src, false);
    assert_eq!(
        find_u32(&link_prog, "VERSION", "link/program.hd"),
        find_u32(&protocol, "LINK_JOB_VERSION", "program/protocol.hd")
    );
    let emit_request = parse_lets(
        include_str!("../../../../selfhost/src/emit/request.hd"),
        false,
    );
    assert_eq!(
        find_u32(&emit_request, "VERSION", "emit/request.hd"),
        find_u32(&protocol, "LINK_REQUEST_VERSION", "program/protocol.hd")
    );
    for (hd_name, proto_name) in [
        ("OPEN", "LINK_OPEN"),
        ("TOOLS", "LINK_TOOLS"),
        ("AUDITS", "LINK_AUDITS"),
        ("INPUT", "LINK_INPUT"),
        ("NATIVE", "LINK_NATIVE"),
        ("STORES", "LINK_STORES"),
        ("COMPARES", "LINK_COMPARES"),
    ] {
        assert_eq!(
            find_u32(&link_prog, hd_name, "link/program.hd"),
            find_u32(&protocol, proto_name, "program/protocol.hd"),
            "selfhost/src/link/program.hd `{hd_name}` drifted from `{proto_name}`"
        );
    }
}

/// Verifies the domain-agnostic primitives added for Phase 2 (`OP_BLOB_HASH`,
/// `OP_BLOB_SCAN`, `OP_HKV_GET`/`PUT`, `OP_KV_SLOT`, `CACHE_INLINE_MASK`,
/// `PUT_BATCH | PUT_MIXED`, `RT_CACHE_COUNT`) and freed-blob error checks.
#[test]
fn back_host_primitives_work_and_reject_freed_blobs() {
    let sources = MemorySources::default();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let mut th = TestHost::new(&host);

    // 1. Put a record-table blob and test `OP_BLOB_SCAN` + `OP_BLOB_HASH`.
    let mut table = Writer::default();
    table.u32(2);
    table.bytes.extend_from_slice(&[1, 2, 3]);
    table.u32(2);
    table.u32(5);
    table.bytes.extend_from_slice(&[4, 5, 6]);
    table.u32(0);
    table.u32(12);
    table.bytes.extend_from_slice(b"hialphabeta-payload");

    let mut put = Writer::default();
    put.u8(host_op::OP_BLOB_PUT);
    put.u8(0);
    put.u32(1);
    put.blob(&table.bytes);
    let rep = th.serve(&put.bytes).expect("OP_BLOB_PUT");
    let mut rr = Reader::new(&rep);
    let _ = (rr.u32(), rr.u32(), rr.count());
    let blob_id = rr.u32();
    assert_ne!(blob_id, 0);

    let mut scan = Writer::default();
    scan.u8(host_op::OP_BLOB_SCAN);
    scan.u32(1);
    scan.u32(blob_id);
    scan.u8(3);
    let srep = th.serve(&scan.bytes).expect("OP_BLOB_SCAN");
    let mut sr = Reader::new(&srep);
    assert_eq!(sr.u8(), 1);
    assert_eq!(sr.count(), 2);
    let p0 = [sr.u8(), sr.u8(), sr.u8()];
    let head0 = (sr.u32(), sr.u32());
    let (off0, len0) = (sr.u32(), sr.u32());
    let p1 = [sr.u8(), sr.u8(), sr.u8()];
    let head1 = (sr.u32(), sr.u32());
    let (off1, len1) = (sr.u32(), sr.u32());
    assert!(sr.ok() && sr.at_end());
    assert_eq!(p0, [1, 2, 3]);
    assert_eq!(p1, [4, 5, 6]);
    assert_eq!((head0, head1), ((26, 2), (28, 0)));
    assert_eq!(len0, 5);
    assert_eq!(len1, 12);

    let mut hreq = Writer::default();
    hreq.u8(host_op::OP_BLOB_HASH);
    hreq.u32(2);
    hreq.u32(blob_id);
    hreq.u32(off0);
    hreq.u32(len0);
    hreq.u32(blob_id);
    hreq.u32(off1);
    hreq.u32(len1);
    let hash_out = th.serve(&hreq.bytes).expect("OP_BLOB_HASH");
    let mut hr = Reader::new(&hash_out);
    assert_eq!(hr.hash(), hd_base::hash128(b"alpha"));
    assert_eq!(hr.hash(), hd_base::hash128(b"beta-payload"));
    assert!(hr.ok() && hr.at_end());

    // 2. Test `OP_CACHE_PUT(PUT_BATCH | PUT_MIXED)` + `OP_CACHE_GET(CACHE_INLINE_MASK)`.
    let key = Hash128(0xABCD_1234);
    let mut cput = Writer::default();
    cput.u8(host_op::OP_CACHE_PUT);
    cput.u8(KIND_OWNED);
    cput.u8(host_op::PUT_BATCH | host_op::PUT_MIXED);
    cput.u32(1);
    cput.hash(key);
    cput.u32(3);
    cput.u8(0);
    cput.blob(b"told-sec");
    cput.u8(0);
    cput.blob(b"reads-sec");
    cput.u8(1);
    cput.u32(blob_id);
    th.serve(&cput.bytes).expect("OP_CACHE_PUT mixed batch");

    let mut cget = Writer::default();
    cget.u8(host_op::OP_CACHE_GET);
    cget.u8(KIND_OWNED);
    cget.u8(host_op::CACHE_INLINE_MASK);
    cget.u8(3);
    cget.u8(0);
    cget.u32(1);
    cget.hash(key);
    let crep = th.serve(&cget.bytes).expect("OP_CACHE_GET masked");
    let mut cr = Reader::new(&crep);
    assert_eq!(cr.u8(), 1);
    assert_eq!(cr.count(), 3);
    assert_eq!(cr.blob(), b"told-sec");
    assert_eq!(cr.blob(), b"reads-sec");
    let body_blob = cr.u32();
    let body_len = cr.u32();
    assert_ne!(body_blob, 0);
    assert_eq!(body_len as usize, table.bytes.len());
    assert!(cr.ok() && cr.at_end());

    // 3. Free blobs and verify `OP_BLOB_HASH` and `OP_BLOB_SCAN` reject freed ids.
    let mut free = Writer::default();
    free.u8(host_op::OP_BLOB_FREE);
    free.u32(2);
    free.u32(blob_id);
    free.u32(body_blob);
    th.serve(&free.bytes).expect("OP_BLOB_FREE");
    assert!(
        th.serve(&hreq.bytes).is_err(),
        "OP_BLOB_HASH must reject freed blob"
    );
    assert!(
        th.serve(&scan.bytes).is_err(),
        "OP_BLOB_SCAN must reject freed blob"
    );

    // 4. Test `OP_HKV_PUT` (insert-only vs overwrite) and `OP_HKV_GET`.
    let hk = Hash128(42);
    let mut hput = Writer::default();
    hput.u8(host_op::OP_HKV_PUT);
    hput.u8(0);
    hput.u8(0); // insert-only
    hput.u32(1);
    hput.hash(hk);
    hput.blob(b"first");
    th.serve(&hput.bytes).expect("OP_HKV_PUT insert-only");

    let mut hput2 = Writer::default();
    hput2.u8(host_op::OP_HKV_PUT);
    hput2.u8(0);
    hput2.u8(0); // insert-only must NOT overwrite
    hput2.u32(1);
    hput2.hash(hk);
    hput2.blob(b"second");
    th.serve(&hput2.bytes)
        .expect("OP_HKV_PUT insert-only second");

    let mut hget = Writer::default();
    hget.u8(host_op::OP_HKV_GET);
    hget.u8(0);
    hget.u32(2);
    hget.hash(hk);
    hget.hash(Hash128(99));
    let grep = th.serve(&hget.bytes).expect("OP_HKV_GET");
    let mut gr = Reader::new(&grep);
    assert_eq!(gr.u8(), 1);
    assert_eq!(gr.blob(), b"first");
    assert_eq!(gr.u8(), 0);
    assert!(gr.ok() && gr.at_end());

    // 5. Test `OP_KV_SLOT` push & batch get.
    let mut push = Writer::default();
    push.u8(host_op::OP_KV_SLOT);
    push.u8(host_op::SLOT_PUSH);
    push.u8(0);
    push.blob(b"slot-zero");
    let prep = th.serve(&push.bytes).expect("OP_KV_SLOT push");
    assert_eq!(Reader::new(&prep).u32(), 0);

    let mut sget = Writer::default();
    sget.u8(host_op::OP_KV_SLOT);
    sget.u8(host_op::SLOT_GET);
    sget.u8(0);
    sget.u32(2);
    sget.u32(0);
    sget.u32(5);
    let slot_out = th.serve(&sget.bytes).expect("OP_KV_SLOT get");
    let mut sgr = Reader::new(&slot_out);
    assert_eq!(sgr.u8(), 1);
    assert_eq!(sgr.blob(), b"slot-zero");
    assert_eq!(sgr.u8(), 0);
    assert!(sgr.ok() && sgr.at_end());

    // 6. Test `RT_CACHE_COUNT`.
    let mut cc = Writer::default();
    cc.u8(host_op::OP_RUNTIME);
    cc.u8(host_op::RT_CACHE_COUNT);
    cc.u8(KIND_OWNED);
    cc.u32(3);
    cc.u32(2);
    th.serve(&cc.bytes).expect("RT_CACHE_COUNT");
}

/// Back-half host-call counts stay batched per round (growing far below 4x when
/// function count quadruples), and zero `BlobArena` bytes leak after build end.
#[test]
fn back_half_host_calls_scale_with_rounds_and_leak_zero_blobs() {
    let measure = |n: usize| -> (usize, usize) {
        let mut src = String::new();
        for i in 0..n {
            let _ = writeln!(src, "fn fn_{i}(x: i64) -> i64:\n    x + {i}\n");
        }
        src.push_str("pub fn main() -> void:\n    let mut s: i64 = 0\n");
        for i in 0..n {
            let _ = writeln!(src, "    s += fn_{i}(s)");
        }
        let mut sources = MemorySources::default();
        sources.insert("main.hd", &src);
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let ((out, calls), end_live, _peak) = with_host_blob_bytes(|| {
            with_host_call_counts(|| {
                build_packages(
                    &host,
                    "scale_back",
                    &Packages::default(),
                    &Goal::Program {
                        entry: "main".to_owned(),
                    },
                )
            })
        });
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert!(out.wasm.is_some(), "expected linked wasm");
        drop(out);
        let total: usize = calls.iter().sum();
        (total, end_live)
    };

    let (calls_10, live_10) = measure(10);
    let (calls_40, live_40) = measure(40);
    assert_eq!(
        live_10, 0,
        "BlobArena leaked {live_10} bytes on 10-fn build"
    );
    assert_eq!(
        live_40, 0,
        "BlobArena leaked {live_40} bytes on 40-fn build"
    );
    assert!(
        calls_40 < calls_10 * 2,
        "expected batched host calls across 4x functions: 10 fns = {calls_10}, 40 fns = {calls_40}"
    );
}

/// A `first_use` std module whose stored `Check` bodies section does not
/// decode must abort the build via `ensure_mod_bodies` rather than silently
/// treating its functions as bodiless.
#[test]
fn corrupt_std_module_check_entry_aborts_build() {
    struct DamagedStdCheck<'a> {
        inner: &'a dyn CacheStore,
        memory: MemoryStore,
        target_key: Hash128,
        damaged: Arc<[u8]>,
    }

    impl CacheStore for DamagedStdCheck<'_> {
        fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
            if kind == EntryKind::Check && *key == self.target_key {
                return Some(Arc::clone(&self.damaged));
            }
            if matches!(
                kind,
                EntryKind::Owned | EntryKind::Link | EntryKind::Collected | EntryKind::Effects
            ) {
                return None;
            }
            self.memory
                .get(kind, key)
                .or_else(|| self.inner.get(kind, key))
        }

        fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
            self.memory.put(kind, key, bytes);
        }

        fn touch(&self, kind: EntryKind, key: &Hash128) {
            self.inner.touch(kind, key);
        }

        fn abandon(&self, kind: EntryKind, key: &Hash128) {
            self.inner.abandon(kind, key);
        }
    }

    let mut sources = MemorySources::default();
    sources.insert(
        "main.hd",
        "use std.text.StringBuilder\n\n\
         pub fn main() -> void:\n\
         \x20\x20\x20\x20let mut b = StringBuilder::new()\n\
         \x20\x20\x20\x20b.push(\"hi\")\n\
         \x20\x20\x20\x20_ := b.build()\n",
    );
    let warm = hd_testkit::warm_std_store();
    let probe_host = hd_testkit::serial_host(&sources, &warm);
    let probe = build_packages(
        &probe_host,
        "corrupt_std",
        &Packages::default(),
        &Goal::Program {
            entry: "main".to_owned(),
        },
    );
    assert!(probe.wasm.is_some(), "{}", probe.render());
    let target_key = probe
        .counters
        .check_keys
        .iter()
        .find_map(|(m, k)| (m == "std.text").then_some(*k))
        .expect("std.text check key");
    let raw = warm
        .get(EntryKind::Check, &target_key)
        .expect("std.text check entry in warm std store");
    let (hdr, secs) = decode_entry(&raw).expect("std.text check entry decodes");
    assert!(secs.len() >= 4 && !secs[3].1.is_empty(), "std.text bodies");
    // Truncated body table (count = 1, 1 byte trailing): valid cache framing
    // so `front` accepts the entry, but `OP_BLOB_SCAN` in `ensure_mod_bodies`
    // answers 0.
    let bad_bodies: &[u8] = &[1, 0, 0, 0, 0xFF];
    let rebuilt_secs: Vec<(u16, u32, std::borrow::Cow<'_, [u8]>)> = secs
        .iter()
        .enumerate()
        .map(|(i, (meta, payload))| {
            let bytes = if i == 3 {
                bad_bodies.into()
            } else {
                meta.plain(payload).expect("a whole section")
            };
            (meta.kind, meta.rows, bytes)
        })
        .collect();
    let rebuilt_secs: Vec<(u16, u32, &[u8])> = rebuilt_secs
        .iter()
        .map(|(kind, rows, bytes)| (*kind, *rows, &**bytes))
        .collect();
    let damaged: Arc<[u8]> = encode_entry(
        EntryKind::Check,
        hdr.layout,
        hdr.key,
        hdr.toolchain,
        hdr.flags,
        &rebuilt_secs,
    )
    .into();

    for executor in [
        hd_driver::Executor::Serial(hd_driver::sched::SerialOrder::Fifo),
        Executor::Pool(2),
    ] {
        let store = DamagedStdCheck {
            inner: &warm,
            memory: MemoryStore::default(),
            target_key,
            damaged: Arc::clone(&damaged),
        };
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        let out = build_packages(
            &host,
            "corrupt_std",
            &Packages::default(),
            &Goal::Program {
                entry: "main".to_owned(),
            },
        );
        let rendered = out.render();
        assert!(
            out.wasm.is_none(),
            "damaged std check entry must not produce wasm"
        );
        assert!(
            rendered.contains("a module's check entry did not decode"),
            "expected decode-abort error, got:\n{rendered}"
        );
    }
}

/// The range proofs bound a list's length by `room_bytes` of
/// `selfhost/src/layout/facts.hd`; std's `room_bytes`, which `room`
/// compares with, is what enforces it on both 32-bit and 64-bit targets.
#[test]
fn room_bytes_match_std() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/memory.hd");
    let text = std::fs::read_to_string(path).expect("std's memory module");
    let limit = text.find("pub fn room_bytes(").expect("its limit");
    let body = text[limit..]
        .lines()
        .nth(1)
        .expect("a one-line body")
        .trim();
    let reserve_hex = body
        .strip_prefix("u64(~usize(0)) - 0x")
        .or_else(|| body.strip_prefix("u64(~usize(0)) - 0X"))
        .expect("room_bytes subtracts the reserved bytes from u64(~usize(0))");
    let reserve =
        u64::from_str_radix(&reserve_hex.replace('_', ""), 16).expect("a hexadecimal reserve");
    let proofs = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../selfhost/src/layout/facts.hd"
    );
    let proofs = std::fs::read_to_string(proofs).expect("the proofs' limit");
    let bound32 = proofs
        .split_once("pub let ROOM_BYTES: u64 = 0x")
        .and_then(|(_, rest)| rest.lines().next())
        .map(|hex| hex.replace('_', ""))
        .and_then(|hex| u64::from_str_radix(&hex, 16).ok())
        .expect("32-bit ROOM_BYTES");
    let bound64 = proofs
        .split_once("if usize_bits == 64: 0x")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(|hex| hex.replace('_', ""))
        .and_then(|hex| u64::from_str_radix(&hex, 16).ok())
        .expect("64-bit room_bytes");
    assert_eq!(
        u64::from(u32::MAX) - reserve,
        bound32,
        "std's 32-bit room limit"
    );
    assert_eq!(u64::MAX - reserve, bound64, "std's 64-bit room limit");
    let start = text.find("pub fn room(").expect("std.rt.memory has `room`");
    let tests: Vec<&str> = text[start..]
        .lines()
        .skip(1)
        .take_while(|l| l.is_empty() || l.starts_with(' '))
        .filter_map(|l| l.trim().strip_prefix("if bytes > "))
        .collect();
    assert_eq!(
        tests,
        ["room_bytes():"],
        "`room` must refuse more than room_bytes() bytes, in one test"
    );
}

/// The allocator's owner table has an entry for each page a shared heap
/// may have, so `owner_entry` needs no bound check.
#[test]
fn shared_pages_match_the_declared_heap() {
    use hd_base::WasmTarget;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/std/rt/alloc.hd");
    let text = std::fs::read_to_string(path).expect("std's allocator");
    let start = text.find("fn shared_pages(").expect("its `shared_pages`");
    let body = text[start..].lines().nth(1).expect("a one-line body");
    let pages: Vec<u64> = body
        .split_whitespace()
        .filter_map(|word| u64::from_str_radix(word.strip_prefix("0x")?, 16).ok())
        .collect();
    assert_eq!(
        pages,
        [WasmTarget::Wasm64, WasmTarget::Wasm32].map(hd_driver::wasm::shared_heap_pages),
        "a shared heap's pages on Wasm64, then on Wasm32: {body}"
    );
}
