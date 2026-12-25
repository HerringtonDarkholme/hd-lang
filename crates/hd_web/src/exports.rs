//! The playground compiler's wasm exports (`crates/hd_web/DESIGN.md` §3.1).
//!
//! Owner decision 2026-10-12 (`crates/hd_web/DESIGN.md` §6, Q1): these
//! hand-written exports carry `#[unsafe(no_mangle)]`, and this module is
//! the only place in the crate where `unsafe_code` is allowed. There are no
//! `unsafe` blocks and no raw-pointer dereferences: every buffer is a `Vec`
//! the crate owns, and JS reads and writes it through the exported memory.
//!
//! First copy the matching std bundle with `hd_input` and call `hd_std`.
//! A compile from JS:
//!
//! 1. `p = hd_input(len)` sizes the request buffer; JS writes `len` request
//!    bytes (the format is in [`crate::wire`]) at `p`.
//! 2. `status = hd_compile()` runs the request: 0 compiled, 1 compiled with
//!    errors, 2 malformed request (or a REPL request that does not fit the
//!    session's state).
//! 3. `hd_output(kind)` and `hd_output_len(kind)` give the address and length
//!    of the response: kind 0 is the JSON text, kind 1 the program's bytes,
//!    or a REPL request's module (length 0 when there is none).
//!
//! An address stays valid until the next call. Memory may grow during any
//! call, so JS takes a fresh view of `memory.buffer` after each one.

use std::cell::RefCell;

use crate::Session;
use crate::wire;

struct State {
    session: Option<Session>,
    input: Vec<u8>,
    json: Vec<u8>,
    wasm: Vec<u8>,
}

// The input is borrowed only for each import call; Rust owns the result
// buffer and validates UTF-8 before making its String. No raw pointer is
// dereferenced in Rust. JS obtains fresh memory views after allocation.
#[link(wasm_import_module = "hd_web")]
unsafe extern "C" {
    safe fn nfc_utf8(input: *const u8, input_len: usize, output: *mut u8, capacity: usize)
    -> usize;
    safe fn stage(module: *const u8, module_len: usize, input: *const u8, len: usize) -> usize;
    safe fn take_answer(output: *mut u8);
    safe fn start(module: *const u8, module_len: usize) -> u32;
    // The page gives `asker` back to `hd_answer` and does nothing else with
    // it, during this call only.
    #[allow(improper_ctypes)]
    safe fn job(instance: u32, job: *const u8, len: usize, asker: &mut Asker<'_>) -> usize;
    safe fn close(instance: u32);
}

/// What answers the questions of a running job.
pub struct Asker<'a> {
    serve: &'a mut dyn FnMut(&[u8]) -> Vec<u8>,
}

thread_local! {
    /// A stage's question, then its answer. It is apart from `STATE`, which
    /// the running `hd_compile` holds.
    static ASKED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Makes the buffer of a stage's question `len` bytes long and returns its
/// address, for JS to write the question into.
#[unsafe(no_mangle)]
pub extern "C" fn hd_request(len: usize) -> *mut u8 {
    ASKED.with_borrow_mut(|asked| {
        asked.clear();
        asked.resize(len, 0);
        asked.as_mut_ptr()
    })
}

/// Answers the question that JS wrote into [`hd_request`]'s buffer, and
/// returns the answer's address: JS calls it while it runs the `job` that
/// `asker` came with.
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn hd_answer(asker: &mut Asker<'_>) -> *const u8 {
    let question = ASKED.take();
    let answer = (asker.serve)(&question);
    ASKED.set(answer);
    ASKED.with_borrow(|answer| answer.as_ptr())
}

/// The length of [`hd_answer`]'s answer.
#[unsafe(no_mangle)]
pub extern "C" fn hd_answer_len() -> usize {
    ASKED.with_borrow(Vec::len)
}

/// Has the page run `job` on `instance` of a stage that takes jobs.
fn run_job(instance: u32, bytes: &[u8], serve: &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let mut asker = Asker { serve };
    taken(job(instance, bytes.as_ptr(), bytes.len(), &mut asker))
}

/// The page's answer, of `len` bytes.
fn taken(len: usize) -> Vec<u8> {
    let mut answer = vec![0; len];
    take_answer(answer.as_mut_ptr());
    answer
}

/// Has the page run the stage `module` on `input` (`stage.rs`). The page
/// reads both and writes the answer into a buffer of the length it gave. It
/// knows a module it compiled by its address, so the module stays where it
/// is for the whole process.
fn run_stage(module: &'static [u8], input: &[u8]) -> Vec<u8> {
    taken(stage(
        module.as_ptr(),
        module.len(),
        input.as_ptr(),
        input.len(),
    ))
}

fn normalize_nfc(text: &str) -> String {
    let len = nfc_utf8(text.as_ptr(), text.len(), std::ptr::null_mut(), 0);
    let mut output = vec![0; len];
    let written = nfc_utf8(text.as_ptr(), text.len(), output.as_mut_ptr(), output.len());
    assert_eq!(
        written, len,
        "the NFC host changed the required buffer length"
    );
    String::from_utf8(output).expect("the NFC host returned invalid UTF-8")
}

impl Default for State {
    fn default() -> Self {
        hd_syntax::set_nfc_normalizer(normalize_nfc);
        // The state is made once, so no stages are installed before.
        let host = crate::stage::Host {
            text: run_stage,
            start: |module| start(module.as_ptr(), module.len()),
            job: run_job,
            close: |instance| close(instance),
        };
        crate::stage::install(host).unwrap_or_else(|why| panic!("{why}"));
        Self {
            session: None,
            input: Vec::new(),
            json: Vec::new(),
            wasm: Vec::new(),
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Makes the request buffer `len` bytes long (zeroed) and returns its
/// address, for JS to write the request into.
#[unsafe(no_mangle)]
pub extern "C" fn hd_input(len: usize) -> *mut u8 {
    STATE.with_borrow_mut(|s| {
        s.input.clear();
        s.input.resize(len, 0);
        s.input.as_mut_ptr()
    })
}

/// Initializes this worker from its separately fetched std bundle. The host
/// writes it with hd_input; no compiler request can run before this succeeds.
#[unsafe(no_mangle)]
pub extern "C" fn hd_std() -> u32 {
    STATE.with_borrow_mut(|state| {
        if state.session.is_some() {
            state.json = b"{\"error\":\"std is already initialized\"}".to_vec();
            return 2;
        }
        match hd_driver::StandardLibrary::from_bundle(&state.input, hd_driver::BROWSER_STD_HASH) {
            Ok(std) => {
                state.session = Some(Session::new(std));
                state.input = Vec::new();
                state.json.clear();
                0
            }
            Err(error) => {
                state.json = format!("{{\"error\":{}}}", hd_diag::quote(&error)).into_bytes();
                2
            }
        }
    })
}

/// Compiles the request buffer; the status is `wire::STATUS_*`.
#[unsafe(no_mangle)]
pub extern "C" fn hd_compile() -> u32 {
    STATE.with_borrow_mut(|s| {
        let State {
            session,
            input,
            json,
            wasm,
        } = s;
        let Some(session) = session else {
            *json = b"{\"error\":\"supply a matching std bundle before compiling\"}".to_vec();
            wasm.clear();
            return 2;
        };
        let response = wire::respond(session, input);
        *json = response.json.into_bytes();
        *wasm = response.wasm;
        response.status
    })
}

/// Builds the property engine's module for the std this worker holds
/// (`std.testing.engine`): output 1 on status 0, else the error as JSON
/// output 0 and status 2. The web build calls it once and ships the module
/// beside the std bundle.
#[unsafe(no_mangle)]
pub extern "C" fn hd_engine() -> u32 {
    STATE.with_borrow_mut(|s| {
        let Some(session) = &s.session else {
            s.json = b"{\"error\":\"supply a matching std bundle first\"}".to_vec();
            return 2;
        };
        match session.engine() {
            Ok(wasm) => {
                s.wasm = wasm.to_vec();
                s.json.clear();
                0
            }
            Err(error) => {
                s.json = format!("{{\"error\":{}}}", hd_diag::quote(&error)).into_bytes();
                s.wasm.clear();
                2
            }
        }
    })
}

/// The address of output `kind` (0 JSON, 1 wasm); null for another kind.
#[unsafe(no_mangle)]
pub extern "C" fn hd_output(kind: u32) -> *const u8 {
    STATE.with_borrow(|s| output(s, kind).map_or(std::ptr::null(), <[u8]>::as_ptr))
}

/// The length of output `kind` (0 JSON, 1 wasm); 0 for another kind.
#[unsafe(no_mangle)]
pub extern "C" fn hd_output_len(kind: u32) -> usize {
    STATE.with_borrow(|s| output(s, kind).map_or(0, <[u8]>::len))
}

fn output(s: &State, kind: u32) -> Option<&[u8]> {
    match kind {
        0 => Some(&s.json),
        1 => Some(&s.wasm),
        _ => None,
    }
}
