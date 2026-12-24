//! A ported stage called through Wasmtime (#3389): the stub syntax stage
//! of `crates/hd_driver/tests/programs/selfhost_stub`, built release for
//! Wasmtime as `hd` builds a stage, and called by `hd_driver::selfhost`.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use hd_driver::selfhost::{Ported, StageRunner, call_syntax};
use hd_run_wasmtime::Stage;
use hd_syntax::frame;

const STUB: &str =
    include_str!("../../../hd_driver/tests/programs/selfhost_stub/syntax/src/main.hd");

struct Runner(Stage);

impl StageRunner for Runner {
    fn call(&self, stage: Ported, input: Vec<u8>) -> Result<Vec<u8>, String> {
        assert_eq!(stage, Ported::Syntax);
        self.0.call(input)
    }
}

/// The stub, built once for the binary: release, tuned for Wasmtime.
fn stub() -> &'static Arc<Runner> {
    static STAGE: OnceLock<Arc<Runner>> = OnceLock::new();
    STAGE.get_or_init(|| {
        use hd_driver::{BuildProfile, EngineTarget, Goal, OptLevel, Packages};
        let mut sources = hd_project::MemorySources::default();
        sources.insert("main.hd", STUB);
        let store = hd_cache::MemoryStore::default();
        let host = hd_testkit::serial_host(&sources, &store);
        let built = hd_driver::build_packages(
            &host,
            "selfhost-stub-syntax",
            &Packages {
                build_profile: BuildProfile::Release,
                level: OptLevel::Optimized,
                target: EngineTarget::Wasmtime,
                ..Packages::default()
            },
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(built.diags.is_empty(), "{}", built.render());
        let wasm = built.wasm.expect("the stub stage builds");
        Arc::new(Runner(
            Stage::compile("syntax", &wasm).expect("the stub stage links"),
        ))
    })
}

/// The Rust stage's output frame for `text`.
fn rust_frame(text: &str) -> Vec<u8> {
    let lexed = hd_syntax::lex(text.as_bytes());
    let diagnostics = lexed.diagnostics.clone();
    let parse = hd_syntax::parse_lexed(text.as_bytes(), lexed);
    frame::encode_parse(text.len(), &diagnostics, &parse)
}

#[test]
fn the_stub_returns_the_rust_stages_columns_for_an_empty_file() {
    let out = stub().0.call(frame::encode_source(b"")).unwrap();
    assert_eq!(out, rust_frame(""), "byte for byte the Rust stage's frame");
    let syntax = call_syntax(&**stub(), "").unwrap().expect("columns");
    assert!(syntax.has_tree(), "the stub parses: no Rust parser runs");
    let parse = syntax.into_parse(b"");
    assert_eq!(parse.tree.len(), 1);
    assert!(parse.diagnostics.is_empty());
}

#[test]
fn the_stub_declines_a_file_it_cannot_lex() {
    let text = "fn main() -> void: pass\n";
    assert!(call_syntax(&**stub(), text).unwrap().is_none());
}

/// One copy per column through the whole call: the echoed columns of a
/// real file come back as `TokenBuf` and `GreenTree` with one decoder
/// copy per section, and its bytes are the frame's payload once.
#[test]
fn a_call_copies_each_column_once() {
    let text = std_text(400);
    let sent = rust_frame(&text);
    let back = stub().0.call(sent.clone()).unwrap();
    assert_eq!(back, sent, "the stub echoes a column frame");
    let read = frame::Frame::read(&back).unwrap();
    let (syntax, columns, bytes) = hd_syntax::work::count_frame_copies(|| {
        frame::decode(&back, text.as_bytes()).unwrap().unwrap()
    });
    assert!(syntax.has_tree());
    assert_eq!(columns, 20, "13 token sections and 7 tree sections");
    let payload: usize = (1..=21)
        .filter_map(|tag| section(&read, tag))
        .map(<[u8]>::len)
        .sum();
    assert_eq!(bytes, payload as u64);
    // The columns are the Rust stage's: re-encoding gives the same frame.
    let lexed = syntax.lexed.diagnostics.clone();
    let parse = syntax.into_parse(text.as_bytes());
    assert_eq!(frame::encode_parse(text.len(), &lexed, &parse), sent);
}

fn section<'a>(frame: &frame::Frame<'a>, tag: u32) -> Option<&'a [u8]> {
    use frame::Tag::*;
    let tags = [
        Source,
        TokKind,
        TokStart,
        TokEnd,
        LineFirst,
        LineStart,
        LineTok,
        LineIndent,
        LineFlags,
        ComStart,
        ComEnd,
        ComKind,
        Resync,
        LexDiagnostics,
        NodeKind,
        NodeFirst,
        NodeLast,
        NodeLen,
        ParseDiagnostics,
        Broken,
        Whole,
    ];
    frame.get(tags[tag as usize - 1])
}

/// `lines` lines of real hd text: std's sources, repeated.
fn std_text(lines: usize) -> String {
    let std = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/std");
    let mut text = String::new();
    let mut n = 0;
    'outer: loop {
        for name in ["iter.hd", "text.hd", "io.hd", "console.hd", "num.hd"] {
            for line in std::fs::read_to_string(std.join(name)).unwrap().lines() {
                text.push_str(line);
                text.push('\n');
                n += 1;
                if n == lines {
                    break 'outer;
                }
            }
        }
    }
    text
}

fn median(mut v: Vec<u64>) -> u64 {
    hd_base::SliceSort::sort_stable(&mut v[..]);
    v[v.len() / 2]
}

fn time<R>(mut run: impl FnMut() -> R) -> u64 {
    let at = Instant::now();
    std::hint::black_box(run());
    u64::try_from(at.elapsed().as_nanos()).unwrap()
}

/// The measurements of #3389, printed: run in a release build with
/// `cargo test --release -p hd_run_wasmtime --test all -- --ignored
/// selfhost_stage::measure --nocapture`.
#[test]
#[ignore = "a measurement; run it in a release build"]
fn measure() {
    const N: usize = 41;
    let stage = &stub().0;
    let empty = frame::encode_source(b"");
    for _ in 0..5 {
        stage.call(empty.clone()).unwrap();
    }
    let mut starts = Vec::new();
    let mut runs = Vec::new();
    let mut walls = Vec::new();
    for _ in 0..N {
        let at = Instant::now();
        let (_, times) = stage.call_timed(empty.clone()).unwrap();
        walls.push(u64::try_from(at.elapsed().as_nanos()).unwrap());
        starts.push(times.start_ns);
        runs.push(times.run_ns);
    }
    println!(
        "empty file: call {} us (instance start {} us, guest run {} us)",
        median(walls) / 1000,
        median(starts) / 1000,
        median(runs) / 1000
    );
    let text = std_text(10_000);
    let sent = rust_frame(&text);
    let lex = median(
        (0..N)
            .map(|_| time(|| hd_syntax::lex(text.as_bytes())))
            .collect(),
    );
    let parse = median(
        (0..N)
            .map(|_| time(|| hd_syntax::parse(text.as_bytes())))
            .collect(),
    );
    let mut echo = Vec::new();
    let mut decode = Vec::new();
    let mut guest = Vec::new();
    for _ in 0..N {
        let input = sent.clone();
        let at = Instant::now();
        let (back, times) = stage.call_timed(input).unwrap();
        echo.push(u64::try_from(at.elapsed().as_nanos()).unwrap());
        guest.push(times.run_ns);
        decode.push(time(|| frame::decode(&back, text.as_bytes()).unwrap()));
    }
    println!(
        "10k lines ({} bytes, frame {} bytes): Rust lex {} us, Rust lex+parse {} us; echo call {} us (guest run {} us), decode {} us",
        text.len(),
        sent.len(),
        lex / 1000,
        parse / 1000,
        median(echo) / 1000,
        median(guest) / 1000,
        median(decode) / 1000
    );
}
