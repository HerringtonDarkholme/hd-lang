//! Incremental edits to a template or its walker invalidate derived bodies.
//! Conformance covers fixed-source runtime output; this test reuses a store
//! and also checks that the deriving module is rechecked.

use std::path::Path;

use hd_testkit::Scratch;

use hd_cache::MemoryStore;
use hd_driver::{Executor, Goal, Host, NoClock, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

fn build_with(store: &MemoryStore, files: &[(&str, &str)]) -> Output {
    build_at(store, files, OptLevel::Dev)
}

fn build_at(store: &MemoryStore, files: &[(&str, &str)], level: OptLevel) -> Output {
    let mut src = MemorySources::default();
    for (name, text) in files {
        src.insert(name, text);
    }
    let host = Host {
        std: hd_testkit::std_library(),
        render_tir: &[],
        sources: &src,
        store,
        clock: &NoClock,
        executor: Executor::Serial(SerialOrder::Priority),
    };
    let packages = Packages {
        level,
        ..Packages::default()
    };
    let out = build_packages(
        &host,
        "app",
        &packages,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(out.diags.is_empty(), "{}", out.render());
    out
}

/// Runs a built program on V8 and returns its standard output.
fn run(out: &Output, name: &str) -> String {
    let wasm = out.wasm.as_ref().expect("wasm");
    let path = Scratch::unmade(
        env!("CARGO_TARGET_TMPDIR"),
        &format!("derive-run-{name}.wasm"),
    );
    std::fs::write(&path, wasm).expect("write wasm");
    let ran = hd_testkit::node::command()
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
        .arg(&path)
        .output()
        .expect("node");
    let _ = std::fs::remove_file(&path);
    assert!(
        ran.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    String::from_utf8(ran.stdout).expect("UTF-8")
}

/// The template and its walker in one module, the deriving type in
/// another: an edit of the walker's helper changes the derived output,
/// and an edit of the template method rechecks the deriving module
/// (`crates/hd_tir/DESIGN.md` §4.13.9).
#[test]
fn template_edits_change_the_derived_output_on_rebuild() {
    let show = |sep: &str, prefix: &str| {
        format!(
            "\
use std.meta.{{Structure, Field, Variant, Walker}}

pub trait Show:
    fn show(self) -> string

fn sep() -> string:
    \"{sep}\"

pub struct Shower:
    pub out: string

impl[S] Walker[S] for Shower:
    type Error = never

    fn variant(&mut self, v: Variant[S]) -> Result[void, never]:
        .Ok(())

    fn member[F < Display](&mut self, h: Field[S, F], value: &F) -> Result[void, never]:
        self.out = self.out + h.info.name + sep() + \"$value \"
        .Ok(())

impl[T] Show for T by Structure:
    fn show(self) -> string:
        let mut w = Shower {{ out: \"{prefix}\" }}
        _ := Structure::walk(&self, &mut w)
        w.out
"
        )
    };
    let main = include_str!("programs/derive_run/main.hd");
    let store = MemoryStore::default();
    let first = build_with(&store, &[("main.hd", main), ("show.hd", &show("=", ""))]);
    assert_eq!(run(&first, "edit-0"), "x=1 y=2 \n");
    let helper = build_with(&store, &[("main.hd", main), ("show.hd", &show(":", ""))]);
    assert_eq!(run(&helper, "edit-1"), "x:1 y:2 \n");
    let template = build_with(&store, &[("main.hd", main), ("show.hd", &show(":", "P "))]);
    assert_eq!(run(&template, "edit-2"), "P x:1 y:2 \n");
    assert!(
        template
            .counters
            .modules_checked
            .iter()
            .any(|m| m.ends_with("main")),
        "a template edit rechecks the deriving module: {:?}",
        template.counters.modules_checked
    );
}

/// The calls of the generated field handle named `suffix` to the count
/// of a known address (`rt:retain_known`): a copy of its facts buffer
/// is one.
fn handle_copies(out: &Output, suffix: &str) -> Result<usize, Box<dyn std::error::Error>> {
    use wasmparser::{BinaryReader, Name, NameSectionReader, Operator, Parser, Payload, TypeRef};

    let wasm = out.wasm.as_deref().ok_or("fixture has no Wasm")?;
    let mut imported = 0usize;
    let mut bodies = Vec::new();
    let mut handle = None;
    let mut copy = None;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    imported += usize::from(matches!(import?.ty, TypeRef::Func(_)));
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            Payload::CustomSection(section) if section.name() == "name" => {
                for name in
                    NameSectionReader::new(BinaryReader::new(section.data(), section.data_offset()))
                {
                    if let Name::Function(map) = name? {
                        for entry in map {
                            let entry = entry?;
                            if entry.name.ends_with(suffix) {
                                handle = Some(entry.index as usize);
                            }
                            if entry.name == "rt:retain_known" {
                                copy = Some(entry.index);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let index = handle.ok_or("fixture has no generated field handle")? - imported;
    let mut ops = bodies[index].get_operators_reader()?;
    let mut copies = 0;
    while !ops.eof() {
        if let Operator::Call { function_index } | Operator::ReturnCall { function_index } =
            ops.read()?
            && Some(function_index) == copy
        {
            copies += 1;
        }
    }
    Ok(copies)
}

/// A once handle's one count is its returned copy's: the cell keeps the
/// buffer it fills, with no copy of its own. The link's count folds take
/// the handle's other copies away, so both build optimized.
#[test]
fn once_handles_keep_a_single_facts_owner() -> Result<(), Box<dyn std::error::Error>> {
    let static_facts = concat!(
        include_str!("../cases/counts/a-generated-record-shares-its-static-facts-buffer.hd"),
        "\npub fn main() -> void $ Console:\n    println(inspect_twice())\n",
    );
    let heap_facts = include_str!(
        "../../../../spec/conformance/lang/annotations/typed-derivation/facts/cached-facts-own-each-returned-copy.hd"
    );
    for (name, source, suffix, expected) in [
        (
            "static-facts",
            static_facts,
            "Record.structure handle 0 0#0",
            "0\n",
        ),
        (
            "heap-facts",
            heap_facts,
            "Record by Structure.structure handle 0 0#0",
            "true true\n",
        ),
    ] {
        let out = build_at(
            &MemoryStore::default(),
            &[("main.hd", source)],
            OptLevel::Optimized,
        );
        assert_eq!(handle_copies(&out, suffix)?, 1, "{name}");
        assert_eq!(run(&out, name), expected);
    }
    Ok(())
}
