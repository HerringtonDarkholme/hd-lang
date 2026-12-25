//! The syntax stage's provider on the stub stages of
//! `crates/hd_driver/tests/programs` (#3389), each built release for
//! Wasmtime as `hd` builds a stage, with an in-memory cache.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use hd_run_wasmtime::native::{Answer, Borrowed, Dispatched, Failure, Handles, HostError, wire};
use hd_syntax::columns::{self, Owned, Tag};

use super::{SyntaxCall, SyntaxStage};

/// The stage of stub package `name`, built once for the binary; the
/// methods named in `also` are the test's to serve.
fn built(name: &str, also: &[&str]) -> SyntaxStage {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hd_driver/tests/programs")
        .join(name);
    stage_of(&dir, also)
}

/// The `syntax-stage` executable of the package at `dir`, as
/// `HD_SELFHOST` builds it, but in this process's memory store.
fn stage_of(dir: &std::path::Path, also: &[&str]) -> SyntaxStage {
    let name = dir.display();
    let package = crate::disk::package_name(dir).expect("a stage package");
    let entry = crate::disk::executables(dir, &package)
        .into_iter()
        .find(|e| e.name == "syntax-stage")
        .expect("a `syntax-stage` executable")
        .file;
    let mut program = crate::disk::load_package(dir, &entry).expect("the stage package loads");
    program.only_program(&entry);
    let mut rep = crate::report::Reporter::stderr(false);
    let store = hd_cache::MemoryStore::default();
    let settings = crate::stage_settings(crate::engine::EngineKind::Wasmtime);
    let (wasm, _) = crate::compile_standalone_in(&program, settings, &mut rep, &store)
        .unwrap_or_else(|_| panic!("the {name} stage builds"));
    let stage = hd_run_wasmtime::Stage::compile("syntax", &wasm).expect("the stage links");
    SyntaxStage::serving(stage, also).expect("the stage's trait is the compiler's")
}

fn stub() -> &'static SyntaxStage {
    static STAGE: OnceLock<SyntaxStage> = OnceLock::new();
    STAGE.get_or_init(|| built("selfhost_stub", &[]))
}

const INPUTS: [&str; 4] = ["input_len", "input_bytes", "input_halves", "input_words"];

fn echo() -> &'static SyntaxStage {
    static STAGE: OnceLock<SyntaxStage> = OnceLock::new();
    STAGE.get_or_init(|| built("selfhost_echo", &INPUTS))
}

/// The real syntax stage: the `syntax-stage` executable of the checkout's
/// `selfhost` package, the ported lexer and parser.
fn ported() -> &'static SyntaxStage {
    static STAGE: OnceLock<SyntaxStage> = OnceLock::new();
    STAGE.get_or_init(|| {
        stage_of(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost"),
            &[],
        )
    })
}

/// The Rust stage's columns for `text`.
fn rust_columns(text: &str) -> Vec<(Tag, Owned)> {
    let lexed = hd_syntax::lex(text.as_bytes());
    let diagnostics = lexed.diagnostics.clone();
    let parse = hd_syntax::parse_lexed(text.as_bytes(), lexed);
    columns::export(&diagnostics, &parse)
}

/// The echo stage's provider: the compiler's, and the `input_*` methods,
/// which lend it `columns` to give back.
struct Echo {
    call: SyntaxCall,
    columns: Arc<Vec<(Tag, Owned)>>,
    /// The method index of each `input_*` method, in [`INPUTS`] order.
    inputs: [Option<usize>; 4],
}

fn echo_dispatch(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    handles: &mut Handles,
) -> Dispatched {
    let echo = wire::provider::<Echo>(provider)?;
    let Some(input) = echo.inputs.iter().position(|i| *i == Some(method)) else {
        return echo.call.serve(method, args, borrowed);
    };
    let d = &mut wire::Decoder::new(args);
    let n = d.unsigned().map_err(Failure::Threw)?;
    let tag = super::column_tag(n).map_err(|why| Failure::Threw(HostError(why)))?;
    d.finish().map_err(Failure::Threw)?;
    let Some((_, column)) = echo.columns.iter().find(|(t, _)| *t == tag) else {
        return Err(wire::unknown_method(method).into());
    };
    match (input, column) {
        (0, column) => {
            let mut e = wire::Encoder::new(handles);
            let len = match column {
                Owned::Bytes(v) => v.len(),
                Owned::Halves(v) => v.len(),
                Owned::Words(v) => v.len(),
            };
            e.unsigned(len as u64);
            return Ok(Answer::Ready(e.into_bytes()));
        }
        (1, Owned::Bytes(v)) => borrowed
            .slice_mut::<u8>(0)
            .map_err(Failure::Threw)?
            .copy_from_slice(v),
        (2, Owned::Halves(v)) => {
            borrowed
                .slice_mut::<u16>(0)
                .map_err(Failure::Threw)?
                .copy_from_slice(v);
        }
        (3, Owned::Words(v)) => {
            borrowed
                .slice_mut::<u32>(0)
                .map_err(Failure::Threw)?
                .copy_from_slice(v);
        }
        _ => return Err(wire::unknown_method(method).into()),
    }
    Ok(Answer::Ready(Vec::new()))
}

/// One echo call on `text`, given back its Rust columns.
fn echo_call(
    text: &Arc<str>,
    columns: &Arc<Vec<(Tag, Owned)>>,
) -> (Option<hd_syntax::columns::Syntax>, super::CallCost) {
    let stage = echo();
    let contract = stage.stage.contract().expect("a contract");
    let methods = &contract.interfaces[0].methods;
    let inputs = INPUTS.map(|name| methods.iter().position(|m| m.member == name));
    let columns = Arc::clone(columns);
    stage
        .call(text, move |call| {
            let echo = Echo {
                call,
                columns,
                inputs,
            };
            (Box::new(echo), echo_dispatch)
        })
        .expect("the echo call")
}

#[test]
fn the_stub_gives_the_rust_stages_columns_for_an_empty_file() {
    let syntax = stub().syntax(&Arc::from("")).unwrap().expect("columns");
    assert!(syntax.has_tree(), "the stub parses: no Rust parser runs");
    let lexed = syntax.lexed.diagnostics.clone();
    let parse = syntax.into_parse(b"");
    assert_eq!(columns::export(&lexed, &parse), rust_columns(""));
    assert_eq!(parse.tree.len(), 1);
}

#[test]
fn the_stub_declines_a_file_it_cannot_lex() {
    let text: Arc<str> = Arc::from("fn main() -> void: pass\n");
    assert!(stub().syntax(&text).unwrap().is_none());
}

#[test]
fn a_stage_whose_columns_make_no_syntax_fails_with_the_reason() {
    let stage = built("selfhost_malformed", &[]);
    let error = stage.syntax(&Arc::from("x")).unwrap_err();
    assert!(error.contains("no TokStart column"), "{error}");
}

/// One copy per column each way (#3389): the source crosses into the
/// stage with one copy, and each column the stage gives crosses out
/// with one, so the call copies the source's bytes and the columns'
/// bytes once each. The echo's own `input_*` copies, the columns' way
/// in, are the test provider's and not counted.
#[test]
fn a_call_copies_the_source_and_each_column_once() {
    let text: Arc<str> = Arc::from(std_text(400));
    let columns = Arc::new(rust_columns(&text));
    let (syntax, cost) = echo_call(&text, &columns);
    let syntax = syntax.expect("the echoed columns");
    assert!(syntax.has_tree());
    let column_bytes: usize = columns.iter().map(|(_, c)| c.column().bytes()).sum();
    assert_eq!(
        cost.copies,
        1 + 20,
        "the source, then 13 token and 7 tree columns"
    );
    assert_eq!(cost.bytes, (text.len() + column_bytes) as u64);
    // The columns are the Rust stage's: exporting them again gives the
    // same columns.
    let lexed = syntax.lexed.diagnostics.clone();
    let parse = syntax.into_parse(text.as_bytes());
    assert_eq!(columns::export(&lexed, &parse), *columns);
}

const LEXER_ERRORS: &str = include_str!("../../../tests/all/programs/selfhost/lexer_errors.hd");

const PARSER_ERRORS: &str = include_str!("../../../tests/all/programs/selfhost/parser_errors.hd");

/// The ported lexer and parser, run as the compiler runs them, give the
/// Rust stage's tokens, tree and diagnostics, their messages and fixes
/// included, each column lent to the compiler and copied once.
#[test]
fn the_ported_syntax_gives_the_rust_stages_columns_through_lent_lists() {
    let texts = [
        String::new(),
        std_text(400),
        LEXER_ERRORS.to_owned(),
        PARSER_ERRORS.to_owned(),
    ];
    for text in texts {
        let text: Arc<str> = Arc::from(text);
        let (syntax, cost) = ported()
            .call(&text, |call| (Box::new(call), super::dispatch))
            .expect("the stage's call");
        let syntax = syntax.expect("the stage's columns");
        assert!(syntax.has_tree(), "the stage parses too");
        let lexed = syntax.lexed.diagnostics.clone();
        let parse = syntax.into_parse(text.as_bytes());
        assert_eq!(
            columns::export(&lexed, &parse),
            rust_columns(&text),
            "the columns of {text:?}"
        );
        assert_eq!(
            cost.copies,
            1 + 20,
            "the source, then 13 token and 7 tree columns"
        );
    }
    let errors = hd_syntax::parse(PARSER_ERRORS.as_bytes()).diagnostics;
    assert!(errors.len() > 3, "{errors:?}");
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

fn nanos(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// The measurements of #3389, printed: run in a release build with
/// `cargo test --release -p hd_command --features wasmtime --lib --
/// --ignored stage::tests::measure --nocapture`.
#[test]
#[ignore = "a measurement; run it in a release build"]
fn measure() {
    const N: usize = 41;
    let empty: Arc<str> = Arc::from("");
    for _ in 0..5 {
        stub().syntax(&empty).unwrap();
    }
    let (mut walls, mut starts, mut runs) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..N {
        let at = Instant::now();
        let (_, cost) = stub()
            .call(&empty, |call| (Box::new(call), super::dispatch))
            .unwrap();
        walls.push(nanos(at));
        starts.push(cost.times.start_ns);
        runs.push(cost.times.run_ns);
    }
    println!(
        "empty file: call {} us (instance start {} us, guest run {} us)",
        median(walls) / 1000,
        median(starts) / 1000,
        median(runs) / 1000
    );
    let text: Arc<str> = Arc::from(std_text(10_000));
    let columns = Arc::new(rust_columns(&text));
    let lex = median(
        (0..N)
            .map(|_| {
                let at = Instant::now();
                std::hint::black_box(hd_syntax::lex(text.as_bytes()));
                nanos(at)
            })
            .collect(),
    );
    let parse = median(
        (0..N)
            .map(|_| {
                let at = Instant::now();
                std::hint::black_box(hd_syntax::parse(text.as_bytes()));
                nanos(at)
            })
            .collect(),
    );
    let (mut echo, mut guest) = (Vec::new(), Vec::new());
    let mut bytes = 0;
    for _ in 0..N {
        let at = Instant::now();
        let (syntax, cost) = echo_call(&text, &columns);
        std::hint::black_box(syntax);
        echo.push(nanos(at));
        guest.push(cost.times.run_ns);
        bytes = cost.bytes;
    }
    println!(
        "10k lines ({} bytes, {} bytes copied out of the stage with the source): Rust lex {} us, Rust lex+parse {} us; echo call {} us (guest run {} us), columns taken in the call",
        text.len(),
        bytes,
        lex / 1000,
        parse / 1000,
        median(echo) / 1000,
        median(guest) / 1000,
    );
    let (mut real, mut guest) = (Vec::new(), Vec::new());
    for _ in 0..N {
        let at = Instant::now();
        let (syntax, cost) = ported()
            .call(&text, |call| (Box::new(call), super::dispatch))
            .unwrap();
        std::hint::black_box(syntax);
        real.push(nanos(at));
        guest.push(cost.times.run_ns);
    }
    println!(
        "10k lines: the ported stage's call {} us (guest run {} us), against the Rust lex+parse {} us",
        median(real) / 1000,
        median(guest) / 1000,
        parse / 1000
    );
}
