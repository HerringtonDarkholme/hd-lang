//! The playground compiler's wasm exports (`crates/hd_web/DESIGN.md` §3.1).
//!
//! Owner decision 2026-10-12 (`crates/hd_web/DESIGN.md` §6, Q1): these
//! hand-written exports carry `#[unsafe(no_mangle)]`, and this module is
//! the only place in the crate where `unsafe_code` is allowed. Every buffer
//! is a `Vec` the crate owns, and JS reads and writes it through the
//! exported memory, so no raw pointer into one is read here. The one
//! `unsafe` pair is [`front_job`] and [`hd_ask`]: JS calls the second inside
//! the first, which lends it what answers a stage.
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

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use crate::Session;
use hd_stages::packed::FRAME;

use crate::stage::{Page, Serve};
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
    safe fn start_stage(frame: *const u8, frame_len: usize, at: usize, len: usize) -> u32;
    safe fn run_job(instance: u32, job: *const u8, len: usize) -> usize;
    safe fn end_stage(instance: u32);
    safe fn stage(
        frame: *const u8,
        frame_len: usize,
        at: usize,
        len: usize,
        input: *const u8,
        input_len: usize,
    ) -> usize;
    safe fn take_answer(output: *mut u8);
}

/// The answer of `len` bytes that the page holds.
fn taken(len: usize) -> Vec<u8> {
    let mut answer = vec![0; len];
    take_answer(answer.as_mut_ptr());
    answer
}

/// What the running job's requests need: [`hd_ask`] is called inside it.
struct Asked {
    /// What answers them, while no answer is being made.
    serve: Cell<Option<NonNull<Serve<'static>>>>,
    request: RefCell<Vec<u8>>,
    answer: RefCell<Vec<u8>>,
}

thread_local! {
    static ASKED: Asked = const {
        Asked {
            serve: Cell::new(None),
            request: RefCell::new(Vec::new()),
            answer: RefCell::new(Vec::new()),
        }
    };
}

/// Has the page's `instance` do `job` (`stage.rs`), whose requests `serve`
/// answers: the page calls [`hd_ask`] for each before this returns.
fn front_job(instance: u32, job: &[u8], serve: &mut Serve<'_>) -> Vec<u8> {
    let serve: NonNull<Serve<'_>> = NonNull::from(serve);
    // SAFETY: only the lifetime changes. The pointer is read by `hd_ask`
    // alone, inside the call of `run_job` below, while `serve` is borrowed
    // here and not used; it is taken back before this returns. A panic of
    // this module is a trap, after which JS calls nothing more in it.
    let serve =
        unsafe { std::mem::transmute::<NonNull<Serve<'_>>, NonNull<Serve<'static>>>(serve) };
    let before = ASKED.with(|asked| asked.serve.replace(Some(serve)));
    let len = run_job(instance, job.as_ptr(), job.len());
    ASKED.with(|asked| asked.serve.set(before));
    taken(len)
}

/// Makes the request buffer of the running job `len` bytes long (zeroed)
/// and returns its address.
#[unsafe(no_mangle)]
pub extern "C" fn hd_ask_input(len: usize) -> *mut u8 {
    ASKED.with(|asked| {
        let mut request = asked.request.borrow_mut();
        request.clear();
        request.resize(len, 0);
        request.as_mut_ptr()
    })
}

/// Answers the request in the running job's buffer, and returns the
/// answer's length. An answer never asks for another
/// (`hd_driver::selfhost`), so the job's `serve` is not in use.
#[unsafe(no_mangle)]
pub extern "C" fn hd_ask() -> usize {
    ASKED.with(|asked| {
        let mut serve = asked.serve.take().expect("a request inside a job");
        let request = asked.request.take();
        // SAFETY: `front_job` put it there, and its call of `run_job`, which
        // this one is inside, has not returned; taking it leaves no second.
        let answer = unsafe { serve.as_mut() }(&request);
        asked.serve.set(Some(serve));
        let len = answer.len();
        asked.answer.replace(answer);
        len
    })
}

/// The address of the last request's answer.
#[unsafe(no_mangle)]
pub extern "C" fn hd_ask_output() -> *const u8 {
    ASKED.with(|asked| asked.answer.borrow().as_ptr())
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
        // The state is made once, so no stage is installed before.
        let page = Page {
            start: |module| start_stage(FRAME.as_ptr(), FRAME.len(), module.start, module.len()),
            job: front_job,
            end: |instance| end_stage(instance),
            once: |module, input| {
                taken(stage(
                    FRAME.as_ptr(),
                    FRAME.len(),
                    module.start,
                    module.len(),
                    input.as_ptr(),
                    input.len(),
                ))
            },
        };
        crate::stage::install(page).unwrap_or_else(|why| panic!("{why}"));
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
