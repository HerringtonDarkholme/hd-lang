#![deny(unsafe_code)]
//! `hd_web`: the playground's compiler (`docs/compiler/design-overview.md` §2.1;
//! `crates/hd_web/DESIGN.md` §3.1). A [`Session`] is one worker's state: the
//! browser std bundle, one in-memory cache store (capped at [`STORE_CAP_BYTES`]),
//! and opaque REPL/editor state blobs owned by `selfhost/src/lsp/web_session.hd`.
//! Each request runs one serial `DriverHost` session (`hd_driver::host::run_raw`)
//! with a clock that reads zero, since `Instant::now()` panics on wasm32. On
//! wasm32 the crate exports nine functions over that session (the `exports`
//! module).

use std::sync::Arc;

use hd_base::diag::quote;
use hd_base::wire::{Reader, Writer};
use hd_cache::MemoryStore;
use hd_driver::{Counters, Host, StandardLibrary, WasmTarget, host, toolchains_for};
use hd_project::{MemorySources, SourceEntry, SourceSet};

// Owner decision 2026-10-12 (`crates/hd_web/DESIGN.md` §6, Q1): the wasm exports
// carry `#[unsafe(no_mangle)]`. This module is the only exception to the
// crate's `deny(unsafe_code)`; its one use of `unsafe` lends a borrow to a
// call that JS makes back.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod exports;
pub mod stage;

/// The playground package's name, which its declarations print under.
pub const PACKAGE: &str = "playground";

/// The store size past which a session drops its store: the next compile
/// is then cold (`crates/hd_web/DESIGN.md` §3.1).
pub const STORE_CAP_BYTES: usize = 64 << 20;

/// `hd_compile`'s status: compiled, and no diagnostic is an error.
pub const STATUS_OK: u32 = 0;
/// Compiled, and some diagnostic is an error.
pub const STATUS_ERRORS: u32 = 1;
/// The request did not decode, or a REPL request did not fit the session's
/// state; the JSON holds the reason.
pub const STATUS_MALFORMED: u32 = 2;

/// Request envelope kinds mirrored in `selfhost/src/lsp/web_session.hd`.
const KIND_WIRE: u8 = 0;
const KIND_ENGINE: u8 = 1;
/// Trailing `page_stage.hd` `TEXTS` tag (`WEB = 0x77`).
const WEB_TAG: u8 = b'w';

/// What one request produced: the status, the JSON text, the concatenated
/// program modules, and the run's cache/task counters.
pub struct Response {
    pub status: u32,
    pub json: String,
    /// The programs one after another; empty when the compile produced none.
    pub wasm: Vec<u8>,
    /// What the request did: tasks, store hits/misses, and checked modules.
    pub counters: Counters,
}

/// One playground worker's state.
pub struct Session {
    std: StandardLibrary,
    std_listed: Vec<SourceEntry>,
    std_pkg_wire: Arc<[u8]>,
    store: MemoryStore,
    /// Opaque REPL session state owned by `selfhost/src/lsp/web_session.hd`.
    repl_state: Option<Arc<[u8]>>,
    /// Committed opaque REPL delta blobs owned by `selfhost/src/driver/session.hd`.
    repl_deltas: Vec<Arc<[u8]>>,
    /// Pending opaque REPL delta blob waiting for its outcome.
    repl_pending_delta: Option<Arc<[u8]>>,
    /// Opaque last-completion state owned by `selfhost/src/lsp/web_session.hd`.
    lsp_state: Option<Arc<[u8]>>,
}

impl Session {
    /// Creates a worker session backed by `std` and an empty in-memory store.
    #[must_use]
    pub fn new(std: StandardLibrary) -> Session {
        let std_listed = std.list();
        let std_pkg_wire = encode_std_pkg_wire(&std_listed, std.identity().is_some());
        Session {
            std,
            std_listed,
            std_pkg_wire,
            store: MemoryStore::default(),
            repl_state: None,
            repl_deltas: Vec::new(),
            repl_pending_delta: None,
            lsp_state: None,
        }
    }

    /// Bytes currently held by the session's in-memory cache store.
    #[must_use]
    pub fn store_bytes(&self) -> usize {
        self.store.bytes()
    }

    /// Number of committed REPL delta blobs retained by this session.
    #[must_use]
    pub fn kept_repl_deltas(&self) -> usize {
        self.repl_deltas.len()
    }

    /// Total opaque session-state bytes retained across requests (REPL state,
    /// committed/pending REPL deltas, and last completion state).
    #[must_use]
    pub fn kept_state_bytes(&self) -> usize {
        self.repl_state.as_deref().map_or(0, <[u8]>::len)
            + self.repl_pending_delta.as_deref().map_or(0, <[u8]>::len)
            + self.lsp_state.as_deref().map_or(0, <[u8]>::len)
            + self.repl_deltas.iter().map(|b| b.len()).sum::<usize>()
    }

    /// Decodes and runs one playground wire request (`crates/hd_web/DESIGN.md` §3.1)
    /// in `page_stage.hd` (`WEB`) over `DriverHost`.
    pub fn respond(&mut self, request: &[u8]) -> Response {
        let out = self.run_raw_web(KIND_WIRE, request);
        let resp = self.finish_wire(out);
        self.tidy_store();
        resp
    }

    /// The property engine's module (`std.testing.engine`) for this std,
    /// which the web build ships beside the std bundle
    /// (`tools/tasks/build-web-compiler.hd`): a dev build, as every program
    /// it steps is, since the page's optimizer stage makes no other.
    pub fn engine(&self) -> Result<Arc<[u8]>, String> {
        let out = self.run_raw_web(KIND_ENGINE, &[]);
        if let Some(why) = raw_error(&self.std, &out) {
            return Err(why);
        }
        let mut r = Reader::new(&out.reply);
        let status = u32::from(r.u8());
        let json = r.str().to_owned();
        let wasm_ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        if status != STATUS_OK || wasm_ids.len() != 1 || !r.ok() {
            return Err(if json.is_empty() {
                "the property engine did not build".to_owned()
            } else {
                json
            });
        }
        out.blobs.read_arc(wasm_ids[0])
    }

    fn run_raw_web(&self, kind: u8, payload: &[u8]) -> host::RawDriverOut {
        let tc = toolchains_for(WasmTarget::Wasm32, self.std.hash);
        let none = MemorySources::default();
        let host = Host::serial(&self.std, &none, &self.store);
        let empty: Arc<[u8]> = Arc::from(&[][..]);
        let mut extra = Vec::with_capacity(3 + self.repl_deltas.len());
        extra.push(Arc::clone(&self.std_pkg_wire));
        extra.push(
            self.repl_state
                .as_ref()
                .map_or_else(|| Arc::clone(&empty), Arc::clone),
        );
        extra.push(
            self.lsp_state
                .as_ref()
                .map_or_else(|| Arc::clone(&empty), Arc::clone),
        );
        for d in &self.repl_deltas {
            extra.push(Arc::clone(d));
        }
        let std_id = self.std.identity();
        host::run_raw(
            &host,
            tc,
            vec![&self.std as &dyn SourceSet],
            vec![self.std_listed.clone()],
            &extra,
            |ids| {
                let mut w = Writer::default();
                w.u8(kind);
                w.hash(tc.front);
                w.hash(tc.bodies);
                w.hash(tc.program);
                w.hash(self.std.hash);
                match std_id {
                    Some(id) => {
                        w.u8(1);
                        w.hash(id);
                    }
                    None => w.u8(0),
                }
                w.u32(ids[0]);
                w.u32(ids[1]);
                w.u32(ids[2]);
                let deltas = &ids[3..];
                w.len_of(deltas);
                for &d in deltas {
                    w.u32(d);
                }
                // `page.wasm` (`opt/dev_builds.hd`) makes dev builds alone and verifies none.
                w.u8(0);
                w.blob(payload);
                w.u8(WEB_TAG);
                w.bytes
            },
        )
    }

    fn finish_wire(&mut self, mut out: host::RawDriverOut) -> Response {
        if let Some(why) = raw_error(&self.std, &out) {
            return refused(&why, out.counters);
        }
        let mut r = Reader::new(&out.reply);
        let status = u32::from(r.u8());
        let json = r.str().to_owned();
        let wasm_ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        let repl_state_act = r.u8();
        let repl_state_id = (repl_state_act == 2).then(|| r.u32());
        let repl_delta_act = r.u8();
        let repl_delta_id = (repl_delta_act == 2).then(|| r.u32());
        let lsp_state_act = r.u8();
        let lsp_state_id = (lsp_state_act == 2).then(|| r.u32());
        let checked: Vec<String> = (0..r.count()).map(|_| r.str().to_owned()).collect();
        if !r.ok() || !r.at_end() {
            return refused("the web stage result does not read", out.counters);
        }
        let mut wasm = Vec::new();
        for id in wasm_ids {
            match out.blobs.read(id) {
                Ok(bytes) => wasm.extend_from_slice(&bytes),
                Err(why) => return refused(&why, out.counters),
            }
        }
        match repl_state_act {
            0 => {}
            1 => self.repl_state = None,
            2 => match out.blobs.read_arc(repl_state_id.unwrap_or(0)) {
                Ok(b) => self.repl_state = (!b.is_empty()).then_some(b),
                Err(why) => return refused(&why, out.counters),
            },
            _ => return refused("the web stage result does not read", out.counters),
        }
        match repl_delta_act {
            0 => {}
            1 => {
                self.repl_deltas.clear();
                self.repl_pending_delta = None;
            }
            2 => match out.blobs.read_arc(repl_delta_id.unwrap_or(0)) {
                Ok(b) => self.repl_pending_delta = (!b.is_empty()).then_some(b),
                Err(why) => return refused(&why, out.counters),
            },
            3 => {
                if let Some(d) = self.repl_pending_delta.take() {
                    self.repl_deltas.push(d);
                }
            }
            4 => self.repl_pending_delta = None,
            _ => return refused("the web stage result does not read", out.counters),
        }
        match lsp_state_act {
            0 => {}
            1 => self.lsp_state = None,
            2 => match out.blobs.read_arc(lsp_state_id.unwrap_or(0)) {
                Ok(b) => self.lsp_state = (!b.is_empty()).then_some(b),
                Err(why) => return refused(&why, out.counters),
            },
            _ => return refused("the web stage result does not read", out.counters),
        }
        out.counters.modules_checked = checked;
        Response {
            status,
            json,
            wasm,
            counters: out.counters,
        }
    }

    /// Drops the store's new-entry list, and the store itself once it
    /// passes [`STORE_CAP_BYTES`].
    fn tidy_store(&mut self) {
        // No host writes the entries back yet, so their list only grows.
        self.store.drain_new();
        if self.store.bytes() > STORE_CAP_BYTES {
            self.store = MemoryStore::default();
        }
    }
}

fn raw_error(std: &StandardLibrary, out: &host::RawDriverOut) -> Option<String> {
    if out.std_err {
        return Some(
            std.read_error()
                .unwrap_or_else(|| "std source could not be loaded".to_owned()),
        );
    }
    if let Some(why) = &out.changed {
        return Some(why.clone());
    }
    if let Some((_, bug)) = &out.stage_stop {
        return Some(bug.what.clone());
    }
    None
}

fn refused(reason: &str, counters: Counters) -> Response {
    Response {
        status: STATUS_MALFORMED,
        json: format!("{{\"error\":{}}}", quote(reason)),
        wasm: Vec::new(),
        counters,
    }
}

/// Pre-encodes the `std` package entry for `DriverReq::open_packages_wire` once
/// per `Session`, matching `hd_driver`'s `write_packages`.
fn encode_std_pkg_wire(listed: &[SourceEntry], has_identity: bool) -> Arc<[u8]> {
    let mut w = Writer::default();
    w.str("std");
    w.str("std");
    w.u8(0);
    w.u32(0);
    w.u32(0);
    w.u32(0);
    w.len_of(listed);
    for e in listed {
        w.str(&e.path);
    }
    for e in listed {
        w.hash(e.stamp);
    }
    w.u8(u8::from(has_identity));
    w.u8(0);
    Arc::from(w.bytes)
}
