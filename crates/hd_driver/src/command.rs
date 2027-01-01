//! A run of `driver_stage.hd` for a request that hd made
//! (`selfhost/src/driver/request.hd`): the program `hd`'s, and the compiler's own
//! tests'. What a run adds to the request is what only the host knows.
//!
//! cost: the request's bytes and its answer's, once each way.

use std::sync::Arc;

use hd_base::wire::Writer;
use hd_base::{Hash128, WasmTarget};
use hd_project::{SourceEntry, SourceSet};

use crate::host::{RawDriverOut, run_raw};
use crate::{Host, toolchains_for};

/// The job tag of the driver stage that says that hd made the request
/// (`selfhost/src/bin/driver_stage.hd`).
const TAG: u8 = b'c';

/// The package std of a run.
pub struct StdPackage {
    pub hash: Hash128,
    pub listed: Vec<SourceEntry>,
    pub id: Option<Hash128>,
    /// As `encode_pkgs_and_hosts` of `selfhost/src/driver/request.hd` writes a
    /// package.
    pub wire: Arc<[u8]>,
}

impl StdPackage {
    /// The std whose sources `set` holds and whose keys hold `hash`.
    ///
    /// cost: one listing.
    pub fn new(set: &dyn SourceSet, hash: Hash128) -> Self {
        let (listed, id) = (set.list(), set.identity());
        let mut w = Writer::default();
        w.str("std");
        w.str("std");
        w.u8(0);
        // What it requires, its entries and what its tests require.
        for _ in 0..3 {
            w.u32(0);
        }
        w.len_of(&listed);
        for e in &listed {
            w.str(&e.path);
        }
        for e in &listed {
            w.hash(e.stamp);
        }
        w.u8(u8::from(id.is_some()));
        w.u8(0);
        Self {
            hash,
            listed,
            id,
            wire: Arc::from(w.bytes),
        }
    }
}

/// What one request runs over.
pub struct CommandRun<'a> {
    pub std: &'a StdPackage,
    /// The sources of each package of the request, std's too, and after them
    /// those that the check of `[host]` reads.
    pub sets: Vec<&'a dyn SourceSet>,
    pub listed: Vec<Vec<SourceEntry>>,
    pub target: WasmTarget,
    /// What the inputs of a session before this one left.
    pub deltas: &'a [Arc<[u8]>],
    /// Whether the lines of its modules are wanted too, whatever `job` says.
    pub positions: bool,
    /// A `CmdReq` of `selfhost/src/driver/request.hd`.
    pub job: &'a [u8],
}

impl CommandRun<'_> {
    /// The run's answer, which is [`failure`]'s where the driver has none.
    #[must_use]
    pub fn go(self, host: &Host<'_>) -> RawDriverOut {
        let toolchains = toolchains_for(self.target, self.std.hash);
        let extra: Vec<_> = std::iter::once(&self.std.wire)
            .chain(self.deltas)
            .cloned()
            .collect();
        let threads = u32::try_from(host.threads()).unwrap_or(1);
        let request = |ids: &[u32]| {
            let mut w = Writer::default();
            w.u32(ids[0]);
            w.u8(u8::from(self.std.id.is_some()));
            if let Some(id) = self.std.id {
                w.hash(id);
            }
            w.len_of(&ids[1..]);
            for &id in &ids[1..] {
                w.u32(id);
            }
            w.u8(u8::from(self.positions));
            w.u32(threads);
            for key in toolchains.all() {
                w.hash(key);
            }
            w.hash(self.std.hash);
            w.bytes.extend_from_slice(self.job);
            w.u8(TAG);
            w.bytes
        };
        let mut out = run_raw(host, toolchains, self.sets, self.listed, &extra, request);
        if hd_base::trace::on() {
            for (kind, n) in &out.counters.misses {
                drop(hd_base::trace::span("made", || {
                    format!("count miss {kind} {n}")
                }));
            }
        }
        if let Some(reply) = no_answer(&out, host) {
            out.reply = reply;
        }
        out
    }
}

/// Why the driver's answer does not count, if so: std cannot be read, a file
/// changed while it ran, or a stage ended.
fn no_answer(out: &RawDriverOut, host: &Host<'_>) -> Option<Vec<u8>> {
    let bug = |stage: &str, what: &str| {
        let why = format!("the compiler hit a bug in stage {stage} ({what}); please report it");
        failure("unsupported", &format!("internal-error: {why}"))
    };
    if out.std_err {
        let why = host.std.read_error().unwrap_or_else(|| {
            "std source could not be loaded; reinstall the release, or rebuild `hd_command` and repackage std".to_owned()
        });
        return Some(failure("invalid-manifest", &why));
    }
    if let Some(why) = &out.changed {
        return Some(failure("", why));
    }
    if let Some(why) = &out.bug {
        return Some(bug(why.stage, &why.what));
    }
    out.reply
        .is_empty()
        .then(|| bug("driver", "it gives no answer"))
}

/// The answer of a run that gives one error and nothing else, as `failure` of
/// `selfhost/src/driver/cmd.hd` writes it.
fn failure(code: &str, message: &str) -> Vec<u8> {
    let mut reply = vec![0];
    reply.extend(error_report(code, message));
    reply
}

/// The list of one error that has no place, as `write_reports` of
/// `selfhost/src/diag/record.hd` writes it. `code` is empty for an error that
/// has none.
#[must_use]
pub fn error_report(code: &str, message: &str) -> Vec<u8> {
    let mut w = Writer::default();
    w.u32(1);
    w.str(code);
    w.u8(0);
    w.str(message);
    // No file, no line or column of its start or its end, and no fix or label.
    w.bytes.extend([0; 5]);
    w.u32(0);
    w.bytes
}
