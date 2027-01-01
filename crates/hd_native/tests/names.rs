//! A function keeps its symbol while its control flow does, whatever an edit
//! does to the others: a profile of the branches finds the functions of
//! another version by their symbols.

#[path = "../codegen/names.rs"]
mod names;
#[path = "../codegen/translate.rs"]
#[expect(dead_code, reason = "only `compile.rs` reads all of it")]
mod translate;

use std::collections::BTreeSet;

use wasm_encoder::{
    BlockType, CodeSection, CustomSection, ExportKind, ExportSection, Function, FunctionSection,
    Instruction, MemorySection, MemoryType, Module, TypeSection, ValType,
};

/// A body over [`translate`]'s size of one that every part has a copy of,
/// which stores to `address` in `blocks` nested ifs.
fn body(address: i32, blocks: usize) -> Vec<Instruction<'static>> {
    let store = [
        Instruction::I32Const(address),
        Instruction::LocalGet(0),
        Instruction::I32Store8(wasm_encoder::MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        }),
    ];
    let mut body = Vec::new();
    for _ in 0..blocks {
        body.extend([Instruction::LocalGet(0), Instruction::If(BlockType::Empty)]);
    }
    for _ in 0..20 {
        body.extend(store.iter().cloned());
    }
    body.extend((0..blocks).map(|_| Instruction::End));
    body
}

/// The section `hd.positions` that gives each function its name, in which none
/// has a row.
fn positions(names: &[&str]) -> Vec<u8> {
    let count = u8::try_from(names.len()).expect("few functions");
    let mut out = vec![count];
    for name in names {
        out.push(u8::try_from(name.len()).expect("a short name"));
        out.extend(name.as_bytes());
    }
    out.push(count);
    for index in 0..count {
        out.extend([index, 0, index, 0]);
    }
    out
}

/// The functions of a stage by their names, each of an `i32` and with no result.
type Functions<'a> = [(&'a str, Vec<Instruction<'static>>)];

/// The stage of `functions` in Rust.
fn sources(functions: &Functions<'_>) -> translate::Sources {
    let mut module = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], []);
    let mut declared = FunctionSection::new();
    let mut memories = MemorySection::new();
    for _ in 0..2 {
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
    }
    let mut exports = ExportSection::new();
    exports.export("hd.init", ExportKind::Func, 0);
    exports.export("hd.poll", ExportKind::Func, 0);
    let mut code = CodeSection::new();
    for (_, body) in functions {
        declared.function(0);
        let mut function = Function::new([]);
        for instruction in body {
            function.instruction(instruction);
        }
        function.instruction(&Instruction::End);
        code.function(&function);
    }
    let names: Vec<&str> = functions.iter().map(|f| f.0).collect();
    module
        .section(&types)
        .section(&declared)
        .section(&memories)
        .section(&exports)
        .section(&code)
        .section(&CustomSection {
            name: "hd.positions".into(),
            data: positions(&names).into(),
        });
    translate::translate("cases", &module.finish(), 1).expect("a module")
}

/// The definitions in `parts`, each from its symbol on.
fn defined(parts: &[translate::Functions]) -> Vec<&str> {
    let text = parts.iter().flat_map(|part| &part.files);
    text.flat_map(|file| file.split("pub unsafe extern \"C\" fn ").skip(1))
        .collect()
}

fn symbol(definition: &str) -> String {
    let symbol = definition.split('(').next();
    symbol.unwrap_or_default().to_owned()
}

/// The symbols that the stage of `functions` defines.
fn symbols(functions: &Functions<'_>) -> BTreeSet<String> {
    let sources = sources(functions);
    defined(&sources.parts).into_iter().map(symbol).collect()
}

#[test]
fn a_symbol_says_what_a_function_is_and_not_where() {
    let before = symbols(&[
        ("a.first", body(8, 1)),
        ("a.same", body(8, 1)),
        ("a.List.push", body(8, 2)),
        ("a.List.push", body(8, 2)),
        ("", body(8, 3)),
    ]);
    assert_eq!(before.len(), 5, "{before:?}");
    assert!(
        before
            .iter()
            .any(|name| name.starts_with("hd_cases_a_List_push_")),
        "{before:?}"
    );
    // One function more in front, and every address moved.
    let after = symbols(&[
        ("a.new", body(16, 1)),
        ("a.first", body(16, 1)),
        ("a.same", body(16, 1)),
        ("a.List.push", body(16, 2)),
        ("a.List.push", body(16, 2)),
        ("", body(16, 3)),
    ]);
    assert_eq!(after.len(), 6, "{after:?}");
    assert!(before.is_subset(&after), "{before:?}\n{after:?}");
    // Another control flow is another function to a profile.
    let changed = symbols(&[
        ("a.first", body(8, 4)),
        ("a.same", body(8, 1)),
        ("a.List.push", body(8, 2)),
        ("a.List.push", body(8, 2)),
        ("", body(8, 3)),
    ]);
    assert_eq!(before.intersection(&changed).count(), 4, "{changed:?}");
}

#[test]
fn nothing_follows_a_call_of_a_function_that_never_returns() {
    let fails = [Instruction::LocalGet(0), Instruction::Call(1)];
    let functions = [
        (
            "a.caller",
            [body(8, 1), fails.to_vec(), vec![Instruction::Unreachable]].concat(),
        ),
        (
            "a.fails",
            [body(8, 1), vec![Instruction::Unreachable]].concat(),
        ),
        // One way out is enough to return.
        (
            "a.may",
            [
                body(8, 1),
                vec![
                    Instruction::Block(BlockType::Empty),
                    Instruction::LocalGet(0),
                    Instruction::BrIf(0),
                    Instruction::Return,
                    Instruction::End,
                    Instruction::Unreachable,
                ],
            ]
            .concat(),
        ),
    ];
    let sources = sources(&functions);
    let found = defined(&sources.parts);
    let of = |name: &str| {
        let named = |text: &&&str| text.starts_with(&format!("hd_cases_{name}"));
        *found.iter().find(named).expect("a function")
    };
    let head = |name: &str| of(name).lines().next().unwrap_or_default().to_owned();
    assert!(head("a_fails").ends_with("-> ! {"), "{}", head("a_fails"));
    assert!(!head("a_may").contains("->"), "{}", head("a_may"));
    // It never returns either, by the other's call alone, and needs no trap.
    assert!(!of("a_caller").contains("trap("), "{}", of("a_caller"));
}
